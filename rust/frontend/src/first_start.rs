// Zaparoo Frontend
// Copyright (c) 2026 Wizzo Pty Ltd and the Zaparoo Project contributors.
// SPDX-License-Identifier: LicenseRef-PolyForm-Noncommercial-1.0.0
//
// The first start of a host that owns the device's folders: a welcome that
// asks for one, then a page to leave from at once, with the choices worth
// making now. Nothing here has to finish: games and covers come in behind
// whatever the user does next, and everything on the page is kept on the
// Settings page (`crate::device_setup`), which decides what its rows say.

use slint::ComponentHandle as _;
use zaparoo_app::cover_sources;
use zaparoo_app::device_setup::{AppState, ArtStatus, EmulatorStatus};
use zaparoo_app::settings::SETUP_EMULATORS_PAGE;
use zaparoo_core::input_actions::actions;

use crate::router::{lock, Ctx};
use crate::{
    ActionStatus, App, ControlKind, FirstStartInput, FirstStartJob, FirstStartPage, FirstStartView,
    RowKind, Screen, SettingsRow, SetupTone,
};

/// What the page keeps between paints.
#[derive(Debug, Clone, Default)]
pub struct Model {
    ready: bool,
    /// The focused row by id, so one that comes or goes above it does not
    /// move the focus. Empty for the button, which is where the page starts.
    focus: String,
    welcome_button: usize,
    /// A Settings page was opened from here, and Back returns here.
    pub(crate) away: bool,
}

/// Open on the welcome.
pub(crate) fn open(ctx: &Ctx, app: &App) {
    {
        let mut shared = lock(&ctx.shared);
        shared.first_start = Model::default();
        // A start before a folder is chosen begins at the Hub, and opens
        // this again.
        shared.persist.active_screen = Screen::Hub.token().to_string();
    }
    crate::router::save_persist(&ctx.shared);
    render(ctx, app);
    crate::router::transition_to_screen(app, Screen::FirstStart, 1);
}

fn active(app: &App) -> bool {
    app.global::<crate::Shell>().get_active_screen() == Screen::FirstStart
}

/// The user gave a folder: there is nothing more to wait for.
#[cfg(any(feature = "hosted", all(test, feature = "mister")))]
pub(crate) fn folder_chosen(ctx: &Ctx, app: &App) {
    if !active(app) {
        return;
    }
    {
        let mut shared = lock(&ctx.shared);
        if !shared.first_start.ready {
            shared.first_start = Model {
                ready: true,
                ..Model::default()
            };
        }
    }
    crate::launchers::refresh(ctx, app);
    render(ctx, app);
}

fn row(id: &str, glyph: &str, control: ControlKind, tone: SetupTone) -> SettingsRow {
    SettingsRow {
        kind: RowKind::Field,
        id: id.into(),
        control,
        enabled: true,
        glyph: glyph.into(),
        tone,
        ..Default::default()
    }
}

/// The page's rows: what is wrong, if anything, then the choices.
fn rows(ctx: &Ctx) -> Vec<SettingsRow> {
    let view = crate::device_setup::view(ctx);
    let mut rows = Vec::new();
    if let Some(folder) = view.folders.iter().find(|folder| !folder.readable) {
        let mut out = row(
            "startLostFolder",
            "icons/Folder",
            ControlKind::Navigate,
            SetupTone::Attention,
        );
        out.value_name = folder.name.as_str().into();
        rows.push(out);
    }
    // Not while systems are still coming in: each could add to the count, and
    // the page would move under whoever is about to leave it.
    if view.emulator.tone() == zaparoo_app::device_setup::Tone::Attention
        && !crate::router::media_state(ctx).indexing
    {
        let mut out = row(
            "startApp",
            "icons/Gamepad",
            ControlKind::Navigate,
            SetupTone::Attention,
        );
        if let EmulatorStatus::Finish(app) = &view.emulator {
            out.value_name = app.as_str().into();
            out.item = view
                .emulators
                .apps
                .iter()
                .find(|a| a.name == *app)
                .map_or(0, |a| i32::try_from(a.systems.len()).unwrap_or(0));
        } else {
            crate::device_setup::fill(ctx, SETUP_EMULATORS_PAGE, None, &mut out);
        }
        rows.push(out);
    }
    let mut add = row(
        "startAddFolder",
        "icons/Folder",
        ControlKind::Navigate,
        SetupTone::Optional,
    );
    add.value_name = view
        .folders
        .iter()
        .map(|folder| folder.name.as_str())
        .collect::<Vec<_>>()
        .join(", ")
        .into();
    rows.push(add);

    let mut covers = row(
        "startCovers",
        "library/image",
        ControlKind::Navigate,
        SetupTone::Optional,
    );
    covers.value_name = crate::device_setup::source_name(ctx).into();
    covers.value = match view.art {
        ArtStatus::Off => "off",
        ArtStatus::Unavailable => {
            covers.tone = SetupTone::Attention;
            "unavailable"
        }
        _ if cover_sources::provider(&crate::cover_sources::used(&lock(&ctx.shared))).is_some() => {
            "account"
        }
        _ => "on",
    }
    .into();
    rows.push(covers);

    for (offered, id, glyph, tone) in [
        (
            ctx.playtime_access.available(),
            "startPlaytime",
            "icons/Clock",
            view.playtime,
        ),
        (
            ctx.home_screen.available(),
            "startHome",
            "library/house",
            view.home,
        ),
    ] {
        if offered {
            let mut out = row(id, glyph, ControlKind::Toggle, SetupTone::Optional);
            out.checked = tone == zaparoo_app::device_setup::Tone::Ready;
            rows.push(out);
        }
    }
    rows
}

