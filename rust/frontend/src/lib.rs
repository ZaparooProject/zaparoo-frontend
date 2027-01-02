// Zaparoo Frontend
// Copyright (c) 2026 Wizzo Pty Ltd and the Zaparoo Project contributors.
// SPDX-License-Identifier: LicenseRef-PolyForm-Noncommercial-1.0.0
//
// Shared Frontend application. Init sequence: config, logger, tokio runtime,
// `Client`, `Store`, persisted state, then the UI. The `zaparoo-core`
// data layer owns the Core connection and caches; watch channels project
// into Slint properties via `upgrade_in_event_loop`.

use crate::navigation::EntryMode;

mod about;
mod actions;
mod add_to_deck;
mod aquarium_assets;
mod artwork;
mod background;
mod blank_token;
mod brand;
mod browse_filter;
mod browse_motion;
mod card_write;
mod context_page;
mod controllers;
mod core_settings;
mod core_ui;
mod cover_fade;
mod cover_sources;
#[cfg_attr(
    not(feature = "mister"),
    allow(dead_code, reason = "only the MiSTer build places its threads")
)]
mod cpu;
mod credits;
mod cue;
#[cfg(not(feature = "hosted"))]
mod curl;
mod customization;
mod deck_filter;
mod decks;
mod device_hud;
mod device_setup;
mod discs;
mod display;
#[cfg_attr(
    not(feature = "mister"),
    allow(dead_code, reason = "only a MiSTer start has settings to go back to")
)]
mod display_revert;
mod drs;
#[cfg(feature = "mister")]
mod dual_head;
#[cfg(all(test, any(feature = "mister", feature = "hosted")))]
#[cfg_attr(
    not(feature = "mister"),
    allow(dead_code, reason = "the host tests use only part of it")
)]
mod fake_core;
mod file_browser;
mod first_start;
mod folder_motion;
mod folder_picker;
mod fonts;
#[cfg(any(feature = "mister", test))]
mod frame_transition;
mod game_edit;
mod game_info;
mod game_info_data;
mod game_picker;
mod gamepad;
mod games;
mod gamescope;
mod glyphs;
mod home_screen;
#[cfg(feature = "hosted")]
pub mod host;
mod hub;
mod hub_covers;
mod hub_items;
mod hub_refresh;
mod image_picker;
mod input;
mod keyboard;
mod kiosk;
#[cfg(feature = "kms")]
mod kms;
mod latch_protocol;
mod launcher_prefs;
mod launcher_scan;
mod launchers;
mod log_upload;
mod manual;
mod mappings;
mod media_cache;
mod media_setup;
#[cfg(feature = "mister")]
mod mister;
mod music;
mod music_layout;
mod navigation;
mod online;
mod online_list;
mod open_url;
mod page_bar;
mod page_motion;
mod pairing;
#[cfg_attr(
    not(feature = "hosted"),
    allow(
        dead_code,
        reason = "only an embedding host installs timing hooks; standalone builds keep the no-op calls"
    )
)]
mod perf;
mod pin;
mod playtime;
mod playtime_access;
mod power;
mod profile_picker;
mod qr;
mod ra_login;
mod rename;
mod retro_achievements;
// Route motion has to be checked by rendering, and that needs the
// software renderer, which only the MiSTer feature set links.
mod press_feedback;
#[cfg(all(test, feature = "mister"))]
mod route_motion;
mod router;
mod scoped_task;
mod screensaver;
mod screensaver_scene;
mod search;
mod settings;
mod showcase;
mod similar;
mod sizing;
mod sounds;
mod speech;
#[cfg(test)]
mod spoken_coverage;
mod stand_in;
mod start_screen;
mod state_types;
mod status;
mod steam;
mod steam_host;
mod system_logos;
mod systems;
mod tag_utils;
mod tate;
mod theme;
mod title_versions;
mod token_inspector;
mod update;
mod user_lists;
mod view_model;

#[cfg(any(
    all(feature = "desktop", feature = "mister"),
    all(feature = "kms", any(feature = "desktop", feature = "mister")),
    all(
        feature = "hosted",
        any(feature = "desktop", feature = "kms", feature = "mister")
    )
))]
compile_error!("enable exactly one of desktop, kms, mister, or hosted");
#[cfg(not(any(
    feature = "desktop",
    feature = "kms",
    feature = "mister",
    feature = "hosted"
)))]
compile_error!("enable exactly one of desktop, kms, mister, or hosted");

// The generated component code does not follow the workspace's
// warn-level style lints; scope the allowances to the macro output.
#[allow(
    unused_qualifications,
    missing_debug_implementations,
    clippy::pedantic,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::todo,
    clippy::unimplemented,
    clippy::undocumented_unsafe_blocks,
    reason = "slint-generated code"
)]
mod generated {
    slint::include_modules!();
}
pub use generated::*;

use router::{lock, Ctx, Shared};
use slint::{ComponentHandle, SharedString};
use std::sync::atomic::{AtomicU64, AtomicU8, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use zaparoo_core::client::{Client, ConnectionState};
use zaparoo_core::endpoints::catalog::CatalogEndpoint;
use zaparoo_core::persist;
use zaparoo_core::platform_paths;
use zaparoo_core::remote_resource::ResourceStatus;
use zaparoo_core::store::Store;
use zaparoo_core::systems_catalog::CatalogData;

/// Categories Core surfaces but the frontend doesn't expose. User-hidden
/// categories are a separate, durable preference (`hidden_categories` in
/// the router state).
const HIDDEN_CATEGORIES: &[&str] = &["Media"];

/// Desktop window size when the config asks for none. `MiSTer` and the CRT
/// canvas take their raster from the presenter, and a fullscreen window
/// takes its size from the compositor, so this covers only the plain
/// windowed case.
const DESKTOP_WINDOW_SIZE: (u32, u32) = (1280, 720);

/// CRT canvas raster for desktop `--crt`. Mirrors `mister::OUTPUT_SIZE`
/// so `output_size()` can lock the layout to CRT dimensions when the
/// desktop window is integer-scaled larger than the native canvas.
#[cfg(not(feature = "mister"))]
static DESKTOP_CRT_SIZE: std::sync::OnceLock<(u32, u32)> = std::sync::OnceLock::new();

/// Physical output raster when a `MiSTer` presenter owns the screen,
/// or the CRT canvas raster on desktop `--crt`; `None` on a plain
/// desktop window. Under dynamic resolution the Slint window is
/// smaller than the output while things move, so anything that must
/// stay stable across res switches (grid shapes, cover tiers) reads
/// this instead of the window size.
pub(crate) fn output_size() -> Option<(u32, u32)> {
    #[cfg(feature = "mister")]
    {
        mister::OUTPUT_SIZE.get().copied()
    }
    #[cfg(not(feature = "mister"))]
    {
        DESKTOP_CRT_SIZE.get().copied()
    }
}

const EXIT_NONE: u8 = 0;
const EXIT_RESTART: u8 = 1;
const EXIT_MAIN_RELOAD: u8 = 2;
static EXIT_ACTION: AtomicU8 = AtomicU8::new(EXIT_NONE);

/// Quit the Slint loop, then exec this binary again after the runtime
/// and presenter have shut down. Used by restart-applied HDMI settings.
pub(crate) fn request_restart() {
    #[cfg(feature = "mister")]
    if mister::lease::managed() {
        request_main_reload();
        return;
    }
    EXIT_ACTION.store(EXIT_RESTART, Ordering::SeqCst);
    let _ = slint::quit_event_loop();
}

/// Select the bundled translation for the Language setting. `auto` (or an
/// empty value) follows the process locale; anything else is tried as
/// given and then by its language part, so `de_AT` still lands on the `de`
/// catalog. English is the source text, so no bundled match means English.
/// The Han fallback faces follow the same language.
/// Safe to call again when the setting changes: Slint re-evaluates every
/// `@tr` binding.
pub(crate) fn apply_language(setting: &str) {
    let setting = setting.trim();
    let auto = setting.is_empty() || setting.eq_ignore_ascii_case("auto");
    let requested = if auto {
        system_locale()
    } else {
        setting.to_string()
    };
    let requested = requested.replace('-', "_");
    for candidate in zaparoo_app::settings::catalog_candidates(&requested) {
        if !candidate.is_empty() && slint::select_bundled_translation(candidate).is_ok() {
            fonts::set_han_preference(candidate);
            tracing::info!(language = candidate, setting, "translation selected");
            return;
        }
    }
    let _ = slint::select_bundled_translation("");
    fonts::set_han_preference(&requested);
    tracing::info!(setting, "translation: English (no bundled catalog matched)");
}

/// The locale the environment declares, as a plain `ll_CC` tag, or empty.
fn system_locale() -> String {
    ["LC_ALL", "LC_MESSAGES", "LANG"]
        .iter()
        .filter_map(|key| std::env::var(key).ok())
        .find(|value| !value.is_empty() && value != "C" && value != "POSIX")
        .map(|value| value.split('.').next().unwrap_or_default().to_string())
        .unwrap_or_default()
}

/// Run a test in the source language whatever the host's locale is: `auto`
/// settings, the region they imply and Slint's own choice of translation all
/// read these. Call it before building an `App` or reading a setting.
#[cfg(test)]
pub(crate) fn clear_host_locale() {
    for key in ["LANGUAGE", "LC_ALL", "LC_MESSAGES", "LANG"] {
        std::env::remove_var(key);
    }
}

/// Ask patched `Main_MiSTer` to re-read the CRT state file, reconfigure
/// fb geometry, and respawn us. Exit 42 is its reserved reload code.
pub(crate) fn request_main_reload() {
    EXIT_ACTION.store(EXIT_MAIN_RELOAD, Ordering::SeqCst);
    let _ = slint::quit_event_loop();
}

/// Set for the process a restart hands over to, so it can tell itself from
/// one the user started.
#[cfg(not(feature = "hosted"))]
const RESTARTED_ENV: &str = "ZAPAROO_RESTARTED";

#[cfg(not(feature = "hosted"))]
fn restart_current_process() -> Result<(), slint::PlatformError> {
    use std::os::unix::process::CommandExt as _;
    let exe = std::env::current_exe()
        .map_err(|e| slint::PlatformError::Other(format!("current executable: {e}")))?;
    let args: Vec<std::ffi::OsString> = std::env::args_os().skip(1).collect();
    let error = std::process::Command::new(exe)
        .args(args)
        .env(RESTARTED_ENV, "1")
        .exec();
    Err(slint::PlatformError::Other(format!(
        "restart frontend: {error}"
    )))
}

/// Apply a calibration nudge to the live DDR presenter. Desktop keeps
/// only the UI state; the next launch reads persisted offsets.
pub(crate) fn set_live_crt_offsets(h_offset: i32, v_offset: i32) {
    #[cfg(feature = "mister")]
    mister::set_crt_offsets(h_offset, v_offset);
    #[cfg(not(feature = "mister"))]
    let _ = (h_offset, v_offset);
}

/// Apply a calibration width nudge to the live DDR presenter (word2
/// analog H size). Desktop keeps only the UI state, same as offsets.
pub(crate) fn set_live_crt_h_size(h_size: i32) {
    #[cfg(feature = "mister")]
    mister::set_crt_h_size(h_size);
    #[cfg(not(feature = "mister"))]
    let _ = h_size;
}

pub(crate) fn set_live_orientation(app: &App, value: Orientation, framebuffer_size: (u32, u32)) {
    #[cfg(feature = "mister")]
    {
        let _ = (app, framebuffer_size);
        mister::set_orientation(value);
    }
    #[cfg(not(feature = "mister"))]
    {
        let (w, h) = if matches!(value, Orientation::Cw | Orientation::Ccw) {
            (framebuffer_size.1, framebuffer_size.0)
        } else {
            framebuffer_size
        };
        app.window()
            .set_size(slint::LogicalSize::new(w as f32, h as f32));
    }
}

/// The background and header logo rows of `[settings]`.
fn merge_image_settings(s: &mut persist::SettingsState, c: &zaparoo_core::config::SettingsConfig) {
    if let Some(v) = &c.background_image {
        s.background_image.clone_from(v);
    }
    if let Some(v) = &c.game_background {
        s.game_background.clone_from(v);
    }
    s.background_blur = c.background_blur.unwrap_or(s.background_blur);
    s.background_dim = c.background_dim.unwrap_or(s.background_dim);
    if let Some(v) = &c.background_list_style {
        s.background_list_style.clone_from(v);
    }
    if let Some(v) = &c.header_logo {
        s.header_logo.clone_from(v);
    }
    if let Some(v) = &c.header_logo_image {
        s.header_logo_image.clone_from(v);
    }
}

/// An install that hid its header logo before the screensaver had a
/// Bouncing choice saw a bouncing clock; keep showing it one. True when the
/// choice changed and wants saving.
fn migrate_screensaver(s: &mut persist::SettingsState) -> bool {
    match zaparoo_app::screensaver::migrate(&s.screensaver_bouncing, &s.header_logo) {
        Some(token) => {
            s.screensaver_bouncing = token.to_string();
            true
        }
        None => false,
    }
}

/// Merge frontend.toml's durable settings over the tmpfs state snapshot;
/// the config file wins at startup.
#[allow(
    clippy::too_many_lines,
    reason = "one line or more per mirrored setting"
)]
fn merge_config_settings(
    persisted: &mut persist::PersistedState,
    config: &zaparoo_core::config::Config,
) {
    let s = &mut persisted.settings;
    s.resolution = if config.video_explicit {
        format!("{}x{}", config.video_width, config.video_height)
    } else {
        String::new()
    };
    // An empty override is `auto`, which is also what a lost snapshot holds.
    if !config.language.is_empty() {
        s.language.clone_from(&config.language);
    }
    s.debug_logging = config.debug_logging;
    let c = &config.settings;
    if let Some(v) = &c.interface_profile {
        s.interface_profile.clone_from(v);
    }
    if let Some(v) = &c.color_scheme {
        s.color_scheme.clone_from(v);
    }
    if let Some(v) = &c.color_intensity {
        s.color_intensity.clone_from(v);
    }
    if let Some(v) = &c.metadata_scraper {
        s.metadata_scraper.clone_from(v);
    }
    if let Some(v) = &c.favorites_grouping {
        s.favorites_grouping.clone_from(v);
    }
    s.swap_confirm_cancel = c.swap_confirm_cancel.unwrap_or(s.swap_confirm_cancel);
    s.swap_options_view = c.swap_options_view.unwrap_or(s.swap_options_view);
    if let Some(v) = &c.orientation {
        s.orientation = if matches!(v.as_str(), "cw" | "ccw") {
            v.clone()
        } else {
            "horizontal".to_string()
        };
    }
    s.vertical_games_only = c.vertical_games_only.unwrap_or(s.vertical_games_only);
    if let Some(v) = &c.clock_format {
        s.clock_format.clone_from(v);
    }
    if let Some(v) = &c.games_browse_layout {
        s.games_browse_layout = zaparoo_app::settings::games_layout(v).to_string();
    }
    if let Some(v) = &c.systems_browse_layout {
        s.systems_browse_layout = match v.as_str() {
            "list" | "list-only" => v.clone(),
            _ => "grid".to_string(),
        };
    }
    if let Some(v) = &c.system_logo_style {
        s.system_logo_style.clone_from(v);
    }
    if let Some(v) = &c.button_layout {
        s.button_layout.clone_from(v);
    }
    s.mouse_enabled = c.mouse_enabled.unwrap_or(s.mouse_enabled);
    s.reduce_motion = c.reduce_motion.unwrap_or(s.reduce_motion);
    if let Some(v) = &c.menu_sounds {
        s.menu_sounds.clone_from(v);
    }
    s.screen_reader = c.screen_reader.unwrap_or(s.screen_reader);
    for (saved, setting) in [
        (&c.speech_speed, &mut s.speech_speed),
        (&c.speech_pitch, &mut s.speech_pitch),
        (&c.speech_volume, &mut s.speech_volume),
        (&c.speech_detail, &mut s.speech_detail),
    ] {
        if let Some(v) = saved {
            setting.clone_from(v);
        }
    }
    s.choose_profile_at_startup = c
        .choose_profile_at_startup
        .unwrap_or(s.choose_profile_at_startup);
    s.show_menu_row = c.show_menu_row.unwrap_or(s.show_menu_row);
    s.show_help_bar = c.show_help_bar.unwrap_or(s.show_help_bar);
    merge_image_settings(s, c);
    merge_screensaver_settings(s, c);
    if let Some(v) = &c.media_image_type {
        s.media_image_type.clone_from(v);
    }
    s.show_hidden = c.show_hidden.unwrap_or(s.show_hidden);
    s.show_original_filenames = c
        .show_original_filenames
        .unwrap_or(s.show_original_filenames);
    s.show_tags = c.show_tags.unwrap_or(s.show_tags);
    s.music_track_name = c.music_track_name.unwrap_or(s.music_track_name);
    s.music_visualizer = c.music_visualizer.unwrap_or(s.music_visualizer);
    if let Some(v) = &c.music_visualizer_style {
        s.music_visualizer_style.clone_from(v);
    }
    if let Some(v) = &c.list_left_right {
        s.list_left_right.clone_from(v);
    }
    if let Some(v) = &c.detail_pane_side {
        s.detail_pane_side.clone_from(v);
    }
    if let Some(v) = &c.detail_pane_side_portrait {
        s.detail_pane_side_portrait.clone_from(v);
    }
    if let Some(v) = &c.hub_tile_size {
        s.hub_tile_size.clone_from(v);
    }
    if let Some(v) = &c.grid_tile_size {
        s.grid_tile_size.clone_from(v);
    }
    if let Some(v) = &c.start_screen {
        s.start_screen.clone_from(v);
    }
    if let Some(v) = &c.region {
        s.region.clone_from(v);
    }
    s.mister_names = c.mister_names.unwrap_or(s.mister_names);
    if let Some(v) = &c.crt_video_standard {
        s.crt_video_standard = zaparoo_core::config::normalize_crt_video_standard(v).to_string();
    }
    if let Some(v) = &c.crt_aspect {
        s.crt_aspect = zaparoo_core::config::normalize_crt_aspect(v).to_string();
    }
    let (h, v) = zaparoo_core::config::clamp_crt_offsets(
        c.crt_h_offset.unwrap_or(s.crt_h_offset),
        c.crt_v_offset.unwrap_or(s.crt_v_offset),
    );
    s.crt_h_offset = h;
    s.crt_v_offset = v;
    s.crt_h_size = zaparoo_core::config::clamp_crt_h_size(c.crt_h_size.unwrap_or(s.crt_h_size));
    let margins = zaparoo_core::config::CrtMargins::new(
        c.crt_margin_h.unwrap_or(s.crt_margin_h),
        c.crt_margin_v.unwrap_or(s.crt_margin_v),
    );
    s.crt_margin_h = margins.h;
    s.crt_margin_v = margins.v;
    merge_list_views(persisted, c);
}

