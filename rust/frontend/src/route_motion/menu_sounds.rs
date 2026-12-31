// Zaparoo Frontend
// Copyright (c) 2026 Wizzo Pty Ltd and the Zaparoo Project contributors.
// SPDX-License-Identifier: LicenseRef-PolyForm-Noncommercial-1.0.0

//! What each press sounds like, on real screens with a player that writes
//! down what it is asked for.

use super::device_setup::{listener, pump, rig, Rig};
use super::*;
use crate::fake_core::FakeCore;
use crate::sounds::Sounds;
use zaparoo_app::sounds::{Level, Sound};

#[allow(clippy::expect_used, reason = "isolated settings fixture")]
/// `boot` and `offline_ctx`, with sounds and no press animation.
fn quiet_room() -> (
    App,
    Rc<MinimalSoftwareWindow>,
    tokio::runtime::Runtime,
    crate::router::Ctx,
) {
    assert!(slint::platform::set_platform(Box::new(ProbePlatform)).is_ok());
    let (app, window) = boot();
    let (runtime, mut ctx) = offline_ctx();
    ctx.sounds = Sounds::recorded(Level::Normal);
    app.global::<crate::Motion>().set_enabled(false);
    // A setting changed here has somewhere to be saved.
    ctx.config_path =
        std::path::PathBuf::from(std::env::var("ZAPAROO_STATE_FILE").expect("isolated state"))
            .with_file_name("frontend.toml");
    (app, window, runtime, ctx)
}

/// What one press plays.
fn press(ctx: &crate::router::Ctx, app: &App, action: &str) -> Vec<Sound> {
    ctx.sounds.heard();
    crate::router::handle_action(ctx, app, action);
    ctx.sounds.heard()
}

#[test]
fn moving_ticks_and_a_dead_end_is_silent() {
    let (app, window, _runtime, ctx) = quiet_room();
    seat_visibility_list(&ctx, &app, GamesMode::Browse);
    crate::games::render(&ctx, &app);
    settle(&window);
    assert_eq!(press(&ctx, &app, "right"), [Sound::Move]);
    let index = || crate::router::lock(&ctx.shared).games.grid.current_index();
    let mut stopped = false;
    for action in ["right", "right", "up", "up", "page_prev"] {
        let before = index();
        let heard = press(&ctx, &app, action);
        assert_eq!(
            heard.is_empty(),
            before == index(),
            "{action} from {before}"
        );
        stopped |= heard.is_empty();
    }
    assert!(stopped, "one of them had nowhere to go");
}

#[test]
fn the_hub_ticks_across_a_page_turn_that_is_still_sliding() {
    let (app, window, _runtime, ctx) = quiet_room();
    app.global::<crate::Motion>().set_enabled(true);
    seed_hub_pages(&ctx, &app);
    settle(&window);
    for action in ["page_next", "page_next", "page_prev", "down", "right"] {
        assert_eq!(press(&ctx, &app, action), [Sound::Move], "{action}");
    }
}

#[test]
fn a_menu_opens_with_select_moves_and_closes_with_back() {
    let (app, window, _runtime, ctx) = quiet_room();
    seat_visibility_list(&ctx, &app, GamesMode::Browse);
    crate::games::render(&ctx, &app);
    settle(&window);
    let overlays = app.global::<crate::Overlays>();
    for close in ["cancel", "context_menu"] {
        assert_eq!(press(&ctx, &app, "context_menu"), [Sound::Select]);
        assert!(overlays.get_context_open());
        assert_eq!(press(&ctx, &app, "down"), [Sound::Move]);
        assert_eq!(press(&ctx, &app, close), [Sound::Back], "{close}");
        assert!(!overlays.get_context_open());
    }
    // A page of the menu: in with Select, out with Back.
    press(&ctx, &app, "context_menu");
    focus_context_row(&app, "manage_game");
    assert_eq!(press(&ctx, &app, "accept"), [Sound::Select]);
    assert_eq!(press(&ctx, &app, "cancel"), [Sound::Back]);
    assert!(overlays.get_context_open());
    // The strip is one more row to move to, and its buttons press.
    overlays.set_context_index(0);
    assert_eq!(press(&ctx, &app, "up"), [Sound::Move]);
    assert_eq!(press(&ctx, &app, "right"), [Sound::Move]);
    assert_eq!(press(&ctx, &app, "accept"), [Sound::Select]);
}

