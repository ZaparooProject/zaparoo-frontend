// Zaparoo Frontend
// Copyright (c) 2026 Wizzo Pty Ltd and the Zaparoo Project contributors.
// SPDX-License-Identifier: LicenseRef-PolyForm-Noncommercial-1.0.0

//! The screen reader on real screens, with a voice that writes down what it
//! is given.

use super::*;
use crate::speech::Speech;
use std::sync::Mutex;
use zaparoo_app::input::CHORD_WINDOW_MS;
use zaparoo_app::speech::{OFFER_AGAIN_MS, SHORTCUT_HOLD_MS};

struct Room {
    app: App,
    window: Rc<MinimalSoftwareWindow>,
    _runtime: tokio::runtime::Runtime,
    ctx: crate::router::Ctx,
}

impl Room {
    fn press(&self, action: &str) -> Vec<String> {
        self.ctx.speech.said();
        crate::router::handle_action(&self.ctx, &self.app, action);
        self.heard()
    }
    /// What has been said since, once the view has caught up.
    fn heard(&self) -> Vec<String> {
        settle(&self.window);
        self.ctx.speech.said()
    }
    fn screen(&self) -> Screen {
        self.app.global::<Shell>().get_active_screen()
    }
    fn on(&self) -> bool {
        crate::router::lock(&self.ctx.shared)
            .persist
            .settings
            .screen_reader
    }
}

#[allow(clippy::expect_used, reason = "isolated settings fixture")]
fn room(spoken: bool) -> Room {
    assert!(slint::platform::set_platform(Box::new(ProbePlatform)).is_ok());
    let (app, window) = boot();
    let (runtime, mut ctx) = offline_ctx();
    ctx.speech = Speech::recorded();
    app.global::<crate::Motion>().set_enabled(false);
    ctx.config_path =
        std::path::PathBuf::from(std::env::var("ZAPAROO_STATE_FILE").expect("isolated state"))
            .with_file_name("frontend.toml");
    crate::router::lock(&ctx.shared)
        .persist
        .settings
        .screen_reader = spoken;
    crate::speech::bind(&ctx, &app);
    Room {
        app,
        window,
        _runtime: runtime,
        ctx,
    }
}

fn keys() -> ModelRc<crate::KeyCell> {
    ModelRc::new(VecModel::from(vec![crate::KeyCell {
        kind: crate::KeyKind::Char,
        text: "k".into(),
        ..Default::default()
    }]))
}

fn named(name: &str) -> ModelRc<GridCell> {
    ModelRc::new(VecModel::from(vec![GridCell {
        name: name.into(),
        ..Default::default()
    }]))
}

fn entries(label: &str) -> ModelRc<crate::MenuEntry> {
    ModelRc::new(VecModel::from(vec![crate::MenuEntry {
        label: label.into(),
        enabled: true,
        ..Default::default()
    }]))
}

/// Every root screen. The `match` has no catch-all on purpose: a new screen
/// does not build until it says here what its focused item is, and the test
/// fails until `SpokenWords` in `app.slint` words it.
#[allow(clippy::too_many_lines, reason = "one arm per screen")]
fn seed(app: &App, screen: Screen) -> &'static str {
    const ITEM: &str = "Focused thing";
    match screen {
        Screen::Hub => app.global::<HubView>().set_label_name(ITEM.into()),
        Screen::Systems | Screen::FavoriteSystems | Screen::TopPlayedSystems => {
            app.global::<SystemsView>().set_label_name(ITEM.into());
        }
        Screen::Games
        | Screen::Favorites
        | Screen::Recents
        | Screen::SearchResults
        | Screen::Decks
        | Screen::Deck
        | Screen::TopPlayed
        | Screen::ListGroups
        | Screen::TopPlayedGroups
        | Screen::Recommended => {
            app.global::<crate::GamesView>().set_mode(match screen {
                Screen::Favorites => GamesMode::Favorites,
                Screen::Recents => GamesMode::Recents,
                Screen::SearchResults => GamesMode::Search,
                Screen::Decks => GamesMode::Decks,
                Screen::Deck => GamesMode::Deck,
                Screen::TopPlayed => GamesMode::TopPlayed,
                Screen::ListGroups => GamesMode::ListGroups,
                Screen::TopPlayedGroups => GamesMode::TopPlayedGroups,
                Screen::Recommended => GamesMode::Recommended,
                _ => GamesMode::Browse,
            });
            app.global::<crate::GamesView>()
                .set_info(crate::InfoLineData {
                    name: ITEM.into(),
                    item_count: -1,
                    game_count: -1,
                    ..Default::default()
                });
        }
        Screen::Search => {
            app.global::<crate::SearchView>().set_keys(keys());
            return "k";
        }
        Screen::Rename => {
            app.global::<crate::RenameView>().set_keys(keys());
            return "k";
        }
        Screen::RaLogin => {
            app.global::<crate::RaLoginView>().set_keys(keys());
            return "k";
        }
        Screen::Settings => {
            app.global::<crate::SettingsView>()
                .set_cells(ModelRc::new(VecModel::from(vec![GridCell {
                    label_key: "pageAppearance".into(),
                    ..Default::default()
                }])));
            return "Appearance";
        }
        Screen::About => return "Version and license",
        Screen::Credits => {
            let view = app.global::<crate::CreditsView>();
            view.set_list_rows(named(ITEM));
            view.set_list_sel(0);
        }
        Screen::HubItems => app
            .global::<crate::HubItemsView>()
            .set_detail_title(ITEM.into()),
        Screen::Update => return "Update",
        Screen::FileBrowser => app
            .global::<crate::FileBrowserView>()
            .set_label_name(ITEM.into()),
        Screen::Music => {
            let view = app.global::<crate::MusicView>();
            view.set_page(crate::MusicPage::Library);
            view.set_list_rows(named(ITEM));
            view.set_list_sel(0);
        }
        Screen::GamePicker => {
            app.global::<crate::GamePickerView>()
                .set_pane(crate::PickerPane::Games);
            let games = app.global::<crate::PickerGamesView>();
            games.set_list_rows(named(ITEM));
            games.set_list_sel(0);
        }
        Screen::ProfilePicker => {
            let view = app.global::<crate::ProfilePickerView>();
            view.set_list_rows(named(ITEM));
            view.set_list_sel(0);
        }
        Screen::FirstStart => return "Find my games",
        Screen::Start => return "Insert game card",
        Screen::None => return "",
    }
    ITEM
}