/// The screensaver's choices.
fn merge_screensaver_settings(
    s: &mut persist::SettingsState,
    c: &zaparoo_core::config::SettingsConfig,
) {
    if let Some(v) = &c.screensaver_timeout {
        s.screensaver_timeout.clone_from(v);
    }
    if let Some(v) = &c.screensaver_style {
        s.screensaver_style.clone_from(v);
    }
    if let Some(v) = &c.screensaver_bouncing {
        s.screensaver_bouncing.clone_from(v);
    }
    if let Some(v) = &c.screensaver_games {
        s.screensaver_games.clone_from(v);
    }
    if let Some(v) = &c.screensaver_artwork {
        s.screensaver_artwork.clone_from(v);
    }
}

/// The order of a category's systems the user chose; A to Z without one.
fn systems_sort(config: &zaparoo_core::config::Config) -> zaparoo_app::systems::SystemSort {
    config
        .settings
        .systems_sort
        .as_deref()
        .and_then(zaparoo_app::systems::SystemSort::from_token)
        .unwrap_or_default()
}

/// The other lists' order and grouping, which only the config keeps.
fn merge_list_views(
    persisted: &mut persist::PersistedState,
    c: &zaparoo_core::config::SettingsConfig,
) {
    let lists = &mut persisted.lists;
    for (list, sort, grouping) in [
        (&mut lists.liked, &c.liked_sort, &c.liked_grouping),
        (
            &mut lists.play_later,
            &c.play_later_sort,
            &c.play_later_grouping,
        ),
        (&mut lists.disliked, &c.disliked_sort, &c.disliked_grouping),
    ] {
        list.sort = sort.clone().unwrap_or_default();
        list.grouping = grouping.clone().unwrap_or_default();
    }
    persisted.top_played.grouping = c.top_played_grouping.clone().unwrap_or_default();
    persisted.hub.deck_filter = c.deck_filter.clone().unwrap_or_default();
}

/// Runtimes that present like a console rather than a desktop: held in
/// the hand, owning the whole screen, driven by a pad. This is what the
/// machine *is*, so it never changes while we run, and it decides the
/// fullscreen default.
pub(crate) fn handheld_runtime() -> bool {
    zaparoo_core::runtime::current().is_steam_os()
}

/// Whether the screen being painted right now is one held in the hand.
/// This is what the `device` interface profile follows, and unlike
/// [`handheld_runtime`] it changes underneath us: a Steam Deck put on a
/// dock is a lean-back device until it is picked back up.
pub(crate) fn handheld_output() -> bool {
    zaparoo_core::display_class::current().is_handheld()
}

/// Resolve `interfaceProfile` against the output in front of the user and
/// push it. Called at seed and again on every scene change, because the
/// answer moves with the dock rather than with the binary.
pub(crate) fn apply_interface_profile(app: &App, setting: &str) {
    app.global::<Sizing>().set_handheld(
        zaparoo_app::sizing::InterfaceProfile::resolve(setting, handheld_output())
            == zaparoo_app::sizing::InterfaceProfile::Handheld,
    );
}

/// Pin logical pixels to physical ones before the window exists.
///
/// Slint's winit backend derives a scale factor from the display's
/// reported DPI. On a Steam Deck's panel that lands at 2.17, so a
/// 1280x800 output becomes a 591x369 logical scene: the whole UI drops
/// into the 240p tier and every rasterized glyph is drawn at logical
/// size and then upscaled by more than two.
///
/// This frontend sizes itself from the real framebuffer on purpose,
/// which is what the resolution tiers in `zaparoo_app::sizing` are, so
/// the two units have to stay the same thing. `MiSTer` never had the
/// question: it owns the framebuffer outright.
///
/// An explicit `SLINT_SCALE_FACTOR` still wins, so a high-density desktop
/// display can ask for the old behavior for one run.
#[cfg(any(feature = "desktop", feature = "kms"))]
fn pin_logical_pixels_to_physical() {
    const VAR: &str = "SLINT_SCALE_FACTOR";
    if std::env::var_os(VAR).is_none() {
        // Desktop CRT preview: integer-scale the native CRT canvas so
        // layout, fonts, and images all scale uniformly instead of the
        // window recalculating against its actual pixel dimensions.
        let crt = std::env::args().any(|a| a == "--crt");
        std::env::set_var(VAR, if crt { "3" } else { "1" });
    }
}

/// Fullscreen is a desktop-only request. `MiSTer` owns the framebuffer
/// outright and the CRT canvas is a fixed raster, so neither takes a window
/// hint. `[video] fullscreen` and `--fullscreen` both ask for it;
/// `--windowed` is the escape hatch for a config that leaves it on. An
/// absent config key is not a `false`: `default_on` decides, so a handheld
/// runtime comes up fullscreen without anyone writing a config file.
fn fullscreen_requested(
    config_fullscreen: Option<bool>,
    default_on: bool,
    crt: bool,
    args: &[String],
) -> bool {
    if cfg!(feature = "mister") || crt {
        return false;
    }
    // The display itself is the only window there is.
    if cfg!(feature = "kms") {
        return true;
    }
    let configured = config_fullscreen.unwrap_or(default_on);
    (configured || args.iter().any(|a| a == "--fullscreen"))
        && !args.iter().any(|a| a == "--windowed")
}

pub(crate) use sizing::scene_size;

/// The effects `ZAPAROO_MOTION` turns off for this run. Read once: a
/// comma-separated list of `zoom`, `cover-fade`, `rail`, `slides` and
/// `clock`; unset or empty leaves every effect on.
pub(crate) fn motion_test() -> zaparoo_app::motion_test::Disabled {
    static DISABLED: std::sync::OnceLock<zaparoo_app::motion_test::Disabled> =
        std::sync::OnceLock::new();
    *DISABLED.get_or_init(|| {
        let value = std::env::var("ZAPAROO_MOTION").unwrap_or_default();
        let (disabled, unknown) = zaparoo_app::motion_test::Disabled::parse(&value);
        if !unknown.is_empty() {
            tracing::warn!(?unknown, "ZAPAROO_MOTION names no such effect; ignored");
        }
        if disabled != zaparoo_app::motion_test::Disabled::default() {
            tracing::info!(?disabled, "ZAPAROO_MOTION turned motion effects off");
        }
        disabled
    })
}

/// CRT/bitmap-font and orientation seeding shared by both platforms.
fn seed_display_globals(
    app: &App,
    persisted: &persist::PersistedState,
    visual_crt: bool,
    crt_enabled: bool,
    framebuffer_size: (u32, u32),
    motion_off: zaparoo_app::motion_test::Disabled,
    presenter_fades: bool,
) {
    app.global::<Theme>().set_crt(visual_crt);
    app.global::<Sizing>().set_crt(visual_crt);
    sizing::set_crt_margins(
        app,
        zaparoo_core::config::CrtMargins::new(
            persisted.settings.crt_margin_h,
            persisted.settings.crt_margin_v,
        ),
    );
    let orientation = Orientation::try_from(persisted.settings.orientation.as_str())
        .unwrap_or(Orientation::Horizontal);
    let rotated = orientation != Orientation::Horizontal;
    app.global::<Sizing>().set_swap_axes(rotated);
    app.global::<Shell>().set_orientation(orientation);
    showcase::set_games_layout(app, &persisted.settings.games_browse_layout);
    app.global::<TouchInput>()
        .set_available(cfg!(not(feature = "mister")));
    app.global::<Shell>()
        .set_detail_pane_side(state_types::pane_side(games::detail_pane_side(
            &persisted.settings,
        )));
    app.global::<Shell>().set_systems_list_layout(matches!(
        persisted.settings.systems_browse_layout.as_str(),
        "list" | "list-only"
    ));
    app.global::<Shell>()
        .set_systems_list_only(persisted.settings.systems_browse_layout == "list-only");
    apply_interface_profile(app, &persisted.settings.interface_profile);
    app.global::<Sizing>()
        .set_menu_row_enabled(persisted.settings.show_menu_row);
    app.global::<Sizing>()
        .set_help_bar_enabled(persisted.settings.show_help_bar);
    app.global::<Sizing>()
        .set_hub_tile_size(state_types::tile_size(&persisted.settings.hub_tile_size));
    app.global::<Sizing>()
        .set_grid_tile_size(state_types::tile_size(&persisted.settings.grid_tile_size));
    let embedded = cfg!(feature = "mister");
    let motion = app.global::<Motion>();
    motion.set_enabled(display::motion_enabled(
        persisted.settings.reduce_motion,
        embedded,
        visual_crt,
        framebuffer_size.1,
    ));
    // The software renderer has no transform support, so a focused tile
    // grows there by its real geometry instead. Say so once, here, rather
    // than letting each consumer guess.
    motion.set_zoom_by_size(embedded);
    // The software-rendered build runs the same motion as the GPU one.
    // `ZAPAROO_MOTION` turns an effect back off for one run, and each one
    // named gets the value that cuts it: a tile that does not grow, so the
    // grid reserves no clip headroom and the context menu cuts its scrim
    // hole at the tile's own size, covers that cut in, and a rail that
    // appears, moves and leaves in cuts.
    // The zoom itself is pushed with every scene (`sizing::apply_scene`),
    // because the 240p tier has none either.
    sizing::set_focus_zoom_disabled(embedded && motion_off.zoom());
    if embedded && motion_off.cover_fade() {
        motion.set_cover_reveal_ms(0);
    }
    if !display::tile_cover_fade(embedded, presenter_fades) || embedded && motion_off.cover_fade() {
        motion.set_tile_cover_reveal_ms(0);
    }
    if embedded && motion_off.rail() {
        motion.set_rail_ms(0);
    }
    display::register_labels(app);
    app.global::<Shell>()
        .set_is_mister(cfg!(feature = "mister"));
    app.global::<Shell>().set_crt_enabled(crt_enabled);
    app.global::<Shell>().set_crt_standard(
        VideoStandard::try_from(persisted.settings.crt_video_standard.as_str())
            .unwrap_or(VideoStandard::Ntsc),
    );
    let bitmap = display::bitmap_type(cfg!(feature = "mister"), visual_crt, framebuffer_size.1);
    app.global::<Sizing>().set_bitmap_fonts(bitmap);
    app.global::<Theme>().set_bitmap_fonts(bitmap);
    // A fullscreen surface is the compositor's to size; asking for one
    // here would fight it and land a wrong-sized first frame.
    #[cfg(not(feature = "mister"))]
    if !app.window().is_fullscreen() {
        let (w, h) = if rotated {
            (framebuffer_size.1, framebuffer_size.0)
        } else {
            framebuffer_size
        };
        app.window()
            .set_size(slint::LogicalSize::new(w as f32, h as f32));
    }
    let (scene_w, scene_h) = scene_size(
        f64::from(framebuffer_size.0),
        f64::from(framebuffer_size.1),
        orientation,
        sizing::safe_area(app),
    );
    app.global::<Sizing>().set_screen_width(scene_w as f32);
    app.global::<Sizing>().set_screen_height(scene_h as f32);
}

/// Run the standalone desktop or `MiSTer` application.
#[cfg(not(feature = "hosted"))]
pub fn run() -> Result<(), slint::PlatformError> {
    run_application()
}

