// Zaparoo Frontend
// Copyright (c) 2026 Wizzo Pty Ltd and the Zaparoo Project contributors.
// SPDX-License-Identifier: LicenseRef-PolyForm-Noncommercial-1.0.0
//
// Settings > Library > Set up Zaparoo, on a host that owns the device's
// folders and apps. A start with no folder and no games opens on it; later
// it is where a missing card or emulator is explained and fixed. The rows
// live on Settings pages; what they say is decided in
// `zaparoo_app::device_setup`, and this reads the state they need, fills
// them, and runs what the user picks.

use std::sync::{Arc, Mutex};

use slint::ComponentHandle as _;
use zaparoo_app::device_setup::{
    self as rules, AppState, ArtJob, ArtRun, ArtStatus, EmulatorStatus, Emulators, Fix, Folder,
    FolderStatus, Launcher, System, Tone,
};
use zaparoo_app::settings::{DEVICE_SETUP_PAGE, SETUP_EMULATORS_PAGE, SETUP_FOLDERS_PAGE};
use zaparoo_core::media_types::{MediaIndexParams, MediaScrapeParams};
use zaparoo_core::persist::SettingsState;
use zaparoo_core::store::MediaStatusState;

use crate::router::{lock, open_dialog, Ctx};
use crate::{ActionStatus, App, DialogButton, DialogKind, SettingsPage, SettingsRow, SetupTone};

/// The one source of box art that needs no account and covers every system.
const ART_SCRAPER: &str = "libretro-thumbnails";

/// How long a scan Core was too busy for waits before asking again.
const SCAN_RETRY: std::time::Duration = std::time::Duration::from_secs(2);

#[derive(Debug, Default)]
struct Data {
    /// A folder was added while Core was busy with another job; its games
    /// are looked for once that ends.
    scan_owed: bool,
    /// The folder or page the open dialog is about.
    folder: Option<u32>,
    url: String,
}

#[derive(Debug, Clone, Default)]
pub struct Model(Arc<Mutex<Data>>);

impl Model {
    fn with<T>(&self, f: impl FnOnce(&mut Data) -> T) -> T {
        f(&mut self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner))
    }
}

impl From<Tone> for SetupTone {
    fn from(tone: Tone) -> Self {
        match tone {
            Tone::Todo => Self::Todo,
            Tone::Optional => Self::Optional,
            Tone::Ready => Self::Ready,
            Tone::Busy => Self::Busy,
            Tone::Attention => Self::Attention,
            Tone::Waiting => Self::Waiting,
        }
    }
}

/// Everything the pages show, read once.
struct View {
    folders: Vec<Folder>,
    folder: FolderStatus,
    emulators: Emulators,
    emulator: EmulatorStatus,
    art: ArtStatus,
    playtime: Tone,
    home: Tone,
    games: u32,
    language: String,
}

fn emulators(shared: &crate::router::Shared) -> Emulators {
    let launchers: Vec<Launcher<'_>> = shared
        .launchers
        .iter()
        .map(|l| Launcher {
            system_id: &l.system_id,
            app: l.groups.first().map_or("", String::as_str),
            available: l.available,
            detected: l.detected,
            download_url: l.download_url.as_deref(),
        })
        .collect();
    rules::emulators(&launchers, &systems(shared))
}

fn systems(shared: &crate::router::Shared) -> Vec<System<'_>> {
    shared
        .systems
        .iter()
        .filter(|s| s.zap_script.is_empty())
        .map(|s| System {
            id: &s.id,
            name: &s.name,
            games: s.media_count.unwrap_or(0),
        })
        .collect()
}

fn art_run(ms: &MediaStatusState) -> ArtRun {
    let ours = ms.scrape_scraper_id == ART_SCRAPER;
    if ms.indexing || ms.optimizing || (ms.scraping && !ours) {
        ArtRun::Blocked
    } else if ms.scraping {
        ArtRun::Running {
            step: ms.scrape_current_step,
            steps: ms.scrape_total_steps,
        }
    } else if !ours {
        ArtRun::None
    } else if !ms.scrape_error.is_empty() {
        ArtRun::Failed
    } else if ms.scrape_done {
        ArtRun::Finished
    } else {
        ArtRun::None
    }
}

