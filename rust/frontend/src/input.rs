// Zaparoo Frontend
// Copyright (c) 2026 Wizzo Pty Ltd and the Zaparoo Project contributors.
// SPDX-License-Identifier: LicenseRef-PolyForm-Noncommercial-1.0.0
//
// The key path: raw key events -> duplicate guard -> swaps -> action ->
// router, plus the hold-repeat cadence, the press-and-hold rapid
// navigation flag, Back tapped or held to the Hub, and the L1+R1 Go to
// chord. The
// rules and their thresholds live in `zaparoo_app::input`; this file owns
// the timers and the wiring.

use std::cell::Cell;
use std::sync::Arc;
use std::time::{Duration, Instant};

use slint::ComponentHandle;
use zaparoo_app::input as rules;
use zaparoo_core::input_actions::actions;

use crate::router::{lock, Ctx};
use crate::App;

thread_local! {
    /// When the key event being dispatched happened, where the platform
    /// knows it.
    static EVENT_MS: Cell<Option<u64>> = const { Cell::new(None) };
}

/// Dispatch a key event stamped with the time it happened. A platform that
/// reads input in batches hands over presses long after they were made, and
/// the duplicate guard must time them as pressed, not as handled.
#[cfg(feature = "mister")]
pub(crate) fn with_event_time(time_ms: u64, dispatch: impl FnOnce()) {
    EVENT_MS.with(|event| event.set(Some(time_ms)));
    dispatch();
    EVENT_MS.with(|event| event.set(None));
}

/// Why a press was not routed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Rejected {
    /// The key is already down: a press with no release in between.
    AlreadyPressed,
    /// The same key again inside the duplicate window.
    Duplicate,
}

/// The key path's state. Held in `Shared` because the repeat timers
/// fire on the event loop with nothing else to hang it from.
#[derive(Debug, Clone)]
pub struct InputModel {
    /// The list a finger is scrolling and the top row it wants, while that
    /// list follows.
    pan_top: Option<(&'static str, usize)>,
    hold: rules::Hold,
    guard: rules::DuplicateGuard,
    // Some desktop backends omit the repeat flag. Physical release, not a
    // timestamp window, distinguishes a new press from native autorepeat.
    pressed_keys: std::collections::HashSet<String>,
    rapid: rules::RapidNav,
    /// Origin for the monotonic millisecond clock the rules take.
    epoch: Instant,
    /// Bumped whenever the hold changes, so a repeat timer armed for an
    /// earlier hold fires as a no-op.
    repeat_seq: u64,
    /// The same ticket for the rapid navigation quiet tail.
    quiet_seq: u64,
    /// The held tier only during a held-repeat dispatch, never its async
    /// tail; `Row` otherwise.
    dispatch_tier: rules::HoldTier,
    /// A held-repeat dispatch is in flight, at any tier. An early repeat
    /// is `Row` like a tap, but it is still a hold.
    dispatching_repeat: bool,
    /// The same for a repeat a modal owns, which `dispatching_repeat`
    /// leaves out so nothing behind the modal treats it as a hold.
    dispatching_modal_repeat: bool,
    /// The key of a Back press waiting for its release: a tap goes back one
    /// level, a hold to the Hub. With the ticket its timer carries.
    back_hold: Option<String>,
    back_hold_seq: u64,
    /// The ticket of the timer a Shift press arms: held to its end, Shift
    /// locks.
    shift_lock_seq: u64,
    /// The first half of an L1+R1 chord, held for the window, and the
    /// ticket its timer carries.
    chord: rules::ShoulderChord,
    chord_seq: u64,
    /// The keys holding L1 and R1 down, and the ticket of the timer both
    /// together arm: held to its end, the screen reader goes on or off.
    shoulders: [Option<String>; 2],
    shoulders_seq: u64,
    /// Non-text navigation count for embedding-host input diagnostics.
    #[cfg(feature = "hosted")]
    navigation_events: u64,
    /// The time a test has stepped to. Once set, real time no longer
    /// counts, so a busy machine cannot lengthen a hold.
    #[cfg(all(test, feature = "mister"))]
    test_ms: Option<u64>,
}

/// A held step's constant-speed glide: a quarter longer than the repeat
/// interval, so the list is still moving when the next repeat lands.
fn steady_glide_ms(interval: u64) -> i32 {
    i32::try_from(interval + interval / 4).unwrap_or(0)
}

impl InputModel {
    pub fn new() -> Self {
        Self {
            pan_top: None,
            hold: rules::Hold::new(),
            guard: rules::DuplicateGuard::new(),
            pressed_keys: std::collections::HashSet::new(),
            rapid: rules::RapidNav::new(),
            epoch: Instant::now(),
            repeat_seq: 0,
            quiet_seq: 0,
            dispatch_tier: rules::HoldTier::Row,
            dispatching_repeat: false,
            dispatching_modal_repeat: false,
            back_hold: None,
            back_hold_seq: 0,
            shift_lock_seq: 0,
            chord: rules::ShoulderChord::new(),
            chord_seq: 0,
            shoulders: [None, None],
            shoulders_seq: 0,
            #[cfg(feature = "hosted")]
            navigation_events: 0,
            #[cfg(all(test, feature = "mister"))]
            test_ms: None,
        }
    }