#[allow(
    clippy::too_many_lines,
    reason = "startup wires independent runtime services in one ordered orchestration path"
)]
fn run_application(
    #[cfg(feature = "hosted")] options: &host::Options,
    #[cfg(feature = "hosted")] ready: impl FnOnce(host::Input),
) -> Result<(), slint::PlatformError> {
    #[cfg(any(feature = "desktop", feature = "kms"))]
    pin_logical_pixels_to_physical();

    let mut config = zaparoo_core::config::load_config(&platform_paths::config_file_path());
    // A hosted application leaves process-global logging to its owner.
    #[cfg(not(feature = "hosted"))]
    let _log_guard = zaparoo_core::logger::install(&config);
    // Before anything else can reach the screen: Main shows our VT as soon
    // as it has switched to it, well before the first frame.
    #[cfg(feature = "mister")]
    let _console = mister::TtyGuard::acquire_controlling();
    tracing::info!("Zaparoo Frontend starting");
    // Read here so anything it has to say lands at the top of the log.
    let _ = motion_test();
    // `load_config` ran before there was a logger, so it reports here.
    if let Some(fault) = &config.fault {
        tracing::error!("{fault}; using defaults and leaving the file untouched");
    } else if config.recoded {
        tracing::warn!(
            "{} is not valid UTF-8; loaded with the invalid bytes replaced, the next save rewrites it and keeps the original as {}",
            platform_paths::config_file_path().display(),
            zaparoo_core::config::backup_path(&platform_paths::config_file_path()).display()
        );
    }
    for skip in &config.theme_skips {
        tracing::warn!("{skip}; skipped");
    }
    // The user's own color schemes join the presets before the first
    // palette push, so a saved `custom:` scheme applies on the first frame.
    let custom_themes: Vec<zaparoo_app::palette::CustomTheme<'_>> = config
        .themes
        .iter()
        .map(|t| zaparoo_app::palette::CustomTheme {
            name: &t.name,
            primary: &t.primary,
            accent: &t.accent,
            text: &t.text,
        })
        .collect();
    zaparoo_app::palette::set_custom(&custom_themes);
    #[cfg(feature = "mister")]
    let scanout_offer = mister::lease::configure();

    let runtime = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .on_thread_start(cpu::ordinary)
        .build()
    {
        Ok(r) => r,
        Err(e) => {
            tracing::error!("failed to build tokio runtime: {e}");
            return Err(slint::PlatformError::Other(format!("tokio runtime: {e}")));
        }
    };
    let handle = runtime.handle().clone();

    #[cfg(not(feature = "hosted"))]
    let client = Client::new(config.core_endpoint.clone(), &handle);
    #[cfg(feature = "hosted")]
    let client = match &options.core_transport {
        Some(transport) => Client::with_transport(transport.clone(), &handle),
        None => Client::waiting(&handle),
    };
    let store = Store::new(client.clone(), handle.clone());

    // Read before anything saves: a first start has no state to restore.
    let has_saved_state = persist::has_saved_state();
    kiosk::arm_away_check(persist::saved_at());
    let mut persisted = persist::load();
    merge_config_settings(&mut persisted, &config);
    let screensaver_migrated = migrate_screensaver(&mut persisted.settings);
    #[cfg(feature = "mister")]
    let previous_display = {
        display_revert::detect_host();
        let crt = std::env::args().any(|a| a == "--crt");
        match display_revert::startup(
            config.fault.is_none(),
            crt,
            &mut persisted.settings,
            settings::mirror_to_config,
        ) {
            display_revert::Startup::Continue => None,
            display_revert::Startup::Ask(previous) => Some(previous),
            // Main sets the output up again and starts a fresh process.
            display_revert::Startup::Reload => std::process::exit(42),
        }
    };
    // A power-on on MiSTer, every process start on desktop, the host's
    // say-so when hosted.
    #[cfg(feature = "mister")]
    let fresh_start = !has_saved_state;
    #[cfg(all(not(feature = "mister"), not(feature = "hosted")))]
    let fresh_start = true;
    #[cfg(feature = "hosted")]
    let fresh_start = options.fresh_start;
    // A desktop's saved state outlives the session, so only the frontend's own
    // restart goes back to the Settings it was asked for in.
    #[cfg(all(not(feature = "mister"), not(feature = "hosted")))]
    let relaunched = std::env::var_os(RESTARTED_ENV).is_some();
    #[cfg(any(feature = "mister", feature = "hosted"))]
    let relaunched = !fresh_start;
    // A start screen set in place of the Hub is what every start opens on,
    // from the first frame and without a curtain.
    let start = zaparoo_app::start_screen::StartScreen::parse(&persisted.settings.start_screen);
    persisted.active_screen = start
        .opens_on(&persisted.active_screen, relaunched)
        .to_string();
    // Main's saved lock, for the first frame: Core has yet to answer.
    #[cfg(feature = "mister")]
    let main_locked = kiosk::saved_by_main();
    #[cfg(not(feature = "mister"))]
    let main_locked = false;
    // Until the notice is accepted the frontend opens on the language and
    // the screen reader, which need nothing from Core: no screen to restore,
    // no curtain and no Hub before them.
    let language_first = !config.notice.commercial_ack && !start.replaces_hub() && !main_locked;
    if language_first {
        persisted.active_screen = Screen::Hub.token().to_string();
    }
    let restore_pending = restores_screen(&persisted.active_screen);
    // The cold-launch curtain covers every Core-dependent restore until
    // the restored screen is complete, so nothing is shown in between.
    // Settings and About never need the catalog and paint final from the
    // first frame. A first start has nothing to restore, so its Hub paints
    // optimistically and fills in when Core answers. Filtered by a deck, it
    // waits for what the deck holds: `frontend.toml` keeps the filter through
    // the power cycle that wiped the saved state.
    let boot_curtain = !language_first
        && boot_curtain_for(
            &persisted.active_screen,
            has_saved_state || !persisted.hub.deck_filter.is_empty(),
        );
    // "Who is playing?" on a fresh start. The curtain holds until Core has
    // said who there is.
    let picker_owed = !language_first
        && zaparoo_app::profile_picker::may_show(
            persisted.settings.choose_profile_at_startup,
            fresh_start,
        );
    // Settings, About and Credits wait for Core's word on the lock too.
    let boot_curtain = boot_curtain || picker_owed || (main_locked && restore_pending);

    #[cfg(not(feature = "hosted"))]
    let args: Vec<String> = std::env::args().collect();
    #[cfg(feature = "hosted")]
    let args: Vec<String> = Vec::new();
    // Main passes --dual-head only when analog CRT is active without
    // direct_video, leaving fb0 available for an independent HDMI UI.
    let crt = args.iter().any(|a| a == "--crt");
    let dual_head = cfg!(feature = "mister") && crt && args.iter().any(|a| a == "--dual-head");
    let fullscreen = fullscreen_requested(config.video_fullscreen, handheld_runtime(), crt, &args);
    // An inherited Main offer is not ownership: the presenter waits for an
    // acknowledged grant after mode setup. A manual --latch grants nothing.
    #[cfg(feature = "mister")]
    let latch = scanout_offer && !args.iter().any(|a| a == "--no-latch");
    #[cfg(not(feature = "mister"))]
    let latch = false;
    let adaptive_render = args.iter().any(|a| a == "--adaptive-render")
        && !args.iter().any(|a| a == "--fixed-render");

    let hdmi_framebuffer_size = (config.video_width, config.video_height);
    let crt_framebuffer_size = zaparoo_core::config::crt_video_dimensions(
        &persisted.settings.crt_video_standard,
        display_revert::crt_wide(&persisted.settings),
    );
    let visual_crt = crt && !dual_head;
    #[cfg(not(feature = "mister"))]
    if visual_crt {
        DESKTOP_CRT_SIZE.set(crt_framebuffer_size).ok();
    }
    #[cfg(feature = "mister")]
    let hdmi_framebuffer_size = if visual_crt {
        hdmi_framebuffer_size
    } else {
        // 540p is drawn one to one, and the saved resolution waits for the
        // output it was picked for.
        let hd_crt = display_revert::host().hd_crt_on;
        let requested = (config.video_explicit && !hd_crt).then_some(hdmi_framebuffer_size);
        let resolved = mister::video_mode::resolve(requested);
        if !hd_crt && resolved.saved_choice_unusable(requested) {
            persisted.settings.resolution.clear();
        }
        resolved.render
    };
    let framebuffer_size = if visual_crt {
        crt_framebuffer_size
    } else {
        hdmi_framebuffer_size
    };

    #[cfg(feature = "mister")]
    {
        let (trim_h, trim_v) = zaparoo_core::config::clamp_crt_offsets(
            persisted.settings.crt_h_offset,
            persisted.settings.crt_v_offset,
        );
        let crt_trims = mister::CrtTrims {
            h_offset: trim_h,
            v_offset: trim_v,
            h_size: zaparoo_core::config::clamp_crt_h_size(persisted.settings.crt_h_size),
        };
        // Ask for Core before the window exists, so its boot overlaps
        // ours.
        mister::ensure_core_running();
        if visual_crt {
            mister::prepare_crt_mode(crt_framebuffer_size);
        }
        mister::install_platform(
            crt,
            crt_framebuffer_size,
            crt_trims,
            latch,
            dual_head,
            if adaptive_render {
                mister::ResolutionPolicy::Adaptive
            } else {
                mister::ResolutionPolicy::Fixed(framebuffer_size.0, framebuffer_size.1)
            },
            &persisted.settings.orientation,
        )?;
    }
    #[cfg(not(feature = "mister"))]
    let _ = (latch, dual_head, adaptive_render);

    // Desktop seeds the first frame from whatever `[video]` asked for, or
    // the default window when it asked for nothing. Under fullscreen this
    // is only a guess: `viewport-changed` re-solves every screen against
    // the surface the compositor actually hands over.
    let ui_framebuffer_size = if cfg!(feature = "mister") || crt {
        framebuffer_size
    } else if config.video_explicit {
        hdmi_framebuffer_size
    } else {
        DESKTOP_WINDOW_SIZE
    };
    let app = App::new()?;
    // The size drawn at is known as soon as the window exists and never changes
    // after, so no `viewport-changed` follows to correct a guess.
    #[cfg(feature = "kms")]
    let ui_framebuffer_size = match app.window().size() {
        size if size.width > 0 && size.height > 0 && !crt => (size.width, size.height),
        _ => ui_framebuffer_size,
    };
    #[cfg(feature = "hosted")]
    perf::attach(&app);
    if fullscreen {
        app.window().set_fullscreen(true);
    }
    fonts::register_embedded_fonts();
    apply_language(&persisted.settings.language);
    showcase::set_language(&persisted.settings.language);
    let palette = theme::apply_palette(
        &app,
        &persisted.settings.color_scheme,
        &persisted.settings.color_intensity,
    );
    let (rest, focus) = theme::logo_tints(&palette);
    let logos = system_logos::Logos::new();
    logos.set_tints(rest, focus);
    app.global::<Sizing>().set_menu_row_blocked(dual_head);
    seed_display_globals(
        &app,
        &persisted,
        visual_crt,
        crt,
        ui_framebuffer_size,
        motion_test(),
        true,
    );
    brand::register(&app);
    // The logo setting applies as saved, before the first frame; Online
    // only ever reverts it later (`settings::enforce_branding`).
    brand::apply(
        &app,
        &persisted.settings.header_logo,
        &persisted.settings.header_logo_image,
    );
    app.global::<GlyphSource>()
        .on_raster(|key, px, tint, pixel_grid| {
            glyphs::render(key.as_str(), px.round().max(0.0) as u32, tint, pixel_grid)
                .unwrap_or_default()
        });

    #[cfg(feature = "mister")]
    let crt_mirror = if dual_head {
        let mirror = App::new()?;
        theme::apply_palette(
            &mirror,
            &persisted.settings.color_scheme,
            &persisted.settings.color_intensity,
        );
        seed_display_globals(
            &mirror,
            &persisted,
            true,
            true,
            crt_framebuffer_size,
            motion_test(),
            false,
        );
        brand::register(&mirror);
        mirror
            .global::<GlyphSource>()
            .on_raster(|key, px, tint, pixel_grid| {
                glyphs::render(key.as_str(), px.round().max(0.0) as u32, tint, pixel_grid)
                    .unwrap_or_default()
            });
        Some(mirror)
    } else {
        None
    };
    #[cfg(not(feature = "mister"))]
    let crt_mirror: Option<App> = None;

    showcase::start(&app, crt_mirror.as_ref());

    // The background starts before the first frame: a user image holds the
    // boot curtain until it is ready.
    background::start(
        &app,
        crt_mirror.as_ref(),
        background::Settings::from_state(&persisted.settings),
        display::background_crossfade(cfg!(feature = "mister"), persisted.settings.reduce_motion),
    );

    seed_startup_state(&app, &persisted, boot_curtain);
    start_screen::seed(&app, start, fresh_start);

    let media = media_cache::MediaCache::new();
    media.set_preferred_image_type(&persisted.settings.media_image_type);
    media.set_artwork_prefs(zaparoo_app::artwork_prefs::ArtworkPrefs::from_entries(
        &config.artwork,
    ));
    // Cover art can be read straight off the SD card when Core is on
    // this machine; the manifest then paints the Hub's real art on the
    // first frame instead of a placeholder. A hosted Core is always this
    // app's own, even before the host hands over its transport.
    let (reads_core_files, core_is_local) = zaparoo_app::covers::startup_local_path(
        cfg!(feature = "hosted"),
        cfg!(feature = "mister"),
        client.is_local(),
    );
    media_cache::configure_local_path(reads_core_files, core_is_local);
    games::seed_detail_ctx(client.clone(), handle.clone());
    let notice_ack = config.notice.commercial_ack;

    let clock_twelve_hour = Arc::new(std::sync::atomic::AtomicBool::new(clock_twelve_hour(
        &persisted.settings,
    )));
    let status_language = effective_language(&persisted.settings.language);
    let (dormant, _) = tokio::sync::watch::channel(false);
    let custom_dir = config
        .custom_dir
        .as_ref()
        .map_or_else(platform_paths::custom_dir, std::path::PathBuf::from);
    let sound_level = zaparoo_app::sounds::Level::parse(&persisted.settings.menu_sounds);
    let sound_files = sounds::Files {
        dir: custom_dir.join("sounds"),
        names: config.sounds.clone(),
    };
    #[cfg(not(feature = "hosted"))]
    let sounds = sounds::Sounds::open(sound_level, sound_files);
    #[cfg(feature = "hosted")]
    let sounds = sounds::Sounds::hosted(options.sounds.clone(), sound_level, sound_files);
    let speech = speech::Speech::new(&sounds);
    let ctx = Arc::new(Ctx {
        folders: folder_picker::Model::default(),
        images: image_picker::Model::default(),
        launcher_scan: launcher_scan::Model::default(),
        playtime_access: playtime_access::Model::default(),
        home_screen: home_screen::Model::default(),
        device_setup: device_setup::Model::default(),
        open_url: open_url::Model::default(),
        store: store.clone(),
        handle: handle.clone(),
        media,
        logos,
        clock_twelve_hour: clock_twelve_hour.clone(),
        dormant,
        status: status::new(&status_language),
        config_path: platform_paths::config_file_path(),
        crt_enabled: crt,
        is_mister: cfg!(feature = "mister"),
        #[cfg(not(feature = "hosted"))]
        log_uploader: Some(log_upload::LogUploader::curl()),
        #[cfg(feature = "hosted")]
        log_uploader: options.log_upload.clone(),
        sounds,
        speech,
        framebuffer_size: ui_framebuffer_size,
        shared: Arc::new(Mutex::new(Shared::new(
            persisted,
            restore_pending,
            config.settings.hidden_categories.clone(),
            config.settings.hidden_system_ids.clone(),
            config.settings.favorites_sort.clone().unwrap_or_default(),
            systems_sort(&config),
            platform_paths::config_file_path(),
        ))),
    });
    lock(&ctx.shared).saved_tags =
        browse_filter::saved_from_config(std::mem::take(&mut config.saved_tags));
    #[cfg(feature = "mister")]
    if main_locked {
        kiosk::seed_locked(&ctx, &app);
    }
    if screensaver_migrated {
        settings::save(&ctx, &app);
    }
    start_media_cache(&ctx, &app, &client);
    system_logos::spawn_driver(&ctx, &app);
    #[cfg(feature = "hosted")]
    host::register_media(&ctx.media, &ctx.logos);

    // Solve the initial grid shapes in logical scene space and re-solve
    // on resize/orientation changes. DRS still keys from the physical
    // output raster so its fidelity switch never changes page shape.
    let initial_orientation = app.global::<Shell>().get_orientation();
    let (initial_w, initial_h) = scene_size(
        f64::from(ui_framebuffer_size.0),
        f64::from(ui_framebuffer_size.1),
        initial_orientation,
        sizing::safe_area(&app),
    );
    apply_grid_shapes(&app, initial_w, initial_h, visual_crt);
    {
        let weak = app.as_weak();
        let ctx = ctx.clone();
        app.on_viewport_changed(move |w, h| {
            if let Some(app) = weak.upgrade() {
                // Desktop CRT: the window is fixed at the CRT canvas
                // size (× the integer scale factor set at init). Snap
                // back if the compositor resized us. TATE swaps the
                // axes so the window becomes portrait.
                #[cfg(not(feature = "mister"))]
                if let Some(&(cw, ch)) = DESKTOP_CRT_SIZE.get() {
                    let orientation = app.global::<Shell>().get_orientation();
                    let rotated = matches!(orientation, Orientation::Cw | Orientation::Ccw);
                    let (tw, th) = if rotated { (ch, cw) } else { (cw, ch) };
                    let scale = app.window().scale_factor().round().max(1.0) as u32;
                    let target = slint::PhysicalSize::new(tw * scale, th * scale);
                    if app.window().size() != target {
                        app.window().set_size(target);
                        return;
                    }
                }
                let orientation = app.global::<Shell>().get_orientation();
                let (w, h) = output_size().map_or((f64::from(w), f64::from(h)), |(ow, oh)| {
                    scene_size(
                        f64::from(ow),
                        f64::from(oh),
                        orientation,
                        sizing::safe_area(&app),
                    )
                });
                // Docking swaps which screen we are painting on, and the
                // compositor tells us by resizing us. Re-resolve the
                // profile before the shapes so the same event carries
                // both halves of the change.
                apply_interface_profile(
                    &app,
                    &lock(&ctx.shared).persist.settings.interface_profile,
                );
                apply_grid_shapes(&app, w, h, visual_crt);
                // The window is rarely the size the config asked for
                // (a tiling WM, a smaller display, a live resize), so
                // every screen has to re-solve against what it got.
                router::relayout(&ctx, &app);
                // The background is prepared at the window's own size.
                background::refresh();
            }
        });
    }
    // A 240p help bar is one row until its entries wrap. The bar measures
    // that itself; the sizing table and every screen's geometry follow it
    // here, through the same push a resize uses.
    {
        let ctx = ctx.clone();
        sizing::bind_help_bar_rows(&app, move |app| {
            sizing::apply_scene(app, router::output_scene(app));
            router::relayout(&ctx, app);
        });
    }

    #[cfg(feature = "mister")]
    if let Some(mirror) = crt_mirror.as_ref() {
        let orientation = mirror.global::<Shell>().get_orientation();
        let (w, h) = scene_size(
            f64::from(crt_framebuffer_size.0),
            f64::from(crt_framebuffer_size.1),
            orientation,
            sizing::safe_area(mirror),
        );
        apply_grid_shapes(mirror, w, h, true);
        let weak = mirror.as_weak();
        mirror.on_viewport_changed(move |w, h| {
            if let Some(mirror) = weak.upgrade() {
                apply_grid_shapes(&mirror, f64::from(w), f64::from(h), true);
                background::refresh();
            }
        });
        // The CRT head measures its own help bar; its screens are re-fit
        // from its `Sizing` table on the next mirror tick.
        sizing::bind_help_bar_rows(mirror, |mirror| {
            let table = mirror.global::<Sizing>();
            apply_grid_shapes(
                mirror,
                f64::from(table.get_screen_width()),
                f64::from(table.get_screen_height()),
                true,
            );
        });
    }

    {
        let mut shared = lock(&ctx.shared);
        shared.notice_ack = notice_ack;
        if let Some(fault) = &config.fault {
            shared.config_fault = Some(fault.path().display().to_string());
            shared.hub.read_only = true;
        }
        // names.txt renames systems on the first frame, so read it now.
        if ctx.is_mister && shared.persist.settings.mister_names {
            systems::load_mister_names(&mut shared);
        }
    }
    // User customization: the name table applies at once, the artwork
    // folder is walked off the event loop once there is a frame up.
    customization::configure(custom_dir, config.system_names.clone());
    let customization_task = customization::start(&ctx, &app);
    scan_customization(&ctx, &app);
    input::bind(&ctx, &app, config.key_to_action.clone());
    // The Hub builds its persisted layout before the first frame. A first
    // start shows it at once and the catalog reconciles it when Core
    // answers; a relaunch keeps it behind the curtain until then.
    hub::bind_input(&ctx, &app);
    page_bar::bind(&ctx, &app);
    systems::bind_input(&ctx, &app);
    games::bind_input(&ctx, &app);
    search::bind(&ctx, &app);
    rename::bind(&ctx, &app);
    ra_login::bind(&ctx, &app);
    first_start::bind(&ctx, &app);
    pin::bind(&ctx, &app);
    file_browser::bind(&ctx, &app);
    credits::bind(&ctx, &app);
    hub_items::bind(&ctx, &app);
    game_picker::bind(&ctx, &app);
    profile_picker::bind(&ctx, &app);
    start_screen::bind(&ctx, &app, config.insert_card_image.as_deref());
    music::bind(&ctx, &app);
    speech::bind(&ctx, &app);
    settings::bind_input(&ctx, &app);
    media_setup::bind_input(&ctx, &app);
    game_info::bind(&ctx, &app);
    game_edit::bind(&ctx, &app);
    manual::bind(&ctx, &app);
    log_upload::bind_input(&ctx, &app);
    update::bind(&ctx, &app);
    router::bind_context_input(&ctx, &app);
    hub::rebuild(&ctx, &app);
    hub::restore(&ctx, &app);
    let hub_seed_task = hub_covers::seed_startup(&ctx, &app);
    bind_resume(&ctx, &app, &client);

    if picker_owed {
        // Settings, About and Credits come back after the pick too.
        profile_picker::owe(&mut lock(&ctx.shared));
    } else {
        let _ = restore_core_independent(&ctx, &app);
    }
    if language_first {
        first_start::open_setup(&ctx, &app, true);
    }
    {
        let ctx = ctx.clone();
        router::on_restore_finished(move |app| {
            router::refresh_startup_notices(&ctx, app);
            // A Core event that arrived under the curtain shows now.
            core_ui::present(&ctx, app);
            // A lock learned under the curtain closes what it restored.
            kiosk::enforce(&ctx, app);
        });
    }
    bind_catalog(&ctx, &app, &store);
    bind_connection_status(&ctx, &app, &client);
    bind_media_status(&ctx, &app, &store);
    bind_desktop_lifecycle(&ctx, &app, &client);
    // Offer to be the Steam session Core launches games into, so it does
    // not have to start a second one.
    steam_host::start(&config.core_endpoint);
    bind_status_events(&ctx, &app, &client);
    bind_core_state(&ctx, &app, &client);
    bind_history_changes(&ctx, &app, &client);
    bind_collection_changes(&ctx, &app, &client);
    #[cfg(feature = "mister")]
    if let Some(previous) = previous_display {
        display_revert::ask(&ctx, &app, previous);
    }
    core_ui::bind(&ctx, &app, &client);
    decks::watch(&ctx, &app);
    pairing::bind_events(&ctx, &app, &client);
    controllers::bind(&ctx, &app);
    online::bind_events(&ctx, &app, &client);
    bind_launchers(&ctx, &app, &store);
    retro_achievements::refresh(&ctx, &app);
    bind_controller_report(&ctx, &app);
    {
        let guard = lock(&ctx.shared);
        push_header_clock(&app, &guard.persist.settings);
    }
    start_clock(&app, &handle, clock_twelve_hour, ctx.dormant.subscribe());
    start_reader_poll(&app, &ctx);

    #[cfg(feature = "mister")]
    let _dual_runtime = crt_mirror
        .map(|mirror| dual_head::Runtime::start(&app, mirror))
        .transpose()?;

    // Nothing has focused us: Steam only does that for what it launched.
    gamescope::claim_focus_when_mapped(&app);

    #[cfg(feature = "hosted")]
    ready(host::Input::new(&ctx, &app));

    let result = app.run();
    router::stop_idle();
    input::stop_repeat(&ctx);
    customization::stop();
    drop(customization_task);
    drop(hub_seed_task);
    // Shutdown also runs on event-loop failure, before a host can recreate us.
    runtime.shutdown_timeout(Duration::from_secs(2));
    result?;
    let exit = EXIT_ACTION.swap(EXIT_NONE, Ordering::SeqCst);
    #[cfg(feature = "hosted")]
    {
        if exit != EXIT_NONE {
            return Err(slint::PlatformError::Other("host restart requested".into()));
        }
        Ok(())
    }
    #[cfg(not(feature = "hosted"))]
    match exit {
        EXIT_RESTART => restart_current_process(),
        EXIT_MAIN_RELOAD => std::process::exit(42),
        _ => Ok(()),
    }
}