#[test]
fn a_games_menu_that_waits_for_its_versions_sounds_when_it_opens() {
    let (app, window, _runtime, ctx) = quiet_room();
    seat_visibility_list(&ctx, &app, GamesMode::Browse);
    crate::router::lock(&ctx.shared).games.rows[0].version_count = None;
    crate::games::render(&ctx, &app);
    settle(&window);
    assert_eq!(press(&ctx, &app, "context_menu"), []);
    let asked = crate::games::pending_versions_request(&ctx);
    assert!(asked.is_some());
    let Some(asked) = asked else { return };
    crate::games::versions_answered(&ctx, &app, &asked, Some(3));
    assert!(app.global::<crate::Overlays>().get_context_open());
    assert_eq!(ctx.sounds.heard(), [Sound::Select]);
}

#[test]
fn a_menu_that_waits_on_core_sounds_when_it_opens() {
    use zaparoo_app::options_menu::Tile;
    let (app, window, _runtime, ctx) = quiet_room();
    seed_hub_tiles(&ctx, &app);
    settle(&window);
    assert_eq!(press(&ctx, &app, "context_menu"), []);
    let asked = crate::hub::pending_game_request(&ctx, Tile::Resume, "NES", "/g/Game.nes");
    let meta = favorite_meta("/g/Game.nes");
    crate::hub::game_answered(&ctx, &app, &asked, Some(&meta), None);
    assert!(app.global::<crate::Overlays>().get_context_open());
    assert_eq!(ctx.sounds.heard(), [Sound::Select]);
    assert_eq!(press(&ctx, &app, "cancel"), [Sound::Back]);
}

#[test]
fn the_header_row_opens_with_select_and_leaves_with_back() {
    let (app, window, _runtime, ctx) = quiet_room();
    seed_hub_pages(&ctx, &app);
    crate::sizing::apply_scene(&app, crate::sizing::Scene::of(&app, 1280.0, 720.0, false));
    crate::hub::rebuild(&ctx, &app);
    settle(&window);
    let bar = app.global::<crate::PageBar>();
    for close in ["cancel", "page_menu"] {
        assert_eq!(press(&ctx, &app, "page_menu"), [Sound::Select]);
        assert!(bar.get_focused());
        assert_eq!(press(&ctx, &app, "right"), [Sound::Move]);
        assert_eq!(press(&ctx, &app, close), [Sound::Back], "{close}");
        assert!(!bar.get_focused());
    }
}

#[test]
fn select_plays_on_the_push_and_not_again_when_it_lands() {
    let (app, window, _runtime, ctx) = quiet_room();
    app.global::<crate::Motion>().set_enabled(true);
    app.global::<Shell>().set_active_screen(Screen::Settings);
    crate::settings::open_page(&ctx, &app, SettingsPage::Appearance);
    focus_settings_row(&app, "colorIntensity");
    settle(&window);
    assert_eq!(press(&ctx, &app, "accept"), [Sound::Select]);
    assert!(
        !app.global::<crate::Overlays>().get_list_open(),
        "the push is still on its way in"
    );
    settle(&window);
    assert!(app.global::<crate::Overlays>().get_list_open());
    assert_eq!(ctx.sounds.heard(), []);
}