const SCREENS: &[Screen] = &[
    Screen::Systems,
    Screen::FavoriteSystems,
    Screen::TopPlayedSystems,
    Screen::Games,
    Screen::Favorites,
    Screen::Recents,
    Screen::SearchResults,
    Screen::Decks,
    Screen::Deck,
    Screen::TopPlayed,
    Screen::ListGroups,
    Screen::TopPlayedGroups,
    Screen::Recommended,
    Screen::Search,
    Screen::Rename,
    Screen::RaLogin,
    Screen::Settings,
    Screen::Credits,
    Screen::HubItems,
    Screen::Update,
    Screen::FileBrowser,
    Screen::Music,
    Screen::GamePicker,
    Screen::ProfilePicker,
    Screen::FirstStart,
    Screen::Start,
    Screen::Hub,
];

#[test]
fn every_screen_says_its_focused_item() {
    let room = room(true);
    room.app
        .global::<crate::StartView>()
        .set_mode(crate::StartScreenMode::InsertCard);
    room.heard();
    room.app.global::<Shell>().set_active_screen(Screen::About);
    assert!(room
        .heard()
        .iter()
        .any(|said| said.contains(seed(&room.app, Screen::About))));
    for &screen in SCREENS {
        // Each is come to from a screen that is not like it.
        room.app.global::<Shell>().set_active_screen(Screen::About);
        room.heard();
        let item = seed(&room.app, screen);
        room.app.global::<Shell>().set_active_screen(screen);
        let heard = room.heard();
        let first = heard.first().cloned().unwrap_or_default();
        assert!(first.contains(item), "{screen:?} said {heard:?}");
        assert!(!first.starts_with(" |"), "{screen:?} has no title: {first}");
    }
}

type Panel = (&'static str, fn(&App), &'static str);

/// Everything that opens over a screen, with something to say.
fn panels() -> Vec<Panel> {
    let mut panels = panels_with_a_view();
    panels.extend(inner_panels());
    panels.extend(overlays());
    panels
}

fn panels_with_a_view() -> Vec<Panel> {
    vec![
        (
            "dialog",
            |app| {
                crate::router::open_dialog(
                    app,
                    DialogKind::QuitConfirm,
                    "",
                    "",
                    &[DialogButton::No, DialogButton::Yes],
                    0,
                );
                app.global::<crate::Overlays>().set_dialog_open(true);
            },
            "button",
        ),
        (
            "crt calibration",
            |app| {
                app.global::<crate::Overlays>()
                    .set_crt_calibration_open(true);
            },
            "Position",
        ),
        (
            "core picker",
            |app| {
                let view = app.global::<crate::CoreUiView>();
                view.set_kind(crate::CoreUiKind::Picker);
                view.set_rows(ModelRc::new(VecModel::from(vec![crate::CorePickerRow {
                    label: "Pick me".into(),
                    ..Default::default()
                }])));
            },
            "Pick me",
        ),
        (
            "core download",
            |app| {
                app.global::<crate::CoreUiView>()
                    .set_kind(crate::CoreUiKind::Download);
            },
            "",
        ),
        (
            "pin",
            |app| app.global::<crate::PinView>().set_open(true),
            "5",
        ),
        (
            "log",
            |app| app.global::<crate::LogUploadView>().set_open(true),
            "",
        ),
        (
            "setup",
            |app| {
                let view = app.global::<crate::SetupModalView>();
                view.set_rows(ModelRc::new(VecModel::from(vec![crate::SettingsRow {
                    kind: RowKind::Field,
                    id: "screenReader".into(),
                    control: ControlKind::Toggle,
                    enabled: true,
                    ..Default::default()
                }])));
                view.set_open(true);
            },
            "Screen reader",
        ),
        (
            "game info",
            |app| {
                let view = app.global::<crate::GameInfoView>();
                view.set_modal_name("Sonic".into());
                view.set_modal_open(true);
            },
            "Sonic",
        ),
    ]
}

fn edit_rows() -> Vec<crate::GameEditRow> {
    let row = |item, role| crate::GameEditRow {
        item,
        role,
        ..Default::default()
    };
    vec![
        row(crate::GameEditItem::EveryVersion, crate::MenuRole::Header),
        crate::GameEditRow {
            value: "Sonic".into(),
            edited: true,
            ..row(crate::GameEditItem::Name, crate::MenuRole::Option)
        },
        row(crate::GameEditItem::Year, crate::MenuRole::Option),
    ]
}

fn inner_panels() -> Vec<Panel> {
    vec![
        (
            "manual",
            |app| {
                let view = app.global::<crate::GameInfoView>();
                view.set_manual_state(crate::ManualState::Ready);
                view.set_manual_page(2);
                view.set_manual_pages(20);
                view.set_modal_open(true);
            },
            "Page 3 of 20",
        ),
        (
            "game info values",
            |app| {
                let view = app.global::<crate::GameInfoView>();
                view.set_values(ModelRc::new(VecModel::from(vec!["Platform".into()])));
                view.set_modal_open(true);
                view.set_values_open(true);
            },
            "Platform",
        ),
        (
            "game info image",
            |app| {
                let view = app.global::<crate::GameInfoView>();
                view.set_image_count(3);
                view.set_modal_open(true);
                view.set_viewer_open(true);
            },
            "1 of 3",
        ),
        (
            "game edit",
            |app| {
                let view = app.global::<crate::GameEditView>();
                view.set_rows(ModelRc::new(VecModel::from(edit_rows())));
                view.set_index(1);
                view.set_page(crate::GameEditPage::Fields);
                app.global::<crate::GameInfoView>().set_modal_open(true);
            },
            "Edit details | Name | Edited: Sonic | 1 of 2 | Every version",
        ),
        (
            "game edit with the App",
            |app| {
                app.global::<crate::GameEditView>()
                    .set_page(crate::GameEditPage::WithApp);
                app.global::<crate::GameInfoView>().set_modal_open(true);
            },
            "Scan this code",
        ),
        (
            "update file",
            |app| {
                let view = app.global::<crate::UpdateView>();
                view.set_info_row(crate::UpdateRow {
                    label: "menu.rbf".into(),
                    ..Default::default()
                });
                view.set_info_open(true);
                app.global::<Shell>().set_active_screen(Screen::Update);
            },
            "menu.rbf",
        ),
    ]
}