/// Settings/About are core-independent: restore them immediately
/// instead of holding them behind the first catalog Ready, the way
/// `MainLayout`'s `coreIndependentStartupVisible` path paints them.
pub(crate) fn restore_core_independent(ctx: &Ctx, app: &App) -> bool {
    let target = lock(&ctx.shared).persist.active_screen.clone();
    if !matches!(target.as_str(), "settings" | "about" | "credits")
        || kiosk::closes_restore(ctx, &target)
    {
        return false;
    }
    lock(&ctx.shared).restore_pending = false;
    match target.as_str() {
        "settings" => settings::enter(ctx, app, EntryMode::Restore),
        "about" => router::enter_about(ctx, app, EntryMode::Restore),
        _ => credits::enter(ctx, app, EntryMode::Restore),
    }
    true
}

/// Walk the customization folder off the event loop and repaint what
/// it can change. On `MiSTer` the folder is on the SD card, so the
/// first frame must never wait on it; a zero-config install finds
/// nothing and repaints nothing.
fn scan_customization(ctx: &Arc<Ctx>, app: &App) {
    let weak = app.as_weak();
    let ctx = ctx.clone();
    ctx.handle.clone().spawn(async move {
        let found = tokio::task::spawn_blocking(customization::scan)
            .await
            .unwrap_or(0);
        if found == 0 {
            return;
        }
        let _ = weak.upgrade_in_event_loop(move |app| {
            hub::rebuild(&ctx, &app);
            systems::render(&ctx, &app);
            // The tiles without art, which `covers/` can fill.
            system_logos::refresh(&ctx, &app);
            core_ui::refresh_cover(&ctx, &app);
        });
    });
}

/// Media status -> the header status line's task tier, plus the
/// settings Library page so its Start/Cancel verbs and busy gates track
/// the running job. Seeded synchronously from the store's singleton
/// `MediaStatusResource`, then followed through its watch channel.
fn bind_media_status(ctx: &Arc<Ctx>, app: &App, store: &Arc<Store>) {
    let resource = store.media_status();
    let mut rx = resource.subscribe();
    status::set_task(
        &ctx.status,
        app,
        &ctx.handle,
        status::task_of(&rx.borrow_and_update()),
    );
    status::enable_media_activity(&ctx.status, app, &ctx.handle);
    router::refresh_startup_notices(ctx, app);
    // Core may have answered before this was bound.
    device_setup::media_changed(ctx, app);
    let weak = app.as_weak();
    let ctx = ctx.clone();
    ctx.handle.clone().spawn(async move {
        let mut prev = rx.borrow().clone();
        let mut art_run = zaparoo_core::store::MediaArtRun::new(&prev);
        let mut arriving = zaparoo_core::store::Paced::default();
        while rx.changed().await.is_ok() {
            let curr = rx.borrow_and_update().clone();
            // A rescan finished: an open list's positions have changed.
            if prev.indexing && !curr.indexing {
                let ctx_event = ctx.clone();
                let _ = weak.upgrade_in_event_loop(move |app| {
                    games::reload_positional(&ctx_event, &app);
                });
            }
            let task = status::task_of(&curr);
            // The store refetches its cached lists on this edge; covers are
            // this process's own cache, so after a run that could have
            // changed art, ask Core for each one again as it is shown.
            let finished = zaparoo_core::store::is_media_db_completion_edge(&prev, &curr);
            let art_changed = art_run.step(&prev, &curr);
            // Covers show as they come in, not only once the last one has.
            let more_art = arriving.step(
                curr.scraping && !curr.scrape_queued,
                curr.scrape_current_step
                    .wrapping_mul(1 << 20)
                    .wrapping_add(curr.scrape_processed),
                std::time::Instant::now(),
            );
            prev = curr;
            if art_changed {
                ctx.media.clear();
            } else if more_art {
                ctx.media.forget_missing();
            }
            // A scrape or a reindex can change any game's metadata too.
            if art_changed || finished {
                games::clear_detail_cache();
            }
            let ctx = ctx.clone();
            let _ = weak.upgrade_in_event_loop(move |app| {
                status::set_task(&ctx.status, &app, &ctx.handle, task);
                device_setup::media_changed(&ctx, &app);
                settings::refresh(&ctx, &app);
                router::refresh_startup_notices(&ctx, &app);
                if more_art || art_changed {
                    games::expect_covers(&ctx);
                }
                if more_art && !finished {
                    hub::rebuild_keeping_focus(&ctx, &app);
                    games::render(&ctx, &app);
                }
                if finished {
                    hub::rebuild(&ctx, &app);
                    hub_refresh::schedule(&ctx, &app);
                    games::reproject(&ctx, &app);
                    // Core imports a game's details again after a reset.
                    game_edit::reread(&ctx, &app, false);
                    fetch_settings(&ctx, &app);
                }
            });
        }
    });
}