#[test]
fn a_toggle_sounds_like_where_it_lands_from_any_button() {
    let (app, window, _runtime, ctx) = quiet_room();
    app.global::<Shell>().set_active_screen(Screen::Settings);
    crate::settings::open_page(&ctx, &app, SettingsPage::Appearance);
    focus_settings_row(&app, "reduceMotion");
    settle(&window);
    assert_eq!(press(&ctx, &app, "accept"), [Sound::SwitchOn]);
    assert_eq!(press(&ctx, &app, "left"), [Sound::SwitchOff]);
    assert_eq!(press(&ctx, &app, "right"), [Sound::SwitchOn]);
    // Core's own settings change on screen at once too.
    online_settings(&ctx, &app, true);
    for id in ["onlineAllFeatures", "onlineRemoteControl"] {
        focus_settings_row(&app, id);
        let sounds = press(&ctx, &app, "accept");
        assert!(
            matches!(sounds[..], [Sound::SwitchOn | Sound::SwitchOff]),
            "{id}: {sounds:?}"
        );
    }
    // A music menu toggle is a row in a list, and answers the same way.
    crate::music::enter(&ctx, &app, crate::music::Origin::Hub);
    crate::sizing::apply_scene(&app, crate::sizing::Scene::of(&app, 352.0, 240.0, false));
    crate::router::lock(&ctx.shared).music_settings_for_test(Some(70));
    settle(&window);
    crate::router::handle_action(&ctx, &app, "page_menu");
    let overlays = app.global::<crate::Overlays>();
    let at = overlays
        .get_list_entries()
        .iter()
        .position(|row| row.id == "music_autoplay")
        .and_then(|at| i32::try_from(at).ok());
    overlays.set_list_index(at.unwrap_or(-1));
    assert_eq!(press(&ctx, &app, "accept"), [Sound::SwitchOn]);
}

#[test]
fn choosing_a_level_plays_it_once_and_off_is_silent() {
    let (app, window, _runtime, ctx) = quiet_room();
    app.global::<Shell>().set_active_screen(Screen::Settings);
    let pick = |level: &str| {
        crate::settings::open_page(&ctx, &app, SettingsPage::Appearance);
        focus_settings_row(&app, "menuSounds");
        crate::router::handle_action(&ctx, &app, "accept");
        settle(&window);
        let overlays = app.global::<crate::Overlays>();
        assert!(overlays.get_list_open());
        let at = zaparoo_app::sounds::LEVELS.iter().position(|l| *l == level);
        overlays.set_list_index(at.and_then(|at| i32::try_from(at).ok()).unwrap_or(-1));
        let heard = press(&ctx, &app, "accept");
        settle(&window);
        assert!(!overlays.get_list_open());
        assert_eq!(settings_row(&app, "menuSounds").value, level);
        heard
    };
    assert_eq!(pick("loud"), [Sound::Select]);
    assert_eq!(pick("off"), []);
    assert_eq!(pick("quiet"), [Sound::Select], "heard as soon as it is on");
}

#[test]
fn without_a_player_there_is_no_row() {
    let (app, _window, _runtime, mut ctx) = quiet_room();
    ctx.sounds = Sounds::none();
    crate::settings::open_page(&ctx, &app, SettingsPage::Appearance);
    assert_eq!(settings_row(&app, "menuSounds").id, "");
}

#[test]
fn a_failed_action_sounds_and_a_failed_launch_does_not() {
    let (app, _window, _runtime, ctx) = quiet_room();
    app.global::<Shell>().set_active_screen(Screen::Hub);
    let fail = |kind: &str| {
        crate::router::report_action_error(&ctx, &app, kind, "");
        let heard = ctx.sounds.heard();
        crate::router::handle_action(&ctx, &app, "cancel");
        ctx.sounds.heard();
        heard
    };
    assert_eq!(fail("setting"), [Sound::Error]);
    assert_eq!(fail("kiosk_refused"), [Sound::Error]);
    // Core plays its own for these, on the machine it runs on.
    assert_eq!(fail("launch"), []);
    app.global::<Shell>().set_boot_curtain(true);
    assert_eq!(fail("browse"), [], "nobody pressed anything yet");
}

