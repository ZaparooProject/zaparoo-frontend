// Zaparoo Frontend
// Copyright (c) 2026 Wizzo Pty Ltd and the Zaparoo Project contributors.
// SPDX-License-Identifier: LicenseRef-PolyForm-Noncommercial-1.0.0

//! Hears what a press did: reads what has focus before and after it, and
//! plays what `zaparoo_app::sounds` says that makes. Only results that come
//! later (a favorite saved, an action refused) are played where they land.

use crate::router::{lock, Ctx};
use crate::{App, Screen, Shell};
use slint::{ComponentHandle, Model};
use std::cell::{Cell, RefCell};
use std::time::{Duration, Instant};
use zaparoo_app::sounds::{self as rules, Outcome, Press, Sound};
use zaparoo_core::input_actions::actions;

/// What has focus.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
struct Focus {
    /// The screen, page, menu or panel that has it.
    surface: String,
    /// The item on that surface.
    item: (i32, i32),
    /// Whether the item is a toggle, and how it stands.
    switch: Option<bool>,
    /// A menu or the header's chips, which the button that opened them also
    /// closes.
    menu: bool,
}

fn at(surface: impl Into<String>, item: i32) -> Focus {
    Focus {
        surface: surface.into(),
        item: (item, 0),
        ..Focus::default()
    }
}

/// What has focus, and how often a control has shown being pressed or left.
#[derive(Debug, Clone)]
struct Moment {
    focus: Focus,
    pressed: i32,
    left: i32,
}

/// A press whose result is still to come.
struct Expected {
    press: Press,
    before: Moment,
    held_ms: u64,
    asked: Instant,
}

thread_local! {
    /// Something played since the press in hand began, so its own default
    /// sound stays out of the way.
    static SPOKE: Cell<bool> = const { Cell::new(false) };
    /// A press whose result comes back on a later turn of the event loop.
    static EXPECTED: RefCell<Option<Expected>> = const { RefCell::new(None) };
}

pub(super) fn spoke() {
    SPOKE.with(|spoke| spoke.set(true));
}

/// What kind of press an action is; `None` for the ones that never sound,
/// such as typing on a keyboard.
pub(crate) fn press_of(action: &str) -> Option<Press> {
    Some(match action {
        actions::UP
        | actions::DOWN
        | actions::LEFT
        | actions::RIGHT
        | actions::PAGE_PREV
        | actions::PAGE_NEXT => Press::Move,
        actions::ACCEPT => Press::Accept,
        actions::CANCEL => Press::Back,
        actions::CONTEXT_MENU | actions::PAGE_MENU => Press::Open,
        _ => return None,
    })
}

/// A press the screen or its owner would never see.
fn unseen(app: &App) -> bool {
    let shell = app.global::<Shell>();
    shell.get_saver_armed() || shell.get_dormant()
}

/// Accept is about to push a control in: Select plays with the push rather
/// than after it. A toggle waits to be heard switching, and the Menu sounds
/// picker plays the level it was given.
pub(crate) fn before_accept(ctx: &Ctx, app: &App) -> bool {
    if !ctx.sounds.audible()
        || unseen(app)
        || previews(app)
        || dimmed(app)
        || focus(ctx, app).switch.is_some()
    {
        return false;
    }
    ctx.sounds.play(Sound::Select);
    true
}

/// The open list is the Menu sounds picker, whose pick plays itself.
fn previews(app: &App) -> bool {
    let ov = app.global::<crate::Overlays>();
    ov.get_list_open() && ov.get_list_setting_id() == "menuSounds"
}

/// The focused row of the open menu cannot be picked now.
fn dimmed(app: &App) -> bool {
    let ov = app.global::<crate::Overlays>();
    let (rows, index) = if ov.get_list_open() {
        (ov.get_list_entries(), ov.get_list_index())
    } else if ov.get_context_open() {
        (ov.get_context_entries(), ov.get_context_index())
    } else {
        return false;
    };
    !ov.get_dialog_open()
        && usize::try_from(index)
            .ok()
            .and_then(|index| rows.row_data(index))
            .is_some_and(|row| !row.enabled)
}

/// Run an Accept, which `before_accept` may have sounded already.
pub(crate) fn while_accepting(ctx: &Ctx, app: &App, sounded: bool, act: impl FnOnce()) {
    if sounded {
        act();
    } else {
        during(ctx, app, Some(Press::Accept), act);
    }
}