/// Local launch lifecycle. Core remains the process supervisor; every
/// frontend goes cooperatively idle for primary media. Desktop stays mapped
/// behind the game so Wayland can reveal it without an unsupported unminimize;
/// `MiSTer` waits quietly for its wrapper to kill the process.
fn bind_desktop_lifecycle(ctx: &Arc<Ctx>, app: &App, client: &Arc<Client>) {
    let resource = ctx.store.media_status();
    let mut media_rx = resource.subscribe();
    let weak = app.as_weak();
    let ctx_media = ctx.clone();
    ctx.handle.clone().spawn(async move {
        let mut was_active = false;
        let mut last_started: Option<String> = None;
        loop {
            let snapshot = media_rx.borrow_and_update().clone();
            // Core's Steam watcher reports every externally started Steam
            // game, and a frontend installed as a Steam shortcut is one of
            // them. Going dormant for our own launch would hide the UI
            // behind its own launch face. Music on the primary slot (an
            // album, an audio CD) plays under the frontend's own player.
            let active = ctx_media.store.client().is_local()
                && snapshot.primary_active.as_ref().is_some_and(|media| {
                    !steam::is_self_media(&media.media_path)
                        && !zaparoo_core::media_types::is_native_audio(media)
                });
            let resumed = was_active && !active;
            was_active = active;
            let ctx_event = ctx_media.clone();
            let _ = weak.upgrade_in_event_loop(move |app| {
                set_dormant(
                    &ctx_event,
                    &app,
                    active && ctx_event.store.client().is_local(),
                );
            });
            if resumed {
                // Core's history tracker consumes the same stop event.
                // Give its durable row a beat to close before refetching,
                // without blocking a rapid next start notification.
                let ctx_refresh = ctx_media.clone();
                let weak_refresh = weak.clone();
                ctx_media.handle.spawn(async move {
                    tokio::time::sleep(Duration::from_millis(200)).await;
                    if *ctx_refresh.dormant.borrow() {
                        return;
                    }
                    ctx_refresh
                        .store
                        .invalidate(&zaparoo_core::store::Tag::any("MediaHistory"));
                    let ctx_event = ctx_refresh.clone();
                    let _ = weak_refresh.upgrade_in_event_loop(move |app| {
                        refresh_resume(&ctx_event, &app);
                        games::refresh_recents(&ctx_event, &app);
                        games::refresh_top_played(&ctx_event, &app);
                        games::refresh_recommended(&ctx_event, &app);
                        games::refresh_after_launch(&ctx_event, &app);
                    });
                });
            }
            // A remote Core's launch leaves this frontend on screen, so the
            // list it launched from is refilled as the game starts.
            let started = snapshot
                .primary_active
                .as_ref()
                .map(|media| media.media_path.clone());
            let new_start = started.is_some() && started != last_started;
            last_started = started;
            if new_start && !ctx_media.store.client().is_local() {
                let ctx_refresh = ctx_media.clone();
                let weak_refresh = weak.clone();
                ctx_media.handle.spawn(async move {
                    tokio::time::sleep(Duration::from_millis(200)).await;
                    let _ = weak_refresh.upgrade_in_event_loop(move |app| {
                        games::refresh_after_launch(&ctx_refresh, &app);
                    });
                });
            }
            if media_rx.changed().await.is_err() {
                return;
            }
        }
    });

    // Never leave input and background work suspended indefinitely when
    // local Core disappears. A short grace avoids flashing awake during
    // an ordinary reconnect; a later successful seed can suspend again.
    let mut connection_rx = client.connection.subscribe();
    let generation = Arc::new(AtomicU64::new(0));
    let weak = app.as_weak();
    let handle = ctx.handle.clone();
    let ctx_connection = ctx.clone();
    handle.clone().spawn(async move {
        while connection_rx.changed().await.is_ok() {
            let state = connection_rx.borrow_and_update().clone();
            let current_generation = generation.fetch_add(1, Ordering::SeqCst) + 1;
            if matches!(state, ConnectionState::Connected) {
                continue;
            }
            let generation = generation.clone();
            let weak = weak.clone();
            let ctx_event = ctx_connection.clone();
            handle.spawn(async move {
                tokio::time::sleep(Duration::from_secs(2)).await;
                if generation.load(Ordering::SeqCst) != current_generation {
                    return;
                }
                let _ = weak.upgrade_in_event_loop(move |app| {
                    set_dormant(&ctx_event, &app, false);
                });
            });
        }
    });
}

fn set_dormant(ctx: &Ctx, app: &App, dormant: bool) {
    let shell = app.global::<Shell>();
    if shell.get_dormant() == dormant {
        return;
    }
    shell.set_dormant(dormant);
    ctx.dormant.send_replace(dormant);
    ctx.logos.suspend(dormant);
    ctx.sounds.suspend(dormant);
    speech::apply(ctx, app);
    #[cfg(feature = "kms")]
    kms::follow_dormant(dormant);
    if dormant {
        hub::interrupt_page(ctx, app);
        input::stop_repeat(ctx);
        // A launch that took the screen has said everything a held press
        // could; nothing may still be pushed in when the frontend comes back.
        press_feedback::cancel(app);
        router::stop_idle();
        screensaver::disarm(app);
        app.global::<Motion>().set_enabled(false);
        // After the launch that led here the last covers have landed.
        hub_covers::record_browse_page(ctx);
        start_screen::stood_aside(ctx);
        if ctx.is_mister {
            ctx.media.clear_decoded();
        }
        tracing::info!("primary media active; frontend dormant");
    } else {
        // The unlock's countdown stood still while a game ran.
        kiosk::publish_header(ctx, app);
        let reduce_motion = lock(&ctx.shared).persist.settings.reduce_motion;
        app.global::<Motion>().set_enabled(display::motion_enabled(
            reduce_motion,
            ctx.is_mister,
            app.global::<Theme>().get_crt(),
            ctx.framebuffer_size.1,
        ));
        router::reset_idle(ctx, app);
        // Steam puts its own shell back in front when a game exits, so
        // the way back on screen is to claim the compositor again rather
        // than to wait for someone to hand it over.
        gamescope::claim_focus_settling(app);
        if ctx.is_mister {
            // The handoff dropped every decoded cover, and a Hub tile only
            // asks for its cover while its entry is being resolved.
            hub::rebuild(ctx, app);
        }
        system_logos::refresh(ctx, app);
        start_screen::came_back(ctx, app);
        // A Core event that is still open shows now; its updates kept
        // arriving while the frontend was dormant.
        core_ui::present(ctx, app);
        playtime::resumed(ctx, app);
        tracing::info!("primary media stopped; frontend resumed");
    }
}

/// Core notifications the status line surfaces as transient events
/// (playtime warnings and notices, inbox messages); everything else is dropped.
fn bind_status_events(ctx: &Arc<Ctx>, app: &App, client: &Arc<Client>) {
    let mut rx = client.subscribe_notifications();
    let weak = app.as_weak();
    let ctx = ctx.clone();
    ctx.handle.clone().spawn(async move {
        let store_running = |ctx: &Ctx| {
            ctx.store
                .media_status()
                .subscribe()
                .borrow()
                .primary_active
                .is_some()
        };
        // Whether a game is running as of the notification in hand. Core
        // says a limit was reached before it stops the game, but the store
        // folds `media.stopped` on its own task and may already be past
        // it, so the game edges are followed here, in this stream's order.
        let mut running = store_running(&ctx);
        loop {
            match rx.recv().await {
                Ok(notification) => {
                    if let Some(started) = playtime::primary_edge(&notification) {
                        running = started;
                        // A session starts or stops with the game; on a
                        // remote Core the frontend never goes dormant to
                        // ask again on resume.
                        let ctx = ctx.clone();
                        let _ = weak.upgrade_in_event_loop(move |app| {
                            playtime::refresh(&ctx, &app);
                        });
                        continue;
                    }
                    if let Some(incoming) = playtime::classify(&notification) {
                        // A start this stream missed (a reconnect) is in
                        // the store's refetch.
                        let game_running = running || store_running(&ctx);
                        let ctx = ctx.clone();
                        let _ = weak.upgrade_in_event_loop(move |app| {
                            playtime::notified(&ctx, &app, incoming, game_running);
                        });
                        continue;
                    }
                    let Some(event) = status::classify(&notification) else {
                        continue;
                    };
                    let ctx = ctx.clone();
                    let _ = weak.upgrade_in_event_loop(move |app| {
                        status::observe_event(&ctx.status, &app, &ctx.handle, &event);
                    });
                }
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
                    running = store_running(&ctx);
                }
                Err(tokio::sync::broadcast::error::RecvError::Closed) => return,
            }
        }
    });
}

/// Core's readers and active profile, kept current in `Shared`: read on
/// every connect, then followed through their notifications. A blank token
/// a reader read offers to write a game to it (`blank_token`).
fn bind_core_state(ctx: &Arc<Ctx>, app: &App, client: &Arc<Client>) {
    let weak = app.as_weak();
    let ctx_connect = ctx.clone();
    let mut connection = client.connection.subscribe();
    ctx.handle.clone().spawn(async move {
        loop {
            let connected = matches!(*connection.borrow_and_update(), ConnectionState::Connected);
            if connected {
                let ctx = ctx_connect.clone();
                let _ = weak.upgrade_in_event_loop(move |app| {
                    router::refresh_active_profile(&ctx, &app);
                    router::refresh_readers(&ctx, &app);
                    kiosk::refresh(&ctx, &app);
                });
            }
            if connection.changed().await.is_err() {
                return;
            }
        }
    });

    let mut rx = client.subscribe_notifications();
    let weak = app.as_weak();
    let ctx = ctx.clone();
    ctx.handle.clone().spawn(async move {
        loop {
            let notification = match rx.recv().await {
                Ok(notification) => notification,
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                Err(tokio::sync::broadcast::error::RecvError::Closed) => return,
            };
            let ctx = ctx.clone();
            match notification.method.as_str() {
                "profiles.active" => {
                    let Ok(result) = serde_json::from_value::<
                        zaparoo_core::profile_types::ActiveProfileResult,
                    >(notification.params) else {
                        continue;
                    };
                    let _ = weak.upgrade_in_event_loop(move |app| {
                        router::store_active_profile(&ctx, &app, result.profile);
                    });
                }
                "kiosk.state" => {
                    let Ok(state) = serde_json::from_value::<
                        zaparoo_core::profile_types::KioskState,
                    >(notification.params) else {
                        continue;
                    };
                    let _ = weak.upgrade_in_event_loop(move |app| {
                        kiosk::store(&ctx, &app, state);
                    });
                }
                "kiosk.launch.refused" => {
                    let Ok(refused) = serde_json::from_value::<
                        zaparoo_core::profile_types::KioskLaunchRefused,
                    >(notification.params) else {
                        continue;
                    };
                    let _ = weak.upgrade_in_event_loop(move |app| {
                        kiosk::refused(&ctx, &app, &refused);
                    });
                }
                // Core's idle reset stopped the game: the next player
                // starts from the Hub.
                "media.stopped"
                    if notification.params.get("reason").and_then(|v| v.as_str())
                        == Some(zaparoo_app::kiosk::IDLE_STOP) =>
                {
                    let _ = weak.upgrade_in_event_loop(move |app| {
                        kiosk::idle_reset(&ctx, &app);
                    });
                }
                "run.failed" => {
                    let Some(reader_id) = blank_token::blank_read(&notification.params) else {
                        continue;
                    };
                    let _ = weak.upgrade_in_event_loop(move |app| {
                        blank_token::offer(&ctx, &app, reader_id);
                    });
                }
                _ => {}
            }
        }
    });
}

/// Core's `media.history.changed`: a platform recorded play history
/// after the fact, with no `media.stopped` to trigger the refresh in
/// `bind_desktop_lifecycle`. Drop cached history and refill what shows it.
fn bind_history_changes(ctx: &Arc<Ctx>, app: &App, client: &Arc<Client>) {
    let mut rx = client.subscribe_notifications();
    let weak = app.as_weak();
    let ctx = ctx.clone();
    ctx.handle.clone().spawn(async move {
        loop {
            let changed = match rx.recv().await {
                Ok(notification) => notification.method == "media.history.changed",
                // A missed notification may have been this one.
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => true,
                Err(tokio::sync::broadcast::error::RecvError::Closed) => return,
            };
            if changed {
                ctx.store
                    .invalidate(&zaparoo_core::store::Tag::any("MediaHistory"));
                let ctx_event = ctx.clone();
                let _ = weak.upgrade_in_event_loop(move |app| {
                    refresh_resume(&ctx_event, &app);
                    games::refresh_recents(&ctx_event, &app);
                    games::refresh_top_played(&ctx_event, &app);
                    games::refresh_recommended(&ctx_event, &app);
                });
            }
        }
    });
}

/// Core's `media.tags.changed` and `decks.changed`: a game's collections,
/// or a deck, changed from this frontend or any other client. Cached lists
/// go stale, the rows and the Options strip on screen take the game's new
/// flags, and an open Add to deck page asks Core again.
fn bind_collection_changes(ctx: &Arc<Ctx>, app: &App, client: &Arc<Client>) {
    use zaparoo_core::collections::{DecksChanged, MediaTagsChanged};
    use zaparoo_core::store::Tag;

    // The cached results that carry a game's collection tags.
    const COLLECTION_KINDS: [&str; 7] = [
        "MediaUserList",
        "ListGroups",
        "SystemsUserList",
        "SystemsTagged",
        "MediaSearch",
        "MediaBrowse",
        "Deck",
    ];

    let mut rx = client.subscribe_notifications();
    let weak = app.as_weak();
    let ctx = ctx.clone();
    ctx.handle.clone().spawn(async move {
        loop {
            let notification = match rx.recv().await {
                Ok(notification) => notification,
                // A missed notification may have been one of these: drop
                // every list it could have changed and ask for the decks
                // again.
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
                    for kind in COLLECTION_KINDS {
                        ctx.store.invalidate(&Tag::any(kind));
                    }
                    let ctx_event = ctx.clone();
                    let _ = weak.upgrade_in_event_loop(move |app| {
                        decks::refresh(&ctx_event, &app);
                        add_to_deck::refresh(&ctx_event, &app);
                    });
                    continue;
                }
                Err(tokio::sync::broadcast::error::RecvError::Closed) => return,
            };
            match notification.method.as_str() {
                // Who may see what changed: an open list's positions have too.
                "media.visibility" => {
                    let ctx_event = ctx.clone();
                    let _ = weak.upgrade_in_event_loop(move |app| {
                        games::reload_positional(&ctx_event, &app);
                    });
                }
                "media.tags.changed" => {
                    let Ok(changed) =
                        serde_json::from_value::<MediaTagsChanged>(notification.params)
                    else {
                        continue;
                    };
                    for kind in COLLECTION_KINDS {
                        ctx.store.invalidate(&Tag::any(kind));
                    }
                    let ctx_event = ctx.clone();
                    let _ = weak.upgrade_in_event_loop(move |app| {
                        games::apply_tags_changed(&ctx_event, &app, &changed);
                    });
                }
                "decks.changed" => {
                    let Ok(changed) = serde_json::from_value::<DecksChanged>(notification.params)
                    else {
                        continue;
                    };
                    let ctx_event = ctx.clone();
                    let _ = weak.upgrade_in_event_loop(move |app| {
                        decks::changed(&ctx_event, &app, &changed);
                        add_to_deck::refresh(&ctx_event, &app);
                    });
                }
                "readers.added" | "readers.removed" => {
                    let ctx_event = ctx.clone();
                    let _ = weak.upgrade_in_event_loop(move |app| {
                        router::refresh_readers(&ctx_event, &app);
                    });
                }
                "tokens.added" => {
                    let reader = notification
                        .params
                        .get("readerId")
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or_default()
                        .to_string();
                    let ctx_event = ctx.clone();
                    let _ = weak.upgrade_in_event_loop(move |app| {
                        token_inspector::token_added(&ctx_event, &app, &reader);
                    });
                }
                _ => {}
            }
        }
    });
}

/// Help-bar glyphs: the controller report (`MiSTer`'s input report,
/// polled by `zaparoo_core::controller_report`) combined with the
/// Controls settings, re-resolved whenever either changes.
fn bind_controller_report(ctx: &Arc<Ctx>, app: &App) {
    let started = zaparoo_core::controller_report::spawn_watcher();
    tracing::debug!(started, "controller report watcher");
    // One producer owns the report. Main's file wins where it exists;
    // everywhere else the pad reader fills the same channel. Start it on
    // its own line: a `tracing` macro does not evaluate its arguments
    // when the level is disabled, so calling `spawn` inside one left the
    // reader unstarted, and the frontend without a controller, on every
    // run that did not have debug logging turned on.
    #[cfg(feature = "gamepad")]
    {
        let reader_started = gamepad::spawn(ctx, app, started);
        tracing::debug!(started = reader_started, "gamepad reader");
    }
    let mut rx = zaparoo_core::controller_report::subscribe();
    // Subscribe before reading the seed so concurrent producer updates stay
    // pending. A late watch subscriber sees the current value as already read;
    // waiting only for changed() would leave startup glyphs at the fallback.
    apply_buttons(ctx, app);
    let weak = app.as_weak();
    let ctx = ctx.clone();
    ctx.handle.clone().spawn(async move {
        while rx.changed().await.is_ok() {
            let ctx = ctx.clone();
            let _ = weak.upgrade_in_event_loop(move |app| apply_buttons(&ctx, &app));
        }
    });
}

