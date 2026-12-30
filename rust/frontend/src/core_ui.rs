// Zaparoo Frontend
// Copyright (c) 2026 Wizzo Pty Ltd and the Zaparoo Project contributors.
// SPDX-License-Identifier: LicenseRef-PolyForm-Noncommercial-1.0.0

//! Core's UI events (`ui`, `ui.changed`, `ui.respond`): the pickers,
//! confirmations, loaders and notices Core asks every client to show. On
//! `MiSTer`, while Main reports this frontend active, Core shows none of
//! them itself, so this is the only place they appear.
//!
//! A picker is its own modal panel (`CoreUiView`), a confirmation the
//! decision dialog (`DialogKind::CoreConfirm`), a loader whose work reports
//! progress (a download, `ui.updated`) the download panel, and any other
//! loader or notice the header status line. Core owns the event: it is never persisted, it is
//! asked for again on every connect, after the boot curtain lifts and when
//! the frontend comes back from dormancy, and it closes here when Core
//! says it is resolved, whoever answered it.

use std::sync::Arc;

use crate::stand_in::Filled;
use slint::{ComponentHandle as _, Model as _, ModelRc, SharedString, VecModel};
use zaparoo_app::covers::Fit;
use zaparoo_app::media_list::StandIn;
use zaparoo_app::status_line::CoreLine;
use zaparoo_core::client::{Client, ConnectionState};
use zaparoo_core::input_actions::actions;
use zaparoo_core::ui_events::{
    UiAction, UiChoice, UiEvent, UiEventKind, UiRespondParams, UiState, UiUpdated,
};

use crate::media_cache::MediaKey;
use crate::router::{lock, Ctx};
use crate::{App, CoreUiKind, CoreUiView, DialogButton, DialogKind, Overlays, Shell};

