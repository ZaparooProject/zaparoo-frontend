// Zaparoo Frontend
// Copyright (c) 2026 Wizzo Pty Ltd and the Zaparoo Project contributors.
// SPDX-License-Identifier: LicenseRef-PolyForm-Noncommercial-1.0.0
//
// Core's kiosk lock, followed (`zaparoo_app::kiosk` holds the rules).
// Core sends `kiosk.state` on every change and the frontend asks again
// on every connect. A change republishes what the lock decides: the
// Hub, the chips, the header padlock and its countdown. Locking also
// closes what was open over the screen and leaves a screen the lock
// closes for the Hub. Core refuses a launch the lock does not allow
// with `kiosk.launch.refused`, which opens one alert.

use std::cell::RefCell;
use std::time::{Duration, Instant};

use slint::ComponentHandle;
use zaparoo_app::kiosk::{self as rules, Area, Kiosk, Lock, Refusal};
use zaparoo_core::client::ConnectionState;
use zaparoo_core::profile_types::{KioskLaunchRefused, KioskState};

use crate::router::{lock, Ctx, Shared};
use crate::{App, KioskLock, Screen};

/// How long after Core failed to report the lock, or never answered, to
/// ask again.
const SEED_RETRY: Duration = Duration::from_secs(3);

/// Whose word the lock is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Source {
    #[default]
    Core,
    /// What Main had saved, until Core first answers.
    #[cfg_attr(
        not(feature = "mister"),
        allow(dead_code, reason = "only a MiSTer start has Main's word")
    )]
    Main {
        /// The catalog is in, and the saved screen waits under the curtain
        /// for Core's word.
        restore_held: bool,
    },
}

#[derive(Default)]
struct Model {
    /// The unlock's time left as Core last gave it, and when.
    left: Option<(Duration, Instant)>,
    /// Bumped on every header publish, so only the newest tick runs.
    tick: u64,
    /// When the last refusal alert opened.
    refused_at: Option<Instant>,
    /// The name of the game a launch from this frontend is waiting on.
    launching: Option<String>,
    /// Core refused the launch this frontend is waiting on: its failed
    /// `run` is that refusal, however long it takes to answer.
    launch_refused: bool,
    /// When an earlier run last saved where the user was (Unix seconds),
    /// until Core's first answer is compared with it.
    away_since: Option<i64>,
    /// Core's idle reset stopped a game while this frontend was not
    /// running, or while its start was still under the curtain: the
    /// start goes to the Hub.
    idle_owed: bool,
    /// Whose word the lock is.
    source: Source,
    /// Core's own question covered the screen when the device locked:
    /// what it covered closes once Core lets go of the screen.
    enforce_owed: bool,
}

thread_local! {
    /// Core has said whether the device is locked, or that it has no lock.
    static KNOWN: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static MODEL: RefCell<Model> = RefCell::new(Model::default());
}

fn with<T>(f: impl FnOnce(&mut Model) -> T) -> T {
    MODEL.with(|m| f(&mut m.borrow_mut()))
}

/// Keep when an earlier run last saved where the user was, so Core's
/// first answer can tell whether its idle reset stopped a game since. On
/// `MiSTer` a running core replaces the frontend, so it never sees that
/// stop happen.
pub(crate) fn arm_away_check(saved_at: Option<std::time::SystemTime>) {
    let saved_at = saved_at
        .and_then(|at| at.duration_since(std::time::UNIX_EPOCH).ok())
        .and_then(|since| i64::try_from(since.as_secs()).ok());
    with(|m| m.away_since = saved_at);
}

/// Whether Core's idle reset stopped a game since this frontend last saved
/// where the user was. Asked once, on Core's first answer.
fn missed_idle_reset(state: &KioskState) -> bool {
    let Some(saved_at) = with(|m| m.away_since.take()) else {
        return false;
    };
    let reset = state.last_idle_reset.as_deref().and_then(|at| {
        time::OffsetDateTime::parse(at, &time::format_description::well_known::Rfc3339).ok()
    });
    rules::reset_while_away(
        reset.map(time::OffsetDateTime::unix_timestamp),
        Some(saved_at),
    )
}