fn overlays() -> Vec<Panel> {
    vec![
        (
            "qr",
            |app| app.global::<crate::Overlays>().set_qr_open(true),
            "",
        ),
        (
            "pair",
            |app| app.global::<crate::Overlays>().set_pair_open(true),
            "Pair a device",
        ),
        (
            "pair code",
            |app| {
                let ov = app.global::<crate::Overlays>();
                ov.set_pair_phase(PairPhase::Showing);
                ov.set_pair_pin("123456".into());
                ov.set_pair_open(true);
            },
            "1, 2, 3, 4, 5, 6",
        ),
        (
            "online link",
            |app| app.global::<crate::Overlays>().set_online_open(true),
            "Link Online account",
        ),
        (
            "online link code",
            |app| {
                let ov = app.global::<crate::Overlays>();
                ov.set_online_phase(crate::OnlineLinkPhase::Showing);
                ov.set_online_code("AB12".into());
                ov.set_online_open(true);
            },
            "A, B, 1, 2",
        ),
        (
            "online list",
            |app| app.global::<crate::Overlays>().set_online_list_open(true),
            "",
        ),
        (
            "launchers",
            |app| {
                app.global::<crate::Overlays>()
                    .set_launcher_prefs_open(true);
            },
            "",
        ),
        (
            "card write",
            |app| app.global::<crate::Overlays>().set_card_write_open(true),
            "",
        ),
        (
            "go to",
            |app| app.global::<crate::Overlays>().set_letter_open(true),
            "Go to",
        ),
        (
            "list",
            |app| {
                let ov = app.global::<crate::Overlays>();
                ov.set_list_entries(entries("Choice"));
                ov.set_list_open(true);
            },
            "",
        ),
        (
            "context menu",
            |app| {
                let ov = app.global::<crate::Overlays>();
                ov.set_context_entries(entries("Do it"));
                ov.set_context_open(true);
            },
            "Do it",
        ),
    ]
}

#[test]
fn every_panel_says_what_it_is() {
    for (name, open, words) in panels() {
        let app_room = PANEL_ROOM.with(|slot| slot.borrow_mut().take());
        let room = app_room.unwrap_or_else(|| room(true));
        room.heard();
        open(&room.app);
        let heard = room.heard();
        let first = heard.first().cloned().unwrap_or_default();
        assert!(
            !first.is_empty() && first.contains(words),
            "{name} said {heard:?}"
        );
        shut(&room.app);
        room.heard();
        PANEL_ROOM.with(|slot| *slot.borrow_mut() = Some(room));
    }
}

thread_local! {
    static PANEL_ROOM: RefCell<Option<Room>> = const { RefCell::new(None) };
}

fn shut(app: &App) {
    let ov = app.global::<crate::Overlays>();
    ov.set_dialog_open(false);
    ov.set_crt_calibration_open(false);
    ov.set_qr_open(false);
    ov.set_pair_open(false);
    ov.set_online_open(false);
    ov.set_online_list_open(false);
    ov.set_launcher_prefs_open(false);
    ov.set_card_write_open(false);
    ov.set_letter_open(false);
    ov.set_list_open(false);
    ov.set_context_open(false);
    app.global::<crate::CoreUiView>()
        .set_kind(crate::CoreUiKind::None);
    app.global::<crate::PinView>().set_open(false);
    app.global::<crate::LogUploadView>().set_open(false);
    app.global::<crate::SetupModalView>().set_open(false);
    let info = app.global::<crate::GameInfoView>();
    info.set_modal_open(false);
    info.set_values_open(false);
    info.set_viewer_open(false);
    info.set_manual_state(crate::ManualState::Closed);
    ov.set_pair_phase(PairPhase::Closed);
    ov.set_online_phase(crate::OnlineLinkPhase::Closed);
    app.global::<crate::GameEditView>()
        .set_page(crate::GameEditPage::Closed);
    app.global::<crate::UpdateView>().set_info_open(false);
    app.global::<Shell>().set_active_screen(Screen::Hub);
}

/// The icons of the info line have words, and its figures say what of.
#[test]
fn a_game_says_its_icons() {
    let room = room(true);
    let view = room.app.global::<crate::GamesView>();
    let game = crate::InfoLineData {
        name: "Sonic".into(),
        favorite: true,
        play_later: true,
        locked: true,
        owner: "Sam".into(),
        versions: 2,
        has_play_time: true,
        hours: 3,
        minutes: 5,
        item_count: -1,
        game_count: -1,
        ..Default::default()
    };
    view.set_info(game.clone());
    view.set_label_system("Mega Drive".into());
    view.set_filter_text("Platform".into());
    view.set_filter_values(1);
    room.app
        .global::<Shell>()
        .set_active_screen(Screen::Favorites);
    let said = room.heard().join(" ");
    for part in [
        "Filter: Platform",
        "Sonic | Mega Drive | favorite, Play later, locked, By Sam",
        "2 other versions, Played for 3 hours 5 minutes",
    ] {
        assert!(said.contains(part), "no {part}: {said}");
    }
    // Only the change is news.
    view.set_info(crate::InfoLineData {
        liked: true,
        ..game
    });
    let said = room.heard().join(" ");
    assert!(said.contains("favorite, Liked, Play later"), "{said}");
    assert!(!said.contains("Sonic"), "{said}");
}

