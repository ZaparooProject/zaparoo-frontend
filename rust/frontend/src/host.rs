// Zaparoo Frontend
// Copyright (c) 2026 Wizzo Pty Ltd and the Zaparoo Project contributors.
// SPDX-License-Identifier: LicenseRef-PolyForm-Noncommercial-1.0.0

//! Platform-neutral entry and input seam. The embedding host owns Slint backend
//! initialization, process logging, and framework lifecycle; this library owns UI.

use std::sync::Arc;

use slint::ComponentHandle;
pub use zaparoo_app::device_setup::Folder as HostFolder;
pub use zaparoo_app::folder_picker::State as FolderPickerState;
pub use zaparoo_app::image_picker::State as ImagePickerState;
pub use zaparoo_app::launcher_scan::State as LauncherScanState;
pub use zaparoo_core::platform_paths::HostPaths;
pub use zaparoo_core::transport::Transport;

pub use crate::log_upload::{LogUploader, UploadRequest};
pub use crate::sounds::SoundPlayer;
pub use crate::speech::{HostVoice, Spoken};

use crate::router::Ctx;
use crate::App;

#[derive(Debug)]
pub struct Options {
    pub paths: HostPaths,
    /// None waits for host readiness; never falls back to desktop localhost.
    pub core_transport: Option<Transport>,
    /// Posts the support bundle; `None` hides Settings > Upload log file.
    pub log_upload: Option<LogUploader>,
    /// Plays the menu sounds; `None` hides Settings > Appearance > Menu
    /// sounds.
    pub sounds: Option<SoundPlayer>,
    /// This start is a fresh one (the device just powered on, not a
    /// relaunch of the frontend): Settings > Profiles > Choose profile at
    /// startup may open on the profile picker.
    pub fresh_start: bool,
}

/// Start the real application on the host's initialized Slint thread.
/// Dropping the event loop releases this instance; paths remain process-stable.
pub fn run(options: &Options, ready: impl FnOnce(Input)) -> Result<(), slint::PlatformError> {
    zaparoo_core::platform_paths::install_host_paths(&options.paths)
        .map_err(|error| slint::PlatformError::Other(error.into()))?;
    crate::run_application(options, ready)
}

/// Semantic action vocabulary; framework key codes remain the host's concern.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Up,
    Down,
    Left,
    Right,
    Accept,
    Cancel,
    ContextMenu,
    PagePrev,
    PageNext,
    PageMenu,
}

impl Action {
    fn name(self) -> &'static str {
        use zaparoo_core::input_actions::actions;
        match self {
            Self::Up => actions::UP,
            Self::Down => actions::DOWN,
            Self::Left => actions::LEFT,
            Self::Right => actions::RIGHT,
            Self::Accept => actions::ACCEPT,
            Self::Cancel => actions::CANCEL,
            Self::ContextMenu => actions::CONTEXT_MENU,
            Self::PagePrev => actions::PAGE_PREV,
            Self::PageNext => actions::PAGE_NEXT,
            Self::PageMenu => actions::PAGE_MENU,
        }
    }
}

/// Host-owned Core startup phases, shown on the boot curtain until the
/// first catalog arrives. Platform error text never crosses this seam.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CorePhase {
    Connecting,
    Starting,
    /// Core is migrating its data before it can serve.
    Migrating,
    /// Core is serving; the library is loading.
    Ready,
    Reconnecting,
}

impl CorePhase {
    fn boot_status(self) -> crate::BootStatus {
        match self {
            Self::Connecting => crate::BootStatus::Connecting,
            Self::Starting => crate::BootStatus::Starting,
            Self::Migrating => crate::BootStatus::Migrating,
            Self::Ready => crate::BootStatus::Loading,
            Self::Reconnecting => crate::BootStatus::Reconnecting,
        }
    }
}

/// Weak window identity prevents callbacks for a destroyed instance from
/// dispatching into its replacement. Callers may retain this across threads.
#[derive(Clone)]
pub struct Input {
    ctx: Arc<Ctx>,
    app: slint::Weak<App>,
}

impl std::fmt::Debug for Input {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Input").finish_non_exhaustive()
    }
}

impl Input {
    pub(crate) fn new(ctx: &Arc<Ctx>, app: &App) -> Self {
        Self {
            ctx: ctx.clone(),
            app: app.as_weak(),
        }
    }