/// The lock as the rules read it.
pub(crate) fn of(state: &KioskState) -> Kiosk {
    Kiosk {
        lock: Lock::from_token(&state.state),
        device_unlock: state.settings.as_ref().is_some_and(|s| s.device_unlock),
        profile_switching: state.profile_switching(),
    }
}

/// The lock now.
pub(crate) fn now(shared: &Shared) -> Kiosk {
    of(&shared.kiosk)
}

/// Whether Core has answered for the lock since this frontend started.
pub(crate) fn is_known() -> bool {
    KNOWN.get()
}

/// Core answered another reader of the lock, or has none to report.
pub(crate) fn mark_known() {
    KNOWN.set(true);
}

/// Whether the lock leaves `area` open.
pub(crate) fn allows(ctx: &Ctx, area: Area) -> bool {
    rules::allows(now(&lock(&ctx.shared)), area)
}

/// Drop the menu rows the lock hides.
pub(crate) fn retain(kiosk: Kiosk, entries: &mut Vec<crate::MenuEntry>) {
    entries.retain(|entry| rules::allows_row(kiosk, entry.id.as_str()));
}

/// The area a screen belongs to, where the lock can close it.
fn screen_area(screen: Screen) -> Option<Area> {
    Some(match screen {
        Screen::Settings | Screen::FirstStart => Area::Settings,
        Screen::About => Area::About,
        Screen::Credits => Area::Credits,
        Screen::HubItems => Area::HubItems,
        Screen::Rename => Area::Rename,
        Screen::FileBrowser => Area::FileBrowser,
        Screen::Update => Area::Update,
        Screen::RaLogin => Area::RaLogin,
        Screen::GamePicker => Area::GamePicker,
        _ => return None,
    })
}

/// Whether the lock keeps `screen` closed.
pub(crate) fn closes_screen(kiosk: Kiosk, screen: Screen) -> bool {
    screen_area(screen).is_some_and(|area| !rules::allows(kiosk, area))
}

/// Whether the saved screen `token` stays closed: the lock closes it, and
/// the saved state keeps it for a start after the device is unlocked, or
/// Core's idle reset stopped a game while the frontend was away. A restore
/// of it lands on the Hub instead.
pub(crate) fn closes_restore(ctx: &Ctx, token: &str) -> bool {
    with(|m| m.idle_owed)
        || Screen::try_from(token)
            .is_ok_and(|screen| closes_screen(now(&lock(&ctx.shared)), screen))
}

/// Hold the restore of the saved screen `token` until Core's first answer,
/// if only Main's saved lock closes it. Returns whether it is held; the
/// curtain stays up meanwhile, bounded by the caller.
pub(crate) fn hold_restore(ctx: &Ctx, token: &str) -> bool {
    if !seeded() || !closes_restore(ctx, token) {
        return false;
    }
    with(|m| m.source = Source::Main { restore_held: true });
    true
}

/// The saved screen waits for Core's word on the lock.
pub(crate) fn holds_restore() -> bool {
    with(|m| m.source) == Source::Main { restore_held: true }
}

/// Whether Main had its menu locked when it started this frontend.
#[cfg(feature = "mister")]
pub(crate) fn saved_by_main() -> bool {
    std::fs::read("/media/fat/config/zaparoo_settings.bin")
        .is_ok_and(|settings| rules::main_locked(&settings))
}

/// Start locked until Core answers: it was when Main last saved, and Core
/// can take seconds to come up after a power-on. No settings are known, so
/// nothing offers an unlock yet.
#[cfg(feature = "mister")]
pub(crate) fn seed_locked(ctx: &Ctx, app: &App) {
    lock(&ctx.shared).kiosk = KioskState {
        state: "locked".into(),
        ..KioskState::default()
    };
    with(|m| {
        m.source = Source::Main {
            restore_held: false,
        };
    });
    publish_header(ctx, app);
}

