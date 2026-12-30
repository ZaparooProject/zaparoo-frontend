// Zaparoo Frontend
// Copyright (c) 2026 Wizzo Pty Ltd and the Zaparoo Project contributors.
// SPDX-License-Identifier: LicenseRef-PolyForm-Noncommercial-1.0.0

//! The Hub menu's Restart, Shut down and Sleep against a Core on a real
//! socket: which rows it offers, what asks first, and what is sent.

use super::device_setup::{listener, pump, rig, Rig};
use super::*;
use crate::fake_core::FakeCore;
use zaparoo_core::device::{ACTION_POWER_REBOOT, ACTION_POWER_SHUTDOWN, ACTION_POWER_SUSPEND};

const ALL: [&str; 3] = [
    ACTION_POWER_REBOOT,
    ACTION_POWER_SHUTDOWN,
    ACTION_POWER_SUSPEND,
];

/// The Hub, connected to a Core that says `answer` for `actions`.
fn hub_rig(actions: &'static [&'static str], answer: &'static str) -> (Rig, FakeCore) {
    let (socket, port) = listener();
    let core = FakeCore::start(socket);
    core.offer(actions, answer);
    let rig = rig(port, Vec::new());
    crate::controllers::bind(&rig.ctx, &rig.app);
    assert!(pump(&rig.window, 5_000, || {
        crate::router::lock(&rig.ctx.shared)
            .controllers
            .device
            .seeded
    }));
    seed_hub_tiles(&rig.ctx, &rig.app);
    crate::sizing::apply_scene(
        &rig.app,
        crate::sizing::Scene::of(&rig.app, 1280.0, 720.0, false),
    );
    settle(&rig.window);
    (rig, core)
}

/// Open the Hub's More list.
fn open_more(rig: &Rig) -> Vec<String> {
    // Backing out of what More opened leaves the focus on its chip.
    crate::page_bar::leave(&rig.app);
    crate::router::handle_action(&rig.ctx, &rig.app, "page_menu");
    crate::router::handle_action(&rig.ctx, &rig.app, "left");
    crate::router::handle_action(&rig.ctx, &rig.app, "accept");
    assert!(rig.app.global::<crate::Overlays>().get_list_open());
    list_rows(&rig.app)
}

/// Accept the More list's `id` row.
fn choose(rig: &Rig, id: &str) {
    let rows = open_more(rig);
    let at = rows.iter().position(|row| row == id);
    assert!(at.is_some(), "{id} is offered");
    let overlays = rig.app.global::<crate::Overlays>();
    for _ in 0..10 {
        if usize::try_from(overlays.get_list_index()).ok() == at {
            break;
        }
        crate::router::handle_action(&rig.ctx, &rig.app, "down");
    }
    answer(rig);
}

fn answer(rig: &Rig) {
    crate::router::handle_action(&rig.ctx, &rig.app, "accept");
    advance(zaparoo_app::input::PRESS_FEEDBACK_MS + 10);
}

#[test]
fn only_what_core_supports_has_a_row() {
    let (rig, _core) = hub_rig(&[ACTION_POWER_REBOOT], "supported");
    assert_eq!(
        open_more(&rig),
        ["hub_reset", "hub_settings", "hub_restart", "hub_quit"]
    );
}

#[test]
fn what_core_does_not_permit_has_no_row() {
    let (rig, _core) = hub_rig(&ALL, "notPermitted");
    assert_eq!(open_more(&rig), ["hub_reset", "hub_settings", "hub_quit"]);
}

#[test]
fn restart_and_shut_down_ask_and_only_yes_sends() {
    let (rig, core) = hub_rig(&ALL, "supported");
    let overlays = rig.app.global::<crate::Overlays>();
    for (row, kind, method) in [
        (
            "hub_restart",
            DialogKind::RestartDevice,
            ACTION_POWER_REBOOT,
        ),
        (
            "hub_shut_down",
            DialogKind::ShutDownDevice,
            ACTION_POWER_SHUTDOWN,
        ),
    ] {
        let before = core.asked().len();
        choose(&rig, row);
        assert!(overlays.get_dialog_open());
        assert_eq!(overlays.get_dialog_kind(), kind);
        assert_eq!(overlays.get_dialog_focus(), 0, "No has the focus");
        answer(&rig);
        assert!(!overlays.get_dialog_open());

        choose(&rig, row);
        crate::router::handle_action(&rig.ctx, &rig.app, "cancel");
        assert!(!overlays.get_dialog_open());
        pump(&rig.window, 200, || false);
        assert_eq!(core.asked().len(), before, "No and Back send nothing");

        choose(&rig, row);
        crate::router::handle_action(&rig.ctx, &rig.app, "right");
        answer(&rig);
        assert!(pump(&rig.window, 5_000, || core.asked().len() > before));
        pump(&rig.window, 200, || false);
        assert_eq!(core.asked()[before..], [method]);
        assert!(!overlays.get_dialog_open(), "accepted: nothing to say");
    }
}

#[test]
fn sleep_runs_at_once() {
    let (rig, core) = hub_rig(&ALL, "supported");
    choose(&rig, "hub_sleep");
    assert!(!rig.app.global::<crate::Overlays>().get_dialog_open());
    assert!(pump(&rig.window, 5_000, || {
        core.asked() == [ACTION_POWER_SUSPEND]
    }));
}

#[test]
fn a_running_backup_says_so_and_another_refusal_names_the_action() {
    let (rig, core) = hub_rig(&ALL, "supported");
    let overlays = rig.app.global::<crate::Overlays>();
    for (category, context) in [("busy", "busy"), ("not_permitted", "sleep")] {
        core.refuse_power(category);
        choose(&rig, "hub_sleep");
        assert!(pump(&rig.window, 5_000, || overlays.get_dialog_open()));
        assert_eq!(overlays.get_dialog_kind(), DialogKind::ActionError);
        assert_eq!(overlays.get_dialog_error(), ErrorKind::Power);
        assert_eq!(overlays.get_dialog_arg(), context);
        answer(&rig);
        assert!(!overlays.get_dialog_open());
    }
}

/// The lock came on while the dialog was up.
#[test]
fn a_locked_device_sends_nothing() {
    let (rig, core) = hub_rig(&ALL, "supported");
    choose(&rig, "hub_restart");
    crate::kiosk::store(&rig.ctx, &rig.app, kiosk_locked(true));
    assert!(!rig.app.global::<crate::Overlays>().get_dialog_open());
    crate::power::send(&rig.ctx, &rig.app, zaparoo_app::power::PowerAction::Restart);
    pump(&rig.window, 300, || false);
    assert!(core.asked().is_empty());
}
