// Zaparoo Frontend
// Copyright (c) 2026 Wizzo Pty Ltd and the Zaparoo Project contributors.
// SPDX-License-Identifier: LicenseRef-PolyForm-Noncommercial-1.0.0

//! The start screen (Settings > Appearance > Start screen) in place of the
//! Hub, from the first frame to the unlock that leaves it.

use zaparoo_app::start_screen::{StartScreen, EMPTY_SETTLE, HOLD_LIMIT};
use zaparoo_core::media_types::{ReaderInfo, RestingToken};
use zaparoo_core::profile_types::KioskState;

use super::device_setup::{pump, LoopPlatform};
use super::*;
use crate::{StartScreenMode, StartView};

/// A start with the setting saved, the way `run_application` seeds it.
/// `fresh` is a power-on.
fn started(
    app: &App,
    ctx: &crate::router::Ctx,
    setting: StartScreen,
    fresh: bool,
    image: Option<&str>,
) {
    {
        let mut shared = crate::router::lock(&ctx.shared);
        shared.persist.settings.start_screen = setting.token().into();
        let saved = shared.persist.active_screen.clone();
        shared.persist.active_screen = setting.opens_on(&saved, !fresh).into();
        // A frontend that has been set up has nothing to say at startup.
        shared.notice_ack = true;
        shared.version_warning_shown = true;
        shared.first_run_shown = true;
    }
    crate::start_screen::seed(app, setting, fresh);
    crate::start_screen::bind(ctx, app, image);
}

fn reader(card: bool) -> ReaderInfo {
    ReaderInfo {
        connected: true,
        path: "usb:1-1.2:0".into(),
        token: card.then(RestingToken::default),
        ..ReaderInfo::default()
    }
}

fn prompt_shown(app: &App) -> bool {
    app.global::<StartView>().get_prompt_shown()
}

/// A power-on opens on the start screen with nothing on it, and asks for a
/// card only once a reader has stayed empty.
#[test]
fn a_power_on_asks_for_a_card_once_a_reader_is_empty() {
    assert!(slint::platform::set_platform(Box::new(ProbePlatform)).is_ok());
    let (app, window) = boot();
    let (_runtime, ctx) = offline_ctx();
    seed_hub_tiles(&ctx, &app);
    started(&app, &ctx, StartScreen::InsertCard, true, None);
    settle(&window);
    let shell = app.global::<Shell>();
    assert_eq!(shell.get_active_screen(), Screen::Start);
    assert!(!prompt_shown(&app));
    let plain = pixels(&window);
    assert!(
        plain.iter().all(|p| p.0 == plain[0].0),
        "nothing is painted before the prompt"
    );

    // Core starts before its reader does.
    crate::router::store_readers(&ctx, &app, Vec::new());
    crate::start_screen::age_for_test(&ctx, &app, EMPTY_SETTLE);
    assert!(!prompt_shown(&app));

    // The reader Core always lists says nothing about the user's own.
    let drive = ReaderInfo {
        path: String::new(),
        ..reader(false)
    };
    crate::router::store_readers(&ctx, &app, vec![drive]);
    crate::start_screen::age_for_test(&ctx, &app, EMPTY_SETTLE);
    assert!(!prompt_shown(&app));

    // A card is on it: Core is about to launch it.
    crate::router::store_readers(&ctx, &app, vec![reader(true)]);
    crate::start_screen::age_for_test(&ctx, &app, EMPTY_SETTLE);
    assert!(!prompt_shown(&app));

    crate::router::store_readers(&ctx, &app, vec![reader(false)]);
    assert!(!prompt_shown(&app), "it may not have scanned yet");
    crate::start_screen::age_for_test(&ctx, &app, EMPTY_SETTLE);
    assert!(prompt_shown(&app));
    settle(&window);
    assert!(changed_box(&plain, &pixels(&window)).is_some());
}