/// What Core's event state is and what of it is on screen.
#[derive(Debug, Default)]
pub struct Model {
    revisions: zaparoo_app::core_ui::Revisions,
    /// Core's newest state, kept while the frontend cannot show it (the
    /// boot curtain, dormancy) and applied when it can.
    latest: Option<UiState>,
    /// The event on screen.
    shown: Option<Shown>,
    /// The event this frontend answered. Its closing `ui.changed` may come
    /// after a state that still lists it, and it must not open again.
    answered: Option<String>,
    /// The last event Core was told is on screen (`ui.shown`), so a picker
    /// that closes and opens again is not reported twice. Cleared when the
    /// report never reached Core, so the next state sends it again.
    reported: Option<String>,
    /// The picker's choices, in the order its rows show them.
    choices: Vec<UiChoice>,
    /// The picker's cover box.
    fit: Fit,
    /// The cover the picker is showing or waiting for.
    cover: Option<MediaKey>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Shown {
    id: String,
    kind: UiEventKind,
    dismissible: bool,
}

/// Watch `ui.changed`, ask for the state on every connect, and take the
/// picker's cover box.
pub fn bind(ctx: &Arc<Ctx>, app: &App, client: &Arc<Client>) {
    {
        let mut rx = client.subscribe_notifications();
        let weak = app.as_weak();
        let ctx = ctx.clone();
        ctx.handle.clone().spawn(async move {
            loop {
                let state = match rx.recv().await {
                    Ok(notification) if notification.method == "ui.updated" => {
                        match serde_json::from_value::<UiUpdated>(notification.params) {
                            Ok(updated) => {
                                let ctx = ctx.clone();
                                let _ = weak.upgrade_in_event_loop(move |app| {
                                    apply_update(&ctx, &app, updated.event);
                                });
                            }
                            Err(e) => tracing::debug!("ui.updated not understood: {e}"),
                        }
                        continue;
                    }
                    Ok(notification) if notification.method == "ui.changed" => {
                        match serde_json::from_value::<UiState>(notification.params) {
                            Ok(state) => Some(state),
                            Err(e) => {
                                tracing::debug!("ui.changed not understood: {e}");
                                None
                            }
                        }
                    }
                    Ok(_) => continue,
                    // A missed notification may have been this one: ask.
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => None,
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => return,
                };
                let ctx = ctx.clone();
                let _ = weak.upgrade_in_event_loop(move |app| match state {
                    Some(state) => apply_state(&ctx, &app, state),
                    None => query(&ctx, &app),
                });
            }
        });
    }
    {
        let mut rx = client.connection.subscribe();
        let weak = app.as_weak();
        let ctx = ctx.clone();
        ctx.handle.clone().spawn(async move {
            let mut connected = false;
            loop {
                let now = matches!(*rx.borrow_and_update(), ConnectionState::Connected);
                if now && !connected {
                    let ctx = ctx.clone();
                    let _ = weak.upgrade_in_event_loop(move |app| {
                        // A new connection may be a restarted Core that
                        // counts its revisions from zero again.
                        lock(&ctx.shared).core_ui.revisions.reset();
                        query(&ctx, &app);
                    });
                }
                connected = now;
                if rx.changed().await.is_err() {
                    return;
                }
            }
        });
    }
    let ctx = ctx.clone();
    let weak = app.as_weak();
    app.global::<CoreUiView>().on_art_box(move |width, height| {
        // A turn later: the view reports its box while it is being laid
        // out, which can be inside this module's own call.
        let ctx = ctx.clone();
        let weak = weak.clone();
        slint::Timer::single_shot(std::time::Duration::ZERO, move || {
            let Some(app) = weak.upgrade() else { return };
            let fit = Fit::new(width, height);
            {
                let mut shared = lock(&ctx.shared);
                if shared.core_ui.fit == fit {
                    return;
                }
                shared.core_ui.fit = fit;
            }
            show_cover(&ctx, &app);
        });
    });
}

/// Ask Core for its current state.
pub fn query(ctx: &Arc<Ctx>, app: &App) {
    let client = ctx.store.client();
    let weak = app.as_weak();
    let ctx = ctx.clone();
    ctx.handle.clone().spawn(async move {
        match client.ui().await {
            Ok(state) => {
                let _ = weak.upgrade_in_event_loop(move |app| apply_state(&ctx, &app, state));
            }
            // An older Core without UI events answers with an error; there
            // is nothing to show either way.
            Err(e) => tracing::debug!("ui query failed: {}", e.message),
        }
    });
}

pub(crate) fn apply_state(ctx: &Ctx, app: &App, state: UiState) {
    {
        let mut shared = lock(&ctx.shared);
        let model = &mut shared.core_ui;
        if !model.revisions.accept(state.revision) {
            return;
        }
        // Once Core no longer lists the answered event, it is over.
        if model
            .answered
            .as_ref()
            .is_some_and(|id| !state.events.iter().any(|event| &event.id == id))
        {
            model.answered = None;
        }
        model.latest = Some(state);
    }
    present(ctx, app);
}

/// `ui.updated`: the work behind the event on screen made progress. It
/// replaces the event of the same id in the newest state, never opens one
/// (it may arrive after its event closed), and leaves the revision alone.
pub(crate) fn apply_update(ctx: &Ctx, app: &App, event: UiEvent) {
    let applied = lock(&ctx.shared)
        .core_ui
        .latest
        .as_mut()
        .is_some_and(|state| state.apply_update(event));
    if applied {
        present(ctx, app);
    }
}

/// Bring the screen in line with Core's newest state: close what Core no
/// longer lists, show what it does. Waits while the boot curtain is up or
/// the frontend is dormant; the curtain's lift and the return from
/// dormancy call here again.
pub fn present(ctx: &Ctx, app: &App) {
    let shell = app.global::<Shell>();
    if shell.get_boot_curtain() || shell.get_dormant() {
        return;
    }
    let (current, shown) = {
        let shared = lock(&ctx.shared);
        let model = &shared.core_ui;
        let current = model
            .latest
            .as_ref()
            .and_then(UiState::current)
            .filter(|event| model.answered.as_ref() != Some(&event.id))
            .cloned();
        (current, model.shown.clone())
    };
    if let Some(shown) = shown {
        if current
            .as_ref()
            .is_none_or(|event| event.id != shown.id || event.kind != shown.kind)
        {
            close_shown(ctx, app);
        }
    }
    if let Some(event) = current {
        show(ctx, app, &event);
    }
}

/// A dialog closed. A confirmation that waited for the dialog takes it.
pub fn surface_free(ctx: &Ctx, app: &App) {
    present(ctx, app);
}

fn show(ctx: &Ctx, app: &App, event: &UiEvent) {
    let already = lock(&ctx.shared)
        .core_ui
        .shown
        .as_ref()
        .is_some_and(|shown| shown.id == event.id);
    match event.kind {
        UiEventKind::Loader if event.progress.is_some() => {
            // The header line gives way to the panel, which owns input.
            crate::status::set_core_line(&ctx.status, app, &ctx.handle, None);
            show_download(app, event);
            if !already {
                wake(ctx, app);
            }
        }
        UiEventKind::Loader | UiEventKind::Notice => {
            let text = zaparoo_app::core_ui::line_text(&event.title, &event.message).to_string();
            let line = if event.kind == UiEventKind::Loader {
                CoreLine::Loader(text)
            } else {
                CoreLine::Notice(text)
            };
            // A loader's text may change while it stays open.
            crate::status::set_core_line(&ctx.status, app, &ctx.handle, Some(line));
            app.global::<CoreUiView>()
                .set_kind(if event.kind == UiEventKind::Loader {
                    CoreUiKind::Loader
                } else {
                    CoreUiKind::Notice
                });
        }
        // An event already on screen is not drawn again, but still goes on
        // to the report below: a report lost to a dropped connection is
        // sent again when the reconnect's state lists the same event.
        UiEventKind::Picker => {
            if !already {
                show_picker(ctx, app, event);
                wake(ctx, app);
            }
            // Every state brings the deadline as it now stands: showing the
            // picker restarts Core's expiry.
            countdown(app, event.expires_unix_ms());
        }
        UiEventKind::Confirm if already => {}
        UiEventKind::Confirm => {
            let overlays = app.global::<Overlays>();
            // One dialog at a time: a confirmation waits for the one up now.
            if overlays.get_dialog_open() {
                return;
            }
            let buttons: &[DialogButton] = if event.dismissible {
                &[DialogButton::Ok, DialogButton::Cancel]
            } else {
                &[DialogButton::Ok]
            };
            crate::router::open_dialog(
                app,
                DialogKind::CoreConfirm,
                event.title.trim(),
                event.message.trim(),
                buttons,
                0,
            );
            // The launch guard names its game: its cover sits over the
            // message, through the picker's cover path as a single choice.
            let media = event.media.clone();
            let view = app.global::<CoreUiView>();
            view.set_has_art(media.is_some());
            view.set_index(0);
            lock(&ctx.shared).core_ui.choices = media
                .map(|media| {
                    vec![UiChoice {
                        media: Some(media),
                        ..Default::default()
                    }]
                })
                .unwrap_or_default();
            view.set_kind(CoreUiKind::Confirm);
            show_cover(ctx, app);
            wake(ctx, app);
        }
        UiEventKind::Unknown => return,
    }
    let report = {
        let mut shared = lock(&ctx.shared);
        let model = &mut shared.core_ui;
        model.shown = Some(Shown {
            id: event.id.clone(),
            kind: event.kind,
            dismissible: event.dismissible,
        });
        let wants_answer = matches!(event.kind, UiEventKind::Picker | UiEventKind::Confirm);
        let first = model.reported.as_ref() != Some(&event.id);
        if wants_answer && first {
            model.reported = Some(event.id.clone());
        }
        wants_answer && first
    };
    if report {
        report_shown(ctx, event.id.clone());
    }
}

/// The event Core was last told is on screen; tests clear it to stand in
/// for a report that never reached Core.
#[cfg(all(test, feature = "mister"))]
pub(crate) fn reported(model: &mut Model) -> &mut Option<String> {
    &mut model.reported
}

/// Tell Core an event that wants an answer is on screen now (`ui.shown`),
/// so its time to answer starts here rather than when Core posted it. An
/// older Core does not know the method; that is only logged.
fn report_shown(ctx: &Ctx, id: String) {
    let client = ctx.store.client();
    let shared = ctx.shared.clone();
    ctx.handle.spawn(async move {
        if let Err(e) = client.ui_shown(&id).await {
            tracing::debug!("ui.shown failed: {}", e.message);
            if e.is_transport() {
                let mut shared = lock(&shared);
                if shared.core_ui.reported.as_ref() == Some(&id) {
                    shared.core_ui.reported = None;
                }
            }
        }
    });
}

/// An event that wants an answer brings the screen back from the
/// screensaver.
fn wake(ctx: &Ctx, app: &App) {
    crate::screensaver::disarm(app);
    crate::router::reset_idle(ctx, app);
}

/// The download panel for a loader with progress: Core's game name and
/// the amounts, which the view words.
fn show_download(app: &App, event: &UiEvent) {
    let Some(progress) = &event.progress else {
        return;
    };
    let download = zaparoo_app::core_ui::download_view(
        &progress.stage,
        progress.bytes_done,
        progress.bytes_total,
        progress.percent,
    );
    let view = app.global::<CoreUiView>();
    view.set_download_stage(match download.stage {
        zaparoo_app::core_ui::DownloadStage::Download => crate::CoreDownloadStage::Download,
        zaparoo_app::core_ui::DownloadStage::Extract => crate::CoreDownloadStage::Extract,
        zaparoo_app::core_ui::DownloadStage::Other => crate::CoreDownloadStage::Other,
    });
    let name = event
        .params
        .get("name")
        .map_or_else(|| event.title.trim(), |name| name.trim());
    view.set_download_name(SharedString::from(name));
    view.set_download_done(SharedString::from(download.done));
    view.set_download_total(SharedString::from(download.total.unwrap_or_default()));
    view.set_download_percent(download.percent.map_or(-1, i32::from));
    view.set_dismissible(event.dismissible);
    view.set_index(0);
    view.set_kind(CoreUiKind::Download);
}

fn show_picker(ctx: &Ctx, app: &App, event: &UiEvent) {
    let rows: Vec<crate::CorePickerRow> = {
        let shared = lock(&ctx.shared);
        event
            .choices
            .iter()
            .map(|choice| crate::CorePickerRow {
                label: SharedString::from(choice.label.trim()),
                detail: choice
                    .media
                    .as_ref()
                    .map_or_else(SharedString::default, |media| {
                        SharedString::from(crate::systems::display_name(&shared, &media.system))
                    }),
            })
            .collect()
    };
    let ids: Vec<&str> = event
        .choices
        .iter()
        .map(|choice| choice.id.as_str())
        .collect();
    let index = zaparoo_app::core_ui::initial_choice(&ids, &event.selected_choice_id);
    let has_art = event.choices.iter().any(|choice| choice.media.is_some());
    lock(&ctx.shared).core_ui.choices.clone_from(&event.choices);
    let view = app.global::<CoreUiView>();
    view.set_title(SharedString::from(event.title.trim()));
    view.set_rows(ModelRc::new(VecModel::from(rows)));
    view.set_index(i32::try_from(index).unwrap_or(0));
    view.set_dismissible(event.dismissible);
    view.set_has_art(has_art);
    view.set_kind(CoreUiKind::Picker);
    show_cover(ctx, app);
}

/// How often the countdown checks the clock. It repaints only when the
/// whole second changes.
const COUNTDOWN_TICK: std::time::Duration = std::time::Duration::from_millis(250);

thread_local! {
    /// The timed picker's deadline (Unix milliseconds) and the timer that
    /// counts it down.
    static COUNTDOWN: std::cell::RefCell<Option<(i64, slint::Timer)>> =
        const { std::cell::RefCell::new(None) };
}

#[cfg(all(test, feature = "mister"))]
thread_local! {
    /// A route test's wall clock, in place of the system's.
    static TEST_NOW_MS: std::cell::Cell<Option<i64>> = const { std::cell::Cell::new(None) };
}

/// Set (or clear) the wall clock a route test's countdown reads.
#[cfg(all(test, feature = "mister"))]
pub(crate) fn set_test_now_ms(now: Option<i64>) {
    TEST_NOW_MS.with(|cell| cell.set(now));
}

fn now_unix_ms() -> i64 {
    #[cfg(all(test, feature = "mister"))]
    if let Some(now) = TEST_NOW_MS.with(std::cell::Cell::get) {
        return now;
    }
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| {
            i64::try_from(since.as_millis()).unwrap_or(i64::MAX)
        })
}

