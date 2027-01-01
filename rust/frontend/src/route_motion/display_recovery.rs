// Zaparoo Frontend
// Copyright (c) 2026 Wizzo Pty Ltd and the Zaparoo Project contributors.
// SPDX-License-Identifier: LicenseRef-PolyForm-Noncommercial-1.0.0
//
// What a display change survives: power cuts, failed writes, and the lock, a
// game or the clock getting in the way of the question.

#![allow(
    clippy::expect_used,
    clippy::panic,
    reason = "a failed file operation fails the test"
)]

use super::*;
use crate::display_revert::{self, Host, Startup};
use crate::router::{lock, Ctx, PendingRestart};
use crate::{DialogKind, Overlays};
use std::path::Path;

const CRT_STATE: &str = "zaparoo_launcher_crt.bin";
const HD_STATE: &str = "zaparoo_launcher_hdcrt.bin";
const RECORD: &str = "zaparoo_display_previous.txt";

struct Rig {
    dir: tempfile::TempDir,
    app: App,
    _window: Rc<MinimalSoftwareWindow>,
    _runtime: tokio::runtime::Runtime,
    ctx: Ctx,
}

/// A device in CRT mode.
fn rig() -> Rig {
    assert!(slint::platform::set_platform(Box::new(ProbePlatform)).is_ok());
    let dir = tempfile::tempdir().expect("a directory for the state files");
    display_revert::set_host(Host {
        config_dir: Some(dir.path().to_path_buf()),
        crt_aspect: true,
        hd_crt: true,
        hd_crt_on: false,
    });
    std::fs::write(dir.path().join(CRT_STATE), [1, 0, 0]).expect("CRT state");
    let (app, window) = boot();
    app.global::<crate::Motion>().set_enabled(true);
    let (runtime, mut ctx) = offline_ctx();
    ctx.crt_enabled = true;
    ctx.config_path = dir.path().join("frontend.toml");
    {
        let mut shared = lock(&ctx.shared);
        shared.notice_ack = true;
        shared.version_warning_shown = true;
        shared.first_run_shown = true;
    }
    Rig {
        dir,
        app,
        _window: window,
        _runtime: runtime,
        ctx,
    }
}

fn exit() -> u8 {
    crate::EXIT_ACTION.swap(crate::EXIT_NONE, std::sync::atomic::Ordering::SeqCst)
}

fn confirm(rig: &Rig) -> u8 {
    for action in ["right", "accept"] {
        crate::router::handle_action(&rig.ctx, &rig.app, action);
        advance(100);
    }
    exit()
}

/// The next process's settings: the saved state with the config file over it.
fn restarted(config: &Path) -> zaparoo_core::persist::SettingsState {
    let mut persisted = zaparoo_core::persist::load();
    crate::merge_config_settings(&mut persisted, &zaparoo_core::config::load_config(config));
    persisted.settings
}

/// Change NTSC to PAL and come back in the new process, asking.
fn asking_after_a_change(rig: &Rig) {
    crate::router::stage_restart(
        &rig.ctx,
        &rig.app,
        PendingRestart::CrtStandard("pal".into()),
    );
    assert_eq!(confirm(rig), crate::EXIT_MAIN_RELOAD);
    let mut settings = restarted(&rig.ctx.config_path);
    let Startup::Ask(previous) = display_revert::startup(true, true, &mut settings, |_| true)
    else {
        panic!("the change must be asked about");
    };
    display_revert::ask(&rig.ctx, &rig.app, previous);
    assert_eq!(
        rig.app.global::<Overlays>().get_dialog_kind(),
        DialogKind::KeepPicture
    );
}

/// Let time pass in 10 ms frames.
fn wait(ms: u64) {
    for _ in 0..ms / 10 {
        advance(10);
    }
}

