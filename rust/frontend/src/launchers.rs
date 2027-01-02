// Zaparoo Frontend
// Copyright (c) 2026 Wizzo Pty Ltd and the Zaparoo Project contributors.
// SPDX-License-Identifier: LicenseRef-PolyForm-Noncommercial-1.0.0
//
// The two "Change launcher" pickers: the system default and the
// per-media override. Both build the same list from
// `zaparoo_app::launchers`; they differ only in where the choice is
// read from and written to - Core's settings for a system, the media
// row's own metadata for a game.

use slint::{ComponentHandle, ModelRc, SharedString, VecModel};
use zaparoo_app::launchers as rules;
use zaparoo_core::media_types::{LauncherInfo, MediaMetaParams, MediaMetaUpdateParams};

use crate::router::{lock, Ctx, ListContext};
use crate::App;

/// Keep the full picker stable while saving; only its selected caption
/// changes, under the shared wait timing (`crate::cue`). The ticket
/// retires stale timers/results.
pub(crate) fn begin_save(ctx: &Ctx, app: &App) -> u64 {
    let ticket = {
        let mut shared = lock(&ctx.shared);
        shared.launcher_save_seq = shared.launcher_save_seq.wrapping_add(1);
        shared.launcher_save_seq
    };
    let ov = app.global::<crate::Overlays>();
    ov.set_launcher_saving(true);
    ov.set_launcher_saving_visible(false);
    let shared = ctx.shared.clone();
    let wait = crate::cue::begin_local(app, move |app| {
        if lock(&shared).launcher_save_seq != ticket {
            return;
        }
        let ov = app.global::<crate::Overlays>();
        if ov.get_launcher_saving() && ov.get_list_open() {
            ov.set_launcher_saving_visible(true);
        }
    });
    lock(&ctx.shared).launcher_save_wait = Some(wait);
    ticket
}

pub(crate) fn finish_save(ctx: &Ctx, app: &App, ticket: u64, failure: Option<&str>) {
    let (wait, settled) = {
        let mut shared = lock(&ctx.shared);
        if shared.launcher_save_seq != ticket {
            return;
        }
        shared.launcher_save_seq = shared.launcher_save_seq.wrapping_add(1);
        // A pick ends on the screen, saved or not.
        shared.menu_return = None;
        (shared.launcher_save_wait.take(), shared.launcher_save_seq)
    };
    let ctx = ctx.clone();
    let failure = failure.map(ToString::to_string);
    let finish = move |app: &App| {
        // The hold can put this off; a Cancel in between retires it.
        if lock(&ctx.shared).launcher_save_seq != settled {
            return;
        }
        let ov = app.global::<crate::Overlays>();
        ov.set_launcher_saving(false);
        ov.set_launcher_saving_visible(false);
        ov.set_list_open(false);
        if let Some(payload) = failure {
            crate::router::report_action_error(&ctx, app, "launcher_save", &payload);
        }
    };
    match wait {
        Some(wait) => crate::cue::end_local(app, wait, finish),
        None => finish(app),
    }
}

/// Cancel pressed while a save is unanswered: stop waiting on it. The
/// ticket retires the answer if it ever comes, and the picker takes input
/// again, so the same press goes on to close it.
pub(crate) fn abandon_save(ctx: &Ctx, app: &App) {
    let wait = {
        let mut shared = lock(&ctx.shared);
        shared.launcher_save_seq = shared.launcher_save_seq.wrapping_add(1);
        shared.launcher_save_wait.take()
    };
    if let Some(wait) = wait {
        crate::cue::abandon_local(wait);
    }
    let ov = app.global::<crate::Overlays>();
    ov.set_launcher_saving(false);
    ov.set_launcher_saving_visible(false);
}

pub(crate) fn retry(ctx: &Ctx, app: &App, payload: &str) {
    let Ok([kind, system, path, selected]) = serde_json::from_str::<[String; 4]>(payload) else {
        return;
    };
    // A game's own default is not read again: the picker only stands behind
    // the save here.
    let (context, default_name) = if kind == "system" {
        (
            ListContext::SystemLauncher(system.clone()),
            preferred_name(ctx, &system),
        )
    } else {
        (
            ListContext::GameLauncher(system.clone(), path.clone()),
            String::new(),
        )
    };
    present(
        ctx,
        app,
        context,
        &launcher_ids(ctx, &system),
        Some(&selected),
        &default_name,
    );
    if kind == "system" {
        set_system_launcher(ctx, app, &system, &selected);
    } else {
        set_game_launcher(ctx, app, &system, &path, &selected);
    }
}

