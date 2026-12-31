// Zaparoo Frontend
// Copyright (c) 2026 Wizzo Pty Ltd and the Zaparoo Project contributors.
// SPDX-License-Identifier: LicenseRef-PolyForm-Noncommercial-1.0.0
//
// The start screen: the root screen that takes the Hub's place at startup
// and after a game when Settings > Appearance > Start screen asks for it.
// It is up from the first frame, with the Hub loading behind it, so
// nothing else ever shows before a card that is already on the reader
// launches. A press goes on to the Hub and Back on the Hub returns, unless
// Core's kiosk lock is on. Rules live in `zaparoo_app::start_screen`.

use std::cell::RefCell;
use std::path::PathBuf;
#[cfg(all(test, feature = "mister"))]
use std::time::Duration;
use std::time::Instant;

use slint::ComponentHandle;
use zaparoo_app::start_screen::{self as rules, Hold, Press, Readers};
use zaparoo_core::input_actions::actions;

use crate::router::{lock, Ctx, Shared};
use crate::{App, Screen, StartInput, StartScreenMode, StartView};

struct Model {
    /// When the frontend started: what the hold and the wait for the kiosk
    /// lock are measured from.
    started: Instant,
    /// The prompt is held back, until a reader is known to be empty.
    hold: Option<Hold>,
    /// The user's image, and the longest edge it was last prepared for.
    image: Option<PathBuf>,
    image_edge: u32,
    image_ticket: u64,
}

thread_local! {
    static MODEL: RefCell<Model> = RefCell::new(Model {
        started: Instant::now(),
        hold: None,
        image: None,
        image_edge: 0,
        image_ticket: 0,
    });
}

fn with<T>(f: impl FnOnce(&mut Model) -> T) -> T {
    MODEL.with(|m| f(&mut m.borrow_mut()))
}

/// The setting as saved.
fn setting(shared: &Shared) -> rules::StartScreen {
    rules::StartScreen::parse(&shared.persist.settings.start_screen)
}

/// A screen other than the Hub is set.
pub(crate) fn replaces_hub(ctx: &Ctx) -> bool {
    setting(&lock(&ctx.shared)).replaces_hub()
}

/// The start screen is the active screen.
pub(crate) fn is_active(app: &App) -> bool {
    app.global::<crate::Shell>().get_active_screen() == Screen::Start
}

/// Solid black is on show: it needs no screensaver.
pub(crate) fn is_blank(app: &App) -> bool {
    is_active(app) && app.global::<StartView>().get_mode() == StartScreenMode::Blank
}

/// The lock leaves nothing open but this screen.
pub(crate) fn locked_in(ctx: &Ctx) -> bool {
    let shared = lock(&ctx.shared);
    crate::kiosk::now(&shared).locked() && setting(&shared).replaces_hub()
}

/// Whether the lock closes `screen` for this one. The profile picker stays:
/// a start that asks who is playing asks before it shows this.
pub(crate) fn closes(ctx: &Ctx, screen: Screen) -> bool {
    !matches!(screen, Screen::Start | Screen::ProfilePicker) && locked_in(ctx)
}

fn publish_mode(app: &App, setting: rules::StartScreen) {
    app.global::<StartView>().set_mode(match setting {
        rules::StartScreen::Hub => StartScreenMode::Hub,
        rules::StartScreen::InsertCard => StartScreenMode::InsertCard,
        rules::StartScreen::Blank => StartScreenMode::Blank,
    });
}

/// The setting changed: what it decides on other screens follows.
pub(crate) fn changed(ctx: &Ctx, app: &App) {
    publish_mode(app, setting(&lock(&ctx.shared)));
}

/// Put the start screen up before the first frame. `hold` keeps its prompt
/// back until the readers have been heard from: a power-on, where a card
/// may already be waiting.
pub(crate) fn seed(app: &App, setting: rules::StartScreen, hold: bool) {
    let hold = hold && setting.replaces_hub();
    with(|m| {
        m.started = Instant::now();
        m.hold = hold.then(Hold::default);
        m.image_edge = 0;
    });
    publish_mode(app, setting);
    app.global::<StartView>().set_prompt_shown(!hold);
    if setting.replaces_hub() {
        app.global::<crate::Shell>()
            .set_active_screen(Screen::Start);
        crate::background::screen_changed(Screen::Start);
    }
}