    /// Offer a host-owned picker; no platform handles or media paths enter Frontend.
    pub fn configure_folder_picker(
        &self,
        request: Arc<dyn Fn() -> bool + Send + Sync>,
    ) -> Result<(), slint::EventLoopError> {
        let ctx = self.ctx.clone();
        self.app.upgrade_in_event_loop(move |app| {
            ctx.folders.configure(request);
            crate::settings::refresh(&ctx, &app);
        })
    }

    /// Offer the host's voice for the screen reader, or withdraw it with
    /// `None`. Without one Settings > Screen reader, the first start's row
    /// and the shortcut are not there. The host says each [`Spoken`] in the
    /// language it names, and drops everything when told to stop.
    pub fn configure_speaker(&self, voice: Option<HostVoice>) -> Result<(), slint::EventLoopError> {
        let ctx = self.ctx.clone();
        self.app.upgrade_in_event_loop(move |app| {
            ctx.speech.configure(voice);
            crate::speech::apply(&ctx, &app);
            crate::settings::refresh(&ctx, &app);
            crate::first_start::voice_offered(&ctx, &app);
        })
    }

    /// Offer a host-owned image picker for Change icon… on a Hub tile. The
    /// host answers through `image_picker_result` with a readable absolute
    /// path, which the tile then names as its `icon`; making the file
    /// readable (a copy into the host's own storage, say) is the host's.
    pub fn configure_image_picker(
        &self,
        request: Arc<dyn Fn() -> bool + Send + Sync>,
    ) -> Result<(), slint::EventLoopError> {
        let ctx = self.ctx.clone();
        self.app.upgrade_in_event_loop(move |_app| {
            ctx.images.configure(request);
        })
    }

    /// The host picker's answer, ordered by revision. A stale revision, or
    /// an answer with no request open, is ignored.
    pub fn image_picker_result(
        &self,
        revision: u64,
        state: ImagePickerState,
    ) -> Result<(), slint::EventLoopError> {
        let ctx = self.ctx.clone();
        self.app.upgrade_in_event_loop(move |app| {
            crate::image_picker::answered(&ctx, &app, revision, state);
        })
    }

    pub fn image_picker_pending(&self) -> bool {
        self.ctx.images.pending()
    }

    /// Change icon… on the focused Hub tile, as its Options row runs it.
    pub fn request_image_picker(&self) -> Result<(), slint::EventLoopError> {
        let ctx = self.ctx.clone();
        self.app
            .upgrade_in_event_loop(move |app| crate::hub::change_focused_icon(&ctx, &app))
    }

    /// Offer a handoff to the system setting that lets the host measure
    /// foreground playtime exactly. Granting it stays the user's action in
    /// system settings.
    pub fn configure_playtime_access(
        &self,
        request: Arc<dyn Fn() -> bool + Send + Sync>,
    ) -> Result<(), slint::EventLoopError> {
        let ctx = self.ctx.clone();
        self.app.upgrade_in_event_loop(move |app| {
            ctx.playtime_access.configure(request);
            crate::settings::refresh(&ctx, &app);
        })
    }

    pub fn playtime_access_status(&self, granted: bool) -> Result<(), slint::EventLoopError> {
        let ctx = self.ctx.clone();
        self.app.upgrade_in_event_loop(move |app| {
            ctx.playtime_access.set_granted(granted);
            if granted {
                crate::device_setup::remember_playtime(&ctx, true);
            }
            crate::device_setup::take_stock(&ctx, &app, false);
            crate::settings::refresh(&ctx, &app);
        })
    }

    /// Offer a handoff to open a URL in the device's own browser, for a
    /// host with one and no separate device at hand to scan a code with.
    pub fn configure_open_url(
        &self,
        open: Arc<dyn Fn(&str) -> bool + Send + Sync>,
    ) -> Result<(), slint::EventLoopError> {
        let ctx = self.ctx.clone();
        self.app.upgrade_in_event_loop(move |_app| {
            ctx.open_url.configure(open);
        })
    }

    /// Offer an optional host-owned scan for installed launchers.
    pub fn configure_launcher_scan(
        &self,
        request: Arc<dyn Fn() -> bool + Send + Sync>,
    ) -> Result<(), slint::EventLoopError> {
        let ctx = self.ctx.clone();
        self.app.upgrade_in_event_loop(move |app| {
            ctx.launcher_scan.configure(request);
            crate::settings::refresh(&ctx, &app);
        })
    }