#[test]
fn hub_and_token_confirmations_sound_and_removals_do_not() {
    let (app, _window, _runtime, ctx) = quiet_room();
    for (cue, sounds) in [
        (crate::AppCue::AddedToHub, vec![Sound::Success]),
        (crate::AppCue::SavedToHub, vec![Sound::Success]),
        (crate::AppCue::TokenWritten, vec![Sound::Success]),
        (crate::AppCue::RemovedFromHub, vec![]),
    ] {
        crate::cue::flash(&ctx, &app, cue, 1000);
        assert_eq!(ctx.sounds.heard(), sounds, "{cue:?}");
    }
}

#[test]
fn waking_the_screen_and_a_running_game_are_silent() {
    let (app, window, _runtime, ctx) = quiet_room();
    seat_visibility_list(&ctx, &app, GamesMode::Browse);
    crate::games::render(&ctx, &app);
    settle(&window);
    app.global::<Shell>().set_saver_armed(true);
    assert_eq!(press(&ctx, &app, "right"), []);
    app.global::<Shell>().set_saver_armed(false);
    crate::set_dormant(&ctx, &app, true);
    assert_eq!(press(&ctx, &app, "right"), []);
    crate::set_dormant(&ctx, &app, false);
    app.global::<crate::Motion>().set_enabled(false);
    crate::router::lock(&ctx.shared)
        .games
        .grid
        .set_current_index_immediate(0);
    assert_eq!(press(&ctx, &app, "right"), [Sound::Move]);
}

#[test]
fn a_system_checked_in_the_setup_panel_sounds_like_a_toggle() {
    use zaparoo_app::media_setup::{Kind, Scope};
    let (app, window, _runtime, ctx) = quiet_room();
    {
        let mut shared = crate::router::lock(&ctx.shared);
        shared.systems = navigation_catalog();
        shared.categories = vec!["Console".into()];
    }
    crate::media_setup::open(&ctx, &app, Kind::Index, Scope::All);
    settle(&window);
    assert_eq!(press(&ctx, &app, "accept"), [Sound::Select]);
    let view = app.global::<crate::SetupModalView>();
    assert!(view.get_picker_page());
    let on_a_system = || {
        let slot = view.get_picker_top() + view.get_picker_sel() - view.get_picker_first();
        view.get_picker_rows()
            .row_data(usize::try_from(slot).unwrap_or(0))
            .is_some_and(|row| row.kind == crate::ScopeKind::System)
    };
    for _ in 0..8 {
        if on_a_system() {
            break;
        }
        press(&ctx, &app, "down");
    }
    assert!(on_a_system());
    assert_eq!(press(&ctx, &app, "accept"), [Sound::SwitchOn]);
    assert_eq!(press(&ctx, &app, "accept"), [Sound::SwitchOff]);
}

#[test]
fn a_clicked_chip_sounds_when_all_it_does_is_send_a_command() {
    let (app, window, _runtime, ctx) = quiet_room();
    crate::music::enter(&ctx, &app, crate::music::Origin::Hub);
    crate::music::media_changed(&ctx, &app, music_state(true));
    settle(&window);
    let stop = crate::page_bar::chip_ids(&app)
        .iter()
        .position(|id| id == "music_stop");
    assert!(stop.is_some());
    ctx.sounds.heard();
    crate::page_bar::clicked(&ctx, &app, stop.unwrap_or(0));
    assert_eq!(ctx.sounds.heard(), [Sound::Select]);
}

