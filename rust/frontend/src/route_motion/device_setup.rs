// Zaparoo Frontend
// Copyright (c) 2026 Wizzo Pty Ltd and the Zaparoo Project contributors.
// SPDX-License-Identifier: LicenseRef-PolyForm-Noncommercial-1.0.0

//! The setup page driven through its rows and dialogs, against a Core on a
//! real socket.
#![allow(
    clippy::unwrap_used,
    reason = "a broken fixture should fail the test that uses it"
)]

use super::*;
use crate::fake_core::{run_events, FakeCore, Proxy};
use std::net::TcpListener;
use std::sync::Arc;

struct LoopPlatform;
impl Platform for LoopPlatform {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, slint::PlatformError> {
        ProbePlatform.create_window_adapter()
    }
    fn duration_since_start(&self) -> Duration {
        ProbePlatform.duration_since_start()
    }
    fn new_event_loop_proxy(&self) -> Option<Box<dyn slint::platform::EventLoopProxy>> {
        Some(Box::new(Proxy))
    }
}

/// Real time and the stepped clock together, until `done` or `ms` is over.
fn pump(window: &Rc<MinimalSoftwareWindow>, ms: u64, mut done: impl FnMut() -> bool) -> bool {
    let end = std::time::Instant::now() + Duration::from_millis(ms);
    loop {
        run_events();
        if done() {
            return true;
        }
        if std::time::Instant::now() > end {
            return false;
        }
        distinct_frames(window, 1);
        std::thread::sleep(Duration::from_millis(5));
    }
}

struct Rig {
    app: App,
    window: Rc<MinimalSoftwareWindow>,
    ctx: crate::router::Ctx,
    _runtimes: (tokio::runtime::Runtime, tokio::runtime::Runtime),
}

/// The app with a folder-owning host, bound to Core at `port` as it is at
/// a real start.
fn rig(port: u16, folders: Vec<zaparoo_app::device_setup::Folder>) -> Rig {
    rig_after(port, folders, |_| {})
}

/// The same, with `before` run ahead of the binding.
fn rig_after(
    port: u16,
    folders: Vec<zaparoo_app::device_setup::Folder>,
    before: impl FnOnce(&crate::router::Ctx),
) -> Rig {
    slint::platform::set_platform(Box::new(LoopPlatform)).unwrap();
    let (app, window) = boot();
    app.global::<crate::Motion>().set_enabled(false);
    let (old, mut ctx) = offline_ctx();
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    let client =
        zaparoo_core::client::Client::new(format!("ws://127.0.0.1:{port}"), runtime.handle());
    ctx.handle = runtime.handle().clone();
    ctx.store = zaparoo_core::store::Store::new(client, runtime.handle().clone());
    seed_hub_tiles(&ctx, &app);
    {
        let mut shared = crate::router::lock(&ctx.shared);
        shared.first_run_shown = true;
        shared.notice_ack = true;
        shared.version_warning_shown = true;
        shared.core_version_checked = true;
    }
    ctx.folders.configure(Arc::new(|| true));
    ctx.folders.configure_remove(Arc::new(|_| true));
    ctx.folders.set_folders(folders);
    before(&ctx);
    crate::bind_media_status(&Arc::new(ctx.clone()), &app, &ctx.store.clone());
    Rig {
        app,
        window,
        ctx,
        _runtimes: (old, runtime),
    }
}

impl Rig {
    fn seeded(&self) -> bool {
        crate::router::media_state(&self.ctx).seeded
    }
    /// Remove the first folder through its row and dialog.
    fn remove_first(&self) {
        crate::settings::enter(&self.ctx, &self.app, EntryMode::Fresh);
        crate::settings::open_page(&self.ctx, &self.app, SettingsPage::SetupFolders);
        pump(&self.window, 300, || false);
        accept_row(&self.ctx, &self.app, "setupFolder");
        let overlays = self.app.global::<crate::Overlays>();
        assert_eq!(overlays.get_dialog_kind(), DialogKind::SetupManageFolder);
        overlays.set_dialog_focus(1);
        crate::router::handle_action(&self.ctx, &self.app, "accept");
    }
    fn row(&self, id: &str) -> crate::SettingsRow {
        self.app
            .global::<crate::SettingsView>()
            .get_rows()
            .iter()
            .find(|row| row.id == id)
            .unwrap()
    }
}