/// Push the resolved glyph selection into the `Buttons` global.
pub(crate) fn apply_buttons(ctx: &Ctx, app: &App) {
    let report = zaparoo_core::controller_report::subscribe()
        .borrow()
        .clone();
    let (layout, swap_cc, swap_ov) = {
        let guard = lock(&ctx.shared);
        let s = &guard.persist.settings;
        (
            s.button_layout.clone(),
            s.swap_confirm_cancel,
            s.swap_options_view,
        )
    };
    let resolved = zaparoo_app::buttons::resolve(
        report.as_ref().map(|r| zaparoo_app::buttons::Report {
            layout: r.layout,
            accept_button: r.accept_button,
            cancel_button: r.cancel_button,
        }),
        &layout,
        swap_cc,
        swap_ov,
    );
    let buttons = app.global::<Buttons>();
    buttons.set_style(SharedString::from(resolved.style));
    buttons.set_confirm(SharedString::from(resolved.confirm));
    buttons.set_cancel(SharedString::from(resolved.cancel));
    buttons.set_options(SharedString::from(resolved.options));
    buttons.set_menu(SharedString::from(resolved.menu));
}

/// Fetch `media.history.latest` once the connection is up and hand the
/// Hub's Resume tile the last-played game (`RecentsModel`'s resume state).
fn bind_resume(ctx: &Arc<Ctx>, app: &App, client: &Arc<Client>) {
    let ctx = ctx.clone();
    let weak = app.as_weak();
    let client = client.clone();
    ctx.handle.clone().spawn(async move {
        let mut rx = client.connection.subscribe();
        loop {
            if matches!(*rx.borrow_and_update(), ConnectionState::Connected) {
                break;
            }
            if rx.changed().await.is_err() {
                return;
            }
        }
        let _ = weak.upgrade_in_event_loop(move |app| {
            request_resume(&ctx, &app, true);
        });
    });
}

/// Refresh the Resume tile after a game exits without blanking its old
/// value while Core writes the new history row.
fn refresh_resume(ctx: &Arc<Ctx>, app: &App) {
    request_resume(ctx, app, false);
}

fn request_resume(ctx: &Arc<Ctx>, app: &App, show_loading: bool) {
    if show_loading {
        hub::set_resume(
            ctx,
            app,
            hub::Resume {
                requested: true,
                loading: true,
                entry: None,
            },
        );
    }
    let ctx = ctx.clone();
    let weak = app.as_weak();
    let client = ctx.store.client();
    ctx.handle.clone().spawn(async move {
        let entry = match client.media_history_latest().await {
            Ok(result) => result.entry,
            Err(e) => {
                tracing::debug!("media.history.latest failed: {}", e.message);
                if show_loading {
                    None
                } else {
                    return;
                }
            }
        };
        let _ = weak.upgrade_in_event_loop(move |app| {
            // Remember which thumbnail the Resume tile wants, so the
            // next cold boot paints it before Core answers.
            hub_covers::refresh_resume_entry(
                &ctx,
                entry
                    .as_ref()
                    .filter(|e| !e.system_id.is_empty() && !e.media_path.is_empty())
                    .map(|e| (e.system_id.clone(), e.media_path.clone())),
            );
            hub::set_resume(
                &ctx,
                &app,
                hub::Resume {
                    requested: true,
                    loading: false,
                    entry,
                },
            );
        });
    });
}

/// Wall-clock readout for the header, ticking every 30 seconds
/// (minutes-only display never needs finer). Until the time is set (a
/// device with no clock battery boots in 1970) the text is empty, which
/// hides the clock, and it is read every 2 seconds so the clock appears
/// soon after the network sets the time.
/// The flag follows `clock_twelve_hour` (the persisted `clock_format`
/// setting, with `auto` following the language or host locale) and is
/// shared with the Settings toggle so format changes apply live.
fn start_clock(
    app: &App,
    handle: &tokio::runtime::Handle,
    twelve_hour: Arc<std::sync::atomic::AtomicBool>,
    mut dormant: tokio::sync::watch::Receiver<bool>,
) {
    push_clock(app, twelve_hour.load(Ordering::Relaxed));
    let weak = app.as_weak();
    handle.spawn(async move {
        let mut shown: Option<String> = None;
        loop {
            while *dormant.borrow_and_update() {
                if dormant.changed().await.is_err() {
                    return;
                }
            }
            let text = clock_string(twelve_hour.load(Ordering::Relaxed));
            let unset = text.is_empty();
            if shown.as_deref() != Some(text.as_str()) {
                shown = Some(text.clone());
                let _ = weak.upgrade_in_event_loop(move |app| {
                    app.global::<Shell>()
                        .set_clock_text(SharedString::from(text.as_str()));
                });
            }
            let wait = Duration::from_secs(if unset { 2 } else { 30 });
            tokio::select! {
                () = tokio::time::sleep(wait) => {}
                changed = dormant.changed() => {
                    if changed.is_err() {
                        return;
                    }
                }
            }
        }
    });
}

/// The header's NFC glyph: Core's `readers`, asked every 30 seconds (Core
/// owns the reader). A failed query keeps the readers already known: only
/// Core's answer can say one went away. The other device glyphs follow
/// Core's device state (`device_hud`).
fn start_reader_poll(app: &App, ctx: &Arc<Ctx>) {
    let weak = app.as_weak();
    let mut dormant = ctx.dormant.subscribe();
    let ctx = ctx.clone();
    ctx.handle.clone().spawn(async move {
        loop {
            while *dormant.borrow_and_update() {
                if dormant.changed().await.is_err() {
                    return;
                }
            }
            if let Ok(readers) = ctx.store.client().readers().await {
                let ctx_inner = ctx.clone();
                let _ = weak.upgrade_in_event_loop(move |app| {
                    router::store_readers(&ctx_inner, &app, readers.readers);
                });
            }
            tokio::select! {
                () = tokio::time::sleep(Duration::from_secs(30)) => {}
                changed = dormant.changed() => {
                    if changed.is_err() {
                        return;
                    }
                }
            }
        }
    });
}

/// Header clock text for the current minute, or empty while the time has
/// not been set.
pub(crate) fn clock_string(twelve_hour: bool) -> String {
    if !clock_is_set() {
        return String::new();
    }
    let now = time::OffsetDateTime::now_local().unwrap_or_else(|_| time::OffsetDateTime::now_utc());
    zaparoo_app::clock::format(now.hour(), now.minute(), twelve_hour)
}

/// Whether this machine's clock holds a real time.
pub(crate) fn clock_is_set() -> bool {
    zaparoo_app::clock::is_set(time::OffsetDateTime::now_utc().year())
}

/// Clock text plus the widest sample for its format, so the header's
/// slot is measured once.
pub(crate) fn push_clock(app: &App, twelve_hour: bool) {
    let shell = app.global::<Shell>();
    shell.set_clock_text(SharedString::from(clock_string(twelve_hour).as_str()));
    shell.set_clock_sample(SharedString::from(zaparoo_app::clock::widest_sample(
        twelve_hour,
    )));
}

/// Whether the header shows the clock: the Clock setting's `Off` hides it.
/// The screensaver's clock styles read `clock-text` either way.
pub(crate) fn push_header_clock(app: &App, settings: &persist::SettingsState) {
    app.global::<Shell>()
        .set_header_clock(zaparoo_app::clock::shown(&settings.clock_format));
}

/// The 12-hour decision for the persisted clock and language settings.
pub(crate) fn clock_twelve_hour(settings: &persist::SettingsState) -> bool {
    let host = system_locale();
    zaparoo_app::clock::uses_twelve_hour(
        &settings.clock_format,
        &settings.language,
        (!host.is_empty()).then_some(host.as_str()),
    )
}

/// The language tag number formatting follows: the setting, or the
/// host locale when it is `auto`.
pub(crate) fn effective_language(setting: &str) -> String {
    let setting = setting.trim();
    if setting.is_empty() || setting.eq_ignore_ascii_case("auto") {
        system_locale()
    } else {
        setting.to_string()
    }
}

/// The language the interface is in, as a tag: what [`effective_language`]
/// asks for where there is a catalog for it, English where there is none.
pub(crate) fn interface_language(setting: &str) -> String {
    let requested = effective_language(setting).replace('-', "_");
    if zaparoo_app::settings::has_catalog(&requested) {
        requested
    } else {
        "en".to_string()
    }
}

/// Media cover fetch driver. Settled covers collect into one batch per
/// event-loop turn and are patched into whatever still shows them.
fn start_media_cache(ctx: &Arc<Ctx>, app: &App, client: &Arc<Client>) {
    let weak = app.as_weak();
    let media = ctx.media.clone();
    let handle = ctx.handle.clone();
    let ctx = ctx.clone();
    let landings = Arc::new(media_cache::Landings::default());
    #[cfg(feature = "mister")]
    let held = Arc::new(Mutex::new(HeldCovers::default()));
    media_cache::spawn_driver(
        media,
        client.clone(),
        &handle,
        ctx.dormant.subscribe(),
        move |key| {
            if !landings.push(key) {
                return;
            }
            let ctx = ctx.clone();
            let landings = landings.clone();
            #[cfg(feature = "mister")]
            let held = held.clone();
            let _ = weak.upgrade_in_event_loop(move |app| {
                let keys = landings.take();
                if *ctx.dormant.borrow() {
                    return;
                }
                #[cfg(feature = "mister")]
                land_covers(&ctx, &app, &held, keys);
                #[cfg(not(feature = "mister"))]
                deliver_covers(&ctx, &app, &keys);
            });
        },
    );
}

/// Browse covers held for the rest of their page (`land_covers`).
#[cfg(feature = "mister")]
#[derive(Default)]
struct HeldCovers {
    keys: Vec<media_cache::MediaKey>,
    hold: zaparoo_app::cover_landing::Hold,
}

/// Settled covers, where the presenter fades covers in: browse covers for
/// the page on screen wait for the rest of it and land together
/// (`zaparoo_app::cover_landing`); everything else lands as it arrives.
/// Other builds deliver every cover as it arrives.
#[cfg(feature = "mister")]
fn land_covers(
    ctx: &Arc<Ctx>,
    app: &App,
    held: &Arc<Mutex<HeldCovers>>,
    keys: Vec<media_cache::MediaKey>,
) {
    {
        use zaparoo_app::cover_landing::Landing;
        let (carousel, browse): (Vec<_>, Vec<_>) =
            keys.into_iter().partition(|key| key.image_type.is_some());
        if !carousel.is_empty() {
            deliver_covers(ctx, app, &carousel);
        }
        if browse.is_empty() {
            return;
        }
        // Without motion nothing fades, so nothing is worth waiting for.
        let waiting = app.global::<Motion>().get_enabled()
            && (games::page_covers_waiting(ctx, app) || hub::page_covers_waiting(ctx, app));
        let now = std::time::Instant::now();
        let (land, deadline) = {
            let mut held = held
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            held.keys.extend(browse);
            match held.hold.arrived(now, waiting) {
                Landing::Now => (std::mem::take(&mut held.keys), None),
                Landing::Hold(deadline) => (Vec::new(), deadline),
            }
        };
        if !land.is_empty() {
            deliver_covers(ctx, app, &land);
        }
        let Some((at, generation)) = deadline else {
            return;
        };
        let ctx = ctx.clone();
        let held = held.clone();
        let weak = app.as_weak();
        slint::Timer::single_shot(at.saturating_duration_since(now), move || {
            let keys = {
                let mut held = held
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                if !held.hold.expired(generation) {
                    return;
                }
                std::mem::take(&mut held.keys)
            };
            if let Some(app) = weak.upgrade() {
                if !*ctx.dormant.borrow() {
                    deliver_covers(&ctx, &app, &keys);
                }
            }
        });
    }
}

/// One batch of settled covers: each screen that shows any of them
/// repaints once.
pub(crate) fn deliver_covers(ctx: &Ctx, app: &App, keys: &[media_cache::MediaKey]) {
    let (carousel, browse): (Vec<_>, Vec<_>) = keys
        .iter()
        .cloned()
        .partition(|key| key.image_type.is_some());
    for key in &carousel {
        if let Some(image) = ctx.media.get(key) {
            game_info::cover_landed(ctx, app, key, &image);
        } else if ctx.media.is_negative(key) {
            game_info::cover_absent(ctx, app, key);
        }
    }
    // The detailed list's pane steps through the same typed images.
    if !carousel.is_empty() {
        games::covers_landed(ctx, app, &carousel);
    }
    if !browse.is_empty() {
        hub::covers_landed(ctx, app, &browse);
        games::covers_landed(ctx, app, &browse);
        core_ui::covers_landed(ctx, app, &browse);
        card_write::covers_landed(ctx, app, &browse);
        file_browser::covers_landed(ctx, app, &browse);
    }
}

/// Catalog endpoint -> categories, systems, cold-start restore.
/// Sync seed first (the `bind_to_endpoint` contract), then a watcher.
fn bind_catalog(ctx: &Arc<Ctx>, app: &App, store: &Arc<Store>) {
    let resource = store.subscribe::<CatalogEndpoint>(());
    let mut rx = resource.subscribe();
    apply_catalog(ctx, app, &rx.borrow_and_update().clone());
    let ctx = ctx.clone();
    let weak = app.as_weak();
    ctx.handle.clone().spawn(async move {
        while rx.changed().await.is_ok() {
            let snapshot = rx.borrow_and_update().clone();
            let ctx = ctx.clone();
            let _ = weak.upgrade_in_event_loop(move |app| apply_catalog(&ctx, &app, &snapshot));
        }
    });
}

/// Connection state -> status readout, seeded synchronously. Also
/// drives the cold-launch curtain's line, including the `BootOverlay`'s
/// 5-second escalation before an unreachable Core is blamed on the
/// user's network (a transient probe failure on first connect isn't
/// worth scaring anyone about).
fn bind_connection_status(ctx: &Arc<Ctx>, app: &App, client: &Arc<Client>) {
    let seed = {
        let rx = client.connection.subscribe();
        let state = rx.borrow().clone();
        state
    };
    status::set_link(&ctx.status, app, &ctx.handle, status::link_of(&seed), None);
    app.global::<Shell>()
        .set_boot_status(boot_status(&seed, false));

    let mut rx = client.connection.subscribe();
    let generation = Arc::new(AtomicU64::new(0));
    let weak = app.as_weak();
    let handle = ctx.handle.clone();
    let escalate_handle = handle.clone();
    let ctx = ctx.clone();
    handle.spawn(async move {
        while rx.changed().await.is_ok() {
            let state = rx.borrow_and_update().clone();
            // The connect loop logs its failures at debug, so at the
            // default level an unreachable Core looks like nothing
            // happening at all. Say it once per transition instead.
            match &state {
                ConnectionState::Connected => tracing::info!("connected to core"),
                ConnectionState::Unreachable(message) => {
                    tracing::warn!("cannot reach core, retrying: {message}");
                }
                other => tracing::info!("core link: {other:?}"),
            }
            let my_generation = generation.fetch_add(1, Ordering::SeqCst) + 1;
            let boot = boot_status(&state, false);
            let link = status::link_of(&state);
            let ctx_inner = ctx.clone();
            let _ = weak.upgrade_in_event_loop(move |app| {
                status::set_link(&ctx_inner.status, &app, &ctx_inner.handle, link, None);
                if !app.global::<Shell>().get_boot_complete() {
                    app.global::<Shell>().set_boot_status(boot);
                }
            });
            if matches!(state, ConnectionState::Unreachable(_)) {
                let generation = generation.clone();
                let weak = weak.clone();
                let escalated = boot_status(&state, true);
                let ctx_escalate = ctx.clone();
                escalate_handle.spawn(async move {
                    tokio::time::sleep(Duration::from_secs(5)).await;
                    if generation.load(Ordering::SeqCst) == my_generation {
                        let _ = weak.upgrade_in_event_loop(move |app| {
                            if !app.global::<Shell>().get_boot_complete() {
                                app.global::<Shell>().set_boot_status(escalated);
                            }
                        });
                    }
                    // The curtain keeps waiting for the rest of the bound a
                    // restore has: a Core that is only slow to come up still
                    // gets the saved screen back.
                    tokio::time::sleep(
                        router::RESTORE_TIMEOUT.saturating_sub(Duration::from_secs(5)),
                    )
                    .await;
                    if generation.load(Ordering::SeqCst) == my_generation {
                        let _ = weak.upgrade_in_event_loop(move |app| {
                            if !app.global::<Shell>().get_boot_complete() {
                                give_up_boot_restore(&ctx_escalate, &app);
                            }
                        });
                    }
                });
            }
        }
    });
}