#[test]
fn the_pin_pad_is_silent_while_a_pin_is_checked() {
    let (app, window, _runtime, ctx) = quiet_room();
    let ctx = std::sync::Arc::new(ctx);
    app.global::<Shell>().set_active_screen(Screen::Settings);
    crate::pin::bind(&ctx, &app);
    crate::pin::set_pin(&ctx, &app, &pin_profile());
    settle(&window);
    let view = app.global::<crate::PinView>();
    let click = |key: zaparoo_app::pin::Key| {
        let index = zaparoo_app::pin::KEYS.iter().position(|k| *k == key);
        view.invoke_pointer_key(index.and_then(|i| i32::try_from(i).ok()).unwrap_or(0));
        ctx.sounds.heard()
    };
    for digit in 1..=4 {
        assert_eq!(click(zaparoo_app::pin::Key::Digit(digit)), [Sound::Select]);
    }
    if !crate::pin::checking() {
        assert_eq!(click(zaparoo_app::pin::Key::Ok), [Sound::Select]);
    }
    assert!(crate::pin::checking());
    assert_eq!(click(zaparoo_app::pin::Key::Digit(5)), []);
    assert_eq!(press(&ctx, &app, "accept"), []);
}

#[test]
fn a_restore_that_times_out_is_silent() {
    assert!(slint::platform::set_platform(Box::new(ProbePlatform)).is_ok());
    let (app, _window, _runtime, ctx) = cold_start("games");
    let ctx = std::sync::Arc::new(crate::router::Ctx {
        sounds: Sounds::recorded(Level::Normal),
        ..crate::router::Ctx::clone(&ctx)
    });
    crate::restore_screens(&ctx, &app);
    advance(crate::router::RESTORE_TIMEOUT.as_millis() as u64 + 1);
    assert!(!app.global::<Shell>().get_boot_curtain());
    assert!(app.global::<crate::Overlays>().get_dialog_open());
    assert_eq!(ctx.sounds.heard(), []);
    // What fails from here on is the user's own doing.
    crate::router::handle_action(&ctx, &app, "accept");
    advance(zaparoo_app::input::PRESS_FEEDBACK_MS);
    ctx.sounds.heard();
    crate::router::report_action_error(&ctx, &app, "setting", "");
    assert_eq!(ctx.sounds.heard(), [Sound::Error]);
}

#[test]
fn the_updaters_late_answer_to_a_held_direction_is_silent() {
    let (app, window, _runtime, ctx) = quiet_room();
    let ctx = std::sync::Arc::new(ctx);
    crate::input::bind(&ctx, &app, std::collections::HashMap::new());
    app.global::<Shell>().set_active_screen(Screen::Update);
    settle(&window);
    let view = app.global::<crate::UpdateView>();
    let answer = || {
        view.set_focused_row(view.get_focused_row() + 1);
        crate::sounds::settle(&ctx, &app);
        ctx.sounds.heard()
    };
    key_down(&app, slint::platform::Key::DownArrow);
    assert_eq!(answer(), [Sound::Move]);
    for _ in 0..1000 / TICK_MS {
        pass(&ctx, TICK_MS);
    }
    assert_eq!(answer(), []);
    key_up(&app, slint::platform::Key::DownArrow);
}

#[test]
fn a_held_direction_ticks_briefly_then_scrolls_in_silence() {
    let (app, window, _runtime, ctx) = quiet_room();
    let ctx = std::sync::Arc::new(ctx);
    crate::input::bind(&ctx, &app, std::collections::HashMap::new());
    crate::sizing::apply_scene(&app, crate::sizing::Scene::of(&app, 1280.0, 720.0, false));
    lettered_folder(&ctx, &app);
    settle(&window);
    key_down(&app, slint::platform::Key::DownArrow);
    let mut ticks = Vec::new();
    for _ in 0..20 {
        for _ in 0..5 {
            pass(&ctx, TICK_MS);
        }
        ticks.push(ctx.sounds.heard().len());
    }
    key_up(&app, slint::platform::Key::DownArrow);
    let total: usize = ticks.iter().sum();
    assert!((2..=5).contains(&total), "{ticks:?}");
    assert!(ticks[8..].iter().all(|n| *n == 0), "{ticks:?}");
    assert!(
        crate::router::lock(&ctx.shared).games.grid.current_index() > total,
        "it kept scrolling"
    );
}

