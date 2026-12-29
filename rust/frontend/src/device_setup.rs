// Zaparoo Frontend
// Copyright (c) 2026 Wizzo Pty Ltd and the Zaparoo Project contributors.
// SPDX-License-Identifier: LicenseRef-PolyForm-Noncommercial-1.0.0
//
// Settings > Set up Zaparoo, on a host that owns the device's
// folders and apps. A start with no folder and no games opens on it; later
// it is where a missing card or emulator is explained and fixed. The rows
// live on Settings pages; what they say is decided in
// `zaparoo_app::device_setup`, and this reads the state they need, fills
// them, and runs what the user picks.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use slint::ComponentHandle as _;
use zaparoo_app::cover_sources;
use zaparoo_app::device_setup::{
    self as rules, AppState, ArtJob, ArtRun, ArtStatus, EmulatorStatus, Emulators, Fix, Folder,
    FolderFacts, FolderStatus, Launcher, System, Tone,
};
use zaparoo_app::settings::{SETUP_EMULATORS_PAGE, SETUP_FOLDERS_PAGE};
use zaparoo_core::client::{ClientError, ConnectionState};
use zaparoo_core::media_types::{MediaIndexParams, MediaScrapeParams, SystemsParams};
use zaparoo_core::persist::DeviceSetupState;
use zaparoo_core::store::MediaStatusState;

use crate::router::{lock, open_dialog, Ctx};
use crate::{ActionStatus, App, DialogButton, DialogKind, SettingsPage, SettingsRow, SetupTone};

/// How long a scan Core could not take waits before asking again.
const SCAN_RETRY: Duration = Duration::from_secs(2);
/// How long the page waits before looking whether what covers the Hub is
/// gone.
const UNCOVERED_RETRY: Duration = Duration::from_millis(500);

/// Where the request for an owed scan stands. That one is owed is kept in
/// the saved state, so a restart does not forget it.
#[derive(Debug, Default)]
struct Scan {
    asking: bool,
    /// The folders changed again while Core was being asked.
    changed: bool,
    /// The last request may have reached Core and its answer did not come
    /// back: a run seen after it is that run.
    unanswered: bool,
}

/// Where the request for owed covers stands, kept the same way.
#[derive(Debug, Default)]
struct Covers {
    asking: bool,
    /// More folders came in meanwhile, which that request may be too early
    /// for.
    more: bool,
}