/// The lock is still Main's word.
pub(crate) fn seeded() -> bool {
    matches!(with(|m| m.source), Source::Main { .. })
}

/// Ask Core for the lock (on every connect). A `kiosk.state` that
/// arrives first is newer, and the reply is dropped; a failed read keeps
/// what the frontend had. A Core without kiosk mode has no lock.
pub(crate) fn refresh(ctx: &Ctx, app: &App) {
    let seq = lock(&ctx.shared).kiosk_seq;
    let client = ctx.store.client();
    let ctx2 = ctx.clone();
    let weak = app.as_weak();
    ctx.handle.spawn(async move {
        let result = client.kiosk().await;
        let _ = weak.upgrade_in_event_loop(move |app| match result {
            Ok(state) if lock(&ctx2.shared).kiosk_seq == seq => store(&ctx2, &app, state),
            Err(error) if error.is_method_not_found() && lock(&ctx2.shared).kiosk_seq == seq => {
                store(&ctx2, &app, KioskState::default());
            }
            Ok(_) => {}
            Err(error) => {
                tracing::debug!("kiosk state failed: {}", error.message);
                // Main's saved lock must not stand in for Core's for long: a
                // lost link asks again when it is back, the rest here. A
                // request Core never answered leaves the link up.
                let connected = matches!(
                    *ctx2.store.client().connection.borrow(),
                    ConnectionState::Connected
                );
                if connected && seeded() {
                    let weak = app.as_weak();
                    slint::Timer::single_shot(SEED_RETRY, move || {
                        if let Some(app) = weak.upgrade() {
                            if seeded() {
                                refresh(&ctx2, &app);
                            }
                        }
                    });
                }
            }
        });
    });
}

/// Keep Core's lock and show what it decides.
pub(crate) fn store(ctx: &Ctx, app: &App, state: KioskState) {
    KNOWN.set(true);
    let left = state.unlock_until.as_deref().map(|until| {
        Duration::from_secs(u64::try_from(crate::online::seconds_until(until)).unwrap_or(0))
    });
    let missed = missed_idle_reset(&state);
    let source = with(|m| std::mem::take(&mut m.source));
    let before = {
        let mut shared = lock(&ctx.shared);
        let before = now(&shared);
        shared.kiosk = state;
        shared.kiosk_seq = shared.kiosk_seq.wrapping_add(1);
        before
    };
    with(|m| {
        m.left = left.map(|left| (left, Instant::now()));
        m.idle_owed |= missed;
    });
    if let Source::Main { restore_held } = source {
        confirmed(ctx, app, restore_held);
    } else {
        changed(ctx, app, before);
    }
    if missed {
        // Paid here once the start is shown; under the curtain the
        // restore lands on the Hub, and `enforce` pays it after.
        if !app.global::<crate::Shell>().get_boot_curtain() {
            enforce(ctx, app);
        }
    }
}

/// Core's first answer to a start seeded from Main's saved lock. Core
/// answered every list under its own state, so nothing is fetched again,
/// and the focus goes back to the saved tile, which the seeded lock may
/// have hidden.
fn confirmed(ctx: &Ctx, app: &App, restore_held: bool) {
    publish_header(ctx, app);
    crate::profile_picker::kiosk_changed(ctx, app);
    crate::hub::rebuild(ctx, app);
    crate::hub::restore(ctx, app);
    crate::page_bar::republish(ctx, app);
    if !now(&lock(&ctx.shared)).locked() {
        // The first run the seeded lock held back.
        crate::router::maybe_open_startup_notices(ctx, app);
    }
    crate::device_setup::ask_if_owed(ctx, app);
    // The catalog came first: the saved screen can come back now, unless
    // the wait ran out and the Hub is up.
    if restore_held && crate::router::restoring(app) {
        crate::restore_screens(ctx, app);
    }
}