fn listener() -> (TcpListener, u16) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    (listener, port)
}

fn two() -> Vec<zaparoo_app::device_setup::Folder> {
    vec![setup_folder(1, "ROMs"), setup_folder(2, "Card")]
}

/// Control: the harness sees exactly one run in the plain case.
#[test]
fn a_removed_folder_is_one_run() {
    let (l, port) = listener();
    let core = FakeCore::start(l);
    let rig = rig(port, two());
    assert!(pump(&rig.window, 5000, || rig.seeded()));
    rig.remove_first();
    assert!(pump(&rig.window, 3000, || core.runs() == 1));
    core.finish();
    pump(&rig.window, 4000, || core.runs() > 1);
    assert_eq!(core.runs(), 1);
}

/// Removed with Core busy: one run after its job, never two.
#[test]
fn a_folder_removed_while_busy_is_one_run_after() {
    let (l, port) = listener();
    let core = FakeCore::start(l);
    core.begin();
    let rig = rig(port, two());
    assert!(pump(&rig.window, 5000, || rig.seeded()));
    rig.remove_first();
    pump(&rig.window, 300, || false);
    assert_eq!(core.runs(), 0);
    core.finish();
    assert!(pump(&rig.window, 5000, || core.runs() == 1));
    core.finish();
    pump(&rig.window, 4000, || core.runs() > 1);
    assert_eq!(core.runs(), 1);
}

/// Removed with Core away: one run once it answers.
#[test]
fn a_folder_removed_offline_is_one_run_on_reconnect() {
    let (l, port) = listener();
    drop(l);
    let rig = rig(port, two());
    rig.remove_first();
    pump(&rig.window, 500, || false);
    let core = FakeCore::start(TcpListener::bind(("127.0.0.1", port)).unwrap());
    assert!(pump(&rig.window, 15000, || core.runs() == 1));
    core.finish();
    pump(&rig.window, 4000, || core.runs() > 1);
    assert_eq!(core.runs(), 1);
}

/// Core takes the request and starts, and the link drops before its answer:
/// the run it started is the run.
#[test]
fn a_lost_answer_does_not_start_a_second_run() {
    let (l, port) = listener();
    let core = FakeCore::start(l);
    let rig = rig(port, two());
    assert!(pump(&rig.window, 5000, || rig.seeded()));
    core.lose_next();
    rig.remove_first();
    assert!(pump(&rig.window, 3000, || core.runs() == 1));
    assert!(
        pump(&rig.window, 15000, || crate::router::media_state(&rig.ctx)
            .indexing),
        "reconnected and saw the run"
    );
    core.finish();
    pump(&rig.window, 6000, || core.runs() > 1);
    assert_eq!(core.runs(), 1, "one folder change, one run");
}

/// A scan owed while the kiosk lock is on starts when the device unlocks.
#[test]
fn an_owed_scan_starts_on_unlock() {
    let (l, port) = listener();
    let core = FakeCore::start(l);
    core.begin();
    let rig = rig(port, two());
    assert!(pump(&rig.window, 5000, || rig.seeded()));
    rig.remove_first();
    crate::kiosk::store(&rig.ctx, &rig.app, kiosk_locked(true));
    core.finish();
    pump(&rig.window, 1000, || false);
    assert!(!crate::router::media_state(&rig.ctx).indexing);
    assert_eq!(core.runs(), 0, "a locked device does not index");
    crate::kiosk::store(&rig.ctx, &rig.app, kiosk_unlocked());
    assert!(
        pump(&rig.window, 6000, || core.runs() == 1),
        "unlocked and idle, and the folder's games are still listed"
    );
}

/// A lock and the folder dialog: locked, its buttons do nothing.
#[test]
fn a_lock_closes_the_folder_dialogs() {
    let (l, port) = listener();
    let core = FakeCore::start(l);
    let rig = rig(port, two());
    assert!(pump(&rig.window, 5000, || rig.seeded()));
    crate::settings::enter(&rig.ctx, &rig.app, EntryMode::Fresh);
    crate::settings::open_page(&rig.ctx, &rig.app, SettingsPage::SetupFolders);
    pump(&rig.window, 300, || false);
    accept_row(&rig.ctx, &rig.app, "setupFolder");
    let overlays = rig.app.global::<crate::Overlays>();
    assert_eq!(overlays.get_dialog_kind(), DialogKind::SetupManageFolder);
    overlays.set_dialog_focus(1);
    crate::kiosk::store(&rig.ctx, &rig.app, kiosk_locked(true));
    crate::router::handle_action(&rig.ctx, &rig.app, "accept");
    pump(&rig.window, 1000, || false);
    assert!(!overlays.get_dialog_open());
    assert_eq!(rig.ctx.folders.folders().len(), 2);
    assert_eq!(core.runs(), 0);
}