#[derive(Debug, Default)]
struct Data {
    scan: Scan,
    /// Asking again for the scan is timed.
    retrying: bool,
    /// The folder the open dialog is about.
    folder: Option<u32>,
    /// The page of the emulator the open dialog is about.
    url: String,
    /// The user gave back the last folder: games still listed are on their
    /// way out, not lost.
    emptied: bool,
    /// The folder being chosen again, and every folder held before it.
    replacing: Option<(u32, Vec<u32>)>,
    /// A look at whether the Hub is uncovered is timed.
    uncovering: bool,
    /// Rows with a problem the user has not seen: the tile's badge.
    waiting: i32,
    /// The rows that had a problem when the page opened: they lead it for as
    /// long as it is open, so nothing moves under the cursor.
    leading: rules::Leading,
    covers: Covers,
    /// Which count of covers is the latest asked for.
    counting: u64,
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
pub(crate) struct View {
    pub folders: Vec<Folder>,
    folder: FolderStatus,
    pub emulators: Emulators,
    pub emulator: EmulatorStatus,
    pub art: ArtStatus,
    pub playtime: Tone,
    pub home: Tone,
    pub games: u32,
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

fn art_run(ms: &MediaStatusState, source: &str) -> ArtRun {
    // Another source's run, such as the one for installed apps' icons, says
    // nothing about covers.
    let ours = !source.is_empty() && ms.scrape_scraper_id == source;
    if !ours {
        ArtRun::None
    } else if ms.scraping && ms.scrape_queued {
        ArtRun::Queued
    } else if ms.scraping {
        ArtRun::Running {
            step: ms.scrape_current_step,
            steps: ms.scrape_total_steps,
        }
    } else if ms.scrape_unavailable {
        ArtRun::Unavailable
    } else if !ms.scrape_error.is_empty() {
        ArtRun::Failed
    } else if ms.scrape_done {
        ArtRun::Finished
    } else {
        ArtRun::None
    }
}

pub(crate) fn view(ctx: &Ctx) -> View {
    let ms = crate::router::media_state(ctx);
    let indexing = ms.indexing || ms.optimizing;
    let listed = ctx.folders.listed();
    let revoked = ctx.folders.revoked();
    let shared = lock(&ctx.shared);
    let games = rules::folder_games(&systems(&shared));
    let emulators = emulators(&shared);
    let emulator = if shared.launchers.is_empty() {
        EmulatorStatus::Unknown
    } else {
        emulators.status()
    };
    View {
        folder: rules::folder_status(&FolderFacts {
            folders: listed.as_deref(),
            games,
            scanning: indexing.then(|| rules::percent(ms.current_step, ms.total_steps)),
            given_back: shared.persist.device_setup.folder_scan_owed
                || ctx.device_setup.with(|data| data.emptied),
            revoked,
        }),
        art: rules::art_status(&ArtJob {
            games,
            run: if shared.persist.device_setup.covers == cover_sources::OFF {
                ArtRun::Off
            } else {
                art_run(&ms, &crate::cover_sources::used(&shared))
            },
            covered: shared.persist.device_setup.box_art_games,
        }),
        playtime: rules::playtime_tone(
            ctx.playtime_access.granted(),
            shared.persist.device_setup.playtime_was_on,
        ),
        home: rules::home_tone(ctx.home_screen.held()),
        language: shared.persist.settings.language.clone(),
        folders: listed.unwrap_or_default(),
        emulators,
        emulator,
        games,
    }
}

impl View {
    fn problems(&self, ctx: &Ctx) -> Vec<rules::Problem> {
        let playtime = if ctx.playtime_access.available() {
            self.playtime
        } else {
            Tone::Optional
        };
        rules::problems(&self.folder, &self.emulators, self.art, playtime)
    }