fn view(ctx: &Ctx) -> View {
    let ms = crate::router::media_state(ctx);
    let indexing = ms.indexing || ms.optimizing;
    let folders = ctx.folders.folders();
    let shared = lock(&ctx.shared);
    let games = rules::folder_games(&systems(&shared));
    let emulators = emulators(&shared);
    let emulator = if shared.launchers.is_empty() {
        EmulatorStatus::Unknown
    } else {
        emulators.status()
    };
    View {
        folder: rules::folder_status(
            &folders,
            games,
            indexing.then(|| rules::percent(ms.current_step, ms.total_steps)),
        ),
        art: rules::art_status(&ArtJob {
            games,
            run: art_run(&ms),
            scraped: shared.persist.settings.box_art_games,
        }),
        playtime: rules::playtime_tone(
            ctx.playtime_access.granted(),
            shared.persist.settings.playtime_was_on,
        ),
        home: rules::home_tone(ctx.home_screen.held()),
        language: shared.persist.settings.language.clone(),
        folders,
        emulators,
        emulator,
        games,
    }
}

impl View {
    fn attention(&self, ctx: &Ctx) -> bool {
        let mut tones = vec![self.folder.tone(), self.emulator.tone(), self.art.tone()];
        if ctx.playtime_access.available() {
            tones.push(self.playtime);
        }
        // With no folder there is nothing to be wrong with yet.
        self.folder != FolderStatus::None && rules::needs_attention(&tones)
    }

    fn count(&self, out: &mut SettingsRow, value: u32) {
        out.status_count = zaparoo_app::format::count(i64::from(value), &self.language).into();
        out.number = i32::try_from(value).unwrap_or(i32::MAX);
    }
}

/// How many entries the lists on the setup pages hold.
pub(crate) fn list_sizes(ctx: &Ctx) -> (usize, usize, usize) {
    if !ctx.folders.available() {
        return (0, 0, 0);
    }
    let found = emulators(&lock(&ctx.shared));
    (
        ctx.folders.folders().len(),
        found.apps.len(),
        found.missing.len(),
    )
}

fn percent(out: &mut SettingsRow, percent: Option<u8>) {
    // The slider's fields carry it: a known percent lights `lit` of 100.
    out.cells = if percent.is_some() { 100 } else { 0 };
    out.lit = i32::from(percent.unwrap_or(0));
}

/// Fill a row of the setup pages, or the row in Library that opens them.
/// True when the row is one of them.
pub(crate) fn fill(ctx: &Ctx, id: &str, item: Option<usize>, out: &mut SettingsRow) -> bool {
    match id {
        DEVICE_SETUP_PAGE => {
            // Plain, like any other page's row, until something is wrong.
            if !view(ctx).attention(ctx) {
                return false;
            }
            out.tone = SetupTone::Attention;
        }
        SETUP_FOLDERS_PAGE => {
            let view = view(ctx);
            out.glyph = "icons/Folder".into();
            out.tone = view.folder.tone().into();
            view.count(out, view.games);
            // What the picker last came back with, when it was no folder.
            let refused = match ctx.folders.status().0 {
                ActionStatus::FolderDenied => Some("denied"),
                ActionStatus::FolderFailed => Some("failed"),
                _ => None,
            };
            if refused.is_some() {
                out.tone = SetupTone::Attention;
            }
            out.value = match &view.folder {
                _ if refused.is_some() => refused.unwrap_or_default(),
                FolderStatus::None => "none",
                FolderStatus::Lost => "lost",
                FolderStatus::Unreadable(name) => {
                    out.value_name = name.into();
                    "unreadable"
                }
                FolderStatus::Scanning(done) => {
                    percent(out, *done);
                    "scanning"
                }
                FolderStatus::One(name) => {
                    out.value_name = name.into();
                    "one"
                }
                FolderStatus::Many(count) => {
                    out.item = i32::try_from(*count).unwrap_or(0);
                    "many"
                }
            }
            .into();
        }
        SETUP_EMULATORS_PAGE => {
            let view = view(ctx);
            out.glyph = "icons/Gamepad".into();
            out.tone = view.emulator.tone().into();
            out.value = match &view.emulator {
                EmulatorStatus::Unknown => "unknown",
                EmulatorStatus::NoneFound => "none",
                EmulatorStatus::Finish(app) => {
                    out.value_name = app.into();
                    "finish"
                }
                EmulatorStatus::MissingFor(system) => {
                    out.value_name = system.into();
                    "missingOne"
                }
                EmulatorStatus::MissingForMany(count) => {
                    out.item = i32::try_from(*count).unwrap_or(0);
                    "missingMany"
                }
                EmulatorStatus::Found(count) => {
                    out.item = i32::try_from(*count).unwrap_or(0);
                    "found"
                }
            }
            .into();
        }
        "setupArt" => fill_art(ctx, out),
        "setupPlaytime" => {
            let tone = view(ctx).playtime;
            out.glyph = "icons/Clock".into();
            out.tone = tone.into();
            out.value = match tone {
                Tone::Ready => "on",
                Tone::Attention => "lost",
                _ => "off",
            }
            .into();
        }
        "setupHome" => {
            let tone = view(ctx).home;
            out.glyph = "library/house".into();
            out.tone = tone.into();
            out.value = if tone == Tone::Ready { "on" } else { "off" }.into();
        }
        "setupDone" => {
            // The way out reads as done once there is something to go to.
            let ready = !ctx.folders.folders().is_empty();
            out.value = if ready { "done" } else { "skip" }.into();
        }
        "setupFolder" | "setupApp" | "setupMissing" => fill_item(ctx, id, item, out),
        _ => return false,
    }
    true
}