/// The lock changed from `before`: republish what it decides.
fn changed(ctx: &Ctx, app: &App, before: Kiosk) {
    publish_header(ctx, app);
    let kiosk = now(&lock(&ctx.shared));
    if kiosk == before {
        return;
    }
    if kiosk.locked() != before.locked() {
        // While locked, Core answers the systems, lists and searches for
        // what the active profile may play: what was fetched under the
        // other state is no longer what Core would answer.
        ctx.store.invalidate(&zaparoo_core::store::Tag::MEDIA_DB);
        // An open list asks Core again; a hidden one when it next shows.
        crate::games::refresh_visibility(ctx, app);
    }
    crate::profile_picker::kiosk_changed(ctx, app);
    crate::hub::rebuild_keeping_focus(ctx, app);
    crate::page_bar::republish(ctx, app);
    if kiosk.locked() && !before.locked() {
        enforce(ctx, app);
    }
    // A folder changed while locked still has its games to look for, and
    // their covers.
    crate::device_setup::ask_if_owed(ctx, app);
}

/// The device is locked: close what was open over the screen, and leave
/// a screen the lock closes for the Hub, or any screen for the start
/// screen where one is set. A start still under its curtain is held until
/// the curtain lifts, when this runs again.
pub(crate) fn enforce(ctx: &Ctx, app: &App) {
    let kiosk = now(&lock(&ctx.shared));
    let shell = app.global::<crate::Shell>();
    if shell.get_boot_curtain() {
        return;
    }
    if with(|m| std::mem::take(&mut m.idle_owed)) {
        idle_reset(ctx, app);
    }
    if !kiosk.locked() {
        return;
    }
    crate::pin::cancel_pending();
    crate::router::retire_first_run(ctx, app);
    // Core's question keeps the screen until it is answered; what it
    // covers closes after.
    if crate::core_ui::owns_input(app) || crate::core_ui::asking(app) {
        with(|m| m.enforce_owed = true);
    } else {
        crate::router::dismiss_overlays(ctx, app);
    }
    let screen = shell.get_active_screen();
    if shell.get_transitioning()
        || closes_screen(kiosk, screen)
        || crate::start_screen::closes(ctx, screen)
    {
        crate::start_screen::go_start(ctx, app);
    }
}

/// Core let go of the screen: close what its question covered when the
/// device locked, if it is still locked.
pub(crate) fn core_released(ctx: &Ctx, app: &App) {
    if with(|m| std::mem::take(&mut m.enforce_owed)) {
        enforce(ctx, app);
    }
}

/// Core's idle reset stopped what was running: go back to the Hub, or the
/// start screen where one is set, and make it the screen a relaunch
/// restores. A cold start still under its curtain restores it once the
/// curtain lifts.
pub(crate) fn idle_reset(ctx: &Ctx, app: &App) {
    let shell = app.global::<crate::Shell>();
    if shell.get_boot_curtain() {
        with(|m| m.idle_owed = true);
        return;
    }
    crate::router::dismiss_overlays(ctx, app);
    let start = if crate::start_screen::replaces_hub(ctx) {
        Screen::Start
    } else {
        Screen::Hub
    };
    if shell.get_transitioning() || shell.get_active_screen() != start {
        crate::start_screen::go_start(ctx, app);
    } else {
        lock(&ctx.shared).persist.active_screen = start.token().to_string();
        crate::router::save_persist(&ctx.shared);
    }
}