/// Count the picker down to Core's deadline, or show no countdown for
/// `None`. Counted from the deadline, not from when the event arrived.
fn countdown(app: &App, deadline_ms: Option<i64>) {
    let view = app.global::<CoreUiView>();
    let Some(deadline) = deadline_ms else {
        COUNTDOWN.with_borrow_mut(|slot| *slot = None);
        view.set_seconds_left(-1);
        return;
    };
    let show = move |view: &CoreUiView<'_>| {
        let left = zaparoo_app::core_ui::seconds_left(deadline, now_unix_ms());
        let left = i32::try_from(left).unwrap_or(i32::MAX);
        if view.get_seconds_left() != left {
            view.set_seconds_left(left);
        }
    };
    show(&view);
    let same = COUNTDOWN.with_borrow(|slot| slot.as_ref().is_some_and(|(at, _)| *at == deadline));
    if same {
        return;
    }
    let timer = slint::Timer::default();
    let weak = app.as_weak();
    timer.start(slint::TimerMode::Repeated, COUNTDOWN_TICK, move || {
        if let Some(app) = weak.upgrade() {
            show(&app.global::<CoreUiView>());
        }
    });
    COUNTDOWN.with_borrow_mut(|slot| *slot = Some((deadline, timer)));
}

/// Take whatever is on screen down without answering it.
fn close_shown(ctx: &Ctx, app: &App) {
    let shown = {
        let mut shared = lock(&ctx.shared);
        shared.core_ui.choices.clear();
        shared.core_ui.cover = None;
        shared.core_ui.shown.take()
    };
    let Some(shown) = shown else { return };
    let view = app.global::<CoreUiView>();
    let asked = asking(app);
    let download = view.get_kind() == CoreUiKind::Download;
    view.set_kind(CoreUiKind::None);
    match shown.kind {
        UiEventKind::Loader | UiEventKind::Notice => {
            // Only the download panel's Cancel can be mid-press; a header
            // line leaves the screen under it, and its press, alone.
            if download {
                crate::press_feedback::cancel(app);
            }
            crate::status::set_core_line(&ctx.status, app, &ctx.handle, None);
        }
        UiEventKind::Picker => {
            crate::press_feedback::cancel(app);
            countdown(app, None);
            view.set_rows(ModelRc::new(VecModel::from(
                Vec::<crate::CorePickerRow>::new(),
            )));
            view.set_has_cover(false);
            view.set_cover(slint::Image::default());
        }
        UiEventKind::Confirm => {
            let overlays = app.global::<Overlays>();
            if overlays.get_dialog_open() && overlays.get_dialog_kind() == DialogKind::CoreConfirm {
                crate::router::close_dialog(app);
                crate::router::dialog_surface_freed(ctx, app);
            }
        }
        UiEventKind::Unknown => {}
    }
    // The screensaver waited out the question; its clock starts again now.
    if asked {
        crate::router::reset_idle(ctx, app);
    }
    // The device locked while Core held the screen.
    crate::kiosk::core_released(ctx, app);
}