/// Taking back the only folder is the user's doing, not lost access, also
/// while Core cannot look yet.
#[test]
fn removing_the_last_folder_is_not_lost_access() {
    let (l, port) = listener();
    drop(l);
    let rig = rig(port, vec![setup_folder(1, "ROMs")]);
    rig.remove_first();
    crate::settings::open_page(&rig.ctx, &rig.app, SettingsPage::DeviceSetup);
    let row = rig.row("pageSetupFolders");
    assert_ne!(row.value, "lost", "the user removed it");
}

/// A host that cannot give the folder back: the user is told.
#[test]
fn a_removal_that_fails_says_so() {
    let (l, port) = listener();
    let _core = FakeCore::start(l);
    let rig = rig(port, two());
    rig.ctx.folders.configure_remove(Arc::new(|_| false));
    assert!(pump(&rig.window, 5000, || rig.seeded()));
    rig.remove_first();
    pump(&rig.window, 300, || false);
    let row = rig.row("setupFolder");
    let overlays = rig.app.global::<crate::Overlays>();
    assert!(
        overlays.get_dialog_open() || row.value != "ready",
        "nothing on screen says the folder is still there because removing it failed"
    );
}

/// A restored start stands on the setup page (it is the persisted screen
/// once the first start opened it). Choosing the first folder there starts
/// the scan by itself, so the prompt to index must not open over it.
#[test]
fn the_first_folder_does_not_bring_the_index_prompt() {
    let (l, port) = listener();
    let core = FakeCore::start(l);
    let rig = rig(port, vec![]);
    let (ctx, app) = (&rig.ctx, &rig.app);
    {
        let mut shared = crate::router::lock(&ctx.shared);
        shared.systems.clear();
        shared.first_run_shown = false;
        shared.notice_ack = true;
        shared.version_warning_shown = true;
        shared.core_version_checked = true;
    }
    crate::settings::enter(ctx, app, EntryMode::Fresh);
    crate::settings::open_page(ctx, app, SettingsPage::DeviceSetup);
    assert!(pump(&rig.window, 5000, || rig.seeded()));
    pump(&rig.window, 300, || false);
    let overlays = app.global::<crate::Overlays>();
    assert!(!overlays.get_dialog_open());
    // What `Input::folder_list` does with the new folder, which the host
    // sends just before the picker's Saved.
    ctx.folders.set_folders(vec![setup_folder(1, "ROMs")]);
    crate::settings::refresh(ctx, app);
    crate::router::refresh_startup_notices(ctx, app);
    pump(&rig.window, 300, || false);
    assert!(
        !overlays.get_dialog_open(),
        "opened {:?} over the setup page",
        overlays.get_dialog_kind()
    );
    assert_eq!(core.runs(), 0);
}

/// The page takes the Hub only when nothing is open over it.
#[test]
fn the_page_does_not_open_under_a_menu() {
    let (l, port) = listener();
    let _core = FakeCore::start(l);
    let rig = rig(port, vec![]);
    let (ctx, app) = (&rig.ctx, &rig.app);
    {
        let mut shared = crate::router::lock(&ctx.shared);
        shared.systems.clear();
        shared.notice_ack = true;
        shared.version_warning_shown = true;
        shared.core_version_checked = true;
    }
    assert!(pump(&rig.window, 5000, || rig.seeded()));
    let overlays = app.global::<crate::Overlays>();
    crate::router::handle_action(ctx, app, "context_menu");
    pump(&rig.window, 300, || false);
    let menu = overlays.get_context_open();
    assert!(menu, "test needs the Hub's menu open");
    crate::router::lock(&ctx.shared).first_run_shown = false;
    crate::router::refresh_startup_notices(ctx, app);
    pump(&rig.window, 300, || false);
    let shell = app.global::<Shell>();
    assert!(
        !(overlays.get_context_open() && shell.get_active_screen() == Screen::Settings),
        "the Hub's menu is open over the setup page"
    );
}