fn fill_art(ctx: &Ctx, out: &mut SettingsRow) {
    let view = view(ctx);
    out.glyph = "library/image".into();
    out.tone = view.art.tone().into();
    out.enabled = !matches!(view.art, ArtStatus::Waiting | ArtStatus::Running(_));
    out.value = match view.art {
        ArtStatus::Waiting => "waiting",
        ArtStatus::Offer => "offer",
        ArtStatus::Running(done) => {
            percent(out, done);
            "running"
        }
        ArtStatus::Failed => "failed",
        ArtStatus::NothingFound => "nothing",
        ArtStatus::Done(count) => {
            view.count(out, count);
            "done"
        }
    }
    .into();
}

fn fill_item(ctx: &Ctx, id: &str, item: Option<usize>, out: &mut SettingsRow) {
    let Some(index) = item else { return };
    let view = view(ctx);
    out.item = i32::try_from(index).unwrap_or(0);
    match id {
        "setupFolder" => {
            let Some(folder) = view.folders.get(index) else {
                return;
            };
            out.glyph = "icons/Folder".into();
            out.title = folder.name.as_str().into();
            out.value = if folder.readable { "ready" } else { "closed" }.into();
            out.tone = if folder.readable {
                SetupTone::Ready
            } else {
                SetupTone::Attention
            };
        }
        "setupApp" => {
            let Some(app) = view.emulators.apps.get(index) else {
                return;
            };
            out.glyph = "icons/Gamepad".into();
            out.title = app.name.as_str().into();
            out.text = app.systems.join(", ").into();
            out.value = match app.state {
                AppState::Ready => "ready",
                AppState::NeedsScan => "scan",
                AppState::NeedsSetup => "setup",
            }
            .into();
            out.tone = if app.state == AppState::Ready {
                SetupTone::Ready
            } else {
                SetupTone::Attention
            };
        }
        _ => {
            let Some(missing) = view.emulators.missing.get(index) else {
                return;
            };
            out.glyph = "library/circle-question-mark".into();
            out.title = missing.system.as_str().into();
            view.count(out, missing.games);
            let (value, app) = match &missing.fix {
                Fix::AddCore { app } => ("core", app),
                Fix::Install { app, .. } => ("install", app),
            };
            out.value = value.into();
            out.value_name = app.as_str().into();
            out.tone = SetupTone::Attention;
        }
    }
}

/// Core re-reads what is installed each time the pages open and each time
/// the user comes back to them, which may be from installing something.
pub(crate) fn opened(ctx: &Ctx, app: &App, page: SettingsPage) {
    if matches!(
        page,
        SettingsPage::DeviceSetup | SettingsPage::SetupEmulators
    ) {
        crate::launchers::refresh(ctx, app);
    }
}

#[cfg(any(feature = "hosted", all(test, feature = "mister")))]
pub(crate) fn activated(ctx: &Ctx, app: &App) {
    if app.global::<crate::Shell>().get_active_screen() == crate::Screen::Settings {
        opened(ctx, app, app.global::<crate::SettingsView>().get_page());
    }
}