/// The cards on the Controllers page never take the focus.
#[test]
fn the_controllers_page_says_what_is_connected() {
    let room = room(true);
    crate::settings::enter(&room.ctx, &room.app, EntryMode::Fresh);
    let view = room.app.global::<crate::ControllersView>();
    let settings = room.app.global::<crate::SettingsView>();
    settings.set_page(SettingsPage::Controllers);
    room.app
        .global::<Shell>()
        .set_active_screen(Screen::Settings);
    view.set_connected(0);
    let said = room.heard().join(" ");
    assert!(said.contains("No controllers connected"), "{said}");
    view.set_slots(ModelRc::new(VecModel::from(vec![
        crate::ControllerSlot {
            filled: true,
            name: "Pad One".into(),
            reading: crate::DeviceValue::Percent,
            percent: 80,
            ..Default::default()
        },
        crate::ControllerSlot::default(),
        crate::ControllerSlot {
            filled: true,
            reading: crate::DeviceValue::Percent,
            percent: 5,
            low: true,
            ..Default::default()
        },
    ])));
    view.set_connected(2);
    let said = room.heard().join(" ");
    let pads = "Pad One, 80%, Controller 3, 5%, low battery";
    assert!(said.contains(pads), "{said}");
}

/// The Update screen's filters take the focus as its rows do.
#[test]
fn the_update_screen_says_its_filters_and_folders() {
    let room = room(true);
    let view = room.app.global::<crate::UpdateView>();
    view.set_rows(ModelRc::new(VecModel::from(vec![crate::UpdateRow {
        kind: crate::UpdateRowKind::Folder,
        label: "_Console".into(),
        collapsed: true,
        ..Default::default()
    }])));
    view.set_filter_visible(true);
    view.set_filter_focused(true);
    view.set_filter_focus(crate::UpdateFilter::Updated);
    view.set_filter(crate::UpdateFilter::Updated);
    room.app.global::<Shell>().set_active_screen(Screen::Update);
    let said = room.heard().join(" ");
    assert!(said.contains("Updated | button | chosen"), "{said}");
    view.set_filter_focused(false);
    view.set_focused_row(0);
    let said = room.heard().join(" ");
    assert!(said.contains("Console | collapsed"), "{said}");
}

/// Game Info reads the rows that never take the focus as it opens.
#[test]
fn game_info_reads_its_details() {
    let room = room(true);
    let view = room.app.global::<crate::GameInfoView>();
    let row = |key: &str, value: &str, stop| crate::InfoRow {
        kind: RowKind::Field,
        key: key.into(),
        value: value.into(),
        stop,
    };
    view.set_info_rows(ModelRc::new(VecModel::from(vec![
        row("path", "/games/sonic.md", -1),
        row("system", "Mega Drive", -1),
        row("genre", "Platform", 1),
        row("core", "Genesis_20240101.rbf", -1),
    ])));
    view.set_modal_name("Sonic".into());
    view.set_play_stop(0);
    view.set_focus(0);
    view.set_modal_open(true);
    let said = room.heard().join(" ");
    assert!(said.contains("System, Mega Drive. Core, Genesis"), "{said}");
    assert!(said.contains(". Path, /games/sonic.md |"), "{said}");
    assert!(!said.contains("Platform"), "{said}");
    view.set_focus(1);
    let said = room.heard().join(" ");
    assert!(said.contains("Platform"), "{said}");
    assert!(!said.contains("Mega Drive"), "{said}");
}

#[test]
fn nothing_is_said_with_screen_reader_off() {
    let room = room(false);
    for &screen in SCREENS {
        seed(&room.app, screen);
        room.app.global::<Shell>().set_active_screen(screen);
    }
    assert!(room.heard().is_empty());
}

/// Neither the password nor the PIN, in whole or in part, however it
/// changes: only how many characters are in.
#[test]
fn a_password_and_a_pin_are_never_spoken() {
    let room = room(true);
    let login = room.app.global::<crate::RaLoginView>();
    login.set_keys(keys());
    login.set_step(crate::RaLoginStep::Password);
    room.app
        .global::<Shell>()
        .set_active_screen(Screen::RaLogin);
    let mut heard = room.heard();
    for typed in ["Q", "QZ", "QZ7", "QZ7#"] {
        login.set_before(typed.into());
        heard.extend(room.heard());
    }
    assert!(
        heard.iter().any(|said| said.contains("4 characters")),
        "{heard:?}"
    );
    assert!(
        !heard
            .iter()
            .any(|said| said.contains('Q') || said.contains("7#")),
        "{heard:?}"
    );

    let pin = room.app.global::<crate::PinView>();
    pin.set_focus(0);
    pin.set_open(true);
    let mut heard = room.heard();
    for digits in 1..=4 {
        pin.set_digits(digits);
        heard.extend(room.heard());
    }
    assert!(heard.iter().any(|said| said.contains('4')), "{heard:?}");
}

/// The Systems screen says what it shows of a system: how many games it has,
/// then who made it and when. A list of systems shows only its own count.
#[test]
fn a_system_says_its_facts() {
    let room = room(true);
    let shell = room.app.global::<Shell>();
    let view = room.app.global::<SystemsView>();
    view.set_count(40);
    view.set_current_index(2);
    view.set_label_name("Focused thing".into());
    view.set_label_maker("Example Corp".into());
    view.set_label_year("1990".into());
    view.set_label_count(247);
    shell.set_active_screen(Screen::Systems);
    let said = room.heard().join(" ");
    for part in [
        "Focused thing",
        "247 games",
        "3 of 40",
        "Example Corp, 1990",
    ] {
        assert!(said.contains(part), "no {part}: {said}");
    }
    shell.set_active_screen(Screen::FavoriteSystems);
    view.set_label_count(0);
    let said = room.heard().join(" ");
    assert!(said.contains("0 games"), "{said}");
    assert!(!said.contains("Example Corp"), "{said}");
    shell.set_active_screen(Screen::Systems);
    let said = room.heard().join(" ");
    assert!(!said.contains("0 games"), "{said}");
}