    fn count(&self, out: &mut SettingsRow, value: u32) {
        out.status_count = zaparoo_app::format::count(i64::from(value), &self.language).into();
        out.number = i32::try_from(value).unwrap_or(i32::MAX);
    }
}

/// The rows that lead the page as it was opened.
pub(crate) fn leading(ctx: &Ctx) -> rules::Leading {
    ctx.device_setup.with(|data| data.leading)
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

/// The badge of a tile that opens the page: rows with something wrong the
/// user has not looked at yet. Kept by `take_stock`.
pub(crate) fn badge(ctx: &Ctx) -> i32 {
    ctx.device_setup.with(|data| data.waiting)
}

/// Look over what is wrong after any of it may have changed. `looking` at
/// the page sees all of it; otherwise what went away is forgotten, so that
/// it is new again if it returns.
pub(crate) fn take_stock(ctx: &Ctx, app: &App, looking: bool) {
    if !ctx.folders.available() {
        return;
    }
    let view = view(ctx);
    let problems = view.problems(ctx);
    // Before the host, Core's launchers and its library are all in, a
    // problem that is not found may only be not found yet.
    let settled = !matches!(view.folder, FolderStatus::Unknown)
        && view.emulator != EmulatorStatus::Unknown
        && lock(&ctx.shared).hub.categories_loaded;
    let mut seen = lock(&ctx.shared).persist.device_setup.seen.clone();
    if settled {
        seen = rules::still_seen(&problems, view.art, &seen);
    }
    if looking || on_screen(app) {
        for problem in &problems {
            if !seen.contains(&problem.key) {
                seen.push(problem.key.clone());
            }
        }
    }
    let waiting = i32::try_from(rules::waiting(&problems, &seen)).unwrap_or(i32::MAX);
    remember(ctx, |notes| &mut notes.seen, seen);
    let before = ctx
        .device_setup
        .with(|data| std::mem::replace(&mut data.waiting, waiting));
    if before != waiting {
        crate::hub::rebuild_keeping_focus(ctx, app);
        crate::settings::refresh(ctx, app);
    }
}

/// Fill a row of the setup pages. True when it is one of theirs.
pub(crate) fn fill(ctx: &Ctx, id: &str, item: Option<usize>, out: &mut SettingsRow) -> bool {
    match id {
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
                FolderStatus::Unknown => "unknown",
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
                EmulatorStatus::NoneFound { .. } => "none",
                EmulatorStatus::Finish(app) => {
                    out.value_name = app.into();
                    "finish"
                }
                EmulatorStatus::MissingFor { system, core } => {
                    out.value_name = system.into();
                    if *core {
                        "missingCore"
                    } else {
                        "missingOne"
                    }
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
            out.checked = tone == Tone::Ready;
        }
        "setupHome" => {
            let tone = view(ctx).home;
            out.glyph = "library/house".into();
            out.tone = tone.into();
            out.value = if tone == Tone::Ready { "on" } else { "off" }.into();
            out.checked = tone == Tone::Ready;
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
    out.enabled = view.art != ArtStatus::Waiting;
    out.value_name = source_name(ctx).into();
    out.value = match view.art {
        ArtStatus::Waiting => "waiting",
        ArtStatus::Off => "off",
        ArtStatus::Queued => "queued",
        ArtStatus::Offer => "offer",
        ArtStatus::Running(done) => {
            percent(out, done);
            "running"
        }
        ArtStatus::Failed => "failed",
        ArtStatus::Unavailable => "unavailable",
        ArtStatus::NothingFound => "nothing",
        ArtStatus::Done(count) => {
            view.count(out, count);
            "done"
        }
    }
    .into();
}

/// What the source in use is called, without waiting on Core's list: one
/// that is not suggested goes by its id. With none chosen, the one that would
/// be.
pub(crate) fn source_name(ctx: &Ctx) -> String {
    let used = crate::cover_sources::used(&lock(&ctx.shared));
    let id = if used.is_empty() {
        cover_sources::LIBRETRO
    } else {
        &used
    };
    cover_sources::name(id).unwrap_or(id).to_string()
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
    if page == SettingsPage::DeviceSetup {
        let leading = rules::leading(&view(ctx).problems(ctx));
        ctx.device_setup.with(|data| data.leading = leading);
        take_stock(ctx, app, true);
        count_covers(ctx, app);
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

/// Whether a start may yet open on the page: it would, or the host has not
/// said what it holds.
pub(crate) fn may_open_first(ctx: &Ctx) -> bool {
    ctx.folders.available() && (!ctx.folders.known() || opens_first(ctx))
}

/// Whether one of the setup pages is what the user is looking at.
pub(crate) fn on_screen(app: &App) -> bool {
    if app.global::<crate::Shell>().get_active_screen() == crate::Screen::FirstStart {
        return true;
    }
    app.global::<crate::Shell>().get_active_screen() == crate::Screen::Settings
        && matches!(
            app.global::<crate::SettingsView>().get_page(),
            SettingsPage::DeviceSetup | SettingsPage::SetupFolders | SettingsPage::SetupEmulators
        )
}

/// Something covers the Hub: look again shortly whether the page can open.
pub(crate) fn ask_again(ctx: &Ctx, app: &App) {
    if ctx
        .device_setup
        .with(|data| std::mem::replace(&mut data.uncovering, true))
    {
        return;
    }
    let (ctx, weak) = (ctx.clone(), app.as_weak());
    slint::Timer::single_shot(UNCOVERED_RETRY, move || {
        ctx.device_setup.with(|data| data.uncovering = false);
        if let Some(app) = weak.upgrade() {
            crate::router::maybe_open_startup_notices(&ctx, &app);
        }
    });
}

/// The host's picker reported back.
#[cfg(any(feature = "hosted", all(test, feature = "mister")))]
pub(crate) fn folder_reported(ctx: &Ctx, app: &App, reported: crate::folder_picker::Reported) {
    use crate::folder_picker::Reported;
    if reported == Reported::Nothing {
        return;
    }
    let replacing = ctx.device_setup.with(|data| {
        data.emptied = false;
        data.replacing.take()
    });
    if reported == Reported::NoFolder {
        crate::first_start::render(ctx, app);
        return;
    }
    // A device's first folder brings covers by itself, on the first start or
    // after skipping it. One that already has games was never asked.
    let first =
        ctx.folders.folders().len() == 1 && rules::folder_games(&systems(&lock(&ctx.shared))) == 0;
    if first && lock(&ctx.shared).persist.device_setup.covers.is_empty() {
        remember(
            ctx,
            |notes| &mut notes.covers,
            cover_sources::LIBRETRO.to_string(),
        );
    }
    crate::first_start::folder_chosen(ctx, app);
    // Choosing the same folder again brings nothing new to replace it with.
    if let Some((old, before)) = replacing {
        let new = ctx.folders.folders();
        if new.iter().any(|folder| !before.contains(&folder.id))
            && new.iter().any(|folder| folder.id == old)
        {
            remove_folder(ctx, app, old);
        }
    }
    folders_changed(ctx, app);
}

fn remove_folder(ctx: &Ctx, app: &App, id: u32) -> bool {
    let gone = ctx.folders.remove(id);
    if gone {
        let emptied = ctx.folders.known_empty();
        ctx.device_setup.with(|data| data.emptied = emptied);
    } else {
        crate::router::report_action_error(ctx, app, "folder_remove", "");
    }
    gone
}

/// Core lists its folders when it scans, so a scan is what brings a new
/// folder's games in and takes a removed one's out: now, or once Core can.
fn folders_changed(ctx: &Ctx, app: &App) {
    remember(ctx, |notes| &mut notes.folder_scan_owed, true);
    if covers_wanted(ctx) {
        remember(ctx, |notes| &mut notes.covers_owed, true);
    }
    ctx.device_setup.with(|data| {
        data.scan.changed = data.scan.asking;
        data.covers.more = data.covers.asking;
        // A run seen from here on may have started before this change.
        data.scan.unanswered = false;
    });
    scan_if_owed(ctx, app);
}

pub(crate) fn scan_owed(ctx: &Ctx) -> bool {
    lock(&ctx.shared).persist.device_setup.folder_scan_owed
}

/// Core's media status changed: a scan may be owed, or box art have come in.
pub(crate) fn media_changed(ctx: &Ctx, app: &App) {
    let ms = crate::router::media_state(ctx);
    // A run that ended may have brought covers in.
    if on_screen(app) && !ms.scraping && !ms.indexing && ms.scrape_done {
        count_covers(ctx, app);
    }
    if ms.indexing
        && ctx
            .device_setup
            .with(|data| std::mem::take(&mut data.scan.unanswered))
    {
        remember(ctx, |notes| &mut notes.folder_scan_owed, false);
    }
    ask_if_owed(ctx, app);
    take_stock(ctx, app, false);
}

/// Ask for whatever the user's folders are owed.
pub(crate) fn ask_if_owed(ctx: &Ctx, app: &App) {
    scan_if_owed(ctx, app);
    covers_if_owed(ctx, app);
}

/// Ask for the scan the user's folders are owed, unless the device is
/// locked: an unlock asks again. Core runs it after whatever it is busy with,
/// and has a cover download step aside for it. With Core away, or one that
/// cannot queue, a timer asks again.
fn scan_if_owed(ctx: &Ctx, app: &App) {
    if !scan_owed(ctx) || !crate::kiosk::allows(ctx, zaparoo_app::kiosk::Area::Index) {
        return;
    }
    let client = ctx.store.client();
    if !matches!(*client.connection.borrow(), ConnectionState::Connected) {
        scan_later(ctx, app);
        return;
    }
    if ctx
        .device_setup
        .with(|data| std::mem::replace(&mut data.scan.asking, true))
    {
        return;
    }
    let (ctx2, weak) = (ctx.clone(), app.as_weak());
    ctx.handle.spawn(async move {
        let result = client
            .media_generate(MediaIndexParams {
                systems: None,
                queue: true,
            })
            .await;
        let _ = weak.upgrade_in_event_loop(move |app| scan_answered(&ctx2, &app, result.err()));
    });
}

fn scan_answered(ctx: &Ctx, app: &App, error: Option<ClientError>) {
    let changed = ctx.device_setup.with(|data| {
        data.scan.asking = false;
        std::mem::take(&mut data.scan.changed)
    });
    let Some(error) = error else {
        // A folder changed meanwhile is owed a run of its own.
        remember(ctx, |notes| &mut notes.folder_scan_owed, changed);
        covers_if_owed(ctx, app);
        return;
    };
    tracing::warn!("folder scan failed to start: {}", error.message);
    if error.is_transport() || error.is_busy() {
        if error.is_transport() && !changed {
            ctx.device_setup.with(|data| data.scan.unanswered = true);
        }
        scan_later(ctx, app);
    } else {
        remember(ctx, |notes| &mut notes.folder_scan_owed, changed);
        crate::router::report_action_error(ctx, app, "media_index", "");
    }
}

fn scan_later(ctx: &Ctx, app: &App) {
    if ctx
        .device_setup
        .with(|data| std::mem::replace(&mut data.retrying, true))
    {
        return;
    }
    let (ctx, weak) = (ctx.clone(), app.as_weak());
    slint::Timer::single_shot(SCAN_RETRY, move || {
        ctx.device_setup.with(|data| data.retrying = false);
        if let Some(app) = weak.upgrade() {
            ask_if_owed(&ctx, &app);
        }
    });
}

/// Whether games that come in get their covers without being asked for.
fn covers_wanted(ctx: &Ctx) -> bool {
    let shared = lock(&ctx.shared);
    let covers = &shared.persist.device_setup.covers;
    !covers.is_empty() && covers != cover_sources::OFF
}

/// The user chose where covers come from, now and for games added later.
pub(crate) fn covers_from(ctx: &Ctx, app: &App, source: &str) {
    remember(ctx, |notes| &mut notes.covers, source.to_string());
    crate::settings::refresh(ctx, app);
}

/// Core's answer to a request for the whole library's covers. True when it
/// did not take it and will be asked again, so there is no failure to show.
pub(crate) fn covers_asked(ctx: &Ctx, app: &App, error: Option<&ClientError>) -> bool {
    let again = error.is_some_and(|e| e.is_transport() || e.is_busy());
    if error.is_none() || again {
        remember(ctx, |notes| &mut notes.covers_owed, again);
    }
    if again {
        scan_later(ctx, app);
    }
    again
}

/// No covers, now or later. What is there stays.
pub(crate) fn covers_off(ctx: &Ctx, app: &App) {
    let source = crate::cover_sources::used(&lock(&ctx.shared));
    let ms = crate::router::media_state(ctx);
    remember(
        ctx,
        |notes| &mut notes.covers,
        cover_sources::OFF.to_string(),
    );
    remember(ctx, |notes| &mut notes.covers_owed, false);
    if ms.scraping && ms.scrape_scraper_id == source {
        crate::cover_sources::stop(ctx, app, Some(source));
    }
    crate::settings::refresh(ctx, app);
}

/// Ask for the covers of games that came in, once the scan for them has been
/// asked for: Core runs the two in that order.
fn covers_if_owed(ctx: &Ctx, app: &App) {
    let source = {
        let shared = lock(&ctx.shared);
        let notes = &shared.persist.device_setup;
        if !notes.covers_owed || notes.folder_scan_owed {
            return;
        }
        notes.covers.clone()
    };
    let client = ctx.store.client();
    if !covers_wanted(ctx) || !crate::kiosk::allows(ctx, zaparoo_app::kiosk::Area::Index) {
        return;
    }
    if !matches!(*client.connection.borrow(), ConnectionState::Connected) {
        scan_later(ctx, app);
        return;
    }
    if ctx
        .device_setup
        .with(|data| std::mem::replace(&mut data.covers.asking, true))
    {
        return;
    }
    let (ctx2, weak) = (ctx.clone(), app.as_weak());
    ctx.handle.spawn(async move {
        let result = client
            .media_scrape(MediaScrapeParams {
                scraper_id: source,
                systems: Vec::new(),
                scope: None,
                force: false,
                queue: true,
            })
            .await;
        let _ = weak.upgrade_in_event_loop(move |app| {
            let more = ctx2.device_setup.with(|data| {
                data.covers.asking = false;
                std::mem::take(&mut data.covers.more)
            });
            match result {
                Err(e) if e.is_transport() || e.is_busy() => scan_later(&ctx2, &app),
                answer => {
                    if let Err(e) = answer {
                        tracing::warn!("covers failed to start: {}", e.message);
                    }
                    remember(&ctx2, |notes| &mut notes.covers_owed, more);
                    covers_if_owed(&ctx2, &app);
                }
            }
        });
    });
}

/// Have Core count the games with a cover, for the row that says so.
fn count_covers(ctx: &Ctx, app: &App) {
    let ticket = ctx.device_setup.with(|data| {
        data.counting = data.counting.wrapping_add(1);
        data.counting
    });
    let client = ctx.store.client();
    let (ctx2, weak) = (ctx.clone(), app.as_weak());
    ctx.handle.spawn(async move {
        let Ok(result) = client
            .systems(SystemsParams {
                covers: true,
                ..SystemsParams::default()
            })
            .await
        else {
            return;
        };
        let covered = result
            .systems
            .iter()
            .filter(|s| !rules::NOT_GAMES.contains(&s.id.as_str()))
            .try_fold(0u32, |sum, s| {
                // Launch-only systems carry no count.
                if s.zap_script.is_empty() {
                    Some(sum.saturating_add(s.cover_count?))
                } else {
                    Some(sum)
                }
            });
        let _ = weak.upgrade_in_event_loop(move |app| {
            let Some(covered) = covered else { return };
            if ctx2.device_setup.with(|data| data.counting) == ticket {
                remember(&ctx2, |notes| &mut notes.box_art_games, covered);
                crate::settings::refresh(&ctx2, &app);
            }
        });
    });
}

pub(crate) fn accept(ctx: &Ctx, app: &App, id: &str) {
    match id {
        "setupArt" => {
            crate::cover_sources::open(ctx, app, zaparoo_app::media_setup::Scope::All);
        }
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
        (DialogKind::SetupFolder, DialogButton::ChooseFolder) => {
            ctx.device_setup.with(|data| data.replacing = None);
            crate::folder_picker::request(ctx, app);
        }
        // What is chosen takes the folder's place, once it is there.
        (DialogKind::SetupManageFolder, DialogButton::ChooseAgain) => {
            let held = ctx.folders.folders().iter().map(|f| f.id).collect();
            let folder = ctx.device_setup.with(|data| data.folder.take());
            let replacing = folder.filter(|_| ctx.folders.can_remove());
            ctx.device_setup
                .with(|data| data.replacing = replacing.map(|id| (id, held)));
            crate::folder_picker::request(ctx, app);
            if ctx.folders.status().0 != ActionStatus::FolderOpening {
                ctx.device_setup.with(|data| data.replacing = None);
            }
        }
        (DialogKind::SetupManageFolder, DialogButton::Remove) => {
            let folder = ctx.device_setup.with(|data| data.folder.take());
            if folder.is_some_and(|id| remove_folder(ctx, app, id)) {
                folders_changed(ctx, app);
            }
        }
        (DialogKind::SetupPlaytime, DialogButton::OpenSettings) => {
            crate::playtime_access::request(ctx, app);
        }
        // Turned down: having had it once no longer reads as a fault.
        (DialogKind::SetupPlaytime, DialogButton::NotNow) => remember_playtime(ctx, false),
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
pub(crate) fn remember_playtime(ctx: &Ctx, on: bool) {
    remember(ctx, |notes| &mut notes.playtime_was_on, on);
}

pub(crate) fn remember<T: PartialEq + Clone>(
    ctx: &Ctx,
    field: fn(&mut DeviceSetupState) -> &mut T,
    value: T,
) {
    {
        let mut shared = lock(&ctx.shared);
        let kept = field(&mut shared.persist.device_setup);
        if *kept == value {
            return;
        }
        *kept = value.clone();
    }
    // A route still arriving may be backed out of, which restores the other.
    crate::navigation::update_source(|persist| *field(&mut persist.device_setup) = value);
    // Notes of this page's own, not settings to write to the config file.
    crate::router::save_persist(&ctx.shared);
}