/// Run `act`, the work of one press, and play what it did.
pub(crate) fn during(ctx: &Ctx, app: &App, press: Option<Press>, act: impl FnOnce()) {
    let Some(press) = press.filter(|_| ctx.sounds.audible() && !unseen(app)) else {
        act();
        return;
    };
    let before = moment(ctx, app);
    SPOKE.with(|spoke| spoke.set(false));
    act();
    if SPOKE.with(Cell::get) {
        return;
    }
    let after = moment(ctx, app);
    let held_ms = crate::input::any_repeat_held_ms(ctx);
    if let Some(sound) = sound_of(app, press, &before, &after, held_ms) {
        ctx.sounds.play(sound);
    } else if app.global::<Shell>().get_active_screen() == Screen::Update {
        // The updater answers a press with an event of its own.
        expect_from(press, before, held_ms);
    }
}

/// A click that goes straight to its handler instead of through the router.
pub(crate) fn accepting(ctx: &Ctx, app: &App, act: impl FnOnce()) {
    during(ctx, app, Some(Press::Accept), act);
}

/// The same for a menu that opens some other way than a press the router
/// sees: a right click, or Core's answer about the game it is for.
pub(crate) fn opening(ctx: &Ctx, app: &App, act: impl FnOnce()) {
    during(ctx, app, Some(Press::Open), act);
}

/// `turn`, for a page button or the wheel: it sounds like the paging key.
pub(crate) fn paging(ctx: &Ctx, app: &App, turn: impl Fn(i32)) -> impl Fn(i32) {
    let ctx = ctx.clone();
    let weak = app.as_weak();
    move |delta| {
        if let Some(app) = weak.upgrade() {
            during(&ctx, &app, Some(Press::Move), || turn(delta));
        }
    }
}

/// A press was handed to something that answers on a later turn of the
/// event loop; `settle` hears what it did.
pub(crate) fn expect(ctx: &Ctx, app: &App, press: Press) {
    if ctx.sounds.audible() && !unseen(app) {
        expect_from(press, moment(ctx, app), 0);
    }
}

fn expect_from(press: Press, before: Moment, held_ms: u64) {
    let expected = Expected {
        press,
        before,
        held_ms,
        asked: Instant::now(),
    };
    EXPECTED.with(|slot| *slot.borrow_mut() = Some(expected));
}

/// Something may have answered the press `expect` was told of.
pub(crate) fn settle(ctx: &Ctx, app: &App) {
    let Some(expected) = EXPECTED.with(|slot| slot.borrow_mut().take()) else {
        return;
    };
    if expected.asked.elapsed() > Duration::from_millis(rules::LATE_MS) {
        return;
    }
    let after = moment(ctx, app);
    let (before, held_ms) = (&expected.before, expected.held_ms);
    match sound_of(app, expected.press, before, &after, held_ms) {
        Some(sound) => ctx.sounds.play(sound),
        None => EXPECTED.with(|slot| *slot.borrow_mut() = Some(expected)),
    }
}

fn sound_of(
    app: &App,
    press: Press,
    before: &Moment,
    after: &Moment,
    held_ms: u64,
) -> Option<Sound> {
    let (from, to) = (&before.focus, &after.focus);
    let surface_changed = from.surface != to.surface;
    let focus_changed = surface_changed || from.item != to.item;
    if let (false, Some(was), Some(is)) = (focus_changed, from.switch, to.switch) {
        if was != is {
            return Some(Sound::switch(is));
        }
    }
    // The button that opened a menu closes it again.
    let press = if press == Press::Open && from.menu && !to.menu {
        Press::Back
    } else {
        press
    };
    let acknowledged = match press {
        Press::Accept => before.pressed != after.pressed || takes_accept(app, from),
        _ => false,
    };
    rules::for_press(
        press,
        Outcome {
            // Backing out of a folder shows its parent once Core lists it.
            focus_changed: focus_changed || (press == Press::Back && before.left != after.left),
            surface_changed,
            pressed: acknowledged,
            held_ms,
        },
    )
}

/// Controls that act on every Accept but have no press of their own to
/// show: the keyboards, chips, and the lists that hand something back.
fn takes_accept(app: &App, from: &Focus) -> bool {
    if from.surface.starts_with("chips:") || from.surface == "strip" {
        return true;
    }
    match app.global::<Shell>().get_active_screen() {
        screen if from.surface != screen_surface(app, screen) => false,
        Screen::Search => app.global::<crate::SearchView>().get_pressed_key() >= 0,
        Screen::Rename => app.global::<crate::RenameView>().get_pressed_key() >= 0,
        Screen::RaLogin => app.global::<crate::RaLoginView>().get_pressed_key() >= 0,
        Screen::GamePicker => match app.global::<crate::GamePickerView>().get_pane() {
            crate::PickerPane::Keyboard => {
                app.global::<crate::GamePickerView>().get_pressed_key() >= 0
            }
            _ => true,
        },
        Screen::FirstStart | Screen::ProfilePicker => true,
        _ => false,
    }
}

