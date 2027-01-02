//! Keep Accept visible through its push, then retain feedback while work is pending.

use crate::{App, Overlays, PressFeedback, PressOwner, Screen, Shell};
use slint::{ComponentHandle, Model};
use std::cell::Cell;
use std::time::Duration;

/// The longest a commit may keep a control pressed. Nothing should reach it:
/// a launch answers, and a launch that takes the screen puts the frontend
/// dormant, which releases too. It is here so a Core that never answers
/// cannot leave a tile pushed in with no way back up.
const HOLD_MAX_MS: u64 = 10_000;

thread_local! {
    static TICKET: Cell<u64> = const { Cell::new(0) };
    /// Set by `keep_held` from inside a commit, read by `dispatch` once the
    /// commit returns.
    static HELD: Cell<bool> = const { Cell::new(false) };
}

/// A press retained while its operation is pending.
///
/// Releasing a stale hold does nothing: every new press bumps the same
/// ticket, so a launch that answers after the user has moved on cannot lift
/// a press that now belongs to something else.
#[derive(Clone, Copy, Debug)]
pub struct Hold(u64);

#[derive(Clone, Debug, PartialEq)]
pub struct Target {
    pub owner: PressOwner,
    pub index: i32,
    key: String,
}

fn target(owner: PressOwner, index: i32, key: impl Into<String>) -> Target {
    Target {
        owner,
        index,
        key: key.into(),
    }
}

fn field_target(
    owner: PressOwner,
    index: i32,
    scope: &str,
    rows: &slint::ModelRc<crate::SettingsRow>,
) -> Option<Target> {
    let row = rows.row_data(usize::try_from(index).ok()?)?;
    if row.control == crate::ControlKind::Toggle
        || !row.enabled
        || row.kind != crate::RowKind::Field
    {
        return None;
    }
    Some(target(owner, index, format!("{scope}:{}", row.id)))
}

/// Follow the router's ownership order; never animate a covered control.
pub fn current(app: &App) -> Option<Target> {
    current_with(app, || {})
}