/// The header's padlock, and while an unlock lasts, its minutes left,
/// counted down once a minute.
pub(crate) fn publish_header(ctx: &Ctx, app: &App) {
    let dormant = *ctx.dormant.borrow();
    let (kiosk, cap) = {
        let shared = lock(&ctx.shared);
        let cap = shared
            .kiosk
            .settings
            .as_ref()
            .and_then(|s| s.unlock_duration)
            .map(Duration::from_secs);
        (now(&shared), cap)
    };
    let (left, tick) = with(|m| {
        m.tick = m.tick.wrapping_add(1);
        let left = m
            .left
            .filter(|_| kiosk.unlocked())
            .map(|(left, at)| rules::unlock_left(left, at.elapsed(), cap));
        (left, m.tick)
    });
    let shell = app.global::<crate::Shell>();
    shell.set_kiosk_lock(match kiosk.lock {
        Lock::Off => KioskLock::Off,
        Lock::Locked => KioskLock::Locked,
        Lock::Unlocked => KioskLock::Unlocked,
    });
    let (hours, minutes) = left.map_or((0, -1), |left| {
        let (hours, minutes) = zaparoo_app::playtime::reading(left).parts();
        (
            i32::try_from(hours).unwrap_or(i32::MAX),
            i32::try_from(minutes).unwrap_or(0),
        )
    });
    shell.set_kiosk_hours(hours);
    shell.set_kiosk_minutes(minutes);
    let Some(next) = left
        .filter(|_| !dormant)
        .and_then(zaparoo_app::playtime::next_tick)
    else {
        return;
    };
    let ctx2 = ctx.clone();
    let weak = app.as_weak();
    ctx.handle.spawn(async move {
        tokio::time::sleep(next).await;
        let _ = weak.upgrade_in_event_loop(move |app| {
            if with(|m| m.tick) == tick {
                publish_header(&ctx2, &app);
            }
        });
    });
}

/// Lock now, ending an unlock before it runs out. A `kiosk.state` that
/// arrives before the reply is newer, and the reply is dropped.
pub(crate) fn lock_now(ctx: &Ctx, app: &App) {
    let seq = lock(&ctx.shared).kiosk_seq;
    let client = ctx.store.client();
    let ctx2 = ctx.clone();
    let weak = app.as_weak();
    ctx.handle.spawn(async move {
        let result = client.kiosk_lock().await;
        let _ = weak.upgrade_in_event_loop(move |app| match result {
            Ok(state) if lock(&ctx2.shared).kiosk_seq == seq => store(&ctx2, &app, state),
            Ok(_) => {}
            Err(error) => {
                tracing::warn!("kiosk lock failed: {}", error.message);
                crate::router::report_action_error(&ctx2, &app, "setting", "");
            }
        });
    });
}

/// A launch from this frontend started (`launch_first`): a refusal that
/// arrives while it waits names the game as the tile does.
pub(crate) fn launch_started(name: &str) {
    with(|m| {
        m.launching = Some(name.to_string());
        m.launch_refused = false;
    });
}

/// The launch Core answered.
pub(crate) fn launch_ended() {
    with(|m| m.launching = None);
}

/// Core refused a launch the lock does not allow. Nothing shows while a
/// game is running: the refusal came from a card, and the alert would
/// wait unseen behind the game.
pub(crate) fn refused(ctx: &Ctx, app: &App, refused: &KioskLaunchRefused) {
    if *ctx.dormant.borrow() {
        return;
    }
    let profile = {
        let shared = lock(&ctx.shared);
        shared
            .active_profile
            .as_ref()
            .filter(|p| !refused.profile_id.is_empty() && p.profile_id == refused.profile_id)
            .map(|p| p.name.clone())
            .unwrap_or_default()
    };
    let game = with(|m| {
        m.refused_at = Some(Instant::now());
        m.launch_refused = m.launching.is_some();
        m.launching.clone()
    })
    .filter(|name| !name.is_empty())
    .unwrap_or_else(|| game_name(&refused.path));
    let reason = match Refusal::from_reason(&refused.reason) {
        Refusal::Download => "download",
        Refusal::Content => "content",
    };
    // The refusal answers a card held to the reader: it wakes a
    // screensaver like a press, or the alert would wait unseen behind it.
    crate::screensaver::disarm(app);
    crate::router::reset_idle(ctx, app);
    let context = crate::router::RepairContext::refusal(reason, &profile, &game);
    crate::router::report_action_error(ctx, app, "kiosk_refused", &context.encode());
}

/// A game's name from its path: the file's name without its extension.
fn game_name(path: &str) -> String {
    let trimmed = path.trim_end_matches(['/', '\\']);
    let file = trimmed.rsplit(['/', '\\']).next().unwrap_or(trimmed);
    match file.rsplit_once('.') {
        Some((stem, _)) if !stem.is_empty() => stem.to_string(),
        _ => file.to_string(),
    }
}