/// A device with no folder still opens on the page when Core was busy (its
/// app list, a metadata run) as the start came up.
#[test]
fn a_busy_start_still_opens_the_page_once_idle() {
    let (l, port) = listener();
    let core = FakeCore::start(l);
    core.begin();
    let rig = rig(port, vec![]);
    let (ctx, app) = (&rig.ctx, &rig.app);
    {
        let mut shared = crate::router::lock(&ctx.shared);
        shared.systems.clear();
        shared.first_run_shown = false;
        shared.notice_ack = true;
        shared.version_warning_shown = true;
        shared.core_version_checked = true;
    }
    assert!(pump(&rig.window, 5000, || rig.seeded()));
    pump(&rig.window, 200, || false);
    core.finish();
    let shell = app.global::<Shell>();
    assert!(
        pump(&rig.window, 3000, || shell.get_active_screen()
            == Screen::Settings),
        "no folder, no games, and nothing asked for one"
    );
}

/// Choosing a folder again puts the new one in its place, with one run for
/// the two changes; choosing the very same folder keeps it.
#[test]
fn a_folder_chosen_again_replaces_the_old_one() {
    use crate::folder_picker::Reported;
    let (l, port) = listener();
    let core = FakeCore::start(l);
    let rig = rig(port, two());
    assert!(pump(&rig.window, 5000, || rig.seeded()));
    let choose_again = |now: Vec<zaparoo_app::device_setup::Folder>| {
        crate::settings::enter(&rig.ctx, &rig.app, EntryMode::Fresh);
        crate::settings::open_page(&rig.ctx, &rig.app, SettingsPage::SetupFolders);
        pump(&rig.window, 300, || false);
        accept_row(&rig.ctx, &rig.app, "setupFolder");
        crate::router::handle_action(&rig.ctx, &rig.app, "accept");
        rig.ctx.folders.set_folders(now);
        crate::device_setup::folder_reported(&rig.ctx, &rig.app, Reported::NewFolder);
    };
    let ids = || -> Vec<u32> { rig.ctx.folders.folders().iter().map(|f| f.id).collect() };

    choose_again(two());
    assert_eq!(ids(), [1, 2], "the same folder again");
    assert!(pump(&rig.window, 3000, || core.runs() == 1));
    core.finish();
    pump(&rig.window, 500, || false);

    let mut three = two();
    three.push(setup_folder(3, "New card"));
    choose_again(three);
    assert_eq!(ids(), [2, 3]);
    pump(&rig.window, 3000, || core.runs() > 2);
    assert_eq!(core.runs(), 2, "one run for both changes");
}

/// A scan still owed when the app closed starts with the next one.
#[test]
fn an_owed_scan_survives_a_restart() {
    let (l, port) = listener();
    let core = FakeCore::start(l);
    let rig = rig(port, two());
    crate::router::lock(&rig.ctx.shared)
        .persist
        .device_setup
        .folder_scan_owed = true;
    assert!(pump(&rig.window, 5000, || core.runs() == 1));
    pump(&rig.window, 500, || false);
    assert!(!crate::device_setup::scan_owed(&rig.ctx));
}

/// A folder changed after a request whose answer was lost gets a run of its
/// own: the one still going may have listed the folders before.
#[test]
fn a_change_after_a_lost_answer_is_still_scanned() {
    let (l, port) = listener();
    let core = FakeCore::start(l);
    let rig = rig(port, two());
    assert!(pump(&rig.window, 5000, || rig.seeded()));
    core.lose_next();
    rig.remove_first();
    assert!(pump(&rig.window, 3000, || core.runs() == 1));
    pump(&rig.window, 100, || false);
    rig.remove_first();
    assert!(pump(&rig.window, 15000, || {
        crate::router::media_state(&rig.ctx).indexing
    }));
    core.finish();
    assert!(pump(&rig.window, 6000, || core.runs() == 2));
}