/// Core is waiting on an answer from what is on screen: the screensaver
/// must not cover it, or the waking press is swallowed while the question's
/// time runs out.
pub fn asking(app: &App) -> bool {
    matches!(
        app.global::<CoreUiView>().get_kind(),
        CoreUiKind::Picker | CoreUiKind::Confirm
    )
}

/// Core's picker or download panel is on screen and takes every press.
pub fn owns_input(app: &App) -> bool {
    matches!(
        app.global::<CoreUiView>().get_kind(),
        CoreUiKind::Picker | CoreUiKind::Download
    )
}

/// Input while the picker is up. It owns every press: Core asked for an
/// answer, and nothing under it may act until there is one.
pub fn handle_action(ctx: &Ctx, app: &App, action: &str) {
    let view = app.global::<CoreUiView>();
    // The download panel's one action: Cancel, or Back, stops the
    // download, and only while Core lets it.
    if view.get_kind() == CoreUiKind::Download {
        if matches!(action, actions::ACCEPT | actions::CANCEL) && dismissible(ctx) {
            respond(ctx, app, UiAction::Dismiss, String::new());
        }
        return;
    }
    let len = view.get_rows().row_count();
    let index = usize::try_from(view.get_index()).unwrap_or(0);
    match action {
        actions::UP | actions::DOWN => {
            let next = zaparoo_app::core_ui::step(len, index, action == actions::DOWN);
            focus(ctx, app, next);
        }
        actions::ACCEPT => {
            let choice = lock(&ctx.shared)
                .core_ui
                .choices
                .get(index)
                .map(|choice| choice.id.clone());
            if let Some(choice) = choice {
                respond(ctx, app, UiAction::Select, choice);
            }
        }
        actions::CANCEL if dismissible(ctx) => {
            respond(ctx, app, UiAction::Dismiss, String::new());
        }
        _ => {}
    }
}

