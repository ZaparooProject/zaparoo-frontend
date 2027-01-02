// Zaparoo Frontend
// Copyright (c) 2026 Wizzo Pty Ltd and the Zaparoo Project contributors.
// SPDX-License-Identifier: LicenseRef-PolyForm-Noncommercial-1.0.0
//
// The first start. It opens on the language and the screen reader, before
// anything that has to be read, and needs nothing from Core. Once the
// notices are answered and Core has no games, it offers to find them: a host
// that owns the device's folders asks for one, and anywhere else Core looks
// by itself. Then a page to leave for the games from at once. Nothing here
// has to finish: games and covers come in behind whatever the user does
// next, and every choice is kept on a Settings page.

use slint::ComponentHandle as _;
use zaparoo_app::cover_sources;
use zaparoo_app::device_setup::{AppState, ArtStatus, EmulatorStatus};
use zaparoo_app::settings::{SETUP_EMULATORS_PAGE, SETUP_FOLDERS_PAGE};
use zaparoo_core::input_actions::actions;

use crate::router::{lock, Ctx};
use crate::{
    ActionStatus, App, ControlKind, FirstStartInput, FirstStartJob, FirstStartPage, FirstStartView,
    RowKind, Screen, SettingsRow, SetupTone,
};

/// What the page keeps between paints.
#[derive(Debug, Clone, Default)]
#[allow(
    clippy::struct_excessive_bools,
    reason = "independent facts about how far the start has come"
)]
pub struct Model {
    page: FirstStartPage,
    /// The focused row by id, so one that comes or goes above it does not
    /// move the focus. Empty for the button, which is where the page starts.
    focus: String,
    welcome_button: usize,
    /// A Settings page was opened from here, and Back returns here.
    pub(crate) away: bool,
    /// The first page has been through this run.
    setup_done: bool,
    /// The welcome is due, and waits for the Hub to come back.
    owed: bool,
    /// Find my games was pressed, and Core has yet to start.
    asked: bool,
    /// Core has looked for games since the page opened.
    looked: bool,
}

/// The first page is what this start opens on: nothing that has to be
/// read was accepted yet.
pub(crate) fn setup_due(ctx: &Ctx) -> bool {
    let shared = lock(&ctx.shared);
    !shared.notice_ack && !shared.first_start.setup_done
}

fn on_setup(app: &App) -> bool {
    active(app) && app.global::<FirstStartView>().get_page() == FirstStartPage::Setup
}

/// The first page is up, or a Settings page that Back returns to it from:
/// the notices wait for Continue.
pub(crate) fn before_notices(ctx: &Ctx, app: &App) -> bool {
    on_setup(app) || {
        let shared = lock(&ctx.shared);
        shared.first_start.away && shared.first_start.page == FirstStartPage::Setup
    }
}

/// Open on the first page. `first_frame` when nothing has been painted
/// yet, so it is what the frontend starts on rather than a route to it.
pub(crate) fn open_setup(ctx: &Ctx, app: &App, first_frame: bool) {
    lock(&ctx.shared).first_start = Model {
        page: FirstStartPage::Setup,
        ..Model::default()
    };
    render(ctx, app);
    if first_frame {
        app.global::<crate::Shell>()
            .set_active_screen(Screen::FirstStart);
        crate::background::screen_changed(Screen::FirstStart);
    } else {
        crate::router::transition_to_screen(app, Screen::FirstStart, 1);
    }
    crate::speech::offer(ctx, app);
}

/// A host gave or withdrew its voice: the page has a row more or less, and
/// speech can be offered aloud now.
#[cfg(feature = "hosted")]
pub(crate) fn voice_offered(ctx: &Ctx, app: &App) {
    if on_setup(app) {
        render(ctx, app);
        crate::speech::offer(ctx, app);
    }
}

/// The welcome could not open where the user is: it does when they come
/// back to the Hub.
pub(crate) fn owe(ctx: &Ctx) {
    lock(&ctx.shared).first_start.owed = true;
}