/// A move says the item alone, and going around says so. The strip of
/// collections is a part of the menu, not another one.
#[test]
fn a_menu_says_where_a_move_went() {
    let room = room(true);
    seat_visibility_list(&room.ctx, &room.app, GamesMode::Browse);
    crate::games::render(&room.ctx, &room.app);
    room.heard();
    let opened = room.press("context_menu");
    let ov = room.app.global::<crate::Overlays>();
    assert!(ov.get_context_open());
    let first = |said: &[String]| said.first().cloned().unwrap_or_default();
    assert!(first(&opened).starts_with("Options"), "{opened:?}");
    let strip = room.press("up");
    assert!(ov.get_context_strip_index() >= 0);
    assert!(!first(&strip).contains("Options"), "{strip:?}");
    assert!(!first(&strip).is_empty());
    for _ in 0..ov.get_context_entries().row_count() {
        room.press("down");
    }
    let last = room.press("down");
    assert!(ov.get_context_strip_index() >= 0, "{last:?}");

    // A plain list goes around.
    room.press("cancel");
    let settings = room.app.global::<crate::SettingsView>();
    crate::settings::enter(&room.ctx, &room.app, EntryMode::Fresh);
    crate::settings::open_page(&room.ctx, &room.app, SettingsPage::Accessibility);
    room.heard();
    let up = room.press("up");
    assert_eq!(settings.get_index(), 4);
    assert!(first(&up).starts_with("Bottom"), "{up:?}");
    let down = room.press("down");
    assert!(first(&down).starts_with("Back to top"), "{down:?}");
    let next = room.press("down");
    assert!(first(&next).starts_with("Voice speed"), "{next:?}");
}

fn setup_room(voice: bool) -> Room {
    let mut room = room(false);
    if !voice {
        room.ctx.speech = Speech::none();
    }
    seed_hub_tiles(&room.ctx, &room.app);
    crate::router::lock(&room.ctx.shared).systems.clear();
    room
}

fn first_rows(room: &Room) -> Vec<String> {
    room.app
        .global::<crate::FirstStartView>()
        .get_rows()
        .iter()
        .map(|row| row.id.to_string())
        .collect()
}

/// The first page offers speech aloud, once more after ten seconds, and Up
/// as the first press takes it.
#[test]
fn up_on_the_first_start_turns_speech_on() {
    let room = setup_room(true);
    crate::first_start::open_setup(&room.ctx, &room.app, true);
    let heard = room.heard();
    assert_eq!(heard, ["To turn on the screen reader, press Up."]);
    advance(OFFER_AGAIN_MS);
    assert_eq!(room.heard(), ["To turn on the screen reader, press Up."]);
    advance(OFFER_AGAIN_MS * 3);
    assert!(room.heard().is_empty(), "twice is enough");
    assert_eq!(
        first_rows(&room),
        [
            "language",
            "startScreenReader",
            "startFindGames",
            "startCovers"
        ]
    );

    let heard = room.press("up");
    assert_eq!(heard, ["Screen reader, on. Press Accept for its settings."]);
    assert!(room.on());
    assert_eq!(
        room.app.global::<crate::FirstStartView>().get_index(),
        1,
        "on the row that opens its settings"
    );
    let heard = room.press("up");
    assert!(
        heard.first().is_some_and(|said| said.contains("Language")),
        "{heard:?}"
    );
    // Accept opens its settings, as it said, and Back returns to the row.
    // The notice waits, whatever asks for it meanwhile.
    room.press("down");
    let heard = room.press("accept");
    settle(&room.window);
    assert_eq!(room.screen(), Screen::Settings);
    assert_eq!(
        room.app.global::<crate::SettingsView>().get_page(),
        SettingsPage::Accessibility
    );
    assert!(
        heard
            .first()
            .is_some_and(|said| said.contains("Screen reader")),
        "{heard:?}"
    );
    crate::router::maybe_open_startup_notices(&room.ctx, &room.app);
    assert!(!room.app.global::<crate::Overlays>().get_dialog_open());
    // Off from there, and the row says so on the way back.
    room.press("accept");
    assert!(!room.on());
    room.press("accept");
    assert!(room.on());
    room.press("cancel");
    settle(&room.window);
    assert_eq!(room.screen(), Screen::FirstStart);
    let view = room.app.global::<crate::FirstStartView>();
    assert_eq!(view.get_page(), crate::FirstStartPage::Setup);
    assert_eq!(view.get_index(), 1);
    let row = view.get_rows().row_data(1).unwrap_or_default();
    assert_eq!((&*row.id, &*row.value), ("startScreenReader", "on"));
}

#[test]
fn any_other_first_press_lets_the_offer_go() {
    let room = setup_room(true);
    crate::first_start::open_setup(&room.ctx, &room.app, true);
    room.heard();
    room.press("down");
    let index = || room.app.global::<crate::FirstStartView>().get_index();
    assert_eq!(index(), 0, "around from the button to the top");
    room.press("up");
    assert!(!room.on(), "Up only moves now");
    assert_eq!(index(), 4);
    advance(OFFER_AGAIN_MS * 2);
    assert!(room.heard().is_empty());
}

/// No voice, so nothing to offer and no row for it.
#[test]
fn a_first_start_without_a_voice_has_no_row_for_it() {
    let room = setup_room(false);
    crate::first_start::open_setup(&room.ctx, &room.app, true);
    assert_eq!(
        first_rows(&room),
        ["language", "startFindGames", "startCovers"]
    );
    room.press("up");
    assert!(!room.on());
}