/// Cold-launch curtain line for a link state, mirroring `BootOverlay`'s
/// wording: don't distinguish "not connected yet" flavors until the
/// unreachable state has persisted long enough to escalate.
fn boot_status(state: &ConnectionState, unreachable_long: bool) -> BootStatus {
    match state {
        ConnectionState::Connected => BootStatus::Loading,
        ConnectionState::Reconnecting => BootStatus::Reconnecting,
        ConnectionState::Unreachable(_) if unreachable_long => BootStatus::Unreachable,
        _ => BootStatus::Connecting,
    }
}

/// Push freshly-solved grid shapes into the UI. The games page size
/// follows the shape (columns x rows), and the router derives its
/// browse page size from the same properties.
/// Re-solve everything the scene decides: the derived Sizing table, the
/// page grid shapes and the browse layout profile.
fn apply_grid_shapes(app: &App, width: f64, height: f64, crt: bool) {
    sizing::apply_scene(app, sizing::Scene::of(app, width, height, crt));
}

/// Project a catalog `ResourceStatus` into the UI. Runs on the Slint
/// event loop thread (or on the main thread for the pre-run seed).
fn apply_catalog(ctx: &Arc<Ctx>, app: &App, status: &ResourceStatus<CatalogData>) {
    match status {
        ResourceStatus::Ready(data) => {
            app.global::<HubView>()
                .set_hub_error(SharedString::default());
            status::set_catalog_error(&ctx.status, app, &ctx.handle, None);
            let categories: Vec<String> = data
                .categories
                .iter()
                .filter(|c| !HIDDEN_CATEGORIES.iter().any(|h| c.eq_ignore_ascii_case(h)))
                .cloned()
                .collect();

            let (first_catalog, was_restore_pending) = {
                let mut shared = lock(&ctx.shared);
                let first = !shared.hub.categories_loaded;
                if !first && shared.all_categories == categories && shared.systems == data.systems {
                    return;
                }
                shared.all_categories = categories;
                shared.systems.clone_from(&data.systems);
                router::project_categories(&mut shared);
                let pending = shared.restore_pending;
                shared.restore_pending = false;
                (first, pending)
            };

            hub::on_catalog_ready(ctx, app);
            device_setup::take_stock(ctx, app, false);
            // The arcade systems are known now: the vertical counts can
            // start, and a list filled before they were decides again.
            tate::sync(ctx, app);
            deck_filter::sync(ctx, app);
            games::recheck_vertical(ctx, app);
            // Core answers: a deck list asked for before it could has its
            // answer now, for the Hub's deck tiles.
            if lock(&ctx.shared).decks.list.is_none() {
                decks::refresh(ctx, app);
            }
            // Start preparing every system's logo now, behind whatever is
            // on screen, so the Systems grid opens with its art in place.
            systems::warm_logos(ctx, app);
            if matches!(
                app.global::<Shell>().get_active_screen(),
                Screen::Systems | Screen::FavoriteSystems | Screen::TopPlayedSystems
            ) && !navigation::active()
            {
                systems::reproject(ctx, app);
            }

            // Background catalog reads never reset the idle timer, restore
            // screens, or reassert the boot curtain.
            if first_catalog {
                app.global::<Shell>().set_boot_complete(true);
                // Settings, About or Credits came back before the catalog:
                // a lock learned meanwhile closes them now.
                kiosk::enforce(ctx, app);
                router::reset_idle(ctx, app);
                fetch_settings(ctx, app);
                hub_refresh::schedule(ctx, app);
            }
            // The curtain stays up until the restored screen is complete.
            // A start owed the profile picker opens on it first; the
            // restore runs after the pick.
            if first_catalog && profile_picker::owed(&lock(&ctx.shared)) {
                profile_picker::begin(ctx, app, was_restore_pending);
            } else if was_restore_pending {
                restore_screens(ctx, app);
            } else if first_catalog {
                finish_hub_restore(ctx, app);
            }
            router::refresh_startup_notices(ctx, app);
        }
        ResourceStatus::Errored { message, .. } => {
            // In-screen terminal error on the Hub, plus the status line's
            // "Core error" tier.
            app.global::<HubView>()
                .set_hub_error(SharedString::from(message.as_str()));
            status::set_catalog_error(&ctx.status, app, &ctx.handle, Some(message));
            hub::render(ctx, app);
            // The error is on the Hub, so show it. A restore that would
            // run on a later catalog is dropped: by then the Hub is in use.
            if app.global::<Shell>().get_boot_curtain() {
                let retired = {
                    let mut shared = lock(&ctx.shared);
                    shared.restore_pending = false;
                    profile_picker::retire(&mut shared)
                };
                // Settings, About and Credits waited for the picker; they
                // need no Core, so they still come back.
                if retired {
                    let _ = restore_core_independent(ctx, app);
                }
                router::finish_restore(app);
            }
        }
        ResourceStatus::Idle | ResourceStatus::Loading => {}
    }
}

/// Core has stayed unreachable: stop holding the curtain for a restore
/// that cannot run, and show the Hub so Settings is still in reach. The
/// restore is dropped rather than left to fire later under the user; the
/// saved state still names its screen for the next start.
fn give_up_boot_restore(ctx: &Arc<Ctx>, app: &App) {
    if !app.global::<Shell>().get_boot_curtain() {
        return;
    }
    let retired = {
        let mut shared = lock(&ctx.shared);
        shared.restore_pending = false;
        profile_picker::retire(&mut shared)
    };
    hub::render(ctx, app);
    if retired {
        let _ = restore_core_independent(ctx, app);
    }
    router::finish_restore(app);
}

/// A start on the Hub is complete once the catalog and the Resume tile
/// (and what a chosen deck holds) are in; until then the curtain stays,
/// bounded like any restore.
fn finish_hub_restore(ctx: &Ctx, app: &App) {
    if !router::restoring(app) {
        return;
    }
    if hub::start_settled(ctx) {
        router::finish_restore(app);
    } else {
        router::arm_restore_timeout(ctx, app);
    }
}

/// Whether a start with this saved screen restores it, rather than
/// showing the Hub. Every screen `restore_target` can restore is here.
fn restores_screen(active_screen: &str) -> bool {
    matches!(
        active_screen,
        "systems"
            | "favorite-systems"
            | "games"
            | "favorites"
            | "recents"
            | "decks"
            | "deck"
            | "top-played"
            | "top-played-systems"
            | "list-groups"
            | "top-played-groups"
            | "recommended"
            | "search"
            | "search-results"
            | "rename"
            | "file-browser"
            | "hub-items"
            | "music"
            | "settings"
            | "about"
            | "credits"
    )
}

/// Whether a start with this saved screen opens behind the curtain.
fn boot_curtain_for(active_screen: &str, has_saved_state: bool) -> bool {
    match active_screen {
        "settings" | "about" | "credits" | "start" => false,
        "systems" | "favorite-systems" | "games" | "favorites" | "recents" | "decks" | "deck"
        | "top-played" | "top-played-systems" | "list-groups" | "top-played-groups"
        | "recommended" | "search" | "search-results" | "rename" | "file-browser" | "hub-items"
        | "music" => true,
        _ => has_saved_state,
    }
}

/// Persisted-state seeds that must land before the first frame: hub
/// selection, the cold-launch curtain, and the reduce-motion flag.
fn seed_startup_state(app: &App, persisted: &persist::PersistedState, boot_curtain: bool) {
    app.global::<Shell>().set_boot_curtain(boot_curtain);
    app.global::<Shell>()
        .set_boot_status(BootStatus::Connecting);
    app.global::<Shell>()
        .set_reduce_motion(persisted.settings.reduce_motion);
    app.global::<Shell>()
        .set_mouse_enabled(persisted.settings.mouse_enabled);
    let list = zaparoo_app::user_flags::Flag::from_tag_value(persisted.lists.active.trim())
        .unwrap_or(zaparoo_app::user_flags::Flag::Favorite);
    user_lists::publish(app, list);
}

/// Launcher inventory + per-system defaults for the "Change launcher"
/// picker: the launchers endpoint streams into Shared, the defaults
/// come from the settings RPC at startup and after a media job finishes.
fn bind_launchers(ctx: &Arc<Ctx>, app: &App, store: &Arc<Store>) {
    use zaparoo_core::endpoints::launchers::LaunchersEndpoint;
    let resource = store.subscribe::<LaunchersEndpoint>(());
    let mut rx = resource.subscribe();
    let shared = ctx.shared.clone();
    let ctx2 = ctx.clone();
    let weak = app.as_weak();
    ctx.handle.spawn(async move {
        loop {
            let snapshot = rx.borrow_and_update().clone();
            if let ResourceStatus::Ready(data) = snapshot {
                lock(&shared).launchers.clone_from(&data.launchers);
                // What is installed decides rows on the RetroAchievements page.
                let ctx = ctx2.clone();
                let _ = weak.upgrade_in_event_loop(move |app| {
                    device_setup::take_stock(&ctx, &app, false);
                    settings::refresh(&ctx, &app);
                });
            }
            if rx.changed().await.is_err() {
                return;
            }
        }
    });
}

/// Core's per-system defaults and global launcher preference.
fn fetch_settings(ctx: &Arc<Ctx>, app: &App) {
    let client = ctx.store.client();
    let ctx = ctx.clone();
    let weak = app.as_weak();
    ctx.handle.clone().spawn(async move {
        if let Ok(result) = client.settings().await {
            {
                let mut shared = lock(&ctx.shared);
                core_settings::observe_settings(&mut shared, &result);
                shared.system_defaults = result.system_defaults;
            }
            launcher_prefs::observe(&ctx, result.launcher_preference.as_deref());
            let _ = weak.upgrade_in_event_loop(move |app| settings::refresh(&ctx, &app));
        }
    });
}

/// Cold-start restore of the persisted screen once the catalog is
/// available: kill-and-relaunch must come back where the user was. The
/// curtain covers the whole of it: each target fills under the curtain
/// and its commit lifts it, so no parent or half-filled screen shows.
pub(crate) fn restore_screens(ctx: &Ctx, app: &App) {
    // Main's saved lock closes the target, and Core has yet to say whether
    // the device is locked: its answer runs this again.
    let target = lock(&ctx.shared).persist.active_screen.clone();
    // Filtered by a deck, it also waits to know what is in the deck.
    if kiosk::hold_restore(ctx, &target)
        || (router::restoring(app) && deck_filter::hold_restore(ctx))
    {
        router::arm_restore_timeout(ctx, app);
        return;
    }
    restore_target(ctx, app);
    if !router::restoring(app) {
        return;
    }
    if app.global::<Shell>().get_transitioning() {
        // Waiting on Core.
        router::arm_restore_timeout(ctx, app);
    } else {
        // Nothing to wait for: the target is gone, so the Hub is the
        // restored screen.
        finish_hub_restore(ctx, app);
    }
}

/// The Decks and Top played screens restore straight from the Hub.
fn restore_collection(ctx: &Ctx, app: &App, target: &str) {
    match target {
        "decks" => decks::enter(ctx, app, EntryMode::Restore),
        "top-played" => games::enter_top_played(ctx, app, EntryMode::Restore),
        // Grouped by a tag no longer (the config changed): the list.
        "top-played-groups" => {
            let grouping =
                zaparoo_app::top_played::grouping(&lock(&ctx.shared).persist.top_played.grouping);
            if grouping.by_tag() {
                games::enter_top_played_groups(ctx, app, EntryMode::Restore);
            } else {
                games::enter_top_played(ctx, app, EntryMode::Restore);
            }
        }
        _ => systems::enter_top_played(ctx, app, EntryMode::Restore),
    }
}

/// Settings and the screens it opens restore without a parent screen.
fn restore_settings(ctx: &Ctx, app: &App, target: &str) {
    match target {
        "about" => router::enter_about(ctx, app, EntryMode::Restore),
        "credits" => credits::enter(ctx, app, EntryMode::Restore),
        _ => settings::enter(ctx, app, EntryMode::Restore),
    }
}

/// A user list's games, systems or groups. Groups whose list is no longer
/// grouped by a tag (the config changed) restore the list's own level.
fn restore_list(ctx: &Ctx, app: &App, target: &str) {
    let (list, by_tag) = {
        let shared = lock(&ctx.shared);
        let list = user_lists::active(&shared);
        (list, user_lists::grouping(&shared, list).by_tag())
    };
    match target {
        "favorites" => games::enter_list(ctx, app, list, EntryMode::Restore),
        "favorite-systems" => systems::enter_list(ctx, app, list, EntryMode::Restore),
        _ if by_tag => games::enter_list_groups(ctx, app, list, EntryMode::Restore),
        _ => router::enter_list(ctx, app, list, EntryMode::Restore),
    }
}