/// No reader ever appears: the prompt shows in the end.
#[test]
fn a_power_on_without_a_reader_asks_in_the_end() {
    assert!(slint::platform::set_platform(Box::new(ProbePlatform)).is_ok());
    let (app, _window) = boot();
    let (_runtime, ctx) = offline_ctx();
    started(&app, &ctx, StartScreen::InsertCard, true, None);
    crate::start_screen::age_for_test(&ctx, &app, HOLD_LIMIT / 2);
    assert!(!prompt_shown(&app));
    crate::start_screen::age_for_test(&ctx, &app, HOLD_LIMIT / 2);
    assert!(prompt_shown(&app));
}

/// A press goes on to the Hub once Core has said the device is not locked,
/// and Back on the Hub returns, asking at once.
#[test]
fn a_press_opens_the_hub_and_back_returns() {
    assert!(slint::platform::set_platform(Box::new(ProbePlatform)).is_ok());
    let (app, window) = boot();
    let (_runtime, ctx) = offline_ctx();
    seed_hub_tiles(&ctx, &app);
    started(&app, &ctx, StartScreen::InsertCard, true, None);
    let shell = app.global::<Shell>();

    crate::router::handle_action(&ctx, &app, "accept");
    assert_eq!(
        shell.get_active_screen(),
        Screen::Start,
        "a locked device cannot be entered before the lock is known"
    );
    crate::kiosk::store(&ctx, &app, KioskState::default());
    crate::router::handle_action(&ctx, &app, "accept");
    settle(&window);
    assert_eq!(shell.get_active_screen(), Screen::Hub);

    crate::router::handle_action(&ctx, &app, "cancel");
    settle(&window);
    assert_eq!(shell.get_active_screen(), Screen::Start);
    assert!(prompt_shown(&app));
    assert_eq!(
        crate::router::lock(&ctx.shared).persist.active_screen,
        "start"
    );
}

/// The first start never covers the start screen; it opens once the user
/// goes on to the Hub, and the notice follows its first page.
#[test]
fn startup_notices_wait_for_the_hub() {
    assert!(slint::platform::set_platform(Box::new(ProbePlatform)).is_ok());
    let (app, window) = boot();
    let (_runtime, ctx) = offline_ctx();
    seed_hub_tiles(&ctx, &app);
    started(&app, &ctx, StartScreen::InsertCard, false, None);
    crate::router::lock(&ctx.shared).notice_ack = false;
    crate::kiosk::store(&ctx, &app, KioskState::default());
    let overlays = app.global::<crate::Overlays>();
    crate::router::maybe_open_startup_notices(&ctx, &app);
    assert!(!overlays.get_dialog_open());
    let screen = || app.global::<Shell>().get_active_screen();
    assert_eq!(screen(), Screen::Start);
    crate::router::handle_action(&ctx, &app, "accept");
    assert_eq!(screen(), Screen::FirstStart);
    assert!(!overlays.get_dialog_open());
    crate::router::handle_action(&ctx, &app, "accept");
    settle(&window);
    assert_eq!(screen(), Screen::Hub);
    assert!(overlays.get_dialog_open());
}

/// A game takes the screen from wherever the user was; when it ends the
/// start screen shows, with nothing left open and the prompt up at once.
#[test]
fn a_game_ends_on_the_start_screen() {
    assert!(slint::platform::set_platform(Box::new(ProbePlatform)).is_ok());
    let (app, window) = boot();
    let (_runtime, ctx) = offline_ctx();
    seed_hub_tiles(&ctx, &app);
    started(&app, &ctx, StartScreen::InsertCard, true, None);
    crate::kiosk::store(&ctx, &app, KioskState::default());
    crate::router::handle_action(&ctx, &app, "accept");
    crate::router::enter_about(&ctx, &app, EntryMode::Fresh);
    settle(&window);
    let shell = app.global::<Shell>();
    assert_eq!(shell.get_active_screen(), Screen::About);

    crate::set_dormant(&ctx, &app, true);
    assert_eq!(
        crate::router::lock(&ctx.shared).persist.active_screen,
        "start",
        "a relaunch while the game runs comes back to it too"
    );
    crate::set_dormant(&ctx, &app, false);
    settle(&window);
    assert_eq!(shell.get_active_screen(), Screen::Start);
    assert!(prompt_shown(&app));
}