    #[cfg(feature = "hosted")]
    pub(crate) fn navigation_events(&self) -> u64 {
        self.navigation_events
    }

    /// Take a press through the held-key check and the duplicate guard.
    /// `event_ms` is when the press happened; without it the press is timed
    /// from now.
    fn accept(&mut self, key: &str, event_ms: Option<u64>) -> Result<(), Rejected> {
        if !self.pressed_keys.insert(key.to_string()) {
            return Err(Rejected::AlreadyPressed);
        }
        let now = event_ms.unwrap_or_else(|| self.now_ms());
        if self.guard.accept(key, now) {
            Ok(())
        } else {
            Err(Rejected::Duplicate)
        }
    }

    /// Retire the repeat ticket and report whether release needs a persist flush.
    fn release(&mut self, key: &str) -> bool {
        self.pressed_keys.remove(key);
        for shoulder in &mut self.shoulders {
            if shoulder.as_deref() == Some(key) {
                *shoulder = None;
                self.shoulders_seq += 1;
            }
        }
        if !self.hold.release(key) {
            return false;
        }
        self.repeat_seq += 1;
        true
    }

    #[cfg(all(test, feature = "mister"))]
    pub(crate) fn advance_test_clock(&mut self, milliseconds: u64) {
        self.test_ms = Some(self.now_ms() + milliseconds);
    }

    /// The top row a finger wants of `list`. Two lists can share a screen,
    /// and the other one stays where it is.
    pub(crate) fn pan_top(&self, list: &str) -> Option<usize> {
        self.pan_top
            .filter(|(panned, _)| *panned == list)
            .map(|(_, top)| top)
    }

    pub(crate) fn set_pan_top(&mut self, top: Option<(&'static str, usize)>) {
        self.pan_top = top;
    }

    /// How a browse list follows a selection that just moved `rows` rows:
    /// whether it glides, and the linear glide's length in milliseconds (0
    /// for the eased glide of a tap). A held key that steps one row glides
    /// at constant speed for a quarter longer than its repeat interval, so
    /// the list is still moving when the next repeat lands and never falls
    /// more than a row behind; that holds at every tier. A held step that
    /// jumps a page or a letter cuts. For a driver that already holds the
    /// shared state.
    pub(crate) fn list_follow(&self, rows: usize) -> (bool, i32) {
        if !self.dispatching_repeat {
            return (true, 0);
        }
        if rows > 1 {
            return (false, 0);
        }
        (true, steady_glide_ms(self.dispatch_tier.repeat_ms()))
    }

    /// The same for a menu inside a modal: a modal keeps a hold on its
    /// own rows at the row tier, so a held step is always one row.
    pub(crate) fn modal_follow(&self) -> i32 {
        if self.dispatching_modal_repeat {
            steady_glide_ms(rules::HoldTier::Row.repeat_ms())
        } else {
            0
        }
    }

    fn now_ms(&self) -> u64 {
        #[cfg(all(test, feature = "mister"))]
        if let Some(ms) = self.test_ms {
            return ms;
        }
        u64::try_from(self.epoch.elapsed().as_millis()).unwrap_or(u64::MAX)
    }
}

impl Default for InputModel {
    fn default() -> Self {
        Self::new()
    }
}

/// The keyboard is the live input source, so neither swap applies.
/// No controller report is the desktop-keyboard case; a report can
/// explicitly identify either keyboard or controller input.
fn keyboard_active_for_layout(layout: Option<&str>) -> bool {
    layout.is_none_or(zaparoo_app::buttons::keyboard_active)
}

fn keyboard_active() -> bool {
    let report = zaparoo_core::controller_report::subscribe();
    let report = report.borrow();
    keyboard_active_for_layout(report.as_ref().map(|report| report.layout))
}

/// The Slint `has-modal()` set, plus the CRT calibration overlay that
/// owns input above it. A repeat that lands while a modal is open still
/// routes to the modal, but it must not arm rapid navigation behind it:
/// the grid is still painted under the scrim.
pub(crate) fn modal_open(app: &App) -> bool {
    let overlays = app.global::<crate::Overlays>();
    app.global::<crate::LogUploadView>().get_open()
        || app.global::<crate::SetupModalView>().get_open()
        || app.global::<crate::GameInfoView>().get_modal_open()
        || overlays.get_card_write_open()
        || overlays.get_qr_open()
        || overlays.get_dialog_open()
        || overlays.get_list_open()
        || overlays.get_letter_open()
        || overlays.get_context_open()
        || overlays.get_crt_calibration_open()
        || crate::pin::is_open(app)
}

/// A screen whose text field takes what is typed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TextOwner {
    Search,
    Rename,
    RaLogin,
    /// The PIN panel: number keys type digits.
    Pin,
    /// The Game picker's Search keyboard.
    GamePicker,
}

impl TextOwner {
    fn key_repeats(self, ctx: &Ctx) -> bool {
        match self {
            Self::Search => crate::search::key_repeats(ctx),
            Self::Rename => crate::rename::key_repeats(ctx),
            Self::RaLogin => crate::ra_login::key_repeats(ctx),
            Self::Pin => false,
            Self::GamePicker => crate::game_picker::key_repeats(ctx),
        }
    }