fn moment(ctx: &Ctx, app: &App) -> Moment {
    let pressed = [
        app.global::<crate::GamesView>().get_activate_pulse(),
        app.global::<crate::SystemsView>().get_activate_pulse(),
        app.global::<crate::SettingsView>().get_activate_pulse(),
        app.global::<crate::SetupModalView>().get_activate_pulse(),
        app.global::<crate::MusicView>().get_activate_pulse(),
        app.global::<crate::FileBrowserView>().get_activate_pulse(),
    ];
    let left = {
        let shared = lock(&ctx.shared);
        shared
            .games
            .release_pulse
            .wrapping_add(shared.systems_model.release_pulse)
    };
    Moment {
        focus: focus(ctx, app),
        pressed: pressed.into_iter().fold(0, i32::wrapping_add),
        left,
    }
}

/// What has focus, as keys: the surface, and the item on it.
pub(crate) fn focus_key(ctx: &Ctx, app: &App) -> (String, (i32, i32)) {
    let focus = focus(ctx, app);
    (focus.surface, focus.item)
}

/// What has focus, in the order `router::route_action` hands out input.
fn focus(ctx: &Ctx, app: &App) -> Focus {
    let shell = app.global::<Shell>();
    if let Some(over) = overlay_focus(app) {
        return over;
    }
    if shell.get_transitioning() {
        return at("leaving", 0);
    }
    let screen = shell.get_active_screen();
    let bar = app.global::<crate::PageBar>();
    if bar.get_focused() {
        return Focus {
            menu: true,
            ..at(format!("chips:{screen:?}"), bar.get_index())
        };
    }
    Focus {
        surface: screen_surface(app, screen),
        item: screen_item(ctx, app, screen),
        switch: match screen {
            Screen::Settings => {
                let view = app.global::<crate::SettingsView>();
                switch_at(&view.get_rows(), view.get_index())
            }
            Screen::HubItems => {
                let view = app.global::<crate::HubItemsView>();
                check_at(&view.get_list_rows(), view.get_list_sel())
            }
            _ => None,
        },
        menu: false,
    }
}

/// Whether the settings row at `index` is a toggle, and how it stands.
fn switch_at(rows: &slint::ModelRc<crate::SettingsRow>, index: i32) -> Option<bool> {
    let row = rows.row_data(usize::try_from(index).ok()?)?;
    match row.control {
        crate::ControlKind::Toggle => Some(row.checked),
        crate::ControlKind::TriToggle => Some(row.value == "on"),
        _ => None,
    }
}

/// Whether the list row at `index` has a check box, and how it stands.
fn check_at(rows: &slint::ModelRc<crate::GridCell>, index: i32) -> Option<bool> {
    match rows.row_data(usize::try_from(index).ok()?)?.check {
        crate::RowCheck::None => None,
        crate::RowCheck::Off => Some(false),
        crate::RowCheck::On => Some(true),
    }
}

/// Everything that can sit over the screen, topmost first.
fn overlay_focus(app: &App) -> Option<Focus> {
    let ov = app.global::<crate::Overlays>();
    if ov.get_crt_calibration_open() {
        return Some(at(format!("crt:{:?}", ov.get_crt_adjust()), 0));
    }
    if ov.get_dialog_open() {
        return Some(at(
            format!("dialog:{:?}", ov.get_dialog_kind()),
            ov.get_dialog_focus(),
        ));
    }
    if crate::core_ui::owns_input(app) {
        let core = app.global::<crate::CoreUiView>();
        return Some(at(format!("core:{}", core.get_title()), core.get_index()));
    }
    if app.global::<Shell>().get_boot_curtain() {
        return Some(at("curtain", 0));
    }
    if crate::pin::is_open(app) {
        let view = app.global::<crate::PinView>();
        let item = match view.get_page() {
            crate::PinPage::Entry => view.get_focus(),
            crate::PinPage::Admins => view.get_admin_index(),
        };
        return Some(at(format!("pin:{:?}", view.get_page()), item));
    }
    if app.global::<crate::LogUploadView>().get_open() {
        return Some(at("log", 0));
    }
    let setup = app.global::<crate::SetupModalView>();
    if setup.get_open() {
        return Some(if setup.get_picker_page() {
            let index = setup.get_picker_top() + setup.get_picker_sel();
            // The rows are a window onto the list. Only a system has a
            // check box; the rest are picked.
            let row = usize::try_from(index - setup.get_picker_first())
                .ok()
                .and_then(|slot| setup.get_picker_rows().row_data(slot));
            Focus {
                switch: row
                    .filter(|row| row.kind == crate::ScopeKind::System)
                    .map(|row| row.checked),
                ..at(format!("setup:{:?}", setup.get_picker_title()), index)
            }
        } else {
            Focus {
                switch: switch_at(&setup.get_rows(), setup.get_index()),
                ..at(format!("setup:{:?}", setup.get_kind()), setup.get_index())
            }
        });
    }
    panel_focus(&ov).or_else(|| menu_focus(app, &ov))
}

