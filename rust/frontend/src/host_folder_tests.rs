// Zaparoo Frontend
// Copyright (c) 2026 Wizzo Pty Ltd and the Zaparoo Project contributors.
// SPDX-License-Identifier: LicenseRef-PolyForm-Noncommercial-1.0.0

//! The folder picker as an embedding host drives it, against a Core on a
//! real socket.
#![allow(
    clippy::unwrap_used,
    reason = "a broken fixture should fail the test that uses it"
)]

use super::*;
use crate::fake_core::{run_events, FakeCore, Proxy};
use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
use slint::platform::{Platform, WindowAdapter};
use std::net::TcpListener;
use std::rc::Rc;
use std::sync::Mutex;
use std::time::{Duration, Instant};

struct LoopPlatform;
impl Platform for LoopPlatform {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, slint::PlatformError> {
        Ok(MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer))
    }
    fn new_event_loop_proxy(&self) -> Option<Box<dyn slint::platform::EventLoopProxy>> {
        Some(Box::new(Proxy))
    }
}

fn pump(ms: u64, mut done: impl FnMut() -> bool) -> bool {
    let end = Instant::now() + Duration::from_millis(ms);
    loop {
        run_events();
        slint::platform::update_timers_and_animations();
        if done() {
            return true;
        }
        if Instant::now() > end {
            return false;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Where the state is saved, removed with the test.
struct StateDir(std::path::PathBuf);

impl StateDir {
    fn new() -> Self {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let name = format!("zaparoo-host-{}-{stamp}", std::process::id());
        let dir = std::env::temp_dir().join(name);
        std::fs::create_dir(&dir).unwrap();
        std::env::set_var("ZAPAROO_STATE_FILE", dir.join("state.toml"));
        Self(dir)
    }
}

impl Drop for StateDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

struct Rig {
    input: Input,
    core: FakeCore,
    _app: App,
    _runtime: tokio::runtime::Runtime,
    _state: StateDir,
}

fn rig() -> Rig {
    slint::platform::set_platform(Box::new(LoopPlatform)).unwrap();
    let state = StateDir::new();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    let handle = runtime.handle().clone();
    let core = FakeCore::start(listener);
    let client = zaparoo_core::client::Client::new(format!("ws://127.0.0.1:{port}"), &handle);
    crate::clear_host_locale();
    let app = App::new().unwrap();
    let ctx = Arc::new(Ctx {
        folders: crate::folder_picker::Model::default(),
        images: crate::image_picker::Model::default(),
        launcher_scan: crate::launcher_scan::Model::default(),
        playtime_access: crate::playtime_access::Model::default(),
        home_screen: crate::home_screen::Model::default(),
        device_setup: crate::device_setup::Model::default(),
        open_url: crate::open_url::Model::default(),
        store: zaparoo_core::store::Store::new(client, handle.clone()),
        handle,
        media: crate::media_cache::MediaCache::new(),
        logos: crate::system_logos::Logos::new(),
        shared: Arc::new(Mutex::new(crate::router::Shared::new(
            zaparoo_core::persist::PersistedState::default(),
            false,
            vec![],
            vec![],
            String::new(),
            zaparoo_app::systems::SystemSort::default(),
            std::path::PathBuf::new(),
        ))),
        clock_twelve_hour: Arc::new(std::sync::atomic::AtomicBool::new(false)),
        dormant: tokio::sync::watch::channel(false).0,
        status: crate::status::new("en"),
        config_path: std::path::PathBuf::new(),
        crt_enabled: false,
        is_mister: false,
        log_uploader: None,
        sounds: crate::sounds::Sounds::none(),
        speech: crate::speech::Speech::none(),
        framebuffer_size: (320, 180),
    });
    crate::bind_media_status(&ctx, &app, &ctx.store.clone());
    let input = Input {
        ctx,
        app: app.as_weak(),
    };
    input.configure_folder_picker(Arc::new(|| true)).unwrap();
    input.configure_folder_removal(Arc::new(|_| true)).unwrap();
    let ctx = input.ctx.clone();
    assert!(pump(5000, || crate::router::media_state(&ctx).seeded));
    Rig {
        input,
        core,
        _app: app,
        _runtime: runtime,
        _state: state,
    }
}

impl Rig {
    fn picks(&self, revision: u64, count: u32) {
        self.input.request_folder_picker().unwrap();
        self.input
            .folder_picker_status(revision, FolderPickerState::Opening, count - 1)
            .unwrap();
        self.input
            .folder_picker_status(revision + 1, FolderPickerState::Saved, count)
            .unwrap();
    }
    fn runs_after(&self, ms: u64, more_than: u32) -> u32 {
        pump(ms, || self.core.runs() > more_than);
        self.core.runs()
    }
}

/// Control: one pick, one run, and resumes add none.
#[test]
fn a_pick_is_one_run_and_resumes_add_none() {
    let rig = rig();
    rig.picks(1, 1);
    assert_eq!(rig.runs_after(3000, 0), 1);
    rig.core.finish();
    pump(300, || false);
    for revision in 3..6 {
        rig.input
            .folder_picker_status(revision, FolderPickerState::Saved, 1)
            .unwrap();
    }
    assert_eq!(rig.runs_after(1500, 1), 1);
}

/// The user opens the picker while the host's resume snapshot, still its
/// last `Saved`, is on its way; then backs out of the picker.
#[test]
fn a_resume_snapshot_behind_a_new_request_is_not_a_new_folder() {
    let rig = rig();
    rig.picks(1, 1);
    assert_eq!(rig.runs_after(3000, 0), 1);
    rig.core.finish();
    pump(300, || false);
    rig.input.request_folder_picker().unwrap();
    rig.input
        .folder_picker_status(3, FolderPickerState::Saved, 1)
        .unwrap();
    rig.input
        .folder_picker_status(4, FolderPickerState::Opening, 1)
        .unwrap();
    rig.input
        .folder_picker_status(5, FolderPickerState::Cancelled, 1)
        .unwrap();
    assert_eq!(rig.runs_after(2000, 1), 1, "no folder was added");
}

/// The picker cannot open (the callback says no), then the host resumes and
/// repeats its last state.
#[test]
fn a_repeat_after_a_failed_request_is_not_a_new_folder() {
    let rig = rig();
    rig.picks(1, 1);
    assert_eq!(rig.runs_after(3000, 0), 1);
    rig.core.finish();
    pump(300, || false);
    rig.input
        .configure_folder_picker(Arc::new(|| false))
        .unwrap();
    rig.input.request_folder_picker().unwrap();
    rig.input
        .folder_picker_status(3, FolderPickerState::Saved, 1)
        .unwrap();
    assert_eq!(rig.runs_after(2000, 1), 1, "no folder was added");
}