/// A launch from this frontend ended. Answers whether its failure is
/// the refusal Core words in `kiosk.launch.refused` (one alert has
/// opened for it, or may still open), rather than a failure to report.
pub(crate) fn launch_blocked(ctx: &Ctx, app: &App, category: Option<&str>, name: &str) -> bool {
    if !rules::holds_launch_error(now(&lock(&ctx.shared)), category) {
        return false;
    }
    if with(|m| std::mem::take(&mut m.launch_refused)) || refused_lately() {
        return true;
    }
    // The refusal may still be on its way: give it a moment, then report
    // the failure only if it never came.
    let ctx2 = ctx.clone();
    let weak = app.as_weak();
    let name = name.to_string();
    slint::Timer::single_shot(rules::REFUSAL_WAIT, move || {
        let Some(app) = weak.upgrade() else { return };
        // A game started meanwhile: the alert would wait unseen behind it.
        if !*ctx2.dormant.borrow() && !refused_lately() {
            crate::router::report_action_error(&ctx2, &app, "launch", &name);
        }
    });
    true
}

fn refused_lately() -> bool {
    with(|m| {
        m.refused_at
            .is_some_and(|at| at.elapsed() < rules::REFUSAL_DEDUPE)
    })
}

/// On `MiSTer`, tell Main this frontend hides what a locked device must
/// not offer, so Core can report the lock sealed. Main forgets it when
/// this process exits.
#[cfg(feature = "mister")]
pub(crate) fn announce_to_main(ctx: &Ctx) {
    ctx.handle.spawn_blocking(|| {
        use std::io::Write;
        use std::os::unix::fs::OpenOptionsExt;
        // Main reads the command FIFO; without it the open fails rather
        // than waiting for a reader.
        let result = std::fs::OpenOptions::new()
            .write(true)
            .custom_flags(libc::O_NONBLOCK)
            .open("/dev/MiSTer_cmd")
            .and_then(|mut cmd| cmd.write_all(b"zaparoo_frontend_kiosk on\n"));
        if let Err(error) = result {
            tracing::warn!("could not tell Main the frontend follows the kiosk lock: {error}");
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn game_names_come_from_the_file() {
        assert_eq!(game_name("/media/fat/games/Genesis/Sonic.md"), "Sonic");
        assert_eq!(game_name("Sonic 2 (USA).zip/Sonic 2.md"), "Sonic 2");
        assert_eq!(game_name("C:\\Games\\Doom.wad"), "Doom");
        assert_eq!(game_name("/games/Folder/"), "Folder");
        assert_eq!(game_name(".hidden"), ".hidden");
        assert_eq!(game_name(""), "");
    }

    #[test]
    fn the_lock_reads_core_state() {
        let state: KioskState = serde_json::from_value(serde_json::json!({
            "state": "locked",
            "settings": {"deviceUnlock": true, "profileSwitching": true}
        }))
        .unwrap_or_default();
        let kiosk = of(&state);
        assert!(kiosk.locked());
        assert!(kiosk.device_unlock);
        assert!(kiosk.profile_switching);
        assert_eq!(of(&KioskState::default()).lock, Lock::Off);
    }

    #[test]
    fn the_lock_closes_settings_screens_only_while_locked() {
        let locked = Kiosk {
            lock: Lock::Locked,
            ..Kiosk::default()
        };
        let unlocked = Kiosk {
            lock: Lock::Unlocked,
            ..Kiosk::default()
        };
        for screen in [
            Screen::Settings,
            Screen::About,
            Screen::Credits,
            Screen::HubItems,
            Screen::Rename,
            Screen::FileBrowser,
            Screen::Update,
            Screen::RaLogin,
            Screen::GamePicker,
        ] {
            assert!(closes_screen(locked, screen));
            assert!(!closes_screen(unlocked, screen));
        }
        assert!(!closes_screen(locked, Screen::Hub));
        assert!(!closes_screen(locked, Screen::Games));
        assert!(!closes_screen(locked, Screen::ProfilePicker));
    }
}