#[test]
fn keys_on_the_keyboard_press_and_typing_them_does_not() {
    let (app, window, _runtime, ctx) = quiet_room();
    crate::search::enter(&ctx, &app, EntryMode::Fresh);
    settle(&window);
    assert_eq!(app.global::<Shell>().get_active_screen(), Screen::Search);
    crate::search::focus_key_for_test(&ctx, zaparoo_app::keyboard::Key::Char('a'));
    assert_eq!(press(&ctx, &app, "accept"), [Sound::Select]);
    assert_eq!(press(&ctx, &app, "accept"), [Sound::Select], "again");
    assert_eq!(press(&ctx, &app, "right"), [Sound::Move]);
    assert_eq!(press(&ctx, &app, zaparoo_app::input::TEXT_KEY), []);
    assert_eq!(press(&ctx, &app, "cancel"), [Sound::Back]);
}

/// The rig with sounds, on a list of three games.
fn games_rig(core: std::net::TcpListener, port: u16) -> (Rig, FakeCore) {
    let core = FakeCore::start(core);
    let mut rig = rig(port, Vec::new());
    rig.ctx.sounds = Sounds::recorded(Level::Normal);
    pump(&rig.window, 5_000, || {
        crate::router::media_state(&rig.ctx).seeded
    });
    seat_visibility_list(&rig.ctx, &rig.app, GamesMode::Browse);
    crate::games::render(&rig.ctx, &rig.app);
    rig.ctx.sounds.heard();
    (rig, core)
}

#[test]
fn a_favorite_added_is_a_success_and_one_removed_is_not() {
    let (socket, port) = listener();
    let (rig, core) = games_rig(socket, port);
    let toggle = |answers: usize| {
        crate::router::handle_action(&rig.ctx, &rig.app, "context_menu");
        crate::router::handle_action(&rig.ctx, &rig.app, "up");
        rig.ctx.sounds.heard();
        crate::router::handle_action(&rig.ctx, &rig.app, "accept");
        assert!(pump(&rig.window, 5_000, || core.asked().len() >= answers));
        pump(&rig.window, 300, || false);
        crate::router::close_context_menu(&rig.ctx, &rig.app);
        rig.ctx.sounds.heard()
    };
    assert_eq!(toggle(1), [Sound::Select, Sound::Success]);
    assert_eq!(toggle(2), [Sound::Select]);
}

#[test]
fn a_game_added_to_a_deck_is_a_success_and_a_full_deck_is_silent() {
    let (socket, port) = listener();
    let (rig, _core) = games_rig(socket, port);
    let deck = |id: &str, count: u32| zaparoo_core::collections::Deck {
        deck_id: id.into(),
        name: id.into(),
        owned: true,
        item_count: count,
        contains_item_ids: Some(Vec::new()),
        ..Default::default()
    };
    crate::router::handle_action(&rig.ctx, &rig.app, "context_menu");
    focus_context_row(&rig.app, "add_to_deck");
    crate::router::handle_action(&rig.ctx, &rig.app, "accept");
    let ticket = crate::context_page::ticket(&rig.ctx);
    crate::context_page::landed(
        &rig.ctx,
        &rig.app,
        crate::context_page::Page::AddToDeck,
        ticket,
        Ok(crate::add_to_deck::rows(&[
            deck("Full", zaparoo_core::collections::MAX_DECK_ITEMS),
            deck("Weekend", 0),
        ])),
    );
    let overlays = rig.app.global::<crate::Overlays>();
    overlays.set_context_index(0);
    assert_eq!(press(&rig.ctx, &rig.app, "accept"), []);
    overlays.set_context_index(1);
    crate::router::handle_action(&rig.ctx, &rig.app, "accept");
    pump(&rig.window, 1_000, || false);
    assert_eq!(rig.ctx.sounds.heard(), [Sound::Select, Sound::Success]);
}