/// Have Core re-check installed launchers, then replace the local snapshot.
/// Runs when a host launcher scan reports a result, and when the setup
/// page opens.
pub(crate) fn refresh(ctx: &Ctx, app: &App) {
    let client = ctx.store.client();
    let ctx2 = ctx.clone();
    let weak = app.as_weak();
    ctx.handle.spawn(async move {
        if client.launchers_refresh().await.is_err() {
            return;
        }
        let Ok(result) = client.launchers().await else {
            return;
        };
        let _ = weak.upgrade_in_event_loop(move |app| {
            lock(&ctx2.shared).launchers = result.launchers;
            crate::device_setup::take_stock(&ctx2, &app, false);
            crate::settings::refresh(&ctx2, &app);
        });
    });
}

/// The launcher ids Core offers for a system.
fn launcher_ids(ctx: &Ctx, system_id: &str) -> Vec<String> {
    lock(&ctx.shared)
        .launchers
        .iter()
        .filter(|l| l.system_id == system_id)
        .map(|l| l.id.clone())
        .collect()
}

/// The launcher a system without a default uses. Empty with no preferred
/// launcher for it: the choice then depends on each game's file.
fn preferred_name(ctx: &Ctx, system_id: &str) -> String {
    lock(&ctx.shared)
        .launchers
        .iter()
        .find(|l| l.preferred && l.system_id == system_id)
        .map(|l| l.display_name().to_string())
        .unwrap_or_default()
}

/// Present the picker for a launcher list and the stored choice. `ids`
/// selects which of Core's launchers to offer; their availability comes
/// from the local snapshot Core already sent, not a fresh query.
/// `default_name` is the launcher Default means now, empty when unknown.
fn present(
    ctx: &Ctx,
    app: &App,
    context: ListContext,
    ids: &[String],
    current: Option<&str>,
    default_name: &str,
) {
    if app.global::<crate::Overlays>().get_launcher_saving() {
        return;
    }
    let launchers = lock(&ctx.shared).launchers.clone();
    let readiness: Vec<rules::LauncherReadiness> = ids
        .iter()
        .map(|id| {
            let info = launchers.iter().find(|l| &l.id == id);
            let runs = info.and_then(|l| l.runs.as_ref());
            rules::LauncherReadiness {
                id: id.clone(),
                name: info.map_or(id.as_str(), |l| l.display_name()).to_string(),
                runs: runs.map(|r| r.label().to_string()).unwrap_or_default(),
                own: info.is_some_and(|l| l.id.eq_ignore_ascii_case(&l.system_id)),
                available: info.is_none_or(|l| l.available),
                not_installed: info.is_some_and(LauncherInfo::not_installed),
                groups: info.map(|l| l.groups.clone()).unwrap_or_default(),
            }
        })
        .collect();
    let rows = rules::picker_rows(&readiness, current, default_name);
    let index = rules::picker_index(&rows, current);
    let entries: Vec<crate::MenuEntry> = rows
        .iter()
        .map(|row| {
            let reason_key = match row.reason {
                rules::PickerReason::NotInstalled => "launcher:not_installed",
                rules::PickerReason::Unavailable => "launcher:unavailable",
                rules::PickerReason::None => "",
            };
            crate::MenuEntry {
                detail: SharedString::from(&row.detail),
                ..crate::router::menu_row_full(
                    &row.id,
                    row.key,
                    &row.name,
                    row.available,
                    reason_key,
                )
            }
        })
        .collect();
    lock(&ctx.shared).list_context = context;
    let overlays = app.global::<crate::Overlays>();
    overlays.set_list_setting_id(SharedString::default());
    overlays.set_list_title(SharedString::from("title:change_launcher"));
    overlays.set_list_form(false);
    overlays.set_list_entries(ModelRc::new(VecModel::from(entries)));
    overlays.set_list_index(i32::try_from(index).unwrap_or(0));
    overlays.set_list_open(true);
}

/// Systems screen: the launcher every game of this system uses unless
/// it overrides it.
pub fn open_system_picker(ctx: &Ctx, app: &App, system_id: &str) {
    let ids = launcher_ids(ctx, system_id);
    let current = lock(&ctx.shared)
        .system_defaults
        .iter()
        .find(|d| d.system == system_id)
        .map(|d| d.launcher.clone())
        .filter(|l| !l.is_empty());
    present(
        ctx,
        app,
        ListContext::SystemLauncher(system_id.to_string()),
        &ids,
        current.as_deref(),
        &preferred_name(ctx, system_id),
    );
}