    pub fn launcher_scan_status(
        &self,
        revision: u64,
        state: LauncherScanState,
        detected: u16,
    ) -> Result<(), slint::EventLoopError> {
        let ctx = self.ctx.clone();
        self.app.upgrade_in_event_loop(move |app| {
            if ctx.launcher_scan.update(revision, state, detected) {
                crate::settings::refresh(&ctx, &app);
                if !matches!(state, LauncherScanState::Opening) {
                    crate::launchers::refresh(&ctx, &app);
                }
            }
        })
    }

    pub fn request_launcher_scan(&self) -> Result<(), slint::EventLoopError> {
        let ctx = self.ctx.clone();
        self.app
            .upgrade_in_event_loop(move |app| crate::launcher_scan::request(&ctx, &app))
    }

    /// Apply an ordered permission snapshot for this window only.
    pub fn folder_picker_status(
        &self,
        revision: u64,
        state: FolderPickerState,
        saved: u32,
    ) -> Result<(), slint::EventLoopError> {
        let ctx = self.ctx.clone();
        self.app.upgrade_in_event_loop(move |app| {
            let Some(reported) = ctx.folders.update(revision, state, saved) else {
                return;
            };
            crate::device_setup::folder_reported(&ctx, &app, reported);
            crate::device_setup::take_stock(&ctx, &app, false);
            crate::settings::refresh(&ctx, &app);
        })
    }

    /// The folders the user gave the host, by name, and whether each can be
    /// opened right now. After a change, sent before the
    /// `folder_picker_status` that reports it. `id` is any number the host can find the folder by
    /// again; neither a path nor a platform handle crosses here.
    pub fn folder_list(&self, folders: Vec<HostFolder>) -> Result<(), slint::EventLoopError> {
        let ctx = self.ctx.clone();
        self.app.upgrade_in_event_loop(move |app| {
            ctx.folders.set_folders(folders);
            crate::device_setup::take_stock(&ctx, &app, false);
            crate::settings::refresh(&ctx, &app);
            crate::router::refresh_startup_notices(&ctx, &app);
        })
    }

    /// Offer to give a folder back. The callback gets the `id` from
    /// `folder_list` and answers whether the folder is gone; the host then
    /// sends the new list.
    pub fn configure_folder_removal(
        &self,
        remove: Arc<dyn Fn(u32) -> bool + Send + Sync>,
    ) -> Result<(), slint::EventLoopError> {
        let ctx = self.ctx.clone();
        self.app.upgrade_in_event_loop(move |app| {
            ctx.folders.configure_remove(remove);
            crate::settings::refresh(&ctx, &app);
        })
    }

    /// Offer to make the host the device's home app. The platform asks the
    /// user; `home_screen_status` reports what holds afterwards.
    pub fn configure_home_screen(
        &self,
        request: Arc<dyn Fn() -> bool + Send + Sync>,
    ) -> Result<(), slint::EventLoopError> {
        let ctx = self.ctx.clone();
        self.app.upgrade_in_event_loop(move |app| {
            ctx.home_screen.configure(request);
            crate::settings::refresh(&ctx, &app);
        })
    }

    pub fn home_screen_status(&self, held: bool) -> Result<(), slint::EventLoopError> {
        let ctx = self.ctx.clone();
        self.app.upgrade_in_event_loop(move |app| {
            ctx.home_screen.set_held(held);
            crate::settings::refresh(&ctx, &app);
        })
    }

    pub fn folder_picker_pending(&self) -> bool {
        self.ctx.folders.status().2
    }

    pub fn folder_permission_count(&self) -> u32 {
        self.ctx.folders.status().1
    }

    pub fn folder_permission_revoked(&self) -> bool {
        self.ctx.folders.revoked()
    }

    /// Invoke the same guarded action as the Library settings row.
    pub fn request_folder_picker(&self) -> Result<(), slint::EventLoopError> {
        let ctx = self.ctx.clone();
        self.app
            .upgrade_in_event_loop(move |app| crate::folder_picker::request(&ctx, &app))
    }