    fn type_char(self, ctx: &Ctx, app: &App, c: char) {
        match self {
            Self::Search => crate::search::type_char(ctx, app, c),
            Self::Rename => crate::rename::type_char(ctx, app, c),
            Self::RaLogin => crate::ra_login::type_char(ctx, app, c),
            Self::Pin => crate::pin::type_char(ctx, app, c),
            Self::GamePicker => crate::game_picker::type_char(ctx, app, c),
        }
    }

    /// Focus is on a Shift key that a long press locks. Search's keyboard
    /// has none.
    fn on_shift(self, ctx: &Ctx) -> bool {
        match self {
            Self::Search | Self::Pin | Self::GamePicker => false,
            Self::Rename => crate::rename::on_shift(ctx),
            Self::RaLogin => crate::ra_login::on_shift(ctx),
        }
    }

    fn lock_shift(self, ctx: &Ctx, app: &App) {
        match self {
            Self::Search | Self::Pin | Self::GamePicker => {}
            Self::Rename => crate::rename::lock_shift(ctx, app),
            Self::RaLogin => crate::ra_login::lock_shift(ctx, app),
        }
    }
}

/// The text field with the input right now: its screen is up with nothing
/// over it.
pub(crate) fn text_owner(app: &App) -> Option<TextOwner> {
    let shell = app.global::<crate::Shell>();
    if shell.get_transitioning() || shell.get_saver_armed() || shell.get_boot_curtain() {
        return None;
    }
    // The PIN panel takes digits while nothing sits above it; only an
    // action-error alert can.
    if crate::pin::is_open(app) {
        return (!app.global::<crate::Overlays>().get_dialog_open()).then_some(TextOwner::Pin);
    }
    if modal_open(app) {
        return None;
    }
    match shell.get_active_screen() {
        crate::Screen::Search => Some(TextOwner::Search),
        crate::Screen::Rename => Some(TextOwner::Rename),
        crate::Screen::RaLogin => Some(TextOwner::RaLogin),
        crate::Screen::GamePicker => (app.global::<crate::GamePickerView>().get_pane()
            == crate::PickerPane::Keyboard)
            .then_some(TextOwner::GamePicker),
        _ => None,
    }
}

/// Something over the screen takes Back the moment it goes down: every
/// modal, and the pairing and Online panels, whose own Back handling
/// cleans up. Wider than `modal_open`, which repeat handling also reads.
pub(crate) fn back_owned(app: &App) -> bool {
    let overlays = app.global::<crate::Overlays>();
    modal_open(app)
        || overlays.get_pair_open()
        || overlays.get_online_open()
        || overlays.get_online_list_open()
        || overlays.get_launcher_prefs_open()
}

/// A real press: guard against a double delivery. Runs before the
/// action lookup so an unbound key still consumes its slot, which is
/// what stops native autorepeat on a key nothing is listening for.
fn accept_press(ctx: &Ctx, app: &App, key: &str) -> bool {
    if app.global::<crate::Shell>().get_dormant() {
        return false;
    }
    let event_ms = EVENT_MS.with(Cell::get);
    match lock(&ctx.shared).input.accept(key, event_ms) {
        Ok(()) => true,
        Err(reason) => {
            // A key that types is logged as rejected, never by name.
            let mut chars = key.chars();
            let typed = matches!(
                (chars.next(), chars.next()),
                (Some(c), None) if zaparoo_app::keyboard::is_text(c)
            );
            let key = if typed { "" } else { key };
            tracing::debug!(key, ?reason, ?event_ms, "press rejected");
            false
        }
    }
}

/// Apply the swaps to a resolved action, route it, then arm the repeat.
/// `key` is the hold identity, which is a keyboard key for the keyboard
/// and a pad-owned string for the gamepad.
fn route_press(ctx: &Ctx, app: &App, action: &str, key: &str) {
    let (swap_cc, swap_ov) = {
        let shared = lock(&ctx.shared);
        let s = &shared.persist.settings;
        (s.swap_confirm_cancel, s.swap_options_view)
    };
    let action = rules::swap_actions(action, swap_cc, swap_ov, keyboard_active()).to_string();
    // The View button deletes while a text field has the input; as its own
    // action it repeats while held.
    // Accept likewise becomes its own repeating action on a key that types.
    let owner = text_owner(app);
    let action = if owner.is_none() {
        action
    } else if action == actions::PAGE_MENU {
        rules::TEXT_DELETE.to_string()
    } else if action == actions::ACCEPT && owner.is_some_and(|owner| owner.key_repeats(ctx)) {
        rules::TEXT_KEY.to_string()
    } else {
        action
    };
    // The screensaver eats the waking press whole, repeat included: a
    // held direction that only woke the screen must not start walking
    // the list behind it.
    let waking = app.global::<crate::Shell>().get_saver_armed();
    #[cfg(feature = "hosted")]
    if matches!(
        action.as_str(),
        actions::UP
            | actions::DOWN
            | actions::LEFT
            | actions::RIGHT
            | actions::PAGE_PREV
            | actions::PAGE_NEXT
    ) {
        let mut shared = lock(&ctx.shared);
        shared.input.navigation_events = shared.input.navigation_events.saturating_add(1);
    }
    if waking {
        flush_chord(ctx, app);
        crate::router::handle_action(ctx, app, &action);
        return;
    }
    // L1+R1: where Go to has somewhere to go, the first shoulder press
    // waits a beat for its partner.
    if chord_applies(ctx, app) {
        let step = lock(&ctx.shared).input.chord.press(&action, key);
        match step {
            rules::ChordPress::Wait => {
                schedule_chord(ctx, app);
                shoulder_held(ctx, app, &action, key);
                return;
            }
            rules::ChordPress::Chord => {
                lock(&ctx.shared).input.chord_seq += 1;
                crate::router::reset_idle(ctx, app);
                crate::router::open_go_to(ctx, app);
                shoulder_held(ctx, app, &action, key);
                return;
            }
            rules::ChordPress::Pass => {}
        }
    }
    flush_chord(ctx, app);
    dispatch_press(ctx, app, &action, key);
    shoulder_held(ctx, app, &action, key);
}

/// A shoulder went down. With the other already held, the two stop paging,
/// and held together for `SHORTCUT_HOLD_MS` they turn the screen reader on or
/// off. A shorter L1+R1 means what it always did.
fn shoulder_held(ctx: &Ctx, app: &App, action: &str, key: &str) {
    let side = match action {
        actions::PAGE_PREV => 0,
        actions::PAGE_NEXT => 1,
        _ => return,
    };
    if !crate::speech::offered(ctx) {
        return;
    }
    {
        let mut shared = lock(&ctx.shared);
        let input = &mut shared.input;
        // The press may have ended its own hold: a game took the screen.
        if !input.pressed_keys.contains(key) {
            return;
        }
        input.shoulders[side] = Some(key.to_string());
        input.shoulders_seq += 1;
        if input.shoulders.iter().any(Option::is_none) {
            return;
        }
    }
    // The first was held past the chord window, so this one is no Go to: it
    // pages now, not when the window closes and under the two being held.
    flush_chord(ctx, app);
    let seq = {
        let mut shared = lock(&ctx.shared);
        let input = &mut shared.input;
        input.hold.stop();
        input.repeat_seq += 1;
        input.shoulders_seq
    };
    let ctx = ctx.clone();
    let weak = app.as_weak();
    slint::Timer::single_shot(
        Duration::from_millis(zaparoo_app::speech::SHORTCUT_HOLD_MS),
        move || {
            let Some(app) = weak.upgrade() else {
                return;
            };
            if lock(&ctx.shared).input.shoulders_seq != seq {
                return;
            }
            // Go to opened on the way here, where it has somewhere to go.
            crate::router::close_go_to(&app);
            crate::speech::shortcut(&ctx, &app);
        },
    );
}

/// Route one press and arm its repeat. A Back a screen would take waits
/// for its release instead: a tap goes back one level, a hold goes
/// straight to the Hub.
fn dispatch_press(ctx: &Ctx, app: &App, action: &str, key: &str) {
    let shell = app.global::<crate::Shell>();
    let landing = if shell.get_transitioning() {
        shell.get_transition_target()
    } else {
        shell.get_active_screen()
    };
    let owned = back_owned(app) || crate::page_bar::focused(app) || shell.get_boot_curtain();
    if rules::back_hold_arms(action, landing == crate::Screen::Hub, owned) {
        hold_back(ctx, app, key);
        return;
    }
    crate::router::handle_action(ctx, app, action);
    arm_repeat(ctx, app, action, key);
    if action == actions::ACCEPT {
        arm_shift_lock(ctx, app, key);
    }
}

/// Accept on the on-screen keyboard's Shift has already shifted the next
/// character. Still held after `SHIFT_LOCK_HOLD_MS`, it locks Shift.
fn arm_shift_lock(ctx: &Ctx, app: &App, key: &str) {
    let Some(owner) = text_owner(app).filter(|owner| owner.on_shift(ctx)) else {
        return;
    };
    let seq = {
        let mut shared = lock(&ctx.shared);
        shared.input.shift_lock_seq += 1;
        shared.input.shift_lock_seq
    };
    let ctx = ctx.clone();
    let weak = app.as_weak();
    let key = key.to_string();
    slint::Timer::single_shot(
        Duration::from_millis(rules::SHIFT_LOCK_HOLD_MS),
        move || {
            let Some(app) = weak.upgrade() else {
                return;
            };
            let held = {
                let shared = lock(&ctx.shared);
                shared.input.shift_lock_seq == seq && shared.input.pressed_keys.contains(&key)
            };
            if held && text_owner(&app) == Some(owner) && owner.on_shift(&ctx) {
                owner.lock_shift(&ctx, &app);
            }
        },
    );
}

/// A keyboard press: guard it, map the key to an action, route it.
fn key_pressed(ctx: &Ctx, app: &App, bindings: &std::collections::HashMap<i32, String>, key: &str) {
    if !accept_press(ctx, app, key) {
        return;
    }
    // A text field takes what is typed before any binding sees it, so a
    // letter bound to an action still types.
    if let Some(owner) = text_owner(app) {
        if type_key(ctx, app, owner, key) {
            return;
        }
    }
    let Some(action) = crate::actions::action_for_key_with(bindings, key) else {
        return;
    };
    route_press(ctx, app, &action, key);
}

/// Feed a key press to the text field with the input: a character types,
/// Backspace deletes and repeats while held. False for any other key,
/// which then keeps its bound action. On `MiSTer`, Main sends a pad's View
/// button as Space on the keyboard's own device, so Space keeps its bound
/// action when the report says a pad sent it.
fn type_key(ctx: &Ctx, app: &App, owner: TextOwner, key: &str) -> bool {
    #[cfg(feature = "mister")]
    if key == " " && zaparoo_core::controller_report::controller_drove_last_press() {
        return false;
    }
    if key == slint::SharedString::from(slint::platform::Key::Backspace).as_str() {
        route_press(ctx, app, rules::TEXT_DELETE, key);
        return true;
    }
    let mut chars = key.chars();
    match (chars.next(), chars.next()) {
        (Some(c), None) if zaparoo_app::keyboard::is_text(c) => {
            crate::router::reset_idle(ctx, app);
            owner.type_char(ctx, app, c);
            true
        }
        _ => false,
    }
}

/// A gamepad button already resolved to an action. It arrives here
/// rather than as a synthetic key event so the live input source stays
/// knowable: the help bar's glyphs and whether the swap settings apply
/// both depend on which device is driving. `[input.keyboard]` does not
/// enter into it -- that file remaps keyboard keys, not pad buttons.
#[cfg(any(feature = "gamepad", feature = "hosted"))]
pub fn gamepad_pressed(ctx: &Ctx, app: &App, action: &str, key: &str) {
    if !accept_press(ctx, app, key) {
        return;
    }
    route_press(ctx, app, action, key);
}

/// The pad button came up. Same retirement as a key release: only the
/// hold that started the repeat cancels it.
#[cfg(any(feature = "gamepad", feature = "hosted"))]
pub fn gamepad_released(ctx: &Ctx, app: &App, key: &str) {
    key_released(ctx, app, key);
}

/// The key came up. Only the key that started the repeat cancels it; a
/// release of any other key in flight is ignored. A shoulder still held
/// for the chord window was a tap: it pages now. Back coming up calls off
/// its way to the Hub.
fn key_released(ctx: &Ctx, app: &App, key: &str) {
    let chord_held = lock(&ctx.shared).input.chord.pending_key() == Some(key);
    if chord_held {
        flush_chord(ctx, app);
    }
    let back_tapped = lock(&ctx.shared).input.back_hold.as_deref() == Some(key);
    if back_tapped {
        // Up before the hold ran out: a tap, and it goes back one level.
        cancel_back_hold(ctx);
        crate::router::handle_action(ctx, app, actions::CANCEL);
    }
    let stopped = lock(&ctx.shared).input.release(key);
    if stopped {
        // Hold::release already cleared the hold. Stopping it again would
        // report false and skip the final selection's synchronous flush.
        crate::games::flush_persist(ctx);
        crate::music::flush_selection(ctx);
    }
}

/// Record the held key and start the initial-delay timer. No-op for
/// actions that do not repeat.
fn arm_repeat(ctx: &Ctx, app: &App, action: &str, key: &str) {
    let armed = {
        let mut shared = lock(&ctx.shared);
        let now = shared.input.now_ms();
        // Invalidate a timer still pending for the previous hold.
        shared.input.repeat_seq += 1;
        shared.input.hold.arm(action, key, now)
    };
    if armed {
        schedule_repeat(ctx, app, rules::REPEAT_INITIAL_MS);
    }
}

/// Stop the repeat and commit whatever cell the hold landed on. The
/// media list debounces its selection writes (one atomic disk write per
/// move would batter `MiSTer`'s SD card on a Down-hold through 20+
/// pages); the flush here lands the final selection so a kill during a
/// launch resumes on the right entry.
pub fn stop_repeat(ctx: &Ctx) {
    let held = {
        let mut shared = lock(&ctx.shared);
        shared.input.repeat_seq += 1;
        shared.input.pressed_keys.clear();
        // A chord half or a Back hold dies with the input it came from.
        shared.input.chord.take();
        shared.input.chord_seq += 1;
        shared.input.shoulders = [None, None];
        shared.input.shoulders_seq += 1;
        shared.input.back_hold = None;
        shared.input.back_hold_seq += 1;
        shared.input.hold.stop()
    };
    if held {
        crate::games::flush_persist(ctx);
        crate::music::flush_selection(ctx);
    }
}

/// The L1+R1 chord means Go to only on a ready browse list with nothing
/// over it; everywhere else a shoulder press pages at once.
fn chord_applies(ctx: &Ctx, app: &App) -> bool {
    let shell = app.global::<crate::Shell>();
    shell.get_active_screen() == crate::Screen::Games
        && !shell.get_transitioning()
        && !modal_open(app)
        && !crate::page_bar::focused(app)
        && crate::games::go_to_available(&lock(&ctx.shared))
}

/// Close the chord window after `CHORD_WINDOW_MS`: a shoulder press still
/// waiting by then was a tap, and pages.
fn schedule_chord(ctx: &Ctx, app: &App) {
    let seq = {
        let mut shared = lock(&ctx.shared);
        shared.input.chord_seq += 1;
        shared.input.chord_seq
    };
    let ctx = ctx.clone();
    let weak = app.as_weak();
    slint::Timer::single_shot(Duration::from_millis(rules::CHORD_WINDOW_MS), move || {
        let Some(app) = weak.upgrade() else {
            return;
        };
        if lock(&ctx.shared).input.chord_seq != seq {
            return;
        }
        flush_chord(&ctx, &app);
    });
}

/// Route the shoulder press the chord window was holding, if there is one.
fn flush_chord(ctx: &Ctx, app: &App) {
    let pending = {
        let mut shared = lock(&ctx.shared);
        let pending = shared.input.chord.take();
        if pending.is_some() {
            shared.input.chord_seq += 1;
        }
        pending
    };
    if let Some((action, key)) = pending {
        dispatch_press(ctx, app, &action, &key);
    }
}

/// A Back press a screen would take: wait to see whether it is a tap or
/// a hold. Held for `BACK_HOLD_TO_HUB_MS`, it goes straight to the Hub.
fn hold_back(ctx: &Ctx, app: &App, key: &str) {
    let seq = {
        let mut shared = lock(&ctx.shared);
        shared.input.back_hold = Some(key.to_string());
        shared.input.back_hold_seq += 1;
        shared.input.back_hold_seq
    };
    crate::router::reset_idle(ctx, app);
    let ctx = ctx.clone();
    let weak = app.as_weak();
    slint::Timer::single_shot(
        Duration::from_millis(rules::BACK_HOLD_TO_HUB_MS),
        move || {
            let Some(app) = weak.upgrade() else {
                return;
            };
            let live = {
                let mut shared = lock(&ctx.shared);
                let live = shared.input.back_hold_seq == seq && shared.input.back_hold.is_some();
                if live {
                    shared.input.back_hold = None;
                }
                live
            };
            if !live {
                return;
            }
            let shell = app.global::<crate::Shell>();
            if shell.get_dormant() || shell.get_saver_armed() {
                return;
            }
            // Something opened over the screen while Back was down: it
            // takes the Back, as it would have from a tap.
            if back_owned(&app) {
                crate::router::handle_action(&ctx, &app, actions::CANCEL);
                return;
            }
            crate::sounds::during(&ctx, &app, Some(zaparoo_app::sounds::Press::Back), || {
                crate::router::go_home(&ctx, &app);
            });
        },
    );
}

/// The input went away with Back down: it was neither a tap nor a hold.
fn cancel_back_hold(ctx: &Ctx) {
    let mut shared = lock(&ctx.shared);
    shared.input.back_hold = None;
    shared.input.back_hold_seq += 1;
}

fn schedule_repeat(ctx: &Ctx, app: &App, delay_ms: u64) {
    let seq = lock(&ctx.shared).input.repeat_seq;
    let ctx = ctx.clone();
    let weak = app.as_weak();
    slint::Timer::single_shot(Duration::from_millis(delay_ms), move || {
        let Some(app) = weak.upgrade() else {
            return;
        };
        if lock(&ctx.shared).input.repeat_seq != seq {
            return;
        }
        repeat_fire(&ctx, &app);
    });
}

/// One repeat: dispatch the held action, then decide whether this hold
/// has run long enough to replace the live grid with rapid navigation.
/// Both go through `handle_action`, so the transition gate, modal
/// routing and screen dispatch all apply exactly as for a fresh press.
fn repeat_fire(ctx: &Ctx, app: &App) {
    let fired = {
        let shared = lock(&ctx.shared);
        let now = shared.input.now_ms();
        shared
            .input
            .hold
            .tick(now)
            .map(|(action, tier)| (action.to_string(), tier))
    };
    let Some((action, tier)) = fired else {
        return;
    };
    // Modals take one row per repeat, never a page or letter. Their timer
    // must use that same tier rather than slowing down a one-row move as
    // the background browse hold crosses its acceleration thresholds.
    let modal = modal_open(app);
    let showcase = (!modal)
        .then(|| crate::games::showcase_step(app, &action))
        .flatten();
    let (tier, pace) = match showcase {
        // A row of covers keeps one steady step for the whole hold, slow
        // enough to follow, and then goes by letter.
        Some(along) if tier != rules::HoldTier::Letter => (
            rules::HoldTier::Row,
            if along {
                zaparoo_app::showcase::HOLD_STEP_MS
            } else {
                zaparoo_app::showcase::HOLD_PAGE_MS
            },
        ),
        Some(_) => (tier, tier.repeat_ms()),
        None if modal => (rules::HoldTier::Row, rules::HoldTier::Row.repeat_ms()),
        None => {
            let tier = rules::repeat_tier(&action, tier);
            (tier, tier.repeat_ms())
        }
    };
    dispatch_repeat(ctx, app, &action, tier);
    schedule_repeat(ctx, app, pace);
}

pub(crate) fn rapid_page(ctx: &Ctx) -> bool {
    lock(&ctx.shared).input.dispatch_tier.is_rapid()
}

/// The dispatch in flight is a held repeat, including one from before the
/// hold turned into a fast scroll.
pub(crate) fn dispatching_repeat(ctx: &Ctx) -> bool {
    lock(&ctx.shared).input.dispatching_repeat
}

/// How long the hold behind the repeat in flight has lasted; 0 for a
/// fresh press.
pub(crate) fn repeat_held_ms(ctx: &Ctx) -> u64 {
    let shared = lock(&ctx.shared);
    if shared.input.dispatching_repeat {
        shared.input.hold.held_ms(shared.input.now_ms())
    } else {
        0
    }
}

/// The same, over a menu too: `repeat_held_ms` leaves those out, since a
/// menu never scrolls fast.
pub(crate) fn any_repeat_held_ms(ctx: &Ctx) -> u64 {
    let shared = lock(&ctx.shared);
    if shared.input.dispatching_repeat || shared.input.dispatching_modal_repeat {
        shared.input.hold.held_ms(shared.input.now_ms())
    } else {
        0
    }
}

/// The dispatch in flight is a long hold's letter step.
pub(crate) fn letter_step(ctx: &Ctx) -> bool {
    lock(&ctx.shared).input.dispatch_tier == rules::HoldTier::Letter
}

/// Async page fills use the input state, never its mirrored render flag.
pub(crate) fn rapid_navigation(ctx: &Ctx) -> bool {
    lock(&ctx.shared).input.rapid.active()
}

/// Keep repeat identity through screen dispatch; rapid rendering state is
/// not suitable because ordinary actions reset it before navigating.
pub(crate) fn dispatch_repeat(ctx: &Ctx, app: &App, action: &str, tier: rules::HoldTier) {
    // Read before dispatch: a modal that owns input keeps this repeat
    // off the rapid flag even though the action still routes to it.
    let owns_input = !modal_open(app);
    // Every direction can run by letter there.
    let showcase = owns_input && crate::games::showcase_step(app, action).is_some();
    {
        let mut shared = lock(&ctx.shared);
        shared.input.dispatch_tier =
            if owns_input && (showcase || rules::is_rapid_navigation_action(action)) {
                tier
            } else {
                rules::HoldTier::Row
            };
        shared.input.dispatching_repeat = owns_input;
        shared.input.dispatching_modal_repeat = !owns_input;
    }
    crate::router::handle_action(ctx, app, action);
    {
        let mut shared = lock(&ctx.shared);
        shared.input.dispatch_tier = rules::HoldTier::Row;
        shared.input.dispatching_repeat = false;
        shared.input.dispatching_modal_repeat = false;
    }
    if owns_input {
        // Publish the held state after dispatch. Qualified repeats preserve
        // the previous rapid state; early repeats still behave like taps.
        let action = if showcase { "down" } else { action };
        note_rapid(ctx, app, action, tier.is_rapid());
    }
}

/// A navigation action was dispatched to a screen (`handle_action`'s
/// own call passes `held_long_enough: false`, so a fresh tap always
/// restores the live grid).
pub fn note_rapid(ctx: &Ctx, app: &App, action: &str, held_long_enough: bool) {
    let (applied, active) = {
        let mut shared = lock(&ctx.shared);
        let applied = shared.input.rapid.note(action, held_long_enough);
        if applied {
            shared.input.quiet_seq += 1;
        }
        (applied, shared.input.rapid.active())
    };
    if !applied {
        return;
    }
    push_rapid(ctx, app, active);
    // The tail only has work to do while the flag is up; a fresh tap
    // has already cleared it (and invalidated the armed timer) by
    // bumping the ticket above.
    if active {
        schedule_quiet(ctx, app);
    }
}

/// Rapid navigation ends a beat after the last navigation action.
fn schedule_quiet(ctx: &Ctx, app: &App) {
    let seq = lock(&ctx.shared).input.quiet_seq;
    let ctx = ctx.clone();
    let weak = app.as_weak();
    slint::Timer::single_shot(Duration::from_millis(rules::RAPID_QUIET_MS), move || {
        let Some(app) = weak.upgrade() else {
            return;
        };
        {
            let mut shared = lock(&ctx.shared);
            if shared.input.quiet_seq != seq {
                return;
            }
            shared.input.rapid.reset();
        }
        push_rapid(&ctx, &app, false);
    });
}

/// The flag only means anything on the media-list screens, so it is
/// gated on the active screen.
fn push_rapid(ctx: &Ctx, app: &App, active: bool) {
    let on_list = matches!(
        app.global::<crate::Shell>().get_active_screen(),
        crate::Screen::Games
            | crate::Screen::Favorites
            | crate::Screen::Recents
            | crate::Screen::SearchResults
            | crate::Screen::Deck
            | crate::Screen::Decks
            | crate::Screen::TopPlayed
            | crate::Screen::Recommended
            | crate::Screen::ListGroups
            | crate::Screen::TopPlayedGroups
    );
    crate::games::set_rapid(ctx, app, active && on_list);
    let on_browser = app.global::<crate::Shell>().get_active_screen() == crate::Screen::FileBrowser;
    crate::file_browser::set_rapid(ctx, app, active && on_browser);
    let on_music = app.global::<crate::Shell>().get_active_screen() == crate::Screen::Music;
    crate::music::set_rapid(ctx, app, active && on_music);
}

/// Key events -> normalized actions -> router, honoring the merged
/// `[input.keyboard]` bindings from frontend.toml.
pub fn bind(ctx: &Arc<Ctx>, app: &App, bindings: std::collections::HashMap<i32, String>) {
    let touch_ctx = ctx.clone();
    let weak = app.as_weak();
    app.global::<crate::TouchInput>().on_used(move || {
        if let Some(app) = weak.upgrade() {
            crate::router::reset_idle(&touch_ctx, &app);
        }
    });
    let pressed_ctx = ctx.clone();
    let weak = app.as_weak();
    app.on_key_pressed(move |text| {
        // The only real-keyboard entry point in the process, so it is
        // also where the help bar learns to go back to keycaps.
        crate::gamepad::note_keyboard_input();
        if let Some(app) = weak.upgrade() {
            key_pressed(&pressed_ctx, &app, &bindings, &text);
        }
    });
    let released_ctx = ctx.clone();
    let weak = app.as_weak();
    app.on_key_released(move |text| {
        if let Some(app) = weak.upgrade() {
            key_released(&released_ctx, &app, &text);
        }
    });
    let lost_ctx = ctx.clone();
    let weak = app.as_weak();
    app.on_input_lost(move || {
        stop_repeat(&lost_ctx);
        cancel_back_hold(&lost_ctx);
        if let Some(app) = weak.upgrade() {
            crate::press_feedback::cancel(&app);
        }
    });
}

/// Hold the focused key down for the press cue, then lift it. `cue` finds
/// the screen's `Flash` and `paint` clears the view's pressed key.
pub(crate) fn flash_key(
    ctx: &Ctx,
    app: &App,
    index: usize,
    cue: fn(&mut crate::router::Shared) -> &mut crate::keyboard::Flash,
    paint: fn(&App),
) {
    let seq = cue(&mut lock(&ctx.shared)).start(index);
    let ctx = ctx.clone();
    let weak = app.as_weak();
    slint::Timer::single_shot(
        Duration::from_millis(zaparoo_app::input::PRESS_FEEDBACK_MS),
        move || {
            let Some(app) = weak.upgrade() else {
                return;
            };
            if cue(&mut lock(&ctx.shared)).lift(seq) {
                paint(&app);
            }
        },
    );
}

#[cfg(test)]
mod tests {
    use super::{keyboard_active_for_layout, InputModel, Rejected};