/// The press can land at any point of the countdown's second, and shows for
/// 50 ms before it acts.
#[test]
fn keep_works_at_every_moment_of_the_countdown() {
    let rig = rig();
    asking_after_a_change(&rig);
    let overlays = rig.app.global::<Overlays>();
    let mut lost = Vec::new();
    for offset in (0..1000).step_by(20) {
        // A fresh question each time, with Keep focused.
        crate::router::close_dialog(&rig.app);
        display_revert::ask(&rig.ctx, &rig.app, display_revert::current(&rig.ctx));
        crate::router::handle_action(&rig.ctx, &rig.app, "right");
        assert_eq!(overlays.get_dialog_focus(), 1);
        wait(1000 + offset);
        crate::router::handle_action(&rig.ctx, &rig.app, "accept");
        wait(150);
        if display_revert::asking() {
            lost.push(offset);
        }
    }
    assert!(
        lost.is_empty(),
        "Keep was ignored when pressed at {lost:?} ms"
    );
}

/// Keep pressed while the question still reads 1.
#[test]
fn keep_pressed_in_the_last_second_keeps() {
    let rig = rig();
    asking_after_a_change(&rig);
    let overlays = rig.app.global::<Overlays>();
    crate::router::handle_action(&rig.ctx, &rig.app, "right");
    // Up to the tick that would revert.
    wait(14_980);
    assert_eq!(overlays.get_dialog_arg(), "1");
    crate::router::handle_action(&rig.ctx, &rig.app, "accept");
    wait(200);
    assert_eq!(exit(), crate::EXIT_NONE, "the kept picture was reverted");
}

/// The lock comes on by itself while the question is up.
#[test]
fn a_kiosk_lock_does_not_answer_the_question() {
    let rig = rig();
    asking_after_a_change(&rig);
    crate::kiosk::store(&rig.ctx, &rig.app, kiosk_locked(true));
    advance(100);
    assert_eq!(exit(), crate::EXIT_NONE, "the lock reverted the picture");
    assert!(display_revert::asking());
}

/// A game launched by a card while the question is up, with a start screen.
#[test]
fn coming_back_from_a_game_does_not_answer_the_question() {
    let rig = rig();
    lock(&rig.ctx.shared).persist.settings.start_screen =
        zaparoo_app::start_screen::StartScreen::InsertCard
            .token()
            .into();
    assert!(crate::start_screen::replaces_hub(&rig.ctx));
    asking_after_a_change(&rig);
    let shell = rig.app.global::<Shell>();
    shell.set_dormant(true);
    wait(60_000);
    shell.set_dormant(false);
    assert!(display_revert::asking(), "the clock waits for the screen");
    crate::start_screen::came_back(&rig.ctx, &rig.app);
    advance(100);
    assert_eq!(
        exit(),
        crate::EXIT_NONE,
        "the game's end reverted the picture"
    );
    assert!(display_revert::asking());
}

/// The config file cannot be saved, but Main's two small state files can.
#[test]
fn a_change_the_config_did_not_take_is_not_left_half_made() {
    let mut rig = rig();
    let blocked = rig.dir.path().join("blocked");
    std::fs::write(&blocked, "").expect("a file where the folder would be");
    rig.ctx.config_path = blocked.join("frontend.toml");
    // What the config says stays what it was.
    let config = rig.dir.path().join("old.toml");
    std::fs::write(&config, "[settings]\ncrt_video_standard = \"ntsc\"\n").expect("config");

    crate::router::stage_restart(
        &rig.ctx,
        &rig.app,
        PendingRestart::CrtStandard("pal".into()),
    );
    let exit = confirm(&rig);
    let mut settings = restarted(&config);
    let outcome = display_revert::startup(true, true, &mut settings, |_| true);
    let main = std::fs::read(rig.dir.path().join(CRT_STATE)).expect("CRT state");
    let drawn = zaparoo_core::config::crt_mode_id(&settings.crt_video_standard);
    assert!(
        matches!(outcome, Startup::Ask(_)) || main[1] == drawn,
        "exit {exit}: Main shows mode {} and the frontend draws mode {drawn}, unasked: {outcome:?}",
        main[1]
    );
}