/// The last folder's removal still to be scanned does not keep a device
/// without folders from the page.
#[test]
fn an_owed_removal_does_not_hide_the_page() {
    let (l, port) = listener();
    drop(l);
    let rig = rig(port, vec![]);
    {
        let mut shared = crate::router::lock(&rig.ctx.shared);
        shared.systems.clear();
        shared.persist.device_setup.folder_scan_owed = true;
    }
    crate::router::open_first_run(&rig.ctx, &rig.app);
    pump(&rig.window, 500, || false);
    assert_eq!(
        rig.app.global::<Shell>().get_active_screen(),
        Screen::Settings
    );
}

/// Closed before setup was done, the next start opens on the page again.
#[test]
fn an_unfinished_setup_starts_over_from_the_hub() {
    let (l, port) = listener();
    drop(l);
    let rig = rig(port, vec![]);
    crate::router::lock(&rig.ctx.shared).systems.clear();
    crate::router::open_first_run(&rig.ctx, &rig.app);
    pump(&rig.window, 500, || false);
    assert!(crate::device_setup::on_screen(&rig.app));
    let shared = crate::router::lock(&rig.ctx.shared);
    assert_eq!(shared.persist.active_screen, Screen::Hub.token());
}

/// Core answered before the frontend listened: an owed scan still starts.
#[test]
fn an_owed_scan_starts_when_core_was_quicker() {
    let (l, port) = listener();
    let core = FakeCore::start(l);
    let rig = rig_after(port, two(), |ctx| {
        crate::router::lock(&ctx.shared)
            .persist
            .device_setup
            .folder_scan_owed = true;
        let end = std::time::Instant::now() + Duration::from_secs(5);
        while !crate::router::media_state(ctx).seeded && std::time::Instant::now() < end {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(crate::router::media_state(ctx).seeded);
    });
    assert!(pump(&rig.window, 3000, || core.runs() == 1));
}

/// The page has a tile of its own in Settings. Its badge counts what is
/// newly wrong: looking clears it, and only something new brings it back.
#[test]
fn the_tile_counts_what_is_new_until_the_page_is_opened() {
    let (l, port) = listener();
    drop(l);
    let rig = rig(port, two());
    let (ctx, app) = (&rig.ctx, &rig.app);
    let hub_badge = || {
        let cells = app.global::<HubView>().get_cells();
        let tile = cells.iter().find(|c| c.label_key == "action:settings");
        tile.map(|c| c.badge)
    };
    {
        let mut shared = crate::router::lock(&ctx.shared);
        shared.hub.categories_loaded = true;
        shared.hub.layout.items = vec![hub_item("action", "settings")];
        shared.launchers = vec![zaparoo_core::media_types::LauncherInfo {
            id: "own".into(),
            system_id: "System00".into(),
            available: true,
            ..Default::default()
        }];
    }
    crate::hub::rebuild(ctx, app);
    let card = |readable: bool| {
        let mut folders = two();
        folders[1].readable = readable;
        ctx.folders.set_folders(folders);
        crate::device_setup::take_stock(ctx, app, false);
    };
    card(true);
    assert_eq!(hub_badge(), Some(0));
    card(false);
    assert_eq!(hub_badge(), Some(1), "Settings on the Hub passes it on");

    crate::settings::enter(ctx, app, EntryMode::Fresh);
    pump(&rig.window, 300, || false);
    let view = app.global::<crate::SettingsView>();
    let last = || {
        let cells = view.get_cells();
        let index = cells.row_count() - 1;
        let cell = cells.row_data(index);
        (index, cell.map(|c| (c.label_key.to_string(), c.badge)))
    };
    let (index, tile) = last();
    assert_eq!(tile, Some(("pageDeviceSetup".into(), 1)));

    let index = i32::try_from(index).unwrap_or_default();
    view.set_index(index);
    crate::router::handle_action(ctx, app, "accept");
    pump(&rig.window, 300, || false);
    assert_eq!(view.get_page(), SettingsPage::DeviceSetup);
    crate::router::handle_action(ctx, app, "cancel");
    pump(&rig.window, 300, || false);
    assert_eq!(
        (view.get_page(), view.get_index()),
        (SettingsPage::Root, index)
    );
    assert_eq!(last().1.map(|c| c.1), Some(0), "seen, though still wrong");
    card(false);
    assert_eq!(last().1.map(|c| c.1), Some(0));
    card(true);
    card(false);
    assert_eq!(
        last().1.map(|c| c.1),
        Some(1),
        "out again after it was back"
    );
}