fn focused(shared: &crate::router::Shared, rows: &[SettingsRow]) -> usize {
    rows.iter()
        .position(|row| row.id == shared.first_start.focus.as_str())
        .unwrap_or(rows.len())
}

/// Paint the page as things stand. Called after anything it shows changed.
pub(crate) fn render(ctx: &Ctx, app: &App) {
    let view = app.global::<FirstStartView>();
    if !lock(&ctx.shared).first_start.ready {
        view.set_page(FirstStartPage::Welcome);
        view.set_index(
            i32::try_from(lock(&ctx.shared).first_start.welcome_button).unwrap_or_default(),
        );
        view.set_problem(match ctx.folders.status().0 {
            status @ (ActionStatus::FolderDenied | ActionStatus::FolderFailed) => status,
            _ => ActionStatus::None,
        });
        return;
    }
    let rows = rows(ctx);
    view.set_page(FirstStartPage::Ready);
    let at = {
        let mut shared = lock(&ctx.shared);
        let at = focused(&shared, &rows);
        // The row went, and the button has the focus now.
        if at == rows.len() {
            shared.first_start.focus.clear();
        }
        at
    };
    view.set_index(i32::try_from(at).unwrap_or(0));
    crate::view_model::publish(&view.get_rows(), rows, |rows| view.set_rows(rows));

    let ms = crate::router::media_state(ctx);
    let source = crate::cover_sources::used(&lock(&ctx.shared));
    let games = crate::device_setup::view(ctx).games;
    // Core counts files as it goes, ahead of the systems it has listed.
    let games = if ms.indexing {
        games.max(u32::try_from(ms.total_files).unwrap_or(0))
    } else {
        games
    };
    let (job, step, total) = if ms.indexing || ms.optimizing {
        (FirstStartJob::Games, ms.current_step, ms.total_steps)
    } else if ms.scraping && !ms.scrape_queued && ms.scrape_scraper_id == source {
        (
            FirstStartJob::Covers,
            ms.scrape_current_step,
            ms.scrape_total_steps,
        )
    } else {
        (FirstStartJob::None, 0, 0)
    };
    view.set_job(job);
    view.set_step(step);
    view.set_total(total);
    view.set_games_number(i32::try_from(games).unwrap_or(i32::MAX));
    let language = lock(&ctx.shared).persist.settings.language.clone();
    view.set_games(zaparoo_app::format::count(i64::from(games), &language).into());
}

/// Something the page shows may have changed.
pub(crate) fn refresh(ctx: &Ctx, app: &App) {
    if active(app) {
        render(ctx, app);
    }
}

fn move_focus(ctx: &Ctx, app: &App, delta: i64) {
    if lock(&ctx.shared).first_start.ready {
        let rows = rows(ctx);
        let mut shared = lock(&ctx.shared);
        let last = rows.len();
        let at = focused(&shared, &rows);
        let to = zaparoo_app::media_setup::move_index(at, last + 1, delta);
        shared.first_start.focus = rows
            .get(to)
            .map(|row| row.id.to_string())
            .unwrap_or_default();
    } else {
        let mut shared = lock(&ctx.shared);
        let model = &mut shared.first_start;
        model.welcome_button = zaparoo_app::media_setup::move_index(model.welcome_button, 2, delta);
    }
    render(ctx, app);
}