/// The single-purpose panels.
fn panel_focus(ov: &crate::Overlays<'_>) -> Option<Focus> {
    if ov.get_qr_open() {
        return Some(at("qr", 0));
    }
    if ov.get_pair_open() {
        return Some(at(
            format!("pair:{:?}", ov.get_pair_phase()),
            i32::from(ov.get_pair_admin()),
        ));
    }
    if ov.get_online_open() {
        return Some(at("online", 0));
    }
    if ov.get_online_list_open() {
        return Some(at(
            format!("online:{:?}", ov.get_online_list_kind()),
            ov.get_online_list_index(),
        ));
    }
    if ov.get_launcher_prefs_open() {
        return Some(at(
            format!(
                "launchers:{:?}:{}",
                ov.get_launcher_prefs_page(),
                ov.get_launcher_prefs_moving()
            ),
            ov.get_launcher_prefs_index(),
        ));
    }
    if ov.get_card_write_open() {
        return Some(at(
            format!(
                "write:{}:{}",
                ov.get_card_write_key(),
                ov.get_card_write_step()
            ),
            ov.get_card_write_focus(),
        ));
    }
    None
}

/// The menus, and Game Info under them.
fn menu_focus(app: &App, ov: &crate::Overlays<'_>) -> Option<Focus> {
    if ov.get_letter_open() {
        return Some(Focus {
            menu: true,
            ..at("letters", ov.get_letter_index())
        });
    }
    if ov.get_list_open() {
        let index = ov.get_list_index();
        let role = usize::try_from(index)
            .ok()
            .and_then(|index| ov.get_list_entries().row_data(index))
            .map(|row| row.role);
        return Some(Focus {
            menu: true,
            switch: match role {
                Some(crate::MenuRole::ToggleOn) => Some(true),
                Some(crate::MenuRole::ToggleOff) => Some(false),
                _ => None,
            },
            ..at(
                format!("list:{}:{}", ov.get_list_title(), ov.get_list_setting_id()),
                index,
            )
        });
    }
    if ov.get_context_open() {
        let strip = ov.get_context_strip_index();
        // The strip is part of the menu, so stepping onto it is a move.
        return Some(Focus {
            menu: true,
            ..if strip >= 0 {
                at("strip", strip)
            } else {
                at(
                    format!("menu:{:?}", ov.get_context_page()),
                    ov.get_context_index(),
                )
            }
        });
    }
    let info = app.global::<crate::GameInfoView>();
    if info.get_modal_open() {
        let manual = info.get_manual_state();
        let edit = app.global::<crate::GameEditView>();
        if edit.get_page() != crate::GameEditPage::Closed {
            return Some(at(
                format!("edit:{:?}:{:?}", edit.get_page(), edit.get_item()),
                edit.get_index(),
            ));
        }
        return Some(if manual != crate::ManualState::Closed {
            at("info:manual", info.get_manual_page())
        } else if info.get_viewer_open() {
            at("info:image", info.get_image_index())
        } else if info.get_values_open() {
            at("info:values", info.get_values_index())
        } else {
            Focus {
                item: (info.get_focus(), info.get_image_index()),
                ..at(format!("info:{}", info.get_modal_path()), 0)
            }
        });
    }
    None
}