/// The language, then the notice, then the games; and a start after the
/// notice was accepted never sees the first page.
#[test]
fn the_first_start_goes_from_the_language_to_the_games() {
    let room = setup_room(false);
    let view = room.app.global::<crate::FirstStartView>();
    let ov = room.app.global::<crate::Overlays>();
    crate::router::lock(&room.ctx.shared).core_version_checked = true;
    crate::first_start::open_setup(&room.ctx, &room.app, true);
    assert_eq!(view.get_page(), crate::FirstStartPage::Setup);
    crate::router::maybe_open_startup_notices(&room.ctx, &room.app);
    assert!(!ov.get_dialog_open(), "the notice waits for the first page");
    room.press("accept");
    assert_eq!(room.screen(), Screen::Hub);
    assert_eq!(ov.get_dialog_kind(), DialogKind::Notice);
    assert!(ov.get_dialog_open());
    room.press("accept");
    crate::router::open_first_run(&room.ctx, &room.app);
    settle(&room.window);
    assert_eq!(room.screen(), Screen::FirstStart);
    assert_eq!(view.get_page(), crate::FirstStartPage::Welcome);
    assert!(!crate::first_start::setup_due(&room.ctx));
}

#[test]
fn a_start_with_the_notice_accepted_skips_the_language() {
    let room = setup_room(true);
    crate::router::lock(&room.ctx.shared).notice_ack = true;
    assert!(!crate::first_start::setup_due(&room.ctx));
}

/// The first page looks for games from its own row and stays where it is,
/// whether or not Core had any already. The page that asks again is not
/// shown after it.
#[test]
fn the_first_page_finds_the_games_itself() {
    let room = setup_room(false);
    let view = room.app.global::<crate::FirstStartView>();
    crate::first_start::open_setup(&room.ctx, &room.app, true);
    let games = || view.get_rows().row_data(1).unwrap_or_default();
    assert_eq!(&*games().value, "");
    room.press("down");
    room.press("down");
    assert_eq!(view.get_index(), 1);
    room.press("accept");
    assert_eq!(view.get_page(), crate::FirstStartPage::Setup);
    assert_eq!(&*games().value, "finding");
    assert_eq!(view.get_index(), 1);
    crate::first_start::search_refused(&room.ctx, &room.app);
    assert_eq!(view.get_page(), crate::FirstStartPage::Setup);
    assert_eq!(&*games().value, "");
    room.press("accept");
    room.press("up");
    room.press("up");
    room.press("accept");
    assert_eq!(room.screen(), Screen::Hub);
    assert!(crate::router::lock(&room.ctx.shared).first_run_shown);
}

/// The focused row is one rounded bar wherever it stands. A row's height is a
/// fraction of a pixel, and the last rows used to lose their lower corners.
#[test]
fn a_focused_row_is_round_at_every_corner() {
    use slint::platform::software_renderer::TargetPixel as _;
    const WIDE: u32 = 960;
    const TALL: u32 = 540;
    let room = setup_room(true);
    room.window.set_size(slint::PhysicalSize::new(WIDE, TALL));
    crate::sizing::apply_scene(
        &room.app,
        crate::sizing::Scene::of(&room.app, f64::from(WIDE), f64::from(TALL), false),
    );
    crate::first_start::open_setup(&room.ctx, &room.app, true);
    let fill = room
        .app
        .global::<crate::Theme>()
        .get_selection_fill()
        .to_argb_u8();
    let fill = Rgb565Pixel::from_rgb(fill.red, fill.green, fill.blue);
    let view = room.app.global::<crate::FirstStartView>();
    let rows = i32::try_from(view.get_rows().row_count()).unwrap_or_default();
    assert_eq!(rows, 4);
    for index in 0..rows {
        crate::router::handle_action(&room.ctx, &room.app, "down");
        assert_eq!(view.get_index(), index);
        let mut drawn = vec![Rgb565Pixel(0); (WIDE * TALL) as usize];
        for _ in 0..SETTLE_TICKS {
            advance(TICK_MS);
            room.window.request_redraw();
            room.window.draw_if_needed(|renderer| {
                renderer.render(&mut drawn, WIDE as usize);
            });
        }
        let lines: Vec<&[Rgb565Pixel]> = drawn
            .chunks(WIDE as usize)
            .filter(|line| line.iter().filter(|p| **p == fill).count() > WIDE as usize / 3)
            .collect();
        let middle = lines[lines.len() / 2];
        let left = middle.iter().position(|p| *p == fill).unwrap_or_default();
        let right = middle.iter().rposition(|p| *p == fill).unwrap_or_default();
        for (at, line) in [("top", lines[0]), ("bottom", lines[lines.len() - 1])] {
            assert!(line[left] != fill, "row {index}, {at} left");
            assert!(line[right] != fill, "row {index}, {at} right");
        }
    }
}

/// Every row and button on the page goes down under a press before it acts.
#[test]
fn a_press_on_the_first_start_is_seen() {
    let room = setup_room(false);
    let feedback = room.app.global::<crate::PressFeedback>();
    room.app.global::<crate::Motion>().set_enabled(true);
    {
        // No notice over the page that comes after this one.
        let mut shared = crate::router::lock(&room.ctx.shared);
        (shared.notice_ack, shared.core_version_checked) = (true, true);
    }
    let view = room.app.global::<crate::FirstStartView>();
    crate::first_start::open_setup(&room.ctx, &room.app, true);
    for focus in [3, 0, 1, 2] {
        settle(&room.window);
        assert_eq!(view.get_index(), focus);
        let target = crate::press_feedback::current(&room.app);
        assert!(
            target.is_some_and(|t| t.owner == PressOwner::FirstStart),
            "{focus}"
        );
        room.press("down");
    }
    crate::router::handle_action(&room.ctx, &room.app, "accept");
    assert!(feedback.invoke_active(PressOwner::FirstStart, 3));
    assert_eq!(room.screen(), Screen::FirstStart, "the press shows first");
    settle(&room.window);
    assert!(!feedback.invoke_active(PressOwner::FirstStart, 3));
    assert_eq!(room.screen(), Screen::Hub);

    crate::first_start::open(&room.ctx, &room.app);
    settle(&room.window);
    crate::router::handle_action(&room.ctx, &room.app, "accept");
    assert!(feedback.invoke_active(PressOwner::FirstStart, 0));
    assert_eq!(view.get_page(), crate::FirstStartPage::Welcome);
    settle(&room.window);
    assert_eq!(view.get_page(), crate::FirstStartPage::Ready);
}