/// Whether this start opens on the page: the host has no folder yet, and
/// nothing indexed came from one.
pub(crate) fn opens_first(ctx: &Ctx) -> bool {
    rules::opens_first(ctx.folders.available(), ctx.folders.known_empty())
        && rules::folder_games(&systems(&lock(&ctx.shared))) == 0
}

/// A folder was saved: look for its games, now or once Core is free.
#[cfg(feature = "hosted")]
pub(crate) fn folder_saved(ctx: &Ctx, app: &App) {
    ctx.device_setup.with(|data| data.scan_owed = true);
    scan_if_owed(ctx, app);
}

/// Core's media status changed: a scan may be owed, or box art have come in.
pub(crate) fn media_changed(ctx: &Ctx, app: &App) {
    let ms = crate::router::media_state(ctx);
    // Core only keeps the last run's count, and the next run is another
    // source's: remember this one's.
    if ms.scrape_scraper_id == ART_SCRAPER && !ms.scraping {
        let games = u32::try_from(ms.scrape_total_scraped).unwrap_or(0);
        remember(ctx, app, |settings| &mut settings.box_art_games, games);
    }
    scan_if_owed(ctx, app);
}

/// Start the scan a changed folder is owed, unless Core is busy; every
/// media status change asks again.
fn scan_if_owed(ctx: &Ctx, app: &App) {
    let ms = crate::router::media_state(ctx);
    if ms.indexing
        || ms.optimizing
        || ms.scraping
        || !crate::kiosk::allows(ctx, zaparoo_app::kiosk::Area::Index)
        || !ctx
            .device_setup
            .with(|data| std::mem::take(&mut data.scan_owed))
    {
        return;
    }
    let client = ctx.store.client();
    let weak = app.as_weak();
    let ctx2 = ctx.clone();
    ctx.handle.spawn(async move {
        let result = client
            .media_generate(MediaIndexParams { systems: None })
            .await;
        let Err(e) = result else { return };
        tracing::warn!("folder scan failed to start: {}", e.message);
        let _ = weak.upgrade_in_event_loop(move |app| {
            if e.is_transport() {
                // Reconnecting reads the media status again, which asks again.
                ctx2.device_setup.with(|data| data.scan_owed = true);
            } else if e.is_busy() {
                // Core reports a job over a moment before it takes the next.
                ctx2.device_setup.with(|data| data.scan_owed = true);
                let weak = app.as_weak();
                slint::Timer::single_shot(SCAN_RETRY, move || {
                    if let Some(app) = weak.upgrade() {
                        scan_if_owed(&ctx2, &app);
                    }
                });
            } else {
                crate::router::report_action_error(&ctx2, &app, "media_index", "");
            }
        });
    });
}

pub(crate) fn accept(ctx: &Ctx, app: &App, id: &str) {
    match id {
        "setupArt" => download_art(ctx, app),
        "setupPlaytime" if ctx.playtime_access.granted() => {
            crate::playtime_access::request(ctx, app);
        }
        "setupPlaytime" => open_dialog(
            app,
            DialogKind::SetupPlaytime,
            "",
            "",
            &[DialogButton::OpenSettings, DialogButton::NotNow],
            0,
        ),
        "setupHome" => crate::home_screen::request(ctx, app),
        "setupDone" => crate::settings::leave_setup(ctx, app),
        _ => {}
    }
}

/// Add a game folder: what to choose, then the platform's own picker.
pub(crate) fn explain_folder(app: &App) {
    open_dialog(
        app,
        DialogKind::SetupFolder,
        "",
        "",
        &[DialogButton::ChooseFolder, DialogButton::Cancel],
        0,
    );
}

