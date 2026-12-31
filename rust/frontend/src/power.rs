// Zaparoo Frontend
// Copyright (c) 2026 Wizzo Pty Ltd and the Zaparoo Project contributors.
// SPDX-License-Identifier: LicenseRef-PolyForm-Noncommercial-1.0.0
//
// The Hub menu's Restart, Shut down and Sleep, which Core does to the
// device it runs on (`device.power.*`). Which are offered, and which ask
// first, are `zaparoo_app::power` rules; this is the adapter.

use slint::ComponentHandle;
use zaparoo_app::power::{self as rules, PowerAction};
use zaparoo_core::device::{ACTION_POWER_REBOOT, ACTION_POWER_SHUTDOWN, ACTION_POWER_SUSPEND};

use crate::router::{lock, Ctx, Shared};
use crate::{App, DialogButton, DialogKind};

/// The Core method behind an action, also its name in `capabilities.actions`.
fn method(action: PowerAction) -> &'static str {
    match action {
        PowerAction::Restart => ACTION_POWER_REBOOT,
        PowerAction::ShutDown => ACTION_POWER_SHUTDOWN,
        PowerAction::Sleep => ACTION_POWER_SUSPEND,
    }
}

/// The actions Core offers this frontend now.
pub(crate) fn offered(shared: &Shared) -> Vec<PowerAction> {
    let capabilities = &shared.controllers.device.capabilities;
    rules::offered(|action| capabilities.action(method(action)))
}

/// A Hub menu row was accepted: ask first, or do it.
pub(crate) fn chosen(ctx: &Ctx, app: &App, action: PowerAction) {
    if !action.confirms() {
        send(ctx, app, action);
        return;
    }
    let kind = match action {
        PowerAction::ShutDown => DialogKind::ShutDownDevice,
        PowerAction::Restart | PowerAction::Sleep => DialogKind::RestartDevice,
    };
    crate::router::open_dialog(app, kind, "", "", &[DialogButton::No, DialogButton::Yes], 0);
}

/// Ask Core. It answers before the device goes down, so only a refusal has
/// anything to show.
pub(crate) fn send(ctx: &Ctx, app: &App, action: PowerAction) {
    let kiosk = crate::kiosk::now(&lock(&ctx.shared));
    if !zaparoo_app::kiosk::allows_row(kiosk, action.row_id()) {
        return;
    }
    let client = ctx.store.client();
    let weak = app.as_weak();
    let ctx = ctx.clone();
    ctx.handle.clone().spawn(async move {
        let Err(error) = client.device_power(method(action)).await else {
            return;
        };
        tracing::warn!("{} failed: {}", method(action), error.message);
        let context = if error.is_busy() {
            rules::BUSY_CONTEXT
        } else {
            action.error_context()
        };
        let _ = weak.upgrade_in_event_loop(move |app| {
            crate::router::report_action_error(&ctx, &app, "power", context);
        });
    });
}