/// The power goes between Main's state file and the config file, so the next
/// boot has Main on PAL and the config on NTSC.
#[test]
fn a_power_cut_halfway_through_a_change_is_recovered() {
    let rig = rig();
    let config = &rig.ctx.config_path;
    std::fs::write(config, "[settings]\ncrt_video_standard = \"ntsc\"\n").expect("config");
    std::fs::write(
        rig.dir.path().join(RECORD),
        "boot earlier\ncrt 1 0 0\nhd 0\nresolution auto\n",
    )
    .expect("record");
    std::fs::write(rig.dir.path().join(CRT_STATE), [1, 2, 0]).expect("CRT state");
    let mut settings = restarted(config);
    let outcome = display_revert::startup(true, true, &mut settings, |_| true);
    let main = std::fs::read(rig.dir.path().join(CRT_STATE)).expect("CRT state");
    assert_eq!(
        main[1],
        zaparoo_core::config::crt_mode_id(&settings.crt_video_standard),
        "Main and the frontend are on different rasters and nothing remembers it: {outcome:?}"
    );
}

/// The power goes again while the old settings are being put back.
#[test]
fn a_second_power_cut_during_the_restore_is_recovered() {
    let rig = rig();
    let record = rig.dir.path().join(RECORD);
    std::fs::write(&record, "boot earlier\ncrt 1 0 0\nhd 0\nresolution auto\n").expect("record");
    let mut settings = zaparoo_core::persist::SettingsState {
        resolution: "1280x720".into(),
        ..Default::default()
    };
    let recorded = Cell::new(false);
    // The power goes as the config file is about to be written.
    let _ = display_revert::startup(true, true, &mut settings, |_| {
        recorded.set(record.exists());
        true
    });
    assert!(
        recorded.get(),
        "the record was gone before the config had the old settings"
    );
}

/// A revert that could not be written leaves its record; a later change that
/// fails as well must not take it away.
#[test]
fn a_failed_change_keeps_an_older_record() {
    let rig = rig();
    let boot = std::fs::read_to_string("/proc/sys/kernel/random/boot_id").expect("boot id");
    let record = rig.dir.path().join(RECORD);
    std::fs::write(
        &record,
        format!("boot {}\ncrt 0 0 0\nhd 0\nresolution auto\n", boot.trim()),
    )
    .expect("record");
    // The state file cannot be written: a folder is in its place.
    std::fs::remove_file(rig.dir.path().join(CRT_STATE)).expect("remove");
    std::fs::create_dir(rig.dir.path().join(CRT_STATE)).expect("blocked state");
    crate::router::stage_restart(
        &rig.ctx,
        &rig.app,
        PendingRestart::CrtStandard("pal".into()),
    );
    assert_eq!(confirm(&rig), crate::EXIT_NONE);
    assert!(
        record.exists(),
        "the way back to the last good picture is gone"
    );
}

/// 540p was on, and this Main no longer offers it.
#[test]
fn crt_mode_never_leaves_540p_on_beside_it() {
    let mut rig = rig();
    let mut host = display_revert::host();
    host.hd_crt = false;
    display_revert::set_host(host);
    rig.ctx.crt_enabled = false;
    std::fs::write(rig.dir.path().join(CRT_STATE), [0, 0, 0]).expect("CRT state");
    std::fs::write(rig.dir.path().join(HD_STATE), [1]).expect("540p state");
    crate::router::stage_restart(&rig.ctx, &rig.app, PendingRestart::CrtEnabled(true));
    assert_eq!(confirm(&rig), crate::EXIT_MAIN_RELOAD);
    assert_eq!(
        std::fs::read(rig.dir.path().join(CRT_STATE)).expect("CRT"),
        [1, 0, 0]
    );
    assert_eq!(
        std::fs::read(rig.dir.path().join(HD_STATE)).expect("540p"),
        [0]
    );
}