/// With the Hub set, a game that ends leaves the user where they were.
#[test]
fn a_game_ends_where_it_started_with_the_hub_set() {
    assert!(slint::platform::set_platform(Box::new(ProbePlatform)).is_ok());
    let (app, window) = boot();
    let (_runtime, ctx) = offline_ctx();
    seed_hub_tiles(&ctx, &app);
    started(&app, &ctx, StartScreen::Hub, true, None);
    let shell = app.global::<Shell>();
    assert_eq!(shell.get_active_screen(), Screen::Hub);
    crate::router::enter_about(&ctx, &app, EntryMode::Fresh);
    settle(&window);
    crate::set_dormant(&ctx, &app, true);
    crate::set_dormant(&ctx, &app, false);
    settle(&window);
    assert_eq!(shell.get_active_screen(), Screen::About);
    crate::router::handle_action(&ctx, &app, "cancel");
    crate::router::go_home(&ctx, &app);
    crate::router::handle_action(&ctx, &app, "cancel");
    settle(&window);
    assert_eq!(shell.get_active_screen(), Screen::Hub);
}

/// Locked, nothing but the start screen is open: a lock closes whatever is
/// up, presses do nothing, and an unlock goes on to the Hub.
#[test]
fn a_lock_leaves_only_the_start_screen_until_an_unlock() {
    assert!(slint::platform::set_platform(Box::new(ProbePlatform)).is_ok());
    let (app, window) = boot();
    let (_runtime, ctx) = offline_ctx();
    seed_hub_tiles(&ctx, &app);
    started(&app, &ctx, StartScreen::Blank, false, None);
    crate::kiosk::store(&ctx, &app, KioskState::default());
    crate::router::handle_action(&ctx, &app, "accept");
    let shell = app.global::<Shell>();
    assert_eq!(shell.get_active_screen(), Screen::Hub);

    // The Hub itself is open under a lock with no start screen; not here.
    // Blank stays black: a screensaver over the Hub ends with it.
    crate::screensaver::arm(&ctx, &app);
    assert!(shell.get_saver_armed());
    crate::kiosk::store(&ctx, &app, kiosk_locked(true));
    settle(&window);
    assert_eq!(shell.get_active_screen(), Screen::Start);
    assert!(!shell.get_saver_armed());
    for action in ["accept", "cancel", "up", "left", "context_menu"] {
        crate::router::handle_action(&ctx, &app, action);
        settle(&window);
        assert_eq!(shell.get_active_screen(), Screen::Start, "{action}");
    }
    assert_eq!(crate::pin::unlocks_asked(), 0);
    crate::router::handle_action(&ctx, &app, "page_menu");
    assert_eq!(crate::pin::unlocks_asked(), 1, "only Menu asks to unlock");
    crate::router::go_home(&ctx, &app);
    assert_eq!(shell.get_active_screen(), Screen::Start);

    // The relock's own answer changes nothing; an unlock does.
    crate::start_screen::unlocked(&ctx, &app);
    assert_eq!(shell.get_active_screen(), Screen::Start);
    crate::kiosk::store(&ctx, &app, kiosk_unlocked());
    crate::start_screen::unlocked(&ctx, &app);
    assert_eq!(shell.get_active_screen(), Screen::Hub);
}