/// Move the picker's focus, from a press or the pointer.
pub fn focus(ctx: &Ctx, app: &App, index: usize) {
    let view = app.global::<CoreUiView>();
    if index >= view.get_rows().row_count() {
        return;
    }
    let index = i32::try_from(index).unwrap_or(0);
    if view.get_index() == index {
        return;
    }
    view.set_index(index);
    show_cover(ctx, app);
}

fn dismissible(ctx: &Ctx) -> bool {
    lock(&ctx.shared)
        .core_ui
        .shown
        .as_ref()
        .is_some_and(|shown| shown.dismissible)
}

/// The confirmation dialog was answered: A on OK confirms, A on Cancel or
/// Back dismisses. A confirmation Core will not let go of stays up on
/// Back.
pub fn confirm_answered(ctx: &Ctx, app: &App, confirmed: bool) {
    if confirmed {
        respond(ctx, app, UiAction::Confirm, String::new());
    } else if dismissible(ctx) {
        respond(ctx, app, UiAction::Dismiss, String::new());
    }
}

/// Answer the event on screen. It closes at once; Core's `ui.changed`
/// confirms it, and an answer Core refuses (the event expired or another
/// client answered first) leaves nothing more to do.
fn respond(ctx: &Ctx, app: &App, action: UiAction, choice_id: String) {
    let Some(id) = lock(&ctx.shared)
        .core_ui
        .shown
        .as_ref()
        .map(|shown| shown.id.clone())
    else {
        return;
    };
    lock(&ctx.shared).core_ui.answered = Some(id.clone());
    close_shown(ctx, app);
    let client = ctx.store.client();
    let ctx = ctx.clone();
    let weak = app.as_weak();
    ctx.handle.clone().spawn(async move {
        if let Err(e) = client
            .ui_respond(UiRespondParams {
                id: id.clone(),
                action,
                choice_id,
            })
            .await
        {
            tracing::debug!("ui.respond failed: {}", e.message);
            if e.is_transport() {
                let _ = weak.upgrade_in_event_loop(move |app| answer_lost(&ctx, &app, &id));
            }
        }
    });
}