/// Both files on: 540p from before, CRT mode from a Main without 540p.
#[test]
fn leaving_crt_mode_does_not_turn_540p_on_unwarned() {
    let rig = rig();
    std::fs::write(rig.dir.path().join(HD_STATE), [1]).expect("540p state");
    let mut host = display_revert::host();
    host.hd_crt_on = true;
    display_revert::set_host(host);
    crate::router::stage_restart(&rig.ctx, &rig.app, PendingRestart::CrtEnabled(false));
    let warned = rig.app.global::<Overlays>().get_dialog_kind() == DialogKind::HdCrtWarning;
    assert_eq!(confirm(&rig), crate::EXIT_MAIN_RELOAD);
    let on = std::fs::read(rig.dir.path().join(HD_STATE)).expect("540p") == [1];
    assert!(warned || !on, "540p came on without its warning");
}

/// Core's idle reset while the question is up.
#[test]
fn an_idle_reset_does_not_answer_the_question() {
    let rig = rig();
    asking_after_a_change(&rig);
    crate::kiosk::idle_reset(&rig.ctx, &rig.app);
    advance(100);
    assert_eq!(
        exit(),
        crate::EXIT_NONE,
        "the idle reset reverted the picture"
    );
}

/// A rig that starts after a power cycle with an unanswered change to PAL.
fn unanswered_after_a_power_cycle() -> (Rig, zaparoo_core::persist::SettingsState) {
    let rig = rig();
    std::fs::write(
        rig.dir.path().join(RECORD),
        "boot earlier\ncrt 1 0 0\nhd 0\nresolution auto\n",
    )
    .expect("record");
    std::fs::write(rig.dir.path().join(CRT_STATE), [1, 2, 0]).expect("CRT state");
    let settings = zaparoo_core::persist::SettingsState {
        crt_video_standard: "pal".into(),
        ..Default::default()
    };
    (rig, settings)
}

/// The config file cannot take the old settings back.
#[test]
fn a_restore_the_config_did_not_take_is_tried_again() {
    let (rig, mut settings) = unanswered_after_a_power_cycle();
    let crt = rig.dir.path().join(CRT_STATE);
    let outcome = display_revert::startup(true, true, &mut settings, |_| false);
    assert!(matches!(outcome, Startup::Continue), "{outcome:?}");
    assert!(rig.dir.path().join(RECORD).exists());
    // This run still matches what Main drew.
    assert_eq!(settings.crt_video_standard, "pal");
    assert_eq!(std::fs::read(&crt).expect("CRT state"), [1, 2, 0]);

    let outcome = display_revert::startup(true, true, &mut settings, |_| true);
    assert!(matches!(outcome, Startup::Reload), "{outcome:?}");
    assert!(!rig.dir.path().join(RECORD).exists());
    assert_eq!(settings.crt_video_standard, "ntsc");
    assert_eq!(std::fs::read(&crt).expect("CRT state"), [1, 0, 0]);
}

/// The first of Main's two state files takes the old settings, the second
/// does not.
#[test]
fn a_restore_main_did_not_take_is_tried_again() {
    let (rig, mut settings) = unanswered_after_a_power_cycle();
    let hd = rig.dir.path().join(HD_STATE);
    std::fs::create_dir(&hd).expect("blocked 540p state");
    let config = RefCell::new(String::new());
    let save = |settings: &zaparoo_core::persist::SettingsState| {
        config.replace(settings.crt_video_standard.clone());
        true
    };
    let outcome = display_revert::startup(true, true, &mut settings, save);
    assert!(matches!(outcome, Startup::Continue), "{outcome:?}");
    assert!(rig.dir.path().join(RECORD).exists());
    assert_eq!(settings.crt_video_standard, "pal");
    assert_eq!(*config.borrow(), "pal");
    assert_eq!(
        std::fs::read(rig.dir.path().join(CRT_STATE)).expect("CRT state"),
        [1, 2, 0]
    );

    std::fs::remove_dir(&hd).expect("unblock");
    let outcome = display_revert::startup(true, true, &mut settings, save);
    assert!(matches!(outcome, Startup::Reload), "{outcome:?}");
    assert_eq!(*config.borrow(), "ntsc");
}