/// Wire the screen up once the rest of the frontend exists, and start
/// watching the readers when its prompt is held back.
pub(crate) fn bind(ctx: &Ctx, app: &App, image: Option<&str>) {
    with(|m| m.image = image.map(PathBuf::from));
    let weak = app.as_weak();
    let c = ctx.clone();
    app.global::<StartInput>().on_pressed(move || {
        if let Some(app) = weak.upgrade() {
            crate::router::reset_idle(&c, &app);
            press(&c, &app, false);
        }
    });
    app.global::<StartView>().set_image_pending(image.is_some());
    prepare_image(ctx, app);
    if is_active(app) {
        // Saved now, not when it is left: on MiSTer the game that starts
        // from here replaces this process, and the start after it must not
        // be taken for a power-on.
        crate::router::save_persist(&ctx.shared);
    }
    watch(ctx, app);
}

/// While the prompt is held back, read the readers more often than the
/// status poll does.
fn watch(ctx: &Ctx, app: &App) {
    if with(|m| m.hold.is_none()) {
        return;
    }
    let weak = app.as_weak();
    let c = ctx.clone();
    slint::Timer::single_shot(rules::HOLD_POLL, move || {
        let Some(app) = weak.upgrade() else { return };
        step(&c, &app);
        if with(|m| m.hold.is_none()) {
            return;
        }
        if is_connected(&c) {
            crate::router::refresh_readers(&c, &app);
        }
        watch(&c, &app);
    });
}

fn is_connected(ctx: &Ctx) -> bool {
    let client = ctx.store.client();
    let state = client.connection.borrow();
    matches!(*state, zaparoo_core::client::ConnectionState::Connected)
}

/// Core listed its readers.
pub(crate) fn readers_changed(ctx: &Ctx, app: &App) {
    if with(|m| m.hold.is_some()) {
        step(ctx, app);
    }
}

/// Read the held prompt against what Core last said of its readers.
fn step(ctx: &Ctx, app: &App) {
    let readers = Readers::of(
        lock(&ctx.shared)
            .readers
            .iter()
            .filter(|reader| reader.connected)
            .map(|reader| (!reader.path.is_empty(), reader.token.is_some())),
    );
    let (shows, now) = with(|m| {
        let now = m.started.elapsed();
        let shows = m.hold.as_mut().is_some_and(|hold| hold.step(readers, now));
        (shows, now)
    });
    tracing::debug!(
        ?readers,
        ms = now.as_millis() as u64,
        shows,
        "start screen prompt held"
    );
    if shows {
        release(app);
    }
}

/// The prompt is held back no longer.
fn release(app: &App) {
    with(|m| m.hold = None);
    app.global::<StartView>().set_prompt_shown(true);
}

/// Show the start screen, and make it the screen a relaunch opens on.
pub(crate) fn enter(ctx: &Ctx, app: &App) {
    if app.global::<crate::Shell>().get_transitioning() {
        crate::navigation::cancel(ctx, app);
    }
    crate::games::flush_persist(ctx);
    changed(ctx, app);
    // A start that asked who is playing and had nobody to ask is still a
    // start: its prompt stays held back.
    if !is_active(app) {
        release(app);
    }
    // Blank has no screensaver, one already running included.
    if app.global::<StartView>().get_mode() == StartScreenMode::Blank {
        crate::screensaver::disarm(app);
    }
    remember(ctx);
    crate::router::transition_to_screen(app, Screen::Start, -1);
}

/// Make the start screen the one a relaunch opens on: a game is about to
/// take the place of whatever is on show.
pub(crate) fn remember(ctx: &Ctx) {
    lock(&ctx.shared).persist.active_screen = Screen::Start.token().to_string();
    crate::router::save_persist(&ctx.shared);
}