pub(crate) fn accept_item(ctx: &Ctx, app: &App, id: &str, index: usize) {
    let view = view(ctx);
    match id {
        "setupFolder" => {
            let Some(folder) = view.folders.get(index) else {
                return;
            };
            ctx.device_setup.with(|data| data.folder = Some(folder.id));
            let mut buttons = vec![DialogButton::ChooseAgain];
            if ctx.folders.can_remove() {
                buttons.push(DialogButton::Remove);
            }
            buttons.push(DialogButton::Cancel);
            open_dialog(
                app,
                DialogKind::SetupManageFolder,
                &folder.name,
                "",
                &buttons,
                0,
            );
        }
        "setupApp" => {
            if view
                .emulators
                .apps
                .get(index)
                .is_some_and(|app| app.state == AppState::NeedsScan)
            {
                crate::launcher_scan::request(ctx, app);
            }
        }
        "setupMissing" => {
            let Some(missing) = view.emulators.missing.get(index) else {
                return;
            };
            let (kind, name, buttons) = match &missing.fix {
                Fix::Install { app, url } if ctx.open_url.available() => {
                    ctx.device_setup.with(|data| data.url.clone_from(url));
                    (
                        DialogKind::SetupGetApp,
                        app,
                        vec![DialogButton::OpenPage, DialogButton::NotNow],
                    )
                }
                Fix::Install { app, .. } => (DialogKind::SetupGetApp, app, vec![DialogButton::Ok]),
                Fix::AddCore { app } => (DialogKind::SetupAddCore, app, vec![DialogButton::Ok]),
            };
            open_dialog(app, kind, &missing.system, name, &buttons, 0);
        }
        _ => {}
    }
}

/// A setup dialog's button. Back answers none of them.
pub(crate) fn answered(ctx: &Ctx, app: &App, kind: DialogKind, button: DialogButton) {
    match (kind, button) {
        (DialogKind::SetupFolder, DialogButton::ChooseFolder)
        | (DialogKind::SetupManageFolder, DialogButton::ChooseAgain) => {
            crate::folder_picker::request(ctx, app);
        }
        (DialogKind::SetupManageFolder, DialogButton::Remove) => {
            let folder = ctx.device_setup.with(|data| data.folder.take());
            if folder.is_some_and(|id| ctx.folders.remove(id)) {
                // Core lists its folders when it scans, so this is what
                // takes the folder's games out of the library.
                ctx.device_setup.with(|data| data.scan_owed = true);
                scan_if_owed(ctx, app);
            }
        }
        (DialogKind::SetupPlaytime, DialogButton::OpenSettings) => {
            crate::playtime_access::request(ctx, app);
        }
        // Turned down: having had it once no longer reads as a fault.
        (DialogKind::SetupPlaytime, DialogButton::NotNow) => remember_playtime(ctx, app, false),
        (DialogKind::SetupGetApp, DialogButton::OpenPage) => {
            let url = ctx.device_setup.with(|data| std::mem::take(&mut data.url));
            if !ctx.open_url.open(&url) {
                crate::router::report_action_error(ctx, app, "open_page", &url);
            }
        }
        _ => {}
    }
    crate::settings::refresh(ctx, app);
}

/// Keep whether playtime access was on, so losing it later is noticed.
pub(crate) fn remember_playtime(ctx: &Ctx, app: &App, on: bool) {
    remember(ctx, app, |settings| &mut settings.playtime_was_on, on);
}

fn remember<T: PartialEq>(
    ctx: &Ctx,
    app: &App,
    field: impl FnOnce(&mut SettingsState) -> &mut T,
    value: T,
) {
    {
        let mut shared = lock(&ctx.shared);
        let kept = field(&mut shared.persist.settings);
        if *kept == value {
            return;
        }
        *kept = value;
    }
    crate::settings::save(ctx, app);
}

fn download_art(ctx: &Ctx, app: &App) {
    if matches!(view(ctx).art, ArtStatus::Waiting | ArtStatus::Running(_)) {
        return;
    }
    let client = ctx.store.client();
    let weak = app.as_weak();
    let ctx2 = ctx.clone();
    let wait = crate::cue::begin(ctx, app, crate::AppCue::Starting, "", "");
    ctx.handle.spawn(async move {
        let result = client
            .media_scrape(MediaScrapeParams {
                scraper_id: ART_SCRAPER.to_string(),
                systems: Vec::new(),
                scope: None,
                force: false,
            })
            .await;
        let _ = weak.upgrade_in_event_loop(move |app| {
            crate::cue::end(&ctx2, &app, wait);
            if let Err(e) = result {
                tracing::warn!("box art download failed to start: {}", e.message);
                crate::router::report_action_error(&ctx2, &app, "media_scrape", "");
            }
        });
    });
}