/// Keep, with a record that cannot be deleted.
#[test]
fn a_keep_that_did_not_take_asks_again() {
    let rig = rig();
    asking_after_a_change(&rig);
    let record = rig.dir.path().join(RECORD);
    std::fs::remove_file(&record).expect("remove");
    std::fs::create_dir(&record).expect("a folder that remove_file refuses");
    display_revert::answered(&rig.ctx, &rig.app, true);
    let overlays = rig.app.global::<Overlays>();
    assert!(overlays.get_dialog_open());
    assert_ne!(overlays.get_dialog_kind(), DialogKind::KeepPicture);

    std::fs::remove_dir(&record).expect("unblock");
    crate::router::handle_action(&rig.ctx, &rig.app, "accept");
    wait(1_000);
    assert_eq!(overlays.get_dialog_kind(), DialogKind::KeepPicture);
    display_revert::answered(&rig.ctx, &rig.app, true);
    assert!(!display_revert::asking());
    wait(20_000);
    assert_eq!(exit(), crate::EXIT_NONE, "the kept picture was reverted");
}

/// The record cannot be deleted after its settings went back: reload onto
/// them once, not on every start.
#[test]
fn a_restore_with_a_record_that_stays_reloads_once() {
    let (rig, mut settings) = unanswered_after_a_power_cycle();
    let folder = rig.dir.path();
    let before = std::fs::read_to_string(folder.join(RECORD)).expect("record");
    let outcome = display_revert::startup(true, true, &mut settings, |_| true);
    assert!(matches!(outcome, Startup::Reload), "{outcome:?}");
    std::fs::write(folder.join(RECORD), before).expect("the record is still there");
    let outcome = display_revert::startup(true, true, &mut settings, |_| true);
    assert!(matches!(outcome, Startup::Continue), "{outcome:?}");
}

/// The config file has a fault in it, so the frontend runs on defaults.
#[test]
fn a_config_that_did_not_load_leaves_the_record_alone() {
    let (rig, mut pal) = unanswered_after_a_power_cycle();
    let record = rig.dir.path().join(RECORD);
    // Defaults that match the record, and ones that do not.
    let mut ntsc = zaparoo_core::persist::SettingsState::default();
    for settings in [&mut ntsc, &mut pal] {
        let outcome = display_revert::startup(false, true, settings, |_| true);
        assert!(matches!(outcome, Startup::Continue), "{outcome:?}");
        assert!(record.exists());
        assert_eq!(
            std::fs::read(rig.dir.path().join(CRT_STATE)).expect("CRT state"),
            [1, 2, 0]
        );
    }
}

/// A display change while the config file has a fault in it: nothing would
/// remember the frontend's half.
#[test]
fn a_change_a_faulty_config_cannot_take_is_refused() {
    let rig = rig();
    lock(&rig.ctx.shared).config_fault = Some("frontend.toml".into());
    crate::router::stage_restart(
        &rig.ctx,
        &rig.app,
        PendingRestart::CrtStandard("pal".into()),
    );
    assert_eq!(confirm(&rig), crate::EXIT_NONE);
    assert!(rig.app.global::<Overlays>().get_dialog_open());
    assert_eq!(
        std::fs::read(rig.dir.path().join(CRT_STATE)).expect("CRT state"),
        [1, 0, 0]
    );
    assert!(!rig.dir.path().join(RECORD).exists());
}

/// Main's state file takes neither the change nor the old settings back: the
/// record is the only way to the last good picture, so it stays.
#[test]
fn a_change_that_cannot_be_undone_keeps_its_record() {
    let rig = rig();
    let state = rig.dir.path().join(CRT_STATE);
    std::fs::remove_file(&state).expect("remove");
    std::fs::create_dir(&state).expect("a folder where the file would be");
    crate::router::stage_restart(
        &rig.ctx,
        &rig.app,
        PendingRestart::CrtStandard("pal".into()),
    );
    assert_eq!(confirm(&rig), crate::EXIT_NONE);
    assert!(rig.dir.path().join(RECORD).exists());
}