/// Persist a system default through the store mutation (which owns the
/// settings invalidation), then mirror it into the local defaults so
/// the next open reflects it immediately.
pub fn set_system_launcher(ctx: &Ctx, app: &App, system_id: &str, launcher_id: &str) {
    use zaparoo_core::endpoints::system_launcher_default::{
        SetSystemLauncherDefaultArgs, SetSystemLauncherDefaultMutation,
    };
    let ticket = begin_save(ctx, app);
    let payload = serde_json::json!(["system", system_id, "", launcher_id]).to_string();
    let launcher = rules::stored_value(launcher_id).unwrap_or_default();
    let store = ctx.store.clone();
    let shared = ctx.shared.clone();
    let ctx2 = ctx.clone();
    let weak = app.as_weak();
    let system_id = system_id.to_string();
    ctx.handle.spawn(async move {
        let args = SetSystemLauncherDefaultArgs {
            system_id: system_id.clone(),
            launcher: launcher.clone(),
        };
        let result = store
            .run_mutation::<SetSystemLauncherDefaultMutation>(args)
            .await;
        let succeeded = result.is_ok();
        match result {
            Ok(()) => {
                let mut guard = lock(&shared);
                if let Some(existing) = guard
                    .system_defaults
                    .iter_mut()
                    .find(|d| d.system == system_id)
                {
                    existing.launcher = launcher;
                } else {
                    guard
                        .system_defaults
                        .push(zaparoo_core::media_types::SystemDefault {
                            system: system_id,
                            launcher,
                            before_exit: String::new(),
                        });
                }
            }
            Err(e) => {
                tracing::warn!("set launcher failed: {}", e.message);
            }
        }
        let _ = weak.upgrade_in_event_loop(move |app| {
            finish_save(
                &ctx2,
                &app,
                ticket,
                (!succeeded).then_some(payload.as_str()),
            );
        });
    });
}

/// Games screen: the launcher this one game uses. The stored value
/// lives on the media row, so the picker waits for one `media.meta`
/// read before it can show the current choice.
pub fn open_game_picker(ctx: &Ctx, app: &App, system_id: &str, path: &str, media_id: Option<i64>) {
    let ids = launcher_ids(ctx, system_id);
    if ids.is_empty() {
        return;
    }
    let ticket = {
        let mut shared = lock(&ctx.shared);
        shared.game_launcher_seq += 1;
        shared.game_launcher_seq
    };
    let client = ctx.store.client();
    let params = MediaMetaParams::for_row(media_id, system_id, path).with_launcher();
    let ctx2 = ctx.clone();
    let weak = app.as_weak();
    let system_id = system_id.to_string();
    let path = path.to_string();
    // Opened from Options, the menu stays up with its row held until the
    // picker can take its place; Back there calls the read off.
    let hold = crate::router::hold_menu_for(|ctx| {
        lock(&ctx.shared).game_launcher_seq += 1;
    })
    .then(|| crate::press_feedback::keep_held(app));
    let wait = crate::cue::begin(ctx, app, crate::AppCue::LoadingLaunchers, "", "");
    ctx.handle.spawn(async move {
        let (current, default_name) = match client.media_meta(params).await {
            Ok(result) => {
                let media = result.media;
                let default_name = media
                    .default_launcher
                    .map(|l| l.display_name().to_string())
                    .unwrap_or_default();
                (media.launcher_override, default_name)
            }
            Err(e) => {
                // A metadata read that fails still leaves a usable
                // picker: it just cannot show which row is current.
                tracing::warn!("launcher override read failed for {path}: {}", e.message);
                (None, String::new())
            }
        };
        let _ = weak.upgrade_in_event_loop(move |app| {
            crate::cue::end(&ctx2, &app, wait);
            if lock(&ctx2.shared).game_launcher_seq != ticket {
                return;
            }
            if let Some(hold) = hold {
                crate::press_feedback::release(&app, hold);
                crate::router::end_held_wait(&app);
            }
            present(
                &ctx2,
                &app,
                ListContext::GameLauncher(system_id, path),
                &ids,
                current.as_deref(),
                &default_name,
            );
        });
    });
}

/// Write the per-game override (`media.meta.update`); the sentinel row
/// clears it and the game falls back to its system's launcher.
pub fn set_game_launcher(ctx: &Ctx, app: &App, system_id: &str, path: &str, launcher_id: &str) {
    let ticket = begin_save(ctx, app);
    let payload = serde_json::json!(["game", system_id, path, launcher_id]).to_string();
    let params = MediaMetaUpdateParams::for_media(
        system_id.to_string(),
        path.to_string(),
        rules::stored_value(launcher_id),
    );
    let client = ctx.store.client();
    let ctx2 = ctx.clone();
    let weak = app.as_weak();
    let path = path.to_string();
    ctx.handle.spawn(async move {
        let result = client.media_meta_update(params).await;
        if let Err(e) = &result {
            tracing::warn!("launcher override write failed for {path}: {}", e.message);
        }
        let _ = weak.upgrade_in_event_loop(move |app| {
            finish_save(
                &ctx2,
                &app,
                ticket,
                result.is_err().then_some(payload.as_str()),
            );
        });
    });
}
