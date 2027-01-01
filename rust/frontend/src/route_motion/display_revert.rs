// Zaparoo Frontend
// Copyright (c) 2026 Wizzo Pty Ltd and the Zaparoo Project contributors.
// SPDX-License-Identifier: LicenseRef-PolyForm-Noncommercial-1.0.0
//
// Display changes and the question that follows them.

#![allow(clippy::expect_used, reason = "a failed file operation fails the test")]

use super::*;
use crate::display_revert::{self, Host};
use crate::router::{lock, Ctx, PendingRestart};
use crate::{DialogButton, DialogKind, Overlays};

const CRT_STATE: &str = "zaparoo_launcher_crt.bin";
const HD_STATE: &str = "zaparoo_launcher_hdcrt.bin";
const RECORD: &str = "zaparoo_display_previous.txt";

fn device() -> tempfile::TempDir {
    let dir = tempfile::tempdir().expect("a directory for the state files");
    display_revert::set_host(Host {
        config_dir: Some(dir.path().to_path_buf()),
        crt_aspect: true,
        hd_crt: true,
        hd_crt_on: false,
    });
    dir
}

fn press(ctx: &Ctx, app: &App, action: &str) {
    crate::router::handle_action(ctx, app, action);
    // Accept acts once the button's press has shown.
    advance(300);
}

/// Confirm a staged change and take the process's exit request.
fn confirm(ctx: &Ctx, app: &App) -> u8 {
    press(ctx, app, "right");
    press(ctx, app, "accept");
    crate::EXIT_ACTION.swap(crate::EXIT_NONE, std::sync::atomic::Ordering::SeqCst)
}

#[test]
fn turning_540p_on_warns_and_leaves_a_way_back() {
    assert!(slint::platform::set_platform(Box::new(ProbePlatform)).is_ok());
    let dir = device();
    let (app, _window) = boot();
    let (_runtime, mut ctx) = offline_ctx();
    ctx.crt_enabled = true;
    ctx.config_path = dir.path().join("frontend.toml");
    let overlays = app.global::<Overlays>();

    crate::router::stage_restart(&ctx, &app, PendingRestart::HdCrt(true));
    assert_eq!(overlays.get_dialog_kind(), DialogKind::HdCrtWarning);
    // No is focused, and nothing has changed yet.
    press(&ctx, &app, "accept");
    assert!(!overlays.get_dialog_open());
    assert!(!dir.path().join(RECORD).exists());

    crate::router::stage_restart(&ctx, &app, PendingRestart::HdCrt(true));
    assert_eq!(confirm(&ctx, &app), crate::EXIT_MAIN_RELOAD);
    // The two CRT modes are never on together.
    assert_eq!(
        std::fs::read(dir.path().join(CRT_STATE)).expect("CRT state"),
        [0, 0, 0]
    );
    assert_eq!(
        std::fs::read(dir.path().join(HD_STATE)).expect("540p state"),
        [1]
    );
    let record = std::fs::read_to_string(dir.path().join(RECORD)).expect("record");
    assert!(record.contains("\ncrt 1 0 0\nhd 0\n"), "{record}");
}

#[test]
fn a_wide_screen_is_saved_for_main_and_the_config() {
    assert!(slint::platform::set_platform(Box::new(ProbePlatform)).is_ok());
    let dir = device();
    let (app, _window) = boot();
    let (_runtime, mut ctx) = offline_ctx();
    ctx.crt_enabled = true;
    ctx.config_path = dir.path().join("frontend.toml");
    crate::router::stage_restart(&ctx, &app, PendingRestart::CrtAspect("16:9".into()));
    assert_eq!(
        app.global::<Overlays>().get_dialog_kind(),
        DialogKind::RestartSetting
    );
    assert_eq!(confirm(&ctx, &app), crate::EXIT_MAIN_RELOAD);
    assert_eq!(
        std::fs::read(dir.path().join(CRT_STATE)).expect("CRT state"),
        [1, 0, 1]
    );
    assert_eq!(lock(&ctx.shared).persist.settings.crt_aspect, "16:9");
}

#[test]
fn an_unanswered_question_goes_back_after_fifteen_seconds() {
    assert!(slint::platform::set_platform(Box::new(ProbePlatform)).is_ok());
    let dir = device();
    let (app, _window) = boot();
    let (_runtime, mut ctx) = offline_ctx();
    let previous = display_revert::current(&ctx);
    ctx.crt_enabled = true;
    ctx.config_path = dir.path().join("frontend.toml");
    lock(&ctx.shared).persist.settings.crt_video_standard = "pal".into();
    let overlays = app.global::<Overlays>();
    let shell = app.global::<Shell>();

    // Nothing is asked, or counted, behind the boot curtain.
    shell.set_boot_curtain(true);
    display_revert::ask(&ctx, &app, previous);
    advance(20_000);
    assert!(!overlays.get_dialog_open());

    shell.set_boot_curtain(false);
    advance(300);
    assert_eq!(overlays.get_dialog_kind(), DialogKind::KeepPicture);
    assert_eq!(overlays.get_dialog_arg(), "15");
    // Revert is the focused answer.
    assert_eq!(
        overlays.get_dialog_buttons().row_data(0),
        Some(DialogButton::Revert)
    );
    assert_eq!(overlays.get_dialog_focus(), 0);
    for _ in 0..20 {
        advance(250);
    }
    assert_eq!(overlays.get_dialog_arg(), "10");

    for _ in 0..44 {
        advance(250);
    }
    assert!(!overlays.get_dialog_open());
    assert_eq!(
        crate::EXIT_ACTION.load(std::sync::atomic::Ordering::SeqCst),
        crate::EXIT_MAIN_RELOAD
    );
    assert_eq!(
        std::fs::read(dir.path().join(CRT_STATE)).expect("CRT state"),
        [0, 0, 0]
    );
    assert_eq!(
        lock(&ctx.shared).persist.settings.crt_video_standard,
        "ntsc"
    );
}

#[test]
fn keeping_the_picture_drops_the_record() {
    assert!(slint::platform::set_platform(Box::new(ProbePlatform)).is_ok());
    let dir = device();
    let (app, _window) = boot();
    let (_runtime, mut ctx) = offline_ctx();
    let previous = display_revert::current(&ctx);
    ctx.crt_enabled = true;
    ctx.config_path = dir.path().join("frontend.toml");
    let record = dir.path().join(RECORD);
    std::fs::write(&record, "boot 1\ncrt 0 0 0\nhd 0\n").expect("record");

    display_revert::ask(&ctx, &app, previous);
    assert!(app.global::<Overlays>().get_dialog_open());
    assert_eq!(confirm(&ctx, &app), crate::EXIT_NONE);
    assert!(!display_revert::asking());
    assert!(!record.exists());
    assert!(!dir.path().join(CRT_STATE).exists());
}