pub fn prepare(ctx: &crate::router::Ctx, app: &App) -> Option<Target> {
    current_with(app, || {
        // A moving page already owns its incoming selection. Seat it before
        // resolving the button, since the outgoing strip can hide its focus.
        match app.global::<Shell>().get_active_screen() {
            Screen::Systems | Screen::FavoriteSystems | Screen::TopPlayedSystems => {
                crate::systems::interrupt_page(ctx, app);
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
            | Screen::TopPlayedGroups => {
                crate::games::interrupt_page(ctx, app);
            }
            Screen::FileBrowser => crate::file_browser::interrupt_page(ctx, app),
            _ => {}
        }
    })
}

fn dialog_target(ov: &Overlays<'_>) -> Option<Target> {
    let index = ov.get_dialog_focus();
    let button = ov
        .get_dialog_buttons()
        .row_data(usize::try_from(index).ok()?)?;
    let kind = ov.get_dialog_kind();
    // The countdown is the same question from one second to the next.
    let arg = if kind == crate::DialogKind::KeepPicture {
        slint::SharedString::default()
    } else {
        ov.get_dialog_arg()
    };
    Some(target(
        PressOwner::Dialog,
        index,
        format!(
            "{kind:?}:{:?}:{}:{arg}:{button:?}",
            ov.get_dialog_error(),
            ov.get_dialog_detail(),
        ),
    ))
}

/// The log uploader: nothing to press while it uploads.
fn log_target(app: &App) -> Option<Target> {
    let log = app.global::<crate::LogUploadView>();
    (log.get_phase() != crate::LogPhase::Uploading).then(|| Target {
        owner: PressOwner::Log,
        index: 0,
        key: format!("{:?}", log.get_phase()),
    })
}

/// Core's picker, or the download panel's Cancel, above every surface but
/// the decision dialog.
fn core_picker_target(app: &App) -> Option<Target> {
    let core = app.global::<crate::CoreUiView>();
    let pressable = match core.get_kind() {
        crate::CoreUiKind::Picker => true,
        crate::CoreUiKind::Download => core.get_dismissible(),
        _ => false,
    };
    if !pressable {
        return None;
    }
    let index = core.get_index();
    Some(target(
        PressOwner::CorePicker,
        index,
        format!("{}:{index}", core.get_title()),
    ))
}

/// The Online lists: only a backup row can be accepted, and only while
/// nothing is already running. The activity log is read only.
fn online_list_target(ov: &Overlays<'_>) -> Option<Target> {
    if ov.get_online_list_kind() != crate::OnlineListKind::Backups
        || matches!(
            ov.get_online_list_status(),
            crate::OnlineListStatus::BackingUp | crate::OnlineListStatus::Restoring
        )
    {
        return None;
    }
    let index = ov.get_online_list_index();
    let row = ov
        .get_online_list_rows()
        .row_data(usize::try_from(index).ok()?)?;
    row.enabled
        .then(|| target(PressOwner::OnlineList, index, row.id.to_string()))
}

/// The PIN panel's pad key, or the admin row on its first page.
fn pin_target(app: &App) -> Option<Target> {
    let view = app.global::<crate::PinView>();
    match view.get_page() {
        crate::PinPage::Entry if crate::pin::checking() => None,
        crate::PinPage::Entry => {
            let focus = view.get_focus();
            Some(target(PressOwner::Pin, focus, format!("entry:{focus}")))
        }
        crate::PinPage::Admins => {
            let index = view.get_admin_index();
            let name = view.get_admins().row_data(usize::try_from(index).ok()?)?;
            Some(target(PressOwner::Pin, index, format!("admins:{name}")))
        }
    }
}

/// The launcher preference list: any row but a held one, which Accept
/// sets down rather than presses.
fn launcher_prefs_target(ov: &Overlays<'_>) -> Option<Target> {
    if ov.get_launcher_prefs_moving() {
        return None;
    }
    let index = ov.get_launcher_prefs_index();
    let row = ov
        .get_launcher_prefs_rows()
        .row_data(usize::try_from(index).ok()?)?;
    Some(target(
        PressOwner::LauncherPrefs,
        index,
        format!(
            "{:?}:{:?}:{}",
            ov.get_launcher_prefs_page(),
            row.kind,
            row.id
        ),
    ))
}

/// The open Settings list modal's row, or none to press.
fn list_modal_target(ov: &Overlays<'_>) -> Option<Target> {
    if ov.get_online_list_open() {
        online_list_target(ov)
    } else {
        launcher_prefs_target(ov)
    }
}

fn current_with(app: &App, prepare_grid: impl FnOnce()) -> Option<Target> {
    let shell = app.global::<Shell>();
    let ov = app.global::<Overlays>();
    if shell.get_saver_armed() || shell.get_dormant() || ov.get_crt_calibration_open() {
        return None;
    }
    if ov.get_dialog_open() {
        return dialog_target(&ov);
    }
    if shell.get_boot_curtain() {
        return None;
    }
    // Core's picker or download panel takes every press, so nothing under
    // it is pushed, even when it has nothing to press itself.
    if crate::core_ui::owns_input(app) {
        return core_picker_target(app);
    }
    // The PIN panel is above every other modal; nothing under it is pushed.
    if crate::pin::is_open(app) {
        return pin_target(app);
    }
    if app.global::<crate::LogUploadView>().get_open() {
        return log_target(app);
    }
    let setup = app.global::<crate::SetupModalView>();
    if setup.get_open() {
        if setup.get_picker_page() {
            return None;
        }
        return field_target(
            PressOwner::Setup,
            setup.get_index(),
            &format!("{:?}", setup.get_kind()),
            &setup.get_rows(),
        );
    }
    // The QR and pairing panels carry no pressable control: the pairing
    // panel's two keys are named in the help bar, and nothing on the
    // screen below either may take the push.
    if ov.get_qr_open() || ov.get_pair_open() {
        return None;
    }
    // The link panel has nothing to press either: Accept is named in its
    // own text, and the settings row under it must not take the push.
    if ov.get_online_open() {
        return None;
    }
    if ov.get_online_list_open() || ov.get_launcher_prefs_open() {
        return list_modal_target(&ov);
    }
    if ov.get_card_write_open() {
        return Some(target(
            PressOwner::CardWrite,
            0,
            ov.get_card_write_key().to_string(),
        ));
    }
    if ov.get_letter_open() {
        let index = ov.get_letter_index();
        let row = ov
            .get_letter_buckets()
            .row_data(usize::try_from(index).ok()?)?;
        return Some(target(PressOwner::Letter, index, format!("{row:?}")));
    }
    if ov.get_list_open() {
        if ov.get_launcher_saving() {
            return None;
        }
        let index = ov.get_list_index();
        let row = ov
            .get_list_entries()
            .row_data(usize::try_from(index).ok()?)?;
        // A toggle answers with its knob sliding, so it takes no push.
        if matches!(
            row.role,
            crate::MenuRole::ToggleOn | crate::MenuRole::ToggleOff
        ) {
            return None;
        }
        return Some(target(
            PressOwner::List,
            index,
            format!(
                "{}:{}:{}",
                ov.get_list_title(),
                ov.get_list_setting_id(),
                row.id
            ),
        ));
    }
    if ov.get_context_open() {
        return context_target(&ov);
    }
    if let Some(pressed) = game_edit_target(app) {
        return Some(pressed);
    }
    if app.global::<crate::GameInfoView>().get_modal_open() || shell.get_transitioning() {
        return None;
    }
    match shell.get_active_screen() {
        Screen::Settings => return settings_target(app),
        Screen::Update => return update_target(app),
        Screen::Music => return music_target(app),
        _ => {}
    }
    prepare_grid();
    grid_target(app)
}

fn context_target(ov: &Overlays<'_>) -> Option<Target> {
    let index = ov.get_context_index();
    let row = ov
        .get_context_entries()
        .row_data(usize::try_from(index).ok()?)?;
    Some(target(PressOwner::Context, index, row.id.to_string()))
}

/// A row of Edit in Game Info, which stands in the panel's place.
fn game_edit_target(app: &App) -> Option<Target> {
    let view = app.global::<crate::GameEditView>();
    if !app.global::<crate::GameInfoView>().get_modal_open()
        || app.global::<Shell>().get_transitioning()
        || view.get_page() == crate::GameEditPage::Closed
    {
        return None;
    }
    let index = view.get_index();
    let row = view.get_rows().row_data(usize::try_from(index).ok()?)?;
    Some(target(
        PressOwner::GameEdit,
        index,
        format!(
            "{:?}:{:?}:{:?}:{}",
            view.get_page(),
            row.item,
            row.action,
            row.text
        ),
    ))
}

fn settings_target(app: &App) -> Option<Target> {
    let view = app.global::<crate::SettingsView>();
    field_target(
        PressOwner::Settings,
        view.get_index(),
        view.get_page().token(),
        &view.get_rows(),
    )
}

fn update_target(app: &App) -> Option<Target> {
    let view = app.global::<crate::UpdateView>();
    if !matches!(
        view.get_page(),
        crate::UpdatePage::Intro | crate::UpdatePage::Finished
    ) {
        return None;
    }
    let index = view.get_button_focus();
    let button = view.get_buttons().row_data(usize::try_from(index).ok()?)?;
    Some(target(
        PressOwner::Update,
        index,
        format!("{:?}:{:?}:{button:?}", view.get_page(), view.get_outcome()),
    ))
}

/// The player's focused transport control. A control that cannot act has
/// no target, so it is never pushed; the lists' rows flash instead.
fn music_target(app: &App) -> Option<Target> {
    if app.global::<crate::PageBar>().get_focused() {
        return None;
    }
    let view = app.global::<crate::MusicView>();
    if view.get_page() != crate::MusicPage::Player {
        return None;
    }
    let index = view.get_control_index();
    let button = view.get_buttons().row_data(usize::try_from(index).ok()?)?;
    if button.unavailable != crate::MusicUnavailable::None {
        return None;
    }
    Some(target(
        PressOwner::Music,
        index,
        format!("{:?}:{:?}", button.control, view.get_playback()),
    ))
}

/// The first start's buttons, and the rows that open or start something.
fn first_start_target(app: &App) -> Option<Target> {
    let view = app.global::<crate::FirstStartView>();
    let (index, page) = (view.get_index(), view.get_page());
    let rows = view.get_rows();
    let buttons = page == crate::FirstStartPage::Welcome;
    if !buttons && usize::try_from(index).is_ok_and(|at| at < rows.row_count()) {
        return field_target(PressOwner::FirstStart, index, &format!("{page:?}"), &rows);
    }
    Some(target(PressOwner::FirstStart, index, format!("{page:?}")))
}

fn grid_target(app: &App) -> Option<Target> {
    // The Menu chip row has focus: no tile under it takes the push.
    if app.global::<crate::PageBar>().get_focused() {
        return None;
    }
    let shell = app.global::<Shell>();
    let (owner, index, scope, rows) = match shell.get_active_screen() {
        Screen::Hub => {
            let view = app.global::<crate::HubView>();
            if view.get_move_armed() {
                return None;
            }
            (
                PressOwner::Hub,
                view.get_selected_local(),
                view.get_page().to_string(),
                view.get_cells(),
            )
        }
        Screen::Systems | Screen::FavoriteSystems | Screen::TopPlayedSystems => {
            let view = app.global::<crate::SystemsView>();
            if shell.get_systems_list_layout() {
                return None;
            }
            (
                PressOwner::Systems,
                view.get_selected_local(),
                format!(
                    "{:?}:{}:{}",
                    view.get_mode(),
                    view.get_category(),
                    view.get_page()
                ),
                view.get_cells(),
            )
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
        | Screen::TopPlayedGroups => {
            let view = app.global::<crate::GamesView>();
            if shell.get_browse_list_layout() {
                return None;
            }
            (
                PressOwner::Games,
                view.get_selected_local(),
                format!(
                    "{:?}:{}:{}",
                    view.get_mode(),
                    view.get_title(),
                    view.get_page()
                ),
                view.get_cells(),
            )
        }
        Screen::FileBrowser => {
            let view = app.global::<crate::FileBrowserView>();
            if view.get_mode() != crate::FileBrowserMode::Images {
                return None;
            }
            (
                PressOwner::FileBrowser,
                view.get_selected_local(),
                format!("{}:{}", view.get_title(), view.get_page()),
                view.get_cells(),
            )
        }
        Screen::FirstStart => return first_start_target(app),
        _ => return None,
    };
    let cell = rows.row_data(usize::try_from(index).ok()?)?;
    if cell.is_empty || cell.disabled {
        return None;
    }
    Some(target(
        owner,
        index,
        format!(
            "{scope}:{}:{}:{}",
            cell.name, cell.label_key, cell.glyph_key
        ),
    ))
}

pub fn pending(app: &App) -> bool {
    app.global::<PressFeedback>().get_owner() != PressOwner::None
}

#[cfg(all(test, feature = "mister"))]
pub(crate) fn held_ticket(app: &App) -> Option<Hold> {
    (HELD.with(Cell::get) && pending(app)).then(|| Hold(TICKET.with(Cell::get)))
}

pub fn cancel(app: &App) {
    TICKET.with(|ticket| ticket.set(ticket.get().wrapping_add(1)));
    HELD.with(|held| held.set(false));
    let feedback = app.global::<PressFeedback>();
    if feedback.get_owner() == PressOwner::Settings {
        let view = app.global::<crate::SettingsView>();
        view.set_release_pulse(view.get_release_pulse().wrapping_add(1));
    }
    feedback.set_owner(PressOwner::None);
}

/// Whether a dialog button is down, its answer on the way.
pub fn pressing_dialog(app: &App) -> bool {
    app.global::<PressFeedback>().get_owner() == PressOwner::Dialog
}

/// Keep the accepting control pressed while asynchronous work runs. Launches
/// release their own ticket; deferred navigation releases when its route ends.
pub fn keep_held(app: &App) -> Hold {
    HELD.with(|held| held.set(true));
    let ticket = TICKET.with(Cell::get);
    let weak = app.as_weak();
    slint::Timer::single_shot(Duration::from_millis(HOLD_MAX_MS), move || {
        if let Some(app) = weak.upgrade() {
            release(&app, Hold(ticket));
        }
    });
    Hold(ticket)
}

/// Lift a held press, if it is still the one that was held.
pub fn release(app: &App, hold: Hold) {
    if TICKET.with(Cell::get) == hold.0 {
        cancel(app);
    }
}

/// Retain the source control through its downstroke and short depressed hold.
/// Disabled motion dispatches immediately; interrupted or changed targets never
/// receive an old Accept.
pub fn dispatch(app: &App, target: &Target, commit: impl FnOnce(&App) + 'static) {
    cancel(app);
    if current(app).as_ref() != Some(target) {
        return;
    }
    let ticket = TICKET.with(Cell::get);
    let feedback = app.global::<PressFeedback>();
    feedback.set_index(target.index);
    feedback.set_owner(target.owner);
    match target.owner {
        PressOwner::Settings => {
            let view = app.global::<crate::SettingsView>();
            view.set_activate_pulse(view.get_activate_pulse().wrapping_add(1));
        }
        PressOwner::Setup => {
            let view = app.global::<crate::SetupModalView>();
            view.set_activate_pulse(view.get_activate_pulse().wrapping_add(1));
        }
        _ => {}
    }
    // Commit before lifting so a launch or pending route can retain the same
    // pressed face without a raised frame between the push and its hold.
    let dispatch = move |app: &App| {
        commit(app);
        if TICKET.with(Cell::get) == ticket && !HELD.with(Cell::get) {
            if app.global::<Shell>().get_transitioning() {
                keep_held(app);
            } else {
                cancel(app);
            }
        }
    };
    if app.global::<crate::Motion>().get_enabled() {
        let weak = app.as_weak();
        let target = target.clone();
        slint::Timer::single_shot(
            Duration::from_millis(zaparoo_app::input::PRESS_FEEDBACK_MS),
            move || {
                if TICKET.with(Cell::get) != ticket {
                    return;
                }
                let Some(app) = weak.upgrade() else {
                    return;
                };
                if current(&app).as_ref() != Some(&target) {
                    // The target's key can hold a game name or dialog text.
                    tracing::debug!(
                        owner = ?target.owner,
                        index = target.index,
                        "accept dropped: its target changed"
                    );
                    cancel(&app);
                    return;
                }
                dispatch(&app);
            },
        );
    } else {
        dispatch(app);
    }
    app.window().request_redraw();
}