/// The frontend stood aside for a game. What was open is over: the start
/// screen is what shows when the game ends.
pub(crate) fn stood_aside(ctx: &Ctx) {
    if replaces_hub(ctx) {
        remember(ctx);
    }
}

/// The game ended and the frontend is back on screen.
pub(crate) fn came_back(ctx: &Ctx, app: &App) {
    if replaces_hub(ctx) {
        crate::router::dismiss_overlays(ctx, app);
        release(app);
        enter(ctx, app);
    }
}

/// Back to where a start would have opened: this screen, or the Hub.
pub(crate) fn go_start(ctx: &Ctx, app: &App) {
    if replaces_hub(ctx) {
        enter(ctx, app);
    } else {
        crate::router::go_home(ctx, app);
    }
}

pub(crate) fn handle_action(ctx: &Ctx, app: &App, action: &str) {
    press(ctx, app, action == actions::PAGE_MENU);
}

fn press(ctx: &Ctx, app: &App, menu: bool) {
    let known = crate::kiosk::is_known() || with(|m| m.started.elapsed()) >= rules::HOLD_LIMIT;
    let kiosk = crate::kiosk::now(&lock(&ctx.shared));
    match rules::press(kiosk, known, menu) {
        Press::Hub => leave(ctx, app),
        Press::Unlock => crate::pin::unlock_device(ctx, app),
        Press::Nothing => {}
    }
}

/// On to the Hub, with whatever a start had to say that waited for it.
fn leave(ctx: &Ctx, app: &App) {
    release(app);
    crate::router::go_home(ctx, app);
    crate::router::refresh_startup_notices(ctx, app);
}

/// An admin unlocked the device from here: they are on their way in.
pub(crate) fn unlocked(ctx: &Ctx, app: &App) {
    if is_active(app) && !crate::kiosk::now(&lock(&ctx.shared)).locked() {
        leave(ctx, app);
    }
}

/// Decode the user's image off the event loop, at the size it is drawn. A
/// file that cannot be shown leaves the icon and the text.
pub(crate) fn prepare_image(ctx: &Ctx, app: &App) {
    let size = app.window().size();
    let edge = match size.width.max(size.height) {
        // No window yet: the frame it will have.
        0 => ctx.framebuffer_size.0.max(ctx.framebuffer_size.1),
        edge => edge,
    };
    let Some((path, ticket)) = with(|m| {
        let path = m.image.clone()?;
        if m.image_edge >= edge {
            return None;
        }
        m.image_edge = edge;
        m.image_ticket = m.image_ticket.wrapping_add(1);
        Some((path, m.image_ticket))
    }) else {
        return;
    };
    let weak = app.as_weak();
    // A thread of its own: the priority it takes stays with the thread.
    let spawned = std::thread::Builder::new()
        .name("start-image".into())
        .spawn(move || {
            crate::background::lowest_priority();
            let pixels = crate::customization::screen_pixels(&path, edge);
            if pixels.is_none() {
                tracing::warn!("insert card image cannot be shown: {}", path.display());
            }
            let _ = weak.upgrade_in_event_loop(move |app| {
                if with(|m| m.image_ticket) != ticket {
                    return;
                }
                let view = app.global::<StartView>();
                view.set_has_image(pixels.is_some());
                if let Some(pixels) = pixels {
                    view.set_image(pixels.into_image());
                }
                view.set_image_pending(false);
            });
        });
    if let Err(error) = spawned {
        tracing::warn!(%error, "insert card image worker did not start");
        app.global::<StartView>().set_image_pending(false);
    }
}

/// Move the start further into the past, and read the held prompt again.
#[cfg(all(test, feature = "mister"))]
pub(crate) fn age_for_test(ctx: &Ctx, app: &App, by: Duration) {
    with(|m| {
        if let Some(earlier) = m.started.checked_sub(by) {
            m.started = earlier;
        }
    });
    if with(|m| m.hold.is_some()) {
        step(ctx, app);
    }
}