/// An answer that never reached Core: Core still waits on the event (a
/// download it was never told to stop keeps running), so it shows again
/// while Core lists it. An answer Core received stays answered.
pub(crate) fn answer_lost(ctx: &Ctx, app: &App, id: &str) {
    let cleared = {
        let mut shared = lock(&ctx.shared);
        let answered = &mut shared.core_ui.answered;
        let ours = answered.as_deref() == Some(id);
        if ours {
            *answered = None;
        }
        ours
    };
    if cleared {
        present(ctx, app);
    }
}

/// Show the focused choice's cover (a confirm's game is its one
/// choice), or ask for it.
fn show_cover(ctx: &Ctx, app: &App) {
    let view = app.global::<CoreUiView>();
    if !matches!(view.get_kind(), CoreUiKind::Picker | CoreUiKind::Confirm) || !view.get_has_art() {
        return;
    }
    let index = usize::try_from(view.get_index()).unwrap_or(0);
    let key = {
        let mut shared = lock(&ctx.shared);
        let model = &mut shared.core_ui;
        let fit = model.fit;
        let key = model
            .choices
            .get(index)
            .and_then(|choice| choice.media.as_ref())
            .filter(|_| fit.width > 0 && fit.height > 0)
            .map(|media| MediaKey {
                media_id: None,
                system: media.system.clone(),
                path: media.path.clone(),
                max_size: crate::sizing::detail_cover_source_size(crate::router::output_scene(app)),
                fit,
                image_type: None,
                folder: false,
                prefer: ctx.media.artwork_for(&media.system, ""),
            });
        model.cover.clone_from(&key);
        key
    };
    view.set_has_cover(false);
    view.set_cover(slint::Image::default());
    let no_media = lock(&ctx.shared)
        .core_ui
        .choices
        .get(index)
        .is_none_or(|choice| choice.media.is_none());
    view.set_cover_absent(no_media);
    view.set_stand_in(StandIn::Unknown.glyph().into());
    let Some(key) = key else { return };
    if let Some(decoded) = ctx.media.get(&key) {
        view.set_cover(slint::Image::from_rgba8(decoded.buffer.clone()));
        view.set_has_cover(true);
    } else if !ctx.media.is_negative(&key) {
        ctx.media.enqueue(key);
    } else {
        let size =
            zaparoo_app::customization::artwork_size(key.fit.width as f32, key.fit.height as f32);
        let shown = crate::stand_in::resolve_plain(&lock(&ctx.shared), &key.system, size);
        match shown {
            Filled::Image(image) => {
                view.set_cover(image);
                view.set_has_cover(true);
            }
            Filled::Icon(icon) => {
                view.set_stand_in(icon.glyph().into());
                view.set_cover_absent(true);
            }
            Filled::Logo(()) | Filled::Pending => {}
        }
    }
}

/// A `custom/covers/` image landed, which the panel may be waiting for.
pub fn refresh_cover(ctx: &Ctx, app: &App) {
    if lock(&ctx.shared).core_ui.cover.is_some() {
        show_cover(ctx, app);
    }
}

/// Covers settled: the picker's, if it is one of them.
pub fn covers_landed(ctx: &Ctx, app: &App, keys: &[MediaKey]) {
    let wanted = lock(&ctx.shared).core_ui.cover.clone();
    let Some(wanted) = wanted.filter(|wanted| keys.contains(wanted)) else {
        return;
    };
    if ctx.media.get(&wanted).is_some() || ctx.media.is_negative(&wanted) {
        show_cover(ctx, app);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_connection_accepts_a_restarted_cores_low_revision() {
        let mut model = Model::default();
        assert!(model.revisions.accept(40));
        assert!(!model.revisions.accept(3));
        model.revisions.reset();
        assert!(model.revisions.accept(3));
    }
}