/// Find my games does not wait for Core; a Core that refuses brings the
/// question back.
#[test]
fn finding_games_moves_on_at_once_and_a_refusal_returns() {
    let room = setup_room(false);
    let view = room.app.global::<crate::FirstStartView>();
    crate::first_start::open(&room.ctx, &room.app);
    settle(&room.window);
    assert!(!view.get_folders());
    room.press("accept");
    assert_eq!(view.get_page(), crate::FirstStartPage::Ready);
    assert_eq!(view.get_job(), crate::FirstStartJob::Games);
    assert!(!view.get_nothing_found());
    crate::first_start::search_refused(&room.ctx, &room.app);
    assert_eq!(view.get_page(), crate::FirstStartPage::Welcome);

    // Skip for now.
    room.press("right");
    room.press("accept");
    assert_eq!(room.screen(), Screen::Hub);
}

/// Both shoulders for two seconds, anywhere. Shorter than that they are
/// still Go to, and one alone still turns the page.
#[test]
fn both_shoulders_held_turn_speech_on_and_off() {
    use slint::platform::Key;
    let room = room(false);
    let ctx = std::sync::Arc::new(room.ctx.clone());
    let app = &room.app;
    crate::sizing::apply_scene(
        app,
        crate::sizing::Scene::of(app, f64::from(W), f64::from(H), false),
    );
    crate::input::bind(&ctx, app, std::collections::HashMap::new());
    lettered_folder(&ctx, app);
    settle(&room.window);
    let overlays = app.global::<crate::Overlays>();
    let page = || crate::router::lock(&ctx.shared).games.grid.current_page();

    for on in [true, false] {
        key_down(app, Key::PageUp);
        key_down(app, Key::PageDown);
        assert!(overlays.get_letter_open(), "Go to opens at once");
        pass(&ctx, SHORTCUT_HOLD_MS);
        assert_eq!(room.on(), on);
        assert!(!overlays.get_letter_open(), "and makes way");
        assert_eq!(page(), 0, "no page turned on the way");
        let words = if on {
            "Screen reader on"
        } else {
            "Screen reader off"
        };
        assert!(ctx.speech.said().iter().any(|said| said == words));
        key_up(app, Key::PageUp);
        key_up(app, Key::PageDown);
        pass(&ctx, 200);
    }

    // Let go in time: Go to, and nothing else.
    key_down(app, Key::PageUp);
    key_down(app, Key::PageDown);
    pass(&ctx, SHORTCUT_HOLD_MS / 2);
    key_up(app, Key::PageUp);
    pass(&ctx, SHORTCUT_HOLD_MS);
    assert!(!room.on());
    assert!(overlays.get_letter_open());
    key_up(app, Key::PageDown);
    crate::router::handle_action(&ctx, app, "cancel");
    pass(&ctx, 200);
    key_down(app, Key::PageDown);
    pass(&ctx, CHORD_WINDOW_MS);
    assert_eq!(page(), 1, "a lone shoulder pages");
    key_up(app, Key::PageDown);
}

/// One shoulder is paging already when the other joins it: that one pages
/// once, and then both are only held.
#[test]
fn a_shoulder_joining_one_that_pages_stops_the_paging() {
    use slint::platform::Key;
    let room = room(false);
    let ctx = std::sync::Arc::new(room.ctx.clone());
    let app = &room.app;
    crate::sizing::apply_scene(
        app,
        crate::sizing::Scene::of(app, f64::from(W), f64::from(H), false),
    );
    crate::input::bind(&ctx, app, std::collections::HashMap::new());
    lettered_folder(&ctx, app);
    settle(&room.window);
    let page = || crate::router::lock(&ctx.shared).games.grid.current_page();
    key_down(app, Key::PageUp);
    pass(&ctx, CHORD_WINDOW_MS);
    let before = page();
    key_down(app, Key::PageDown);
    let joined = page();
    assert_ne!(joined, before, "the second pages as it goes down");
    for _ in 0..10 {
        pass(&ctx, SHORTCUT_HOLD_MS / 20);
        assert_eq!(page(), joined, "and neither pages again");
    }
    pass(&ctx, SHORTCUT_HOLD_MS);
    assert!(room.on());
}

/// What a host's voice is told, as it is told it.
fn host_voice() -> (crate::speech::HostVoice, std::sync::Arc<Mutex<Vec<String>>>) {
    let told = std::sync::Arc::new(Mutex::new(Vec::new()));
    let (spoke, stopped) = (told.clone(), told.clone());
    let voice = crate::speech::HostVoice {
        speak: std::sync::Arc::new(move |say| {
            if let Ok(mut told) = spoke.lock() {
                told.push(format!("{}: {}", say.language, say.text));
            }
        }),
        stop: std::sync::Arc::new(move || {
            if let Ok(mut told) = stopped.lock() {
                told.push("stop".into());
            }
        }),
    };
    (voice, told)
}

/// A voice that is replaced or taken back is cut off: nothing could do it
/// later.
#[test]
fn a_voice_that_goes_is_stopped() {
    let speech = Speech::none();
    let (first, told_first) = host_voice();
    let (second, told_second) = host_voice();
    let stops = |told: &Mutex<Vec<String>>| told.lock().map_or(0, |told| told.len());
    speech.configure(Some(first));
    assert_eq!(stops(&told_first), 0);
    speech.configure(Some(second));
    assert_eq!((stops(&told_first), stops(&told_second)), (1, 0));
    speech.configure(None);
    assert_eq!((stops(&told_first), stops(&told_second)), (1, 1));
}