    #[test]
    fn presses_are_timed_from_the_event_not_from_handling() {
        // Three taps handled in the same instant, as one slow frame hands
        // them over. Only their own times decide which is a bounce.
        let mut model = InputModel::new();
        assert_eq!(model.accept("down", Some(1_000)), Ok(()));
        model.release("down");
        assert_eq!(model.accept("down", Some(1_120)), Ok(()));
        model.release("down");
        assert_eq!(model.accept("down", Some(1_130)), Err(Rejected::Duplicate));
    }

    #[test]
    fn a_press_without_a_release_is_rejected() {
        let mut model = InputModel::new();
        assert_eq!(model.accept("down", Some(1_000)), Ok(()));
        assert_eq!(
            model.accept("down", Some(2_000)),
            Err(Rejected::AlreadyPressed)
        );
    }

    #[test]
    fn missing_controller_report_means_keyboard_input() {
        assert!(keyboard_active_for_layout(None));
        assert!(keyboard_active_for_layout(Some(
            zaparoo_app::buttons::KEYBOARD_STYLE
        )));
        assert!(!keyboard_active_for_layout(Some("style_b")));
    }

    #[test]
    fn held_key_release_retires_timer_and_requests_exactly_one_flush() {
        let mut model = InputModel::new();
        model.hold.arm("down", "ArrowDown", 0);
        let ticket = model.repeat_seq;
        assert!(!model.release("ArrowUp"));
        assert_eq!(model.repeat_seq, ticket);
        assert!(model.release("ArrowDown"));
        assert!(model.repeat_seq > ticket);
        assert!(model.hold.tick(1000).is_none());
        assert!(!model.release("ArrowDown"));
    }
}