pub fn handle_action(ctx: &Ctx, app: &App, action: &str) {
    let ready = lock(&ctx.shared).first_start.ready;
    match action {
        actions::UP => move_focus(ctx, app, -1),
        actions::DOWN => move_focus(ctx, app, 1),
        // The welcome's buttons are side by side.
        actions::LEFT if !ready => move_focus(ctx, app, -1),
        actions::RIGHT if !ready => move_focus(ctx, app, 1),
        actions::ACCEPT => accept(ctx, app),
        _ => {}
    }
}

fn accept(ctx: &Ctx, app: &App) {
    let (ready, button, focus) = {
        let shared = lock(&ctx.shared);
        let model = &shared.first_start;
        (model.ready, model.welcome_button, model.focus.clone())
    };
    if !ready {
        if button == 0 {
            crate::folder_picker::request(ctx, app);
            render(ctx, app);
        } else {
            leave(ctx, app);
        }
        return;
    }
    match focus.as_str() {
        "startAddFolder" => crate::folder_picker::request(ctx, app),
        "startLostFolder" => away(ctx, app, crate::SettingsPage::SetupFolders),
        "startApp" => {
            // One app's last step runs here; the rest needs the page that
            // lists them.
            let view = crate::device_setup::view(ctx);
            let scan = matches!(&view.emulator, EmulatorStatus::Finish(name)
                if view.emulators.apps.iter()
                    .any(|a| a.name == *name && a.state == AppState::NeedsScan));
            if scan && ctx.launcher_scan.available() {
                crate::launcher_scan::request(ctx, app);
            } else {
                away(ctx, app, crate::SettingsPage::SetupEmulators);
            }
        }
        "startCovers" => crate::cover_sources::choose(ctx, app),
        "startPlaytime" => crate::device_setup::accept(ctx, app, "setupPlaytime"),
        "startHome" => crate::device_setup::accept(ctx, app, "setupHome"),
        _ => leave(ctx, app),
    }
}

/// A Settings page that Back returns here from.
fn away(ctx: &Ctx, app: &App, page: crate::SettingsPage) {
    crate::settings::enter_page_from_hub(ctx, app, page);
    {
        let mut shared = lock(&ctx.shared);
        shared.first_start.away = shared.settings_from_hub == Some(page);
    }
    // A start before setup is done begins at the Hub, not on that page.
    lock(&ctx.shared).persist.active_screen = Screen::Hub.token().to_string();
    crate::router::save_persist(&ctx.shared);
}

/// Settings is being left for where it was opened from. True when that was
/// this page, which is shown again.
pub(crate) fn returned(ctx: &Ctx, app: &App) -> bool {
    if !std::mem::take(&mut lock(&ctx.shared).first_start.away) {
        return false;
    }
    render(ctx, app);
    crate::router::transition_to_screen(app, Screen::FirstStart, -1);
    true
}

/// On to the games, whatever is still coming in.
fn leave(ctx: &Ctx, app: &App) {
    lock(&ctx.shared).persist.active_screen = Screen::Hub.token().to_string();
    crate::router::save_persist(&ctx.shared);
    crate::router::return_to_hub(ctx, app);
}

/// Wire the view's pointer callbacks.
pub fn bind(ctx: &Ctx, app: &App) {
    let input = app.global::<FirstStartInput>();
    let focus = |ctx: &Ctx, app: &App, index: i32| -> bool {
        if !active(app)
            || crate::input::modal_open(app)
            || crate::press_feedback::pending(app)
            || !lock(&ctx.shared).persist.settings.mouse_enabled
        {
            return false;
        }
        let Ok(index) = usize::try_from(index) else {
            return false;
        };
        if lock(&ctx.shared).first_start.ready {
            let id = rows(ctx)
                .get(index)
                .map(|row| row.id.to_string())
                .unwrap_or_default();
            lock(&ctx.shared).first_start.focus = id;
        } else {
            lock(&ctx.shared).first_start.welcome_button = index.min(1);
        }
        render(ctx, app);
        true
    };
    {
        let (ctx, weak) = (ctx.clone(), app.as_weak());
        input.on_hovered(move |index| {
            if let Some(app) = weak.upgrade() {
                focus(&ctx, &app, index);
            }
        });
    }
    let (ctx, weak) = (ctx.clone(), app.as_weak());
    input.on_clicked(move |index| {
        if let Some(app) = weak.upgrade() {
            if focus(&ctx, &app, index) {
                crate::router::handle_action(&ctx, &app, actions::ACCEPT);
            }
        }
    });
}