/// A start Main saved as locked keeps the start screen closed until Core
/// answers, and the answer leaves it on show.
#[test]
fn a_start_seeded_locked_waits_for_core_on_the_start_screen() {
    assert!(slint::platform::set_platform(Box::new(ProbePlatform)).is_ok());
    let (app, window) = boot();
    let (_runtime, ctx) = offline_ctx();
    seed_hub_tiles(&ctx, &app);
    started(&app, &ctx, StartScreen::InsertCard, true, None);
    crate::kiosk::seed_locked(&ctx, &app);
    let shell = app.global::<Shell>();
    let held = |action: &str| {
        crate::router::handle_action(&ctx, &app, action);
        settle(&window);
        assert_eq!(shell.get_active_screen(), Screen::Start, "{action}");
    };
    held("accept");
    held("page_menu");
    assert_eq!(crate::pin::unlocks_asked(), 0, "no unlock before Core");
    crate::start_screen::age_for_test(&ctx, &app, HOLD_LIMIT);
    held("accept");

    crate::kiosk::store(&ctx, &app, KioskState::default());
    settle(&window);
    assert_eq!(shell.get_active_screen(), Screen::Start);
    crate::router::handle_action(&ctx, &app, "accept");
    assert_eq!(shell.get_active_screen(), Screen::Hub);
}

/// Settings held back by Main's saved lock ends on the start screen when
/// Core says the device is locked, and never shows the Hub.
#[test]
fn a_held_settings_restore_ends_on_the_start_screen_when_locked() {
    assert!(slint::platform::set_platform(Box::new(ProbePlatform)).is_ok());
    let (app, window) = boot();
    let (_runtime, ctx) = offline_ctx();
    seed_hub_tiles(&ctx, &app);
    crate::router::lock(&ctx.shared).persist.active_screen = "settings".into();
    started(&app, &ctx, StartScreen::InsertCard, false, None);
    let c = ctx.clone();
    crate::router::on_restore_finished(move |app| crate::kiosk::enforce(&c, app));
    crate::kiosk::seed_locked(&ctx, &app);
    let shell = app.global::<Shell>();
    shell.set_boot_curtain(true);
    crate::restore_screens(&ctx, &app);
    assert!(shell.get_boot_curtain());

    crate::kiosk::store(&ctx, &app, kiosk_locked(false));
    crate::router::finish_restore(&app);
    assert!(!shell.get_boot_curtain());
    assert_eq!(shell.get_active_screen(), Screen::Start);
    settle(&window);
    assert_eq!(shell.get_active_screen(), Screen::Start);
}

/// Core's idle reset ends on the start screen.
#[test]
fn an_idle_reset_goes_back_to_the_start_screen() {
    assert!(slint::platform::set_platform(Box::new(ProbePlatform)).is_ok());
    let (app, window) = boot();
    let (_runtime, ctx) = offline_ctx();
    seed_hub_tiles(&ctx, &app);
    started(&app, &ctx, StartScreen::InsertCard, false, None);
    crate::router::enter_about(&ctx, &app, EntryMode::Fresh);
    settle(&window);
    crate::kiosk::idle_reset(&ctx, &app);
    settle(&window);
    assert_eq!(app.global::<Shell>().get_active_screen(), Screen::Start);
}

/// A restart from Settings (a new language or resolution) comes back to
/// Settings, not to the start screen.
#[test]
fn a_restart_from_settings_comes_back_to_settings() {
    assert!(slint::platform::set_platform(Box::new(ProbePlatform)).is_ok());
    let (app, window) = boot();
    let (_runtime, ctx) = offline_ctx();
    crate::router::lock(&ctx.shared).persist.active_screen = "settings".into();
    started(&app, &ctx, StartScreen::InsertCard, false, None);
    assert!(crate::restore_core_independent(&ctx, &app));
    settle(&window);
    let shell = app.global::<Shell>();
    assert_eq!(shell.get_active_screen(), Screen::Settings);
}