/// The screensaver cuts off what is being said, and drops a notice that was
/// about to be.
#[test]
fn the_screensaver_cuts_speech_off() {
    let mut room = room(true);
    let (voice, told) = host_voice();
    room.ctx.speech = Speech::none();
    room.ctx.speech.configure(Some(voice));
    crate::speech::bind(&room.ctx, &room.app);
    seed(&room.app, Screen::Hub);
    settle(&room.window);
    let take = || {
        told.lock()
            .map_or_else(|_| Vec::new(), |mut told| std::mem::take(&mut *told))
    };
    take();
    let news = room.app.global::<crate::Speech>();
    news.invoke_news("40 games".into());
    room.app.global::<Shell>().set_saver_armed(true);
    settle(&room.window);
    advance(1000);
    settle(&room.window);
    let told = take();
    assert!(told.contains(&"stop".to_string()), "{told:?}");
    assert!(
        !told.iter().any(|said| said.contains("40 games")),
        "{told:?}"
    );
}

/// The voice follows the language on screen: English stands in for one that
/// has no catalog.
#[test]
fn a_language_without_a_catalog_is_read_in_english() {
    for (setting, language) in [
        ("pt_BR", "en"),
        ("zh-HK", "en"),
        ("de_AT", "de_AT"),
        ("en", "en"),
    ] {
        assert_eq!(crate::interface_language(setting), language);
    }
    let speech = Speech::recorded();
    assert!(speech.available("pt_BR"));
    assert!(!speech.available("de_AT"));
}

/// A setup row's state in the words the row shows, not the key behind them.
#[test]
fn setup_rows_say_their_state_as_drawn() {
    let room = room(true);
    room.app
        .global::<Shell>()
        .set_active_screen(Screen::FirstStart);
    let view = room.app.global::<crate::FirstStartView>();
    view.set_page(crate::FirstStartPage::Ready);
    view.set_index(0);
    for (id, value, said) in [
        ("startCovers", "account", "On"),
        ("startCovers", "off", "Off"),
        ("startScreenReader", "on", "On"),
    ] {
        view.set_rows(ModelRc::default());
        room.heard();
        view.set_rows(ModelRc::new(VecModel::from(vec![crate::SettingsRow {
            id: id.into(),
            value: value.into(),
            value_name: "ScreenScraper".into(),
            control: ControlKind::Navigate,
            tone: crate::SetupTone::Optional,
            enabled: true,
            ..Default::default()
        }])));
        let heard = room.heard().join(" | ");
        let parts: Vec<&str> = heard.split(" | ").collect();
        assert!(parts.contains(&said), "{id} {value}: {heard}");
        assert!(!parts.contains(&value), "{id} {value}: {heard}");
    }
}

/// A scrolled list of searches says the one that Accept opens.
#[test]
fn a_scrolled_search_pane_says_the_focused_row() {
    let room = room(true);
    room.app.global::<Shell>().set_active_screen(Screen::Search);
    let view = room.app.global::<crate::SearchView>();
    view.set_pane_rows(ModelRc::new(VecModel::from(
        (0..8)
            .map(|n| crate::SearchPaneRow {
                title: format!("Query {n}").into(),
                ..Default::default()
            })
            .collect::<Vec<_>>(),
    )));
    view.set_zone(crate::SearchZone::Pane);
    view.set_pane_top(3);
    view.set_pane_index(5);
    let heard = room.heard().join(" | ");
    assert!(heard.contains("Query 5"), "{heard}");
}

/// Every key has a name the built-in voice can say, and a locked Shift is
/// told from one that is on for a letter.
#[test]
fn every_symbol_key_has_a_name() {
    use zaparoo_app::keyboard::{rows, Key as Cell, Layer, Layers};
    let room = room(true);
    let labels = room.app.global::<crate::SpeechLabels>();
    let key = |kind, text: &str, shift, locked| {
        labels.invoke_key(
            crate::KeyCell {
                kind,
                text: text.into(),
                ..Default::default()
            },
            "Save".into(),
            shift,
            locked,
            false,
        )
    };
    for cell in rows(Layers::Full, Layer::Symbols).into_iter().flatten() {
        if let Cell::Char(c) = cell.key {
            let name = key(crate::KeyKind::Char, &c.to_string(), false, false);
            assert!(name.chars().count() > 1, "{c} is said as {name:?}");
        }
    }
    let shift = |on, locked| key(crate::KeyKind::Shift, "", on, locked);
    assert_eq!(shift(true, false), "Shift, on");
    assert_eq!(shift(true, true), "Shift, locked");
}

/// The voice reads English. Another language says so, stops, and keeps the
/// choice for a return to English.
#[test]
fn another_language_stops_an_english_voice_and_keeps_the_choice() {
    let room = room(true);
    room.heard();
    crate::speech::before_language(&room.ctx, &room.app, "de");
    assert!(room
        .heard()
        .iter()
        .any(|said| said.contains("only in English")));
    crate::router::lock(&room.ctx.shared)
        .persist
        .settings
        .language = "de".into();
    crate::speech::apply(&room.ctx, &room.app);
    assert!(room.on());
    assert!(!crate::speech::speaks(&room.ctx));
    assert!(!crate::speech::offered(&room.ctx));
    crate::router::lock(&room.ctx.shared)
        .persist
        .settings
        .language = "en".into();
    assert!(crate::speech::speaks(&room.ctx));
}

/// A game has the screen: nothing is said, and the way back says where the
/// user is in full.
#[test]
fn a_game_silences_the_menus_until_it_ends() {
    let room = room(true);
    seed(&room.app, Screen::Hub);
    room.heard();
    let shell = room.app.global::<Shell>();
    shell.set_dormant(true);
    crate::speech::apply(&room.ctx, &room.app);
    room.app.global::<HubView>().set_label_name("Other".into());
    assert!(room.heard().is_empty());
    shell.set_dormant(false);
    crate::speech::apply(&room.ctx, &room.app);
    let heard = room.heard();
    assert!(
        heard
            .first()
            .is_some_and(|said| said.contains("Hub") && said.contains("Other")),
        "{heard:?}"
    );
}