/// Back on the Hub: whether the welcome was waiting for it.
pub(crate) fn take_owed(ctx: &Ctx) -> bool {
    std::mem::take(&mut lock(&ctx.shared).first_start.owed)
}

/// Open on the welcome.
pub(crate) fn open(ctx: &Ctx, app: &App) {
    {
        let mut shared = lock(&ctx.shared);
        shared.first_start = Model {
            page: FirstStartPage::Welcome,
            setup_done: true,
            ..Model::default()
        };
        // A start before a folder is chosen begins at the Hub, and opens
        // this again.
        shared.persist.active_screen = Screen::Hub.token().to_string();
    }
    crate::router::save_persist(&ctx.shared);
    render(ctx, app);
    crate::router::transition_to_screen(app, Screen::FirstStart, 1);
}

/// Finding games starts with choosing a folder: the host has them to give
/// and has given none.
fn chooses_folder(ctx: &Ctx) -> bool {
    ctx.folders.available() && ctx.folders.known_empty()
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
        if shared.first_start.page == FirstStartPage::Welcome {
            shared.first_start = Model {
                page: FirstStartPage::Ready,
                setup_done: true,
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

/// The language, and the screen reader where there is a voice for it.
fn accessibility_rows(ctx: &Ctx) -> Vec<SettingsRow> {
    let (language, spoken) = {
        let shared = lock(&ctx.shared);
        let s = &shared.persist.settings;
        (s.language.clone(), s.screen_reader)
    };
    let mut rows = vec![row(
        "language",
        "icons/Language",
        ControlKind::Picker,
        SetupTone::Optional,
    )];
    rows[0].value = language.into();
    if crate::speech::offered(ctx) {
        // Its page, not a switch: whoever wants it sets the speed next.
        let mut out = row(
            "startScreenReader",
            "icons/Speaker",
            ControlKind::Navigate,
            SetupTone::Optional,
        );
        out.value = if spoken { "on" } else { "off" }.into();
        rows.push(out);
    }
    rows
}

/// Where the games come from, on the first page: a folder to choose where the
/// host has them to give, Core's own search elsewhere.
fn games_row(ctx: &Ctx, games: u32) -> Option<SettingsRow> {
    if ctx.folders.available() {
        return chooses_folder(ctx).then(|| {
            let mut out = row(
                SETUP_FOLDERS_PAGE,
                "icons/Folder",
                ControlKind::Navigate,
                SetupTone::Optional,
            );
            crate::device_setup::fill(ctx, SETUP_FOLDERS_PAGE, None, &mut out);
            out
        });
    }
    let mut out = row(
        "startFindGames",
        "icons/Search",
        ControlKind::Action,
        SetupTone::Optional,
    );
    let ms = crate::router::media_state(ctx);
    let shared = lock(&ctx.shared);
    let model = &shared.first_start;
    out.value = if ms.indexing || ms.optimizing || model.asked {
        "finding"
    } else if games > 0 {
        "found"
    } else if model.looked {
        "none"
    } else {
        ""
    }
    .into();
    out.number = i32::try_from(games).unwrap_or(i32::MAX);
    out.status_count =
        zaparoo_app::format::count(i64::from(games), &shared.persist.settings.language).into();
    Some(out)
}

/// One more folder, naming the ones there are.
fn add_folder_row(ctx: &Ctx, folders: &[zaparoo_app::device_setup::Folder]) -> Option<SettingsRow> {
    if !ctx.folders.available() || !ctx.folders.known() || chooses_folder(ctx) {
        return None;
    }
    let mut add = row(
        "startAddFolder",
        "icons/Folder",
        ControlKind::Navigate,
        SetupTone::Optional,
    );
    add.value_name = folders
        .iter()
        .map(|folder| folder.name.as_str())
        .collect::<Vec<_>>()
        .join(", ")
        .into();
    Some(add)
}

/// The page's rows: what is wrong, if anything, then the choices.
fn rows(ctx: &Ctx) -> Vec<SettingsRow> {
    let setup = lock(&ctx.shared).first_start.page == FirstStartPage::Setup;
    let view = crate::device_setup::view(ctx);
    let mut rows = Vec::new();
    // Before anything is set up, what the rest is read or heard in leads.
    if setup {
        rows.extend(accessibility_rows(ctx));
        rows.extend(games_row(ctx, view.games));
    }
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
    if !setup && chooses_folder(ctx) {
        // The last folder went while the page was up.
        rows.extend(games_row(ctx, view.games));
    }
    rows.extend(add_folder_row(ctx, &view.folders));

    let mut covers = row(
        "startCovers",
        "library/image",
        ControlKind::Navigate,
        SetupTone::Optional,
    );
    covers.value_name = crate::device_setup::source_name(ctx).into();
    covers.value = match view.art {
        ArtStatus::Off => "off",
        // Nobody has picked a source: no covers come by themselves.
        _ if crate::cover_sources::used(&lock(&ctx.shared)).is_empty() => "off",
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
    if !setup {
        rows.extend(accessibility_rows(ctx));
    }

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

/// The search this page asked for has begun.
fn note_search(ctx: &Ctx) {
    if crate::router::media_state(ctx).indexing {
        let model = &mut lock(&ctx.shared).first_start;
        model.asked = false;
        model.looked = true;
    }
}

/// Paint the page as things stand. Called after anything it shows changed.
pub(crate) fn render(ctx: &Ctx, app: &App) {
    let view = app.global::<FirstStartView>();
    let choose = chooses_folder(ctx);
    view.set_folders(choose);
    note_search(ctx);
    let ms = crate::router::media_state(ctx);
    let page = {
        let mut shared = lock(&ctx.shared);
        let indexed = zaparoo_core::systems_catalog::indexed_count(&shared.systems) > 0;
        let model = &mut shared.first_start;
        // Games came in, or Core is looking for them, without this page's
        // doing: there is nothing left to ask.
        if model.page == FirstStartPage::Welcome
            && !choose
            && (ms.indexing || ms.optimizing || indexed)
        {
            model.page = FirstStartPage::Ready;
        }
        model.page
    };
    if page == FirstStartPage::Welcome {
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
    view.set_page(page);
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

    let source = crate::cover_sources::used(&lock(&ctx.shared));
    let games = crate::device_setup::view(ctx).games;
    // Core counts files as it goes, ahead of the systems it has listed.
    let games = if ms.indexing {
        games.max(u32::try_from(ms.total_files).unwrap_or(0))
    } else {
        games
    };
    let (asked, looked) = {
        let shared = lock(&ctx.shared);
        (shared.first_start.asked, shared.first_start.looked)
    };
    let (job, step, total) = if ms.indexing || ms.optimizing || asked {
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
    // The first page's own row says it there.
    view.set_nothing_found(
        page == FirstStartPage::Ready && looked && games == 0 && job == FirstStartJob::None,
    );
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
    } else {
        // A page of Settings opened from here covers it, and the search can
        // come and go meanwhile.
        note_search(ctx);
    }
}

fn on_welcome(ctx: &Ctx) -> bool {
    lock(&ctx.shared).first_start.page == FirstStartPage::Welcome
}

fn move_focus(ctx: &Ctx, app: &App, delta: i64) {
    if on_welcome(ctx) {
        let mut shared = lock(&ctx.shared);
        let model = &mut shared.first_start;
        model.welcome_button = zaparoo_app::media_setup::move_index(model.welcome_button, 2, delta);
    } else {
        let rows = rows(ctx);
        let mut shared = lock(&ctx.shared);
        let last = rows.len();
        let at = focused(&shared, &rows);
        let to = zaparoo_app::media_setup::move_index(at, last + 1, delta);
        shared.first_start.focus = rows
            .get(to)
            .map(|row| row.id.to_string())
            .unwrap_or_default();
    }
    render(ctx, app);
}

pub fn handle_action(ctx: &Ctx, app: &App, action: &str) {
    if crate::speech::answer_offer(ctx, app, action) {
        lock(&ctx.shared).first_start.focus = "startScreenReader".to_string();
        render(ctx, app);
        return;
    }
    let welcome = on_welcome(ctx);
    match action {
        actions::UP => move_focus(ctx, app, -1),
        actions::DOWN => move_focus(ctx, app, 1),
        // The welcome's buttons are side by side.
        actions::LEFT if welcome => move_focus(ctx, app, -1),
        actions::RIGHT if welcome => move_focus(ctx, app, 1),
        actions::ACCEPT => accept(ctx, app),
        _ => {}
    }
}

fn accept(ctx: &Ctx, app: &App) {
    let (page, button, focus) = {
        let shared = lock(&ctx.shared);
        let model = &shared.first_start;
        (model.page, model.welcome_button, model.focus.clone())
    };
    if page == FirstStartPage::Welcome {
        if button == 0 && chooses_folder(ctx) {
            crate::folder_picker::request(ctx, app);
            render(ctx, app);
        } else if button == 0 {
            find_games(ctx, app);
        } else {
            leave(ctx, app);
        }
        return;
    }
    match focus.as_str() {
        "startAddFolder" | SETUP_FOLDERS_PAGE => crate::folder_picker::request(ctx, app),
        "startFindGames" => find_games(ctx, app),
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
        "language" => crate::settings::open_picker(ctx, app, "language"),
        "startScreenReader" => away(ctx, app, crate::SettingsPage::Accessibility),
        "startCovers" => crate::cover_sources::choose(ctx, app),
        "startPlaytime" => crate::device_setup::accept(ctx, app, "setupPlaytime"),
        "startHome" => crate::device_setup::accept(ctx, app, "setupHome"),
        _ => leave(ctx, app),
    }
}

/// Core looks for the games by itself. The first page's row shows how it is
/// getting on; the question goes on to the page that does.
fn find_games(ctx: &Ctx, app: &App) {
    if !crate::kiosk::allows(ctx, zaparoo_app::kiosk::Area::Index) {
        return;
    }
    let ms = crate::router::media_state(ctx);
    {
        let mut shared = lock(&ctx.shared);
        let model = &mut shared.first_start;
        if model.asked || ms.indexing || ms.optimizing {
            return;
        }
        if model.page == FirstStartPage::Welcome {
            model.page = FirstStartPage::Ready;
        }
        model.asked = true;
    }
    crate::router::start_index(ctx, app, None);
    render(ctx, app);
}

/// Core would not start looking, and has said so: back to the question.
pub(crate) fn search_refused(ctx: &Ctx, app: &App) {
    {
        let mut shared = lock(&ctx.shared);
        let model = &mut shared.first_start;
        if !std::mem::take(&mut model.asked) {
            return;
        }
        if model.page == FirstStartPage::Ready {
            model.page = FirstStartPage::Welcome;
        }
    }
    refresh(ctx, app);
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

/// On to the games, whatever is still coming in. After the first page, the
/// notices come next.
fn leave(ctx: &Ctx, app: &App) {
    {
        let mut shared = lock(&ctx.shared);
        shared.first_start.setup_done = true;
        // Looked for already: the page that asks has nothing to add.
        if shared.first_start.asked || shared.first_start.looked {
            shared.first_run_shown = true;
        }
    }
    lock(&ctx.shared).persist.active_screen = Screen::Hub.token().to_string();
    crate::router::save_persist(&ctx.shared);
    crate::router::return_to_hub(ctx, app);
    crate::router::maybe_open_startup_notices(ctx, app);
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
        if on_welcome(ctx) {
            lock(&ctx.shared).first_start.welcome_button = index.min(1);
        } else {
            let id = rows(ctx)
                .get(index)
                .map(|row| row.id.to_string())
                .unwrap_or_default();
            lock(&ctx.shared).first_start.focus = id;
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