/// Which page of itself `screen` shows.
fn screen_surface(app: &App, screen: Screen) -> String {
    let page = match screen {
        Screen::Hub => app.global::<crate::HubView>().get_move_armed().to_string(),
        Screen::Systems | Screen::FavoriteSystems | Screen::TopPlayedSystems => {
            app.global::<crate::SystemsView>().get_category().into()
        }
        Screen::Games
        | Screen::Favorites
        | Screen::Recents
        | Screen::SearchResults
        | Screen::Deck
        | Screen::Decks
        | Screen::TopPlayed
        | Screen::Recommended
        | Screen::ListGroups
        | Screen::TopPlayedGroups => app.global::<crate::GamesView>().get_title().into(),
        Screen::RaLogin => format!("{:?}", app.global::<crate::RaLoginView>().get_step()),
        Screen::FileBrowser => app.global::<crate::FileBrowserView>().get_title().into(),
        Screen::Music => {
            let view = app.global::<crate::MusicView>();
            format!("{:?}:{}", view.get_page(), view.get_title())
        }
        Screen::Settings => app
            .global::<crate::SettingsView>()
            .get_page()
            .token()
            .to_string(),
        Screen::Credits => format!("{:?}", app.global::<crate::CreditsView>().get_page()),
        Screen::HubItems => app
            .global::<crate::HubItemsView>()
            .get_settings_pages()
            .to_string(),
        Screen::FirstStart => format!("{:?}", app.global::<crate::FirstStartView>().get_page()),
        Screen::Update => format!("{:?}", app.global::<crate::UpdateView>().get_page()),
        Screen::None
        | Screen::Search
        | Screen::Rename
        | Screen::GamePicker
        | Screen::ProfilePicker
        | Screen::Start
        | Screen::About => String::new(),
    };
    format!("{screen:?}:{page}")
}

/// The focused item of `screen`. The paged grids are read from their model:
/// a page turn moves the selection before the view seats it.
fn screen_item(ctx: &Ctx, app: &App, screen: Screen) -> (i32, i32) {
    let int = |index: usize| i32::try_from(index).unwrap_or(i32::MAX);
    match screen {
        Screen::Hub => (int(lock(&ctx.shared).hub.grid.current_index()), 0),
        Screen::Systems | Screen::FavoriteSystems | Screen::TopPlayedSystems => {
            (int(lock(&ctx.shared).systems_model.grid.current_index()), 0)
        }
        Screen::Games
        | Screen::Favorites
        | Screen::Recents
        | Screen::SearchResults
        | Screen::Deck
        | Screen::Decks
        | Screen::TopPlayed
        | Screen::Recommended
        | Screen::ListGroups
        | Screen::TopPlayedGroups => (int(lock(&ctx.shared).games.grid.current_index()), 0),
        Screen::Search => {
            let view = app.global::<crate::SearchView>();
            let zone = view.get_zone();
            let item = match zone {
                crate::SearchZone::Keys => view.get_key_index(),
                crate::SearchZone::Pane if view.get_pane_on_clear() => -1,
                crate::SearchZone::Pane => view.get_pane_top() + view.get_pane_index(),
                crate::SearchZone::System | crate::SearchZone::Filter => 0,
            };
            (zone as i32, item)
        }
        Screen::Rename => (app.global::<crate::RenameView>().get_key_index(), 0),
        Screen::RaLogin => (app.global::<crate::RaLoginView>().get_key_index(), 0),
        Screen::FileBrowser => (
            app.global::<crate::FileBrowserView>().get_current_index(),
            0,
        ),
        Screen::Music => {
            let view = app.global::<crate::MusicView>();
            (view.get_control_index(), view.get_current_index())
        }
        Screen::Settings => (app.global::<crate::SettingsView>().get_index(), 0),
        Screen::Credits => (app.global::<crate::CreditsView>().get_current_index(), 0),
        Screen::HubItems => (app.global::<crate::HubItemsView>().get_current_index(), 0),
        Screen::GamePicker => {
            let view = app.global::<crate::GamePickerView>();
            let pane = view.get_pane();
            let item = match pane {
                crate::PickerPane::Sources => {
                    let sources = app.global::<crate::PickerSourcesView>();
                    sources.get_list_view_top() + sources.get_list_sel()
                }
                crate::PickerPane::Games => view.get_current_index(),
                crate::PickerPane::Keyboard => view.get_key_index(),
            };
            (pane as i32, item)
        }
        Screen::FirstStart => (app.global::<crate::FirstStartView>().get_index(), 0),
        Screen::ProfilePicker => {
            let view = app.global::<crate::ProfilePickerView>();
            (view.get_list_view_top() + view.get_list_sel(), 0)
        }
        Screen::Update => {
            let view = app.global::<crate::UpdateView>();
            let filter = if view.get_filter_focused() {
                1 + view.get_filter_focus() as i32
            } else {
                0
            };
            (
                view.get_button_focus() + filter * 100,
                view.get_focused_row(),
            )
        }
        // Text to scroll, with nothing in it to focus.
        Screen::Start | Screen::About | Screen::None => (0, 0),
    }
}