    /// Replace the private endpoint only on this live window's event thread.
    pub fn set_core_transport(
        &self,
        transport: Option<Transport>,
    ) -> Result<(), slint::EventLoopError> {
        let ctx = self.ctx.clone();
        self.app.upgrade_in_event_loop(move |_| {
            let client = ctx.store.client();
            client.set_transport(transport);
            // The embedding host runs Core as this same app, so the thumbnail
            // paths a local Core names are this process's to open.
            crate::media_cache::configure_local_path(true, client.is_local());
        })
    }

    /// Initial navigation/paging presses routed by this window (not text or repeats).
    pub fn navigation_events(&self) -> u64 {
        crate::router::lock(&self.ctx.shared)
            .input
            .navigation_events()
    }

    /// Indexed systems represented by the live catalog (excludes launchable-only entries).
    pub fn indexed_system_count(&self) -> usize {
        let shared = crate::router::lock(&self.ctx.shared);
        zaparoo_core::systems_catalog::indexed_count(&shared.systems)
    }

    /// Show a Core startup phase on the boot curtain; ignored once boot completes.
    pub fn core_phase(&self, phase: CorePhase) -> Result<(), slint::EventLoopError> {
        let status = phase.boot_status();
        self.app.upgrade_in_event_loop(move |app| {
            let shell = app.global::<crate::Shell>();
            if !shell.get_boot_complete() {
                shell.set_boot_status(status);
            }
        })
    }

    pub fn core_connected(&self) -> bool {
        matches!(
            *self.ctx.store.client().connection.borrow(),
            zaparoo_core::client::ConnectionState::Connected
        )
    }

    /// Raw press/release only. Duplicate suppression and hold-repeat remain in
    /// the shared Rust input path, not in the host's framework key repeat.
    pub fn action(&self, action: Action, pressed: bool) -> Result<(), slint::EventLoopError> {
        let ctx = self.ctx.clone();
        self.app.upgrade_in_event_loop(move |app| {
            let name = action.name();
            let key = format!("host:{name}");
            if pressed {
                crate::router::window_shown();
                crate::input::gamepad_pressed(&ctx, &app, name, &key);
            } else {
                crate::input::gamepad_released(&ctx, &app, &key);
            }
        })
    }

    /// The host's own status bar is shown over the top of the window (an
    /// edge swipe revealing a hidden system bar, say). The header fades out
    /// of its way while it is shown, and returns when it hides.
    pub fn system_bar_shown(&self, shown: bool) -> Result<(), slint::EventLoopError> {
        self.app.upgrade_in_event_loop(move |app| {
            app.global::<crate::Shell>().set_system_bar_shown(shown);
        })
    }

    /// A host window regaining focus dismisses the saver and restarts its idle clock.
    pub fn activated(&self) -> Result<(), slint::EventLoopError> {
        let ctx = self.ctx.clone();
        self.app
            .upgrade_in_event_loop(move |app| crate::router::on_app_activated(&ctx, &app))
    }

    /// The host is hiding its window: drops the saver while there is still a
    /// surface to draw the screen under it on, and starts no other until
    /// [`Input::activated`] or an [`Input::action`] press. This is queued like every other call
    /// here, so call it when the host first learns of it (Android's pause, not
    /// its stop) and leave the event loop a frame before the surface goes.
    pub fn deactivated(&self) -> Result<(), slint::EventLoopError> {
        self.app
            .upgrade_in_event_loop(move |app| crate::router::on_app_deactivated(&app))
    }

    /// Focus loss retires held inputs so no repeat survives app switching.
    pub fn clear(&self) -> Result<(), slint::EventLoopError> {
        let ctx = self.ctx.clone();
        self.app
            .upgrade_in_event_loop(move |_| crate::input::stop_repeat(&ctx))
    }
}

/// The running window's cover cache, for [`trim_memory`]. Weak, so a
/// released window's cache is not kept alive by the host.
static MEDIA: std::sync::Mutex<std::sync::Weak<crate::media_cache::MediaCache>> =
    std::sync::Mutex::new(std::sync::Weak::new());

static LOGOS: std::sync::Mutex<std::sync::Weak<crate::system_logos::Logos>> =
    std::sync::Mutex::new(std::sync::Weak::new());

pub(crate) fn register_media(
    media: &Arc<crate::media_cache::MediaCache>,
    logos: &Arc<crate::system_logos::Logos>,
) {
    *MEDIA
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = Arc::downgrade(media);
    *LOGOS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = Arc::downgrade(logos);
}