/// Route to the saved screen: a cold-start restore, or the start that
/// opened on the profile picker carrying on after the pick.
pub(crate) fn restore_target(ctx: &Ctx, app: &App) {
    let (target, category, system_id, entered_from_hub) = {
        let shared = lock(&ctx.shared);
        (
            shared.persist.active_screen.clone(),
            shared.persist.hub.category.clone(),
            shared.persist.games.system_id.clone(),
            shared.persist.games.entered_from_hub,
        )
    };
    // A screen the lock closes is not restored: the Hub shows.
    if kiosk::closes_restore(ctx, &target) {
        return;
    }
    // Favorites/Recents restore straight from the Hub - they don't
    // pass through a category.
    match target.as_str() {
        "favorites" | "favorite-systems" | "list-groups" => {
            restore_list(ctx, app, &target);
            return;
        }
        "recents" => {
            games::enter_recents(ctx, app, EntryMode::Restore);
            return;
        }
        "recommended" => {
            games::enter_recommended(ctx, app, EntryMode::Restore);
            return;
        }
        "decks" | "top-played" | "top-played-systems" | "top-played-groups" => {
            restore_collection(ctx, app, &target);
            return;
        }
        "deck" => {
            if !lock(&ctx.shared).persist.deck.deck_id.is_empty() {
                games::enter_deck(ctx, app, EntryMode::Restore);
            }
            return;
        }
        "search" => {
            search::enter(ctx, app, EntryMode::Restore);
            return;
        }
        "search-results" => {
            search::restore_results(ctx, app);
            return;
        }
        "rename" => {
            rename::restore(ctx, app);
            return;
        }
        "file-browser" => {
            file_browser::restore(ctx, app);
            return;
        }
        "hub-items" => return hub_items::enter(ctx, app, EntryMode::Restore),
        "music" => return music::restore(ctx, app),
        "settings" | "about" | "credits" => {
            restore_settings(ctx, app, &target);
            return;
        }
        _ => {}
    }
    // A Hub shortcut skipped Systems: no category stands behind it and
    // Back returns to the Hub, which is also where a failed restore ends.
    if target == "games" && entered_from_hub {
        if lock(&ctx.shared).persist.games.live {
            games::enter_live_restored(ctx, app);
            return;
        }
        let sys = lock(&ctx.shared)
            .systems
            .iter()
            .find(|s| s.id == system_id)
            .cloned();
        if let Some(sys) = sys {
            games::enter_restored(ctx, app, &sys);
        }
        return;
    }
    let category_exists = lock(&ctx.shared).categories.contains(&category);
    if !category_exists {
        return;
    }
    if target == "games" {
        let sys = lock(&ctx.shared)
            .systems
            .iter()
            .find(|s| s.id == system_id)
            .cloned();
        if let Some(sys) = sys {
            // Fill the category under the Games screen without showing it:
            // Back needs it complete, the user must not see it first.
            systems::prepare_parent(ctx, app, &category);
            // Restored entry preserves the persisted folder stack and
            // browses its top level, so a kill inside a folder resumes
            // inside that folder.
            games::enter_restored(ctx, app, &sys);
            if !app.global::<Shell>().get_transitioning() {
                // The system cannot be browsed after all.
                systems::enter(ctx, app, &category, EntryMode::Restore, true);
            }
        } else {
            // The system is gone: its category is the nearest screen left.
            systems::enter(ctx, app, &category, EntryMode::Restore, true);
        }
    } else {
        systems::enter(ctx, app, &category, EntryMode::Restore, true);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_catalog_list_is_what_the_binary_holds() {
        let folder = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("translations");
        let mut found: Vec<String> = std::fs::read_dir(folder)
            .into_iter()
            .flatten()
            .flatten()
            .filter(|entry| entry.path().is_dir())
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .collect();
        found.sort_unstable();
        assert_eq!(found, zaparoo_app::settings::CATALOGS);
    }

    #[test]
    fn every_core_dependent_start_with_saved_state_opens_behind_the_curtain() {
        for screen in [
            "systems",
            "favorite-systems",
            "games",
            "favorites",
            "recents",
            "decks",
            "deck",
            "top-played",
            "top-played-systems",
            "list-groups",
            "top-played-groups",
            "recommended",
            "search",
            "search-results",
            "rename",
            "file-browser",
            "hub-items",
        ] {
            assert!(boot_curtain_for(screen, true), "{screen}");
            assert!(boot_curtain_for(screen, false), "{screen}");
            assert!(restores_screen(screen), "{screen} is restored");
        }
        assert!(
            restores_screen("settings") && restores_screen("about") && restores_screen("credits")
        );
        assert!(!restores_screen("hub") && !restores_screen("screen-from-the-future"));
        // Settings, About and the start screen paint final without Core.
        assert!(!restores_screen("start"));
        for screen in ["settings", "about", "credits", "start"] {
            assert!(!boot_curtain_for(screen, true), "{screen}");
        }
        // A Hub relaunch waits for Core; a first start paints optimistically.
        for screen in ["hub", "", "screen-from-the-future"] {
            assert!(boot_curtain_for(screen, true), "{screen:?}");
            assert!(!boot_curtain_for(screen, false), "{screen:?}");
        }
    }

    #[test]
    fn connection_state_maps_to_closed_translated_boot_status() {
        assert_eq!(
            boot_status(&ConnectionState::Connecting, false),
            BootStatus::Connecting
        );
        assert_eq!(
            boot_status(&ConnectionState::Reconnecting, false),
            BootStatus::Reconnecting
        );
        assert_eq!(
            boot_status(&ConnectionState::Connected, false),
            BootStatus::Loading
        );
        assert_eq!(
            boot_status(&ConnectionState::Unreachable("offline".to_string()), false),
            BootStatus::Connecting
        );
        assert_eq!(
            boot_status(&ConnectionState::Unreachable("offline".to_string()), true),
            BootStatus::Unreachable
        );
    }

    #[test]
    fn crt_margins_add_to_the_tuned_safe_area_on_the_physical_axes() {
        let scene = |w, h, orientation, side, top| {
            scene_size(
                w,
                h,
                orientation,
                Some(zaparoo_core::config::CrtMargins::new(side, top)),
            )
        };
        let level = Orientation::Horizontal;
        assert_eq!(scene(352.0, 240.0, level, 0, 0), (340.0, 216.0));
        assert_eq!(scene(352.0, 240.0, level, 10, 3), (320.0, 210.0));
        assert_eq!(scene(352.0, 240.0, Orientation::Cw, 10, 3), (210.0, 320.0));
        // The same step covers the same share of a 480-line picture.
        assert_eq!(scene(720.0, 480.0, level, 10, 3), (668.0, 420.0));
        assert_eq!(scene(468.0, 288.0, level, 10, 3), (436.0, 254.0));
        // All the way out is the whole picture, never more.
        assert_eq!(scene(352.0, 240.0, level, -99, -99), (352.0, 240.0));
        assert_eq!(scene(720.0, 480.0, level, -99, -99), (720.0, 480.0));
    }

    #[test]
    fn scene_size_insets_then_rotates_crt_canvas() {
        let tuned = Some(zaparoo_core::config::CrtMargins::default());
        assert_eq!(
            scene_size(1280.0, 720.0, Orientation::Horizontal, None),
            (1280.0, 720.0)
        );
        assert_eq!(
            scene_size(720.0, 480.0, Orientation::Horizontal, tuned),
            (708.0, 432.0)
        );
        assert_eq!(
            scene_size(720.0, 480.0, Orientation::Cw, tuned),
            (432.0, 708.0)
        );
        assert_eq!(
            scene_size(720.0, 480.0, Orientation::Ccw, tuned),
            (432.0, 708.0)
        );
    }

    #[test]
    #[cfg(not(any(feature = "kms", feature = "mister")))]
    fn fullscreen_requested_reads_config_then_flags() {
        let none: Vec<String> = Vec::new();
        let on = vec!["--fullscreen".to_string()];
        let off = vec!["--windowed".to_string()];
        let both = vec!["--fullscreen".to_string(), "--windowed".to_string()];

        assert!(!fullscreen_requested(Some(false), false, false, &none));
        assert!(fullscreen_requested(Some(true), false, false, &none));
        assert!(fullscreen_requested(None, false, false, &on));
        // --windowed is the escape hatch, so it wins over both.
        assert!(!fullscreen_requested(Some(true), false, false, &off));
        assert!(!fullscreen_requested(None, false, false, &both));
        // The CRT canvas is a fixed raster, never a window hint.
        assert!(!fullscreen_requested(Some(true), false, true, &on));
    }

    #[test]
    #[cfg(not(any(feature = "kms", feature = "mister")))]
    fn a_handheld_runtime_is_fullscreen_until_the_config_says_otherwise() {
        let none: Vec<String> = Vec::new();
        let off = vec!["--windowed".to_string()];

        // No config key at all: the runtime decides.
        assert!(fullscreen_requested(None, true, false, &none));
        assert!(!fullscreen_requested(None, false, false, &none));
        // An explicit false is not an absent key, so it still wins.
        assert!(!fullscreen_requested(Some(false), true, false, &none));
        assert!(!fullscreen_requested(None, true, false, &off));
    }

    #[test]
    #[cfg(feature = "kms")]
    fn the_kms_build_is_always_fullscreen() {
        let off = vec!["--windowed".to_string()];
        assert!(fullscreen_requested(Some(false), false, false, &off));
    }

    #[test]
    #[cfg(feature = "mister")]
    fn fullscreen_is_never_requested_on_mister() {
        let on = vec!["--fullscreen".to_string()];
        assert!(!fullscreen_requested(Some(true), true, false, &on));
    }

    #[test]
    fn list_order_and_grouping_come_from_the_config() {
        let mut persisted = persist::PersistedState::default();
        let mut config = zaparoo_core::config::Config::default();
        config.settings.liked_sort = Some("name".to_string());
        config.settings.liked_grouping = Some("system".to_string());
        config.settings.disliked_grouping = Some("none".to_string());
        config.settings.top_played_grouping = Some("system".to_string());
        config.settings.deck_filter = Some("abc".to_string());

        merge_config_settings(&mut persisted, &config);

        assert_eq!(persisted.lists.liked.sort, "name");
        assert_eq!(persisted.lists.liked.grouping, "system");
        assert_eq!(persisted.lists.disliked.grouping, "none");
        assert_eq!(persisted.lists.play_later.sort, "");
        assert_eq!(persisted.top_played.grouping, "system");
        assert_eq!(persisted.hub.deck_filter, "abc");
    }

    #[test]
    fn durable_display_config_overrides_tmpfs_state() {
        let mut persisted = persist::PersistedState::default();
        persisted.settings.orientation = "ccw".to_string();
        persisted.settings.crt_video_standard = "ntsc".to_string();
        persisted.settings.crt_h_offset = 3;
        persisted.settings.crt_v_offset = -4;

        let mut config = zaparoo_core::config::Config {
            video_explicit: true,
            video_width: 1024,
            video_height: 768,
            ..zaparoo_core::config::Config::default()
        };
        config.settings.orientation = Some("cw".to_string());
        config.settings.crt_video_standard = Some("pal".to_string());
        config.settings.crt_h_offset = Some(99);
        config.settings.crt_v_offset = Some(-99);
        config.settings.crt_h_size = Some(-99);

        merge_config_settings(&mut persisted, &config);

        assert_eq!(persisted.settings.resolution, "1024x768");
        config.video_explicit = false;
        merge_config_settings(&mut persisted, &config);
        assert!(persisted.settings.resolution.is_empty());
        assert_eq!(persisted.settings.orientation, "cw");
        assert_eq!(persisted.settings.crt_video_standard, "pal");
        // Offsets clamp to whatever range Core's config currently honors;
        // the point is that a wild config value is clamped rather than
        // persisted verbatim, not what those bounds happen to be today.
        let (h, v) = zaparoo_core::config::clamp_crt_offsets(99, -99);
        assert!(h < 99 && v > -99);
        assert_eq!(persisted.settings.crt_h_offset, h);
        assert_eq!(persisted.settings.crt_v_offset, v);
        let w = zaparoo_core::config::clamp_crt_h_size(-99);
        assert!(w > -99);
        assert_eq!(persisted.settings.crt_h_size, w);
    }

    /// `MiSTer` loses the state snapshot at every power-off, so a setting
    /// that is not both written to `frontend.toml` and read back silently
    /// resets to its default. Every field is listed on purpose, with no
    /// `..default()`: a new setting does not compile until it is added here,
    /// and then fails until it is saved.
    #[test]
    #[allow(
        clippy::expect_used,
        reason = "tests should fail fast on a filesystem they just set up"
    )]
    fn every_setting_survives_a_lost_state_snapshot() {
        let saved = persist::SettingsState {
            resolution: "1280x720".to_string(),
            language: "de".to_string(),
            clock_format: "24h".to_string(),
            interface_profile: "handheld".to_string(),
            orientation: "cw".to_string(),
            vertical_games_only: false,
            // Read once from an old state file and split into the two
            // layouts below; never a setting of its own.
            browse_layout: persist::SettingsState::default().browse_layout,
            systems_browse_layout: "list".to_string(),
            games_browse_layout: "list".to_string(),
            favorites_grouping: "system".to_string(),
            system_logo_style: "color".to_string(),
            color_scheme: "classic-purple".to_string(),
            color_intensity: "vivid".to_string(),
            metadata_scraper: "libretrothumbs".to_string(),
            button_layout: "style_b".to_string(),
            mouse_enabled: false,
            reduce_motion: true,
            menu_sounds: "loud".to_string(),
            screen_reader: true,
            speech_speed: "faster".to_string(),
            speech_pitch: "high".to_string(),
            speech_volume: "quiet".to_string(),
            speech_detail: "short".to_string(),
            choose_profile_at_startup: true,
            show_menu_row: false,
            show_help_bar: false,
            background_image: "/media/fat/Wallpapers".to_string(),
            game_background: "screenshot".to_string(),
            background_blur: 30,
            background_dim: -2,
            background_list_style: "solid".to_string(),
            header_logo: "none".to_string(),
            header_logo_image: "/media/fat/logo.png".to_string(),
            debug_logging: true,
            screensaver_timeout: "600".to_string(),
            screensaver_style: "maze".to_string(),
            screensaver_bouncing: "clock".to_string(),
            screensaver_games: "favorites".to_string(),
            screensaver_artwork: "fanart".to_string(),
            media_image_type: "boxart".to_string(),
            show_hidden: true,
            show_original_filenames: true,
            show_tags: false,
            music_track_name: false,
            music_visualizer: false,
            music_visualizer_style: "mirror".to_string(),
            list_left_right: "image".to_string(),
            detail_pane_side: "left".to_string(),
            detail_pane_side_portrait: "right".to_string(),
            hub_tile_size: "small".to_string(),
            grid_tile_size: "large".to_string(),
            start_screen: "insert-card".to_string(),
            swap_confirm_cancel: true,
            swap_options_view: true,
            region: "jp".to_string(),
            mister_names: true,
            crt_video_standard: "pal".to_string(),
            crt_aspect: "16:9".to_string(),
            crt_h_offset: 2,
            crt_v_offset: -1,
            crt_h_size: -3,
            crt_margin_h: 5,
            crt_margin_v: -2,
        };
        // A field left at its default would pass even if nothing saved it.
        let table = |s: &persist::SettingsState| toml::Table::try_from(s).expect("settings table");
        let defaults = table(&persist::SettingsState::default());
        let untested: Vec<String> = table(&saved)
            .into_iter()
            .filter(|(key, value)| key != "browse_layout" && defaults.get(key) == Some(value))
            .map(|(key, _)| key)
            .collect();
        assert!(
            untested.is_empty(),
            "give {untested:?} a value other than the default above"
        );
        let dir = std::env::temp_dir().join(format!("zaparoo-mirror-merge-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("temp dir");
        let path = dir.join("frontend.toml");
        zaparoo_core::config::save_settings_mirror(&path, settings::mirror_of(&saved))
            .expect("mirror saved");
        let config = zaparoo_core::config::load_config(&path);
        let _ = std::fs::remove_dir_all(&dir);

        let mut persisted = persist::PersistedState::default();
        merge_config_settings(&mut persisted, &config);

        assert_eq!(
            persisted.settings, saved,
            "a setting is not kept in frontend.toml, so MiSTer forgets it at power-off: add it to \
             SettingsConfig and SettingsMirror (zaparoo_core::config), settings::mirror_of and \
             merge_config_settings"
        );
    }

    #[test]
    fn a_hidden_header_logo_turns_an_unchosen_bouncing_logo_into_the_clock() {
        let mut s = persist::SettingsState {
            header_logo: "none".to_string(),
            ..persist::SettingsState::default()
        };
        assert!(migrate_screensaver(&mut s));
        assert_eq!(s.screensaver_bouncing, "clock");
        // Once chosen, never again.
        assert!(!migrate_screensaver(&mut s));
        let mut chosen = persist::SettingsState {
            header_logo: "none".to_string(),
            screensaver_bouncing: "logo".to_string(),
            ..persist::SettingsState::default()
        };
        assert!(!migrate_screensaver(&mut chosen));
        assert_eq!(chosen.screensaver_bouncing, "logo");
        let mut shown = persist::SettingsState::default();
        assert!(!migrate_screensaver(&mut shown));
        assert!(shown.screensaver_bouncing.is_empty());
    }
}