/// "Who is playing?" comes first; the pick carries on to the start screen.
/// With nobody to ask, the start screen's prompt is still held back.
#[test]
fn the_profile_picker_hands_over_to_the_start_screen() {
    assert!(slint::platform::set_platform(Box::new(ProbePlatform)).is_ok());
    let (app, _runtime, ctx, ticket) = picker_start("hub");
    started(&app, &ctx, StartScreen::InsertCard, true, None);
    let shell = app.global::<Shell>();
    assert!(shell.get_boot_curtain());
    crate::profile_picker::landed_for_test(
        &ctx,
        &app,
        ticket,
        picker_profiles(),
        Some("kid"),
        KioskState::default(),
    );
    assert_eq!(shell.get_active_screen(), Screen::ProfilePicker);
    crate::router::handle_action(&ctx, &app, "cancel");
    assert_eq!(shell.get_active_screen(), Screen::Start);
    assert!(prompt_shown(&app));
    // The picker's own answer about the lock is enough to act on.
    crate::router::handle_action(&ctx, &app, "accept");
    assert_eq!(shell.get_active_screen(), Screen::Hub);
}

#[test]
fn a_picker_with_nobody_to_ask_keeps_the_prompt_held_back() {
    assert!(slint::platform::set_platform(Box::new(ProbePlatform)).is_ok());
    let (app, _runtime, ctx, ticket) = picker_start("hub");
    started(&app, &ctx, StartScreen::InsertCard, true, None);
    crate::profile_picker::landed_for_test(
        &ctx,
        &app,
        ticket,
        Vec::new(),
        None,
        KioskState::default(),
    );
    let shell = app.global::<Shell>();
    assert!(!shell.get_boot_curtain());
    assert_eq!(shell.get_active_screen(), Screen::Start);
    assert!(!prompt_shown(&app));
}

/// Blank is solid black to every edge, and only a token that did not start
/// or a Core that cannot be reached is written on it.
#[test]
fn blank_is_solid_black_until_something_is_wrong() {
    assert!(slint::platform::set_platform(Box::new(ProbePlatform)).is_ok());
    let (app, window) = boot();
    let (_runtime, ctx) = offline_ctx();
    seed_hub_tiles(&ctx, &app);
    started(&app, &ctx, StartScreen::Blank, false, None);
    settle(&window);
    assert_eq!(app.global::<StartView>().get_mode(), StartScreenMode::Blank);
    assert!(pixels(&window).iter().all(|p| p.0 == 0));

    let status = app.global::<crate::Status>();
    status.set_kind(crate::StatusKind::Indexing);
    settle(&window);
    assert!(pixels(&window).iter().all(|p| p.0 == 0));
    status.set_kind(crate::StatusKind::ScanMediaNotFound);
    settle(&window);
    assert!(pixels(&window).iter().any(|p| p.0 != 0));
}

/// The user's image takes the place of the icon and the text; one that
/// cannot be read leaves them.
#[test]
fn an_insert_card_image_replaces_the_prompt_or_falls_back() {
    assert!(slint::platform::set_platform(Box::new(LoopPlatform)).is_ok());
    let (app, window) = boot();
    let (_runtime, ctx) = offline_ctx();
    let path = std::env::temp_dir().join(format!("zaparoo-start-{}.png", std::process::id()));
    assert!(
        image::RgbaImage::from_pixel(64, 32, image::Rgba([255, 0, 0, 255]))
            .save(&path)
            .is_ok()
    );
    let view = app.global::<StartView>();
    started(&app, &ctx, StartScreen::InsertCard, false, path.to_str());
    assert!(view.get_image_pending());
    assert!(pump(&window, 5_000, || !view.get_image_pending()));
    let _ = std::fs::remove_file(&path);
    assert!(view.get_has_image());
    settle(&window);
    let red = Rgb565Pixel(0xf800);
    assert_eq!(pixels(&window)[(H / 2 * W + W / 2) as usize].0, red.0);

    started(
        &app,
        &ctx,
        StartScreen::InsertCard,
        false,
        Some("/nonexistent/insert-card.png"),
    );
    assert!(pump(&window, 5_000, || !view.get_image_pending()));
    assert!(!view.get_has_image());
}