/// The system asked the app to use less memory (the window is hidden or
/// memory is short): drop every decoded cover. Tiles already on screen
/// keep their own copy; anything else is fetched again when it is next
/// shown. Safe from any thread; a no-op before the first window.
pub fn trim_memory() {
    let logos = LOGOS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .upgrade();
    if let Some(logos) = logos {
        logos.clear();
        TRIMMED.store(true, std::sync::atomic::Ordering::Release);
    }
    let media = MEDIA
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .upgrade();
    if let Some(media) = media {
        media.clear_decoded();
        // Screens request art only while they resolve their tiles, so the
        // next activation must re-resolve them or the art never returns.
        TRIMMED.store(true, std::sync::atomic::Ordering::Release);
    }
}

/// Decoded art was dropped while the window was away.
static TRIMMED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// True once after [`trim_memory`] dropped decoded art.
pub(crate) fn take_trimmed() -> bool {
    TRIMMED.swap(false, std::sync::atomic::Ordering::AcqRel)
}

pub use crate::perf::Hooks as PerfHooks;

/// Timing milestones for the host to stamp with its own clock. Install
/// once per process, before [`run`]; later calls are ignored.
pub fn install_perf(hooks: PerfHooks) {
    crate::perf::install(hooks);
}

/// The host gave the running window a new native surface (after another
/// app held the screen). Safe from any thread.
pub fn window_renewed() {
    crate::perf::window_renewed();
}

/// The pad now driving the UI, by the name its driver reports, or `None`
/// when no pad is connected. Updates the help bar's glyphs and returns the
/// actions for the pad's labelled A, B, X and Y buttons, so a host that
/// reads buttons by label binds options and view to the faces the bar
/// draws: options on the top face, view on the left. Device-level, so it
/// may run before any window exists. Safe from any thread.
pub fn controller(name: Option<&str>) -> [Action; 4] {
    use zaparoo_core::controller_report::{self, ControllerGlyphs};
    let face_action = |face: &str| {
        if face == "FaceNorth" {
            Action::ContextMenu
        } else {
            Action::PageMenu
        }
    };
    let Some(name) = name else {
        controller_report::publish(None);
        return [
            Action::Accept,
            Action::Cancel,
            Action::PageMenu,
            Action::ContextMenu,
        ];
    };
    let faces = controller_report::labelled_faces(name);
    controller_report::publish(Some(ControllerGlyphs {
        layout: controller_report::style_for_device_name(name),
        accept_button: faces.a,
        cancel_button: faces.b,
    }));
    [
        Action::Accept,
        Action::Cancel,
        face_action(faces.x),
        face_action(faces.y),
    ]
}

#[cfg(test)]
#[allow(
    clippy::expect_used,
    reason = "a failed test thread should fail the test"
)]
mod tests {
    use super::*;

    #[test]
    fn trim_memory_drops_decoded_covers_and_logos() {
        trim_memory();
        let media = crate::media_cache::MediaCache::new();
        let logos = crate::system_logos::Logos::new();
        register_media(&media, &logos);
        let logo = logos
            .key(
                "SNES",
                "SNES",
                false,
                zaparoo_app::logo_cache::Bounds::new(128, 64),
            )
            .expect("logo");
        logos.request([logo]);
        logos.prepare_queued();
        assert!(logos.get(&logo).is_some());
        let key = crate::media_cache::MediaKey {
            media_id: Some(1),
            system: "SNES".into(),
            path: "/a".into(),
            max_size: 256,
            fit: zaparoo_app::covers::Fit::SOURCE,
            folder: false,
            image_type: None,
            prefer: None,
        };
        media.seed(
            key.clone(),
            crate::media_cache::DecodedImage {
                buffer: slint::SharedPixelBuffer::new(2, 2),
            },
        );
        let _ = take_trimmed();
        let other_thread = std::thread::spawn(trim_memory);
        other_thread.join().expect("trim thread");
        assert!(!media.is_cached(&key));
        assert!(logos.get(&logo).is_none());
        // The next activation must re-resolve the screens, once.
        assert!(take_trimmed());
        assert!(!take_trimmed());
        drop(media);
        drop(logos);
        trim_memory();
        assert!(!take_trimmed(), "nothing was dropped without a cache");
    }
}

#[cfg(test)]
#[path = "host_folder_tests.rs"]
mod folder_tests;
