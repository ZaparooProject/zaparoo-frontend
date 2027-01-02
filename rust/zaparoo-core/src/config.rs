// Zaparoo Frontend
// Copyright (c) 2026 Wizzo Pty Ltd and the Zaparoo Project contributors.
// SPDX-License-Identifier: LicenseRef-PolyForm-Noncommercial-1.0.0

use crate::input_actions;
use serde::Deserialize;
use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone)]
pub struct Config {
    pub core_endpoint: String,
    pub video_width: u32,
    pub video_height: u32,
    /// True when at least one of `[video] width` / `height` was present in
    /// the loaded `frontend.toml`. The desktop CRT preview uses this to
    /// distinguish "user wants the default 1920x1080" (in which case the
    /// preview canvas would be too large to upscale into a desktop window)
    /// from "user didn't write a [video] section at all" (in which case
    /// `--crt` overrides this to the 320x240 native CRT canvas).
    pub video_explicit: bool,
    /// Ask the windowing system for a fullscreen window at startup. Set by
    /// `[video] fullscreen` or the `--fullscreen` flag, and ignored on
    /// `MiSTer`, which owns the framebuffer outright. A fullscreen window's
    /// size belongs to the compositor, so `[video] width` / `height` are not
    /// applied alongside it.
    ///
    /// `None` means the key is absent, which is not the same as `false`: a
    /// runtime that presents like a console starts fullscreen on its own,
    /// and only an explicit `false` puts it back in a window.
    pub video_fullscreen: Option<bool>,
    pub debug_logging: bool,
    /// Language override for the UI. An empty string means "follow the host
    /// locale"; any non-empty value is treated as a BCP-47 tag (e.g.
    /// `en_US`, `ja`, `de_DE`). Populated from `[general] language` in the
    /// config file; the literal `auto` is normalized to an empty string.
    pub language: String,
    /// Key code → action name, in the numbering `input_actions` defines.
    /// Built at load time by merging `[input.keyboard]` overrides onto
    /// `input_actions::default_bindings()` and inverting.
    pub key_to_action: HashMap<i32, String>,
    /// Durable mirror of frontend-owned settings. These stay in
    /// `frontend.toml` so they survive `MiSTer`'s `/tmp` lifecycle.
    pub settings: SettingsConfig,
    /// First-run notices the user has acknowledged. Stored in
    /// `frontend.toml` (not `state.toml`) because `MiSTer`'s `/tmp`
    /// state is wiped on reboot — using state would re-show the notice
    /// every cold boot.
    pub notice: NoticeConfig,
    /// Optional override for the user customization root. When absent the
    /// frontend uses `platform_paths::custom_dir()` (zero-config default).
    /// The root holds `systems/` and `hub/` subfolders of override images
    /// named by id, served as-is — no tint pipeline — via the `custom-image`
    /// image provider. Configured via `[custom] dir` in `frontend.toml`.
    pub custom_dir: Option<String>,
    /// The user's own image for the insert card start screen, in place of its
    /// icon and text. Configured via `[custom] insert_card_image`; there is no
    /// row for it in Settings.
    pub insert_card_image: Option<String>,
    /// User-supplied system display-name overrides, keyed by system id.
    /// Parsed from the `[custom.system_names]` table in `frontend.toml`. Takes
    /// priority over the bundled `Names_MiSTer` localized data and the Core
    /// catalog name. Empty when the table is absent.
    pub system_names: HashMap<String, String>,
    /// The user's own menu sounds, from the `[custom.sounds]` table: a sound's
    /// key to a file name, a full path or `none`. What each value means is
    /// `zaparoo_app::sounds::Source`'s to say.
    pub sounds: HashMap<String, String>,
    /// Preferred artwork per system or folder, from the `[artwork]` table:
    /// a system id, or a system id, a slash and Core's launcher-relative
    /// folder path, mapped to an image type. Values that are not strings
    /// are dropped; `zaparoo_app::artwork_prefs` decides which apply.
    pub artwork: HashMap<String, String>,
    /// User color schemes from `[[themes]]`, in file order. Entries with a
    /// missing field, an invalid color or a repeated name are skipped and
    /// logged by the caller from `theme_skips`.
    pub themes: Vec<ThemeConfig>,
    /// Why each skipped `[[themes]]` entry was dropped, for the caller to
    /// log once the logger is up.
    pub theme_skips: Vec<String>,
    /// The `[[saved_tags]]` entries, in file order. An entry with a key of
    /// the wrong type reads as if the key were missing;
    /// `zaparoo_app::saved_tags::usable` decides which apply.
    pub saved_tags: Vec<SavedTagsConfig>,
    /// Why `frontend.toml` could not be used, when it exists but did not
    /// load. Everything above is then defaults, and nothing may be written
    /// back: a save would replace the user's file with those defaults.
    pub fault: Option<ConfigFault>,
    /// The file was not valid UTF-8 and loaded with its invalid bytes
    /// replaced. The next save rewrites it as UTF-8 and keeps the original
    /// beside it (see `ConfigDocument::write_if_changed`).
    pub recoded: bool,
}

/// A `frontend.toml` that exists but cannot be used. `load_config` runs
/// before the logger is installed, so it hands this back for the caller to
/// log and show rather than logging it itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConfigFault {
    /// The file is there but could not be read.
    Unreadable { path: PathBuf, error: String },
    /// The file is not valid TOML, or a key holds the wrong type of value.
    /// `line` is 1-based, and 0 when the parser gave no position.
    Invalid {
        path: PathBuf,
        line: usize,
        message: String,
    },
}

impl ConfigFault {
    pub fn path(&self) -> &Path {
        match self {
            Self::Unreadable { path, .. } | Self::Invalid { path, .. } => path,
        }
    }

    fn invalid(
        path: &Path,
        src: &str,
        span: Option<std::ops::Range<usize>>,
        message: &str,
    ) -> Self {
        let line = span
            .and_then(|span| src.get(..span.start))
            .map_or(0, |head| head.matches('\n').count() + 1);
        Self::Invalid {
            path: path.to_path_buf(),
            line,
            message: message.to_string(),
        }
    }
}

impl std::fmt::Display for ConfigFault {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unreadable { path, error } => {
                write!(f, "could not read {}: {error}", path.display())
            }
            Self::Invalid {
                path,
                line: 0,
                message,
            } => write!(f, "config parse error in {}: {message}", path.display()),
            Self::Invalid {
                path,
                line,
                message,
            } => write!(
                f,
                "config parse error in {} at line {line}: {message}",
                path.display()
            ),
        }
    }
}

/// The text of a config file, as every reader and writer sees it.
pub(crate) struct ConfigSource {
    pub(crate) text: String,
    /// The file held bytes that are not UTF-8; `text` has U+FFFD in their
    /// place.
    pub(crate) recoded: bool,
}

/// Read `frontend.toml` once, the same way for every caller. `Ok(None)` is
/// the first-run case of no file at all.
///
/// A file saved in another encoding (an editor on another machine writing a
/// legacy code page) still loads: its keys and plain values are ASCII, so
/// only the non-ASCII characters in a name or a comment are lost.
pub(crate) fn read_config_source(path: &Path) -> Result<Option<ConfigSource>, ConfigFault> {
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => {
            return Err(ConfigFault::Unreadable {
                path: path.to_path_buf(),
                error: e.to_string(),
            })
        }
    };
    let (text, recoded) = match String::from_utf8(bytes) {
        Ok(text) => (text, false),
        Err(e) => (String::from_utf8_lossy(e.as_bytes()).into_owned(), true),
    };
    Ok(Some(ConfigSource { text, recoded }))
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SettingsConfig {
    pub interface_profile: Option<String>,
    pub orientation: Option<String>,
    pub vertical_games_only: Option<bool>,
    pub clock_format: Option<String>,
    // Round 10: split into per-screen fields below.
    // `settings_config_from_raw` already folds the legacy `browse_layout`
    // key into both as a fallback, so this consumed struct no longer
    // exposes the single field at all.
    pub systems_browse_layout: Option<String>,
    pub games_browse_layout: Option<String>,
    pub favorites_sort: Option<String>,
    pub systems_sort: Option<String>,
    pub system_logo_style: Option<String>,
    pub color_scheme: Option<String>,
    pub color_intensity: Option<String>,
    pub metadata_scraper: Option<String>,
    pub button_layout: Option<String>,
    pub mouse_enabled: Option<bool>,
    pub reduce_motion: Option<bool>,
    pub menu_sounds: Option<String>,
    pub screen_reader: Option<bool>,
    pub speech_speed: Option<String>,
    pub speech_pitch: Option<String>,
    pub speech_volume: Option<String>,
    pub speech_detail: Option<String>,
    pub choose_profile_at_startup: Option<bool>,
    pub start_screen: Option<String>,
    pub show_menu_row: Option<bool>,
    pub show_help_bar: Option<bool>,
    pub background_image: Option<String>,
    pub game_background: Option<String>,
    pub background_blur: Option<i32>,
    pub background_dim: Option<i32>,
    pub background_list_style: Option<String>,
    pub header_logo: Option<String>,
    pub header_logo_image: Option<String>,
    pub screensaver_timeout: Option<String>,
    pub screensaver_style: Option<String>,
    pub screensaver_bouncing: Option<String>,
    pub screensaver_games: Option<String>,
    pub screensaver_artwork: Option<String>,
    pub media_image_type: Option<String>,
    pub favorites_grouping: Option<String>,
    /// The other lists' order and grouping (`LIST_VIEW_KEYS`).
    pub liked_sort: Option<String>,
    pub liked_grouping: Option<String>,
    pub play_later_sort: Option<String>,
    pub play_later_grouping: Option<String>,
    pub disliked_sort: Option<String>,
    pub disliked_grouping: Option<String>,
    pub top_played_grouping: Option<String>,
    /// The id of the deck the Hub is filtered by.
    pub deck_filter: Option<String>,
    pub show_hidden: Option<bool>,
    pub show_original_filenames: Option<bool>,
    pub show_tags: Option<bool>,
    pub music_track_name: Option<bool>,
    pub music_visualizer: Option<bool>,
    pub music_visualizer_style: Option<String>,
    pub list_left_right: Option<String>,
    pub detail_pane_side: Option<String>,
    pub detail_pane_side_portrait: Option<String>,
    pub hub_tile_size: Option<String>,
    pub grid_tile_size: Option<String>,
    pub swap_confirm_cancel: Option<bool>,
    pub swap_options_view: Option<bool>,
    /// Retired from Hub use (the Hub grid is a persisted `[[hub.items]]`
    /// layout now — see `hub_layout.rs`, which consumes this ONCE as a
    /// migration input when seeding a layout for the first time, then never
    /// reads it again). No writer touches this anymore, but the key stays
    /// in `SettingsConfig` so `load_config` can still parse it, and
    /// `save_hidden_browse_prefs` still writes back whatever value it
    /// loaded so an existing user's list isn't silently dropped from their
    /// config file the next time an unrelated hidden-prefs save fires.
    pub hidden_categories: Vec<String>,
    /// Systems grid hide/unhide — unrelated to the Hub, unchanged.
    pub hidden_system_ids: Vec<String>,
    pub region: Option<String>,
    pub mister_names: Option<bool>,
    pub crt_video_standard: Option<String>,
    pub crt_aspect: Option<String>,
    pub crt_h_offset: Option<i32>,
    pub crt_v_offset: Option<i32>,
    pub crt_h_size: Option<i32>,
    pub crt_margin_h: Option<i32>,
    pub crt_margin_v: Option<i32>,
}

#[allow(
    clippy::struct_excessive_bools,
    reason = "flat settings mirror; each bool is an independent user-visible toggle"
)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SettingsMirror<'a> {
    pub resolution: &'a str,
    pub language: &'a str,
    pub interface_profile: &'a str,
    pub orientation: &'a str,
    pub vertical_games_only: bool,
    pub clock_format: &'a str,
    pub systems_browse_layout: &'a str,
    pub games_browse_layout: &'a str,
    pub system_logo_style: &'a str,
    pub color_scheme: &'a str,
    pub color_intensity: &'a str,
    pub metadata_scraper: &'a str,
    pub button_layout: &'a str,
    pub mouse_enabled: bool,
    pub reduce_motion: bool,
    pub menu_sounds: &'a str,
    pub screen_reader: bool,
    pub speech_speed: &'a str,
    pub speech_pitch: &'a str,
    pub speech_volume: &'a str,
    pub speech_detail: &'a str,
    pub choose_profile_at_startup: bool,
    pub start_screen: &'a str,
    pub show_menu_row: bool,
    pub show_help_bar: bool,
    pub background_image: &'a str,
    pub game_background: &'a str,
    pub background_blur: i32,
    pub background_dim: i32,
    pub background_list_style: &'a str,
    pub header_logo: &'a str,
    pub header_logo_image: &'a str,
    pub debug_logging: bool,
    pub screensaver_timeout: &'a str,
    pub screensaver_style: &'a str,
    pub screensaver_bouncing: &'a str,
    pub screensaver_games: &'a str,
    pub screensaver_artwork: &'a str,
    pub media_image_type: &'a str,
    pub favorites_grouping: &'a str,
    pub show_hidden: bool,
    pub show_original_filenames: bool,
    pub show_tags: bool,
    pub music_track_name: bool,
    pub music_visualizer: bool,
    pub music_visualizer_style: &'a str,
    pub list_left_right: &'a str,
    pub detail_pane_side: &'a str,
    pub detail_pane_side_portrait: &'a str,
    pub hub_tile_size: &'a str,
    pub grid_tile_size: &'a str,
    pub swap_confirm_cancel: bool,
    pub swap_options_view: bool,
    pub region: &'a str,
    pub mister_names: bool,
    pub crt_video_standard: &'a str,
    pub crt_aspect: &'a str,
    pub crt_h_offset: i32,
    pub crt_v_offset: i32,
    pub crt_h_size: i32,
    pub crt_margin_h: i32,
    pub crt_margin_v: i32,
}

/// One `[[themes]]` entry: a color scheme the user wrote by hand. The
/// colors are kept as written (`#RRGGBB`); the palette derives every other
/// role from them, as it does for the built-in presets.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ThemeConfig {
    pub name: String,
    pub primary: String,
    pub accent: String,
    pub text: String,
}

/// One `[[saved_tags]]` entry: a named set of tags for the systems it lists.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SavedTagsConfig {
    pub name: String,
    pub systems: Vec<String>,
    pub tags: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NoticeConfig {
    pub commercial_ack: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            core_endpoint: "ws://localhost:7497/api/v0.1".into(),
            video_width: 1920,
            video_height: 1080,
            video_explicit: false,
            video_fullscreen: None,
            debug_logging: false,
            language: String::new(),
            key_to_action: input_actions::invert(&input_actions::default_bindings()),
            settings: SettingsConfig::default(),
            notice: NoticeConfig::default(),
            custom_dir: None,
            insert_card_image: None,
            system_names: HashMap::new(),
            sounds: HashMap::new(),
            artwork: HashMap::new(),
            themes: Vec::new(),
            theme_skips: Vec::new(),
            saved_tags: Vec::new(),
            fault: None,
            recoded: false,
        }
    }
}

#[derive(Deserialize, Default)]
struct RawConfig {
    #[serde(default)]
    general: RawGeneral,
    #[serde(default)]
    core: RawCore,
    #[serde(default)]
    video: RawVideo,
    #[serde(default)]
    logging: RawLogging,
    #[serde(default)]
    input: RawInput,
    #[serde(default)]
    settings: RawSettings,
    #[serde(default)]
    notice: RawNotice,
    #[serde(default)]
    custom: RawCustom,
    #[serde(default)]
    artwork: HashMap<String, toml::Value>,
    #[serde(default)]
    themes: Vec<RawTheme>,
    #[serde(default)]
    saved_tags: Vec<toml::Value>,
}

#[derive(Deserialize, Default)]
struct RawTheme {
    name: Option<String>,
    primary: Option<String>,
    accent: Option<String>,
    text: Option<String>,
}

/// `#RRGGBB`, with or without the leading `#`.
fn theme_color(value: Option<&String>) -> Option<String> {
    let hex = value?.trim().trim_start_matches('#');
    (hex.len() == 6 && hex.chars().all(|c| c.is_ascii_hexdigit()))
        .then(|| format!("#{}", hex.to_ascii_lowercase()))
}

fn themes_from_raw(raw: Vec<RawTheme>) -> (Vec<ThemeConfig>, Vec<String>) {
    let mut themes: Vec<ThemeConfig> = Vec::new();
    let mut skips = Vec::new();
    for (index, entry) in raw.into_iter().enumerate() {
        let name = entry.name.as_deref().map(str::trim).unwrap_or_default();
        let label = if name.is_empty() {
            format!("entry {}", index + 1)
        } else {
            format!("\"{name}\"")
        };
        if name.is_empty() {
            skips.push(format!("theme {label}: missing name"));
            continue;
        }
        if themes.iter().any(|t| t.name == name) {
            skips.push(format!("theme {label}: duplicate name"));
            continue;
        }
        let colors = (
            theme_color(entry.primary.as_ref()),
            theme_color(entry.accent.as_ref()),
            theme_color(entry.text.as_ref()),
        );
        let (Some(primary), Some(accent), Some(text)) = colors else {
            skips.push(format!(
                "theme {label}: primary, accent and text must each be #RRGGBB"
            ));
            continue;
        };
        themes.push(ThemeConfig {
            name: name.to_string(),
            primary,
            accent,
            text,
        });
    }
    (themes, skips)
}

fn saved_tags_from_raw(entry: &toml::Value) -> SavedTagsConfig {
    let list = |key: &str| {
        let values = entry.get(key).and_then(toml::Value::as_array);
        clean_strings(values.into_iter().flatten().map(toml::Value::as_str))
    };
    SavedTagsConfig {
        name: entry
            .get("name")
            .and_then(toml::Value::as_str)
            .unwrap_or_default()
            .trim()
            .to_string(),
        systems: list("systems"),
        tags: list("tags"),
    }
}

/// The strings of a list, trimmed, without the empty ones. A list that holds
/// anything else is not read in part: it comes back empty.
fn clean_strings<'a>(values: impl Iterator<Item = Option<&'a str>>) -> Vec<String> {
    let strings: Option<Vec<&str>> = values.collect();
    strings
        .unwrap_or_default()
        .into_iter()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
        .collect()
}

/// The same entry read from the document being edited.
fn saved_tags_from_table(table: &toml_edit::Table) -> SavedTagsConfig {
    let list = |key: &str| {
        let values = table.get(key).and_then(toml_edit::Item::as_array);
        clean_strings(values.into_iter().flatten().map(toml_edit::Value::as_str))
    };
    SavedTagsConfig {
        name: table
            .get("name")
            .and_then(toml_edit::Item::as_str)
            .unwrap_or_default()
            .trim()
            .to_string(),
        systems: list("systems"),
        tags: list("tags"),
    }
}

#[derive(Deserialize, Default)]
struct RawGeneral {
    language: Option<String>,
}

#[derive(Deserialize, Default)]
struct RawCore {
    endpoint: Option<String>,
}

#[derive(Deserialize, Default)]
struct RawVideo {
    width: Option<u32>,
    height: Option<u32>,
    fullscreen: Option<bool>,
}

#[derive(Deserialize, Default)]
struct RawLogging {
    debug: Option<bool>,
}

#[derive(Deserialize, Default)]
struct RawInput {
    #[serde(default)]
    keyboard: HashMap<String, Vec<String>>,
}

#[derive(Deserialize, Default)]
struct RawSettings {
    interface_profile: Option<String>,
    orientation: Option<String>,
    vertical_games_only: Option<bool>,
    clock_format: Option<String>,
    // Round 10: pre-round-10 config files only have this key. Kept for
    // parse compatibility; `settings_config_from_raw` folds it into both
    // new fields below as a fallback, mirroring `favorites_grouped`'s
    // legacy-bool-to-string migration just above `favorites_grouping`.
    browse_layout: Option<String>,
    systems_browse_layout: Option<String>,
    games_browse_layout: Option<String>,
    favorites_sort: Option<String>,
    systems_sort: Option<String>,
    system_logo_style: Option<String>,
    color_scheme: Option<String>,
    color_intensity: Option<String>,
    metadata_scraper: Option<String>,
    button_layout: Option<String>,
    mouse_enabled: Option<bool>,
    reduce_motion: Option<bool>,
    menu_sounds: Option<String>,
    screen_reader: Option<bool>,
    speech_speed: Option<String>,
    speech_pitch: Option<String>,
    speech_volume: Option<String>,
    speech_detail: Option<String>,
    choose_profile_at_startup: Option<bool>,
    start_screen: Option<String>,
    show_menu_row: Option<bool>,
    show_help_bar: Option<bool>,
    background_image: Option<String>,
    game_background: Option<String>,
    background_blur: Option<i32>,
    background_dim: Option<i32>,
    background_list_style: Option<String>,
    header_logo: Option<String>,
    header_logo_image: Option<String>,
    screensaver_timeout: Option<String>,
    screensaver_style: Option<String>,
    screensaver_bouncing: Option<String>,
    screensaver_games: Option<String>,
    screensaver_artwork: Option<String>,
    media_image_type: Option<String>,
    favorites_grouping: Option<String>,
    // Pre-release compatibility: early grouped-Favorites builds wrote a bool.
    favorites_grouped: Option<bool>,
    liked_sort: Option<String>,
    liked_grouping: Option<String>,
    play_later_sort: Option<String>,
    play_later_grouping: Option<String>,
    disliked_sort: Option<String>,
    disliked_grouping: Option<String>,
    top_played_grouping: Option<String>,
    deck_filter: Option<String>,
    show_hidden: Option<bool>,
    show_original_filenames: Option<bool>,
    show_tags: Option<bool>,
    music_track_name: Option<bool>,
    music_visualizer: Option<bool>,
    music_visualizer_style: Option<String>,
    list_left_right: Option<String>,
    detail_pane_side: Option<String>,
    detail_pane_side_portrait: Option<String>,
    hub_tile_size: Option<String>,
    grid_tile_size: Option<String>,
    swap_confirm_cancel: Option<bool>,
    swap_options_view: Option<bool>,
    #[serde(default)]
    hidden_categories: Vec<String>,
    #[serde(default)]
    hidden_system_ids: Vec<String>,
    region: Option<String>,
    mister_names: Option<bool>,
    crt_video_standard: Option<String>,
    crt_aspect: Option<String>,
    crt_h_offset: Option<i32>,
    crt_v_offset: Option<i32>,
    crt_h_size: Option<i32>,
    crt_margin_h: Option<i32>,
    crt_margin_v: Option<i32>,
}

#[derive(Deserialize, Default)]
struct RawNotice {
    commercial_ack: Option<bool>,
}

#[derive(Deserialize, Default)]
struct RawCustom {
    dir: Option<String>,
    insert_card_image: Option<String>,
    #[serde(default)]
    system_names: HashMap<String, String>,
    #[serde(default)]
    sounds: HashMap<String, String>,
}

/// A table's entries with both sides trimmed, without the blank ones.
fn trimmed(table: HashMap<String, String>) -> HashMap<String, String> {
    table
        .into_iter()
        .map(|(k, v)| (k.trim().to_string(), v.trim().to_string()))
        .filter(|(k, v)| !k.is_empty() && !v.is_empty())
        .collect()
}

/// Parse everything the frontend reads from the file, so one fault covers
/// both halves: `[hub]` is loaded separately by `hub_layout`, and a layout
/// that failed to parse there would be replaced by the seeded default on
/// the next save.
fn parse_config(path: &Path, src: &str) -> Result<RawConfig, ConfigFault> {
    let raw: RawConfig =
        toml::from_str(src).map_err(|e| ConfigFault::invalid(path, src, e.span(), e.message()))?;
    crate::hub_layout::check_source(src)
        .map_err(|e| ConfigFault::invalid(path, src, e.span(), e.message()))?;
    Ok(raw)
}

pub fn load_config(path: &Path) -> Config {
    let mut cfg = Config::default();
    // A missing file is the first-run case, and a file that will not load
    // leaves a fault for the caller to report. Neither returns early: the
    // env-var override below must still apply, otherwise an invocation like
    // `ZAPAROO_CORE_ENDPOINT=… just run` silently falls back to the
    // localhost default and the frontend sits in CONNECTING forever.
    let raw = match read_config_source(path) {
        Ok(Some(source)) => {
            cfg.recoded = source.recoded;
            match parse_config(path, &source.text) {
                Ok(raw) => raw,
                Err(fault) => {
                    cfg.fault = Some(fault);
                    RawConfig::default()
                }
            }
        }
        Ok(None) => RawConfig::default(),
        Err(fault) => {
            cfg.fault = Some(fault);
            RawConfig::default()
        }
    };
    if let Some(lang) = raw.general.language {
        // "auto" is the documented opt-in to system-locale detection; treat
        // it as an empty override so the caller falls back to the host locale.
        cfg.language = if lang.eq_ignore_ascii_case("auto") {
            String::new()
        } else {
            lang
        };
    }
    if let Some(ep) = raw.core.endpoint {
        cfg.core_endpoint = ep;
    }
    // Env-var override wins over both the built-in default and any
    // frontend.toml setting. Used by run-dev.sh to point the frontend at
    // mock-core (port 27497) without forcing the user to maintain a
    // throwaway frontend.toml.
    if let Ok(ep) = std::env::var("ZAPAROO_CORE_ENDPOINT") {
        if !ep.is_empty() {
            cfg.core_endpoint = ep;
        }
    }
    cfg.video_explicit = raw.video.width.is_some() || raw.video.height.is_some();
    if let Some(w) = raw.video.width {
        cfg.video_width = w;
    }
    if let Some(h) = raw.video.height {
        cfg.video_height = h;
    }
    cfg.video_fullscreen = raw.video.fullscreen;
    if let Some(d) = raw.logging.debug {
        cfg.debug_logging = d;
    }
    if !raw.input.keyboard.is_empty() {
        let mut merged = input_actions::default_bindings();
        for (action, keys) in raw.input.keyboard {
            merged.insert(action, keys);
        }
        cfg.key_to_action = input_actions::invert(&merged);
    }
    cfg.settings = settings_config_from_raw(raw.settings);
    (cfg.themes, cfg.theme_skips) = themes_from_raw(raw.themes);
    cfg.saved_tags = raw.saved_tags.iter().map(saved_tags_from_raw).collect();
    cfg.notice = NoticeConfig {
        commercial_ack: raw.notice.commercial_ack.unwrap_or(false),
    };
    cfg.custom_dir = raw
        .custom
        .dir
        .map(|value| value.trim().to_string())
        .filter(|s| !s.is_empty());
    cfg.insert_card_image = trim_opt(raw.custom.insert_card_image).filter(|path| !path.is_empty());
    // A stray `"" = "x"` line must not shadow a real system or render blank.
    cfg.system_names = trimmed(raw.custom.system_names);
    cfg.sounds = trimmed(raw.custom.sounds);
    cfg.artwork = raw
        .artwork
        .into_iter()
        .filter_map(|(k, v)| v.as_str().map(|v| (k, v.to_string())))
        .collect();
    cfg
}

fn trim_opt(value: Option<String>) -> Option<String> {
    value.map(|s| s.trim().to_string())
}

fn normalize_string_list(values: Vec<String>) -> Vec<String> {
    let mut out = Vec::with_capacity(values.len());
    for value in values {
        let trimmed = value.trim().to_string();
        if !trimmed.is_empty() && !out.contains(&trimmed) {
            out.push(trimmed);
        }
    }
    out
}

fn settings_config_from_raw(raw: RawSettings) -> SettingsConfig {
    SettingsConfig {
        interface_profile: trim_opt(raw.interface_profile),
        orientation: trim_opt(raw.orientation),
        vertical_games_only: raw.vertical_games_only,
        clock_format: trim_opt(raw.clock_format),
        // Round 10: prefer the new per-screen key; fall back to the
        // legacy single key for an existing user's config file. Same
        // `.or_else` shape `favorites_grouping` uses for its own
        // legacy-bool migration below.
        systems_browse_layout: trim_opt(raw.systems_browse_layout)
            .or_else(|| trim_opt(raw.browse_layout.clone())),
        games_browse_layout: trim_opt(raw.games_browse_layout)
            .or_else(|| trim_opt(raw.browse_layout)),
        favorites_sort: trim_opt(raw.favorites_sort),
        systems_sort: trim_opt(raw.systems_sort),
        system_logo_style: trim_opt(raw.system_logo_style),
        color_scheme: trim_opt(raw.color_scheme),
        color_intensity: trim_opt(raw.color_intensity),
        metadata_scraper: trim_opt(raw.metadata_scraper),
        button_layout: trim_opt(raw.button_layout),
        mouse_enabled: raw.mouse_enabled,
        reduce_motion: raw.reduce_motion,
        menu_sounds: trim_opt(raw.menu_sounds),
        screen_reader: raw.screen_reader,
        speech_speed: trim_opt(raw.speech_speed),
        speech_pitch: trim_opt(raw.speech_pitch),
        speech_volume: trim_opt(raw.speech_volume),
        speech_detail: trim_opt(raw.speech_detail),
        choose_profile_at_startup: raw.choose_profile_at_startup,
        start_screen: trim_opt(raw.start_screen),
        show_menu_row: raw.show_menu_row,
        show_help_bar: raw.show_help_bar,
        background_image: trim_opt(raw.background_image),
        game_background: trim_opt(raw.game_background),
        background_blur: raw.background_blur,
        background_dim: raw.background_dim,
        background_list_style: trim_opt(raw.background_list_style),
        header_logo: trim_opt(raw.header_logo),
        header_logo_image: trim_opt(raw.header_logo_image),
        screensaver_timeout: trim_opt(raw.screensaver_timeout),
        screensaver_style: trim_opt(raw.screensaver_style),
        screensaver_bouncing: trim_opt(raw.screensaver_bouncing),
        screensaver_games: trim_opt(raw.screensaver_games),
        screensaver_artwork: trim_opt(raw.screensaver_artwork),
        media_image_type: trim_opt(raw.media_image_type),
        favorites_grouping: trim_opt(raw.favorites_grouping).or_else(|| {
            raw.favorites_grouped
                .map(|grouped| if grouped { "system" } else { "none" }.to_string())
        }),
        liked_sort: trim_opt(raw.liked_sort),
        liked_grouping: trim_opt(raw.liked_grouping),
        play_later_sort: trim_opt(raw.play_later_sort),
        play_later_grouping: trim_opt(raw.play_later_grouping),
        disliked_sort: trim_opt(raw.disliked_sort),
        disliked_grouping: trim_opt(raw.disliked_grouping),
        top_played_grouping: trim_opt(raw.top_played_grouping),
        deck_filter: trim_opt(raw.deck_filter),
        show_hidden: raw.show_hidden,
        show_original_filenames: raw.show_original_filenames,
        show_tags: raw.show_tags,
        music_track_name: raw.music_track_name,
        music_visualizer: raw.music_visualizer,
        music_visualizer_style: trim_opt(raw.music_visualizer_style),
        list_left_right: trim_opt(raw.list_left_right),
        detail_pane_side: trim_opt(raw.detail_pane_side),
        detail_pane_side_portrait: trim_opt(raw.detail_pane_side_portrait),
        hub_tile_size: trim_opt(raw.hub_tile_size),
        grid_tile_size: trim_opt(raw.grid_tile_size),
        swap_confirm_cancel: raw.swap_confirm_cancel,
        swap_options_view: raw.swap_options_view,
        hidden_categories: normalize_string_list(raw.hidden_categories),
        hidden_system_ids: normalize_string_list(raw.hidden_system_ids),
        region: trim_opt(raw.region),
        mister_names: raw.mister_names,
        crt_video_standard: trim_opt(raw.crt_video_standard),
        crt_aspect: trim_opt(raw.crt_aspect),
        crt_h_offset: raw.crt_h_offset,
        crt_v_offset: raw.crt_v_offset,
        crt_h_size: raw.crt_h_size,
        crt_margin_h: raw.crt_margin_h,
        crt_margin_v: raw.crt_margin_v,
    }
}

// ── Format-preserving writes ────────────────────────────────────────────
//
// `load_config` above reads through plain `toml`/serde (`RawConfig` et al)
// because the read side never needs to round-trip formatting. The write
// side does: a hand-edited `frontend.toml` is an expected, supported way to
// configure the Hub layout (`hub_layout.rs`) and everything else in this
// file, and a save that silently drops comments or reorders keys every
// time the user touches an unrelated setting is hostile to that workflow.
// `toml_edit::DocumentMut` parses and re-serializes losslessly; the
// `set_*` helpers below additionally skip writing a key whose value hasn't
// changed, so an unrelated save doesn't even touch that key's own
// formatting/quoting — only genuinely changed keys are rewritten.

/// Get a mutable reference to a TOML section table, creating it if absent.
pub(crate) fn section_mut<'a>(
    doc: &'a mut toml_edit::DocumentMut,
    key: &'static str,
    path: &Path,
) -> Result<&'a mut toml_edit::Table, String> {
    doc.entry(key)
        .or_insert_with(|| toml_edit::Item::Table(toml_edit::Table::new()))
        .as_table_mut()
        .ok_or_else(|| format!("config key [{key}] in {} is not a table", path.display()))
}

/// A config file opened for a format-preserving edit: change `doc`, then
/// `write_if_changed`.
pub(crate) struct ConfigDocument {
    pub(crate) doc: toml_edit::DocumentMut,
    before: String,
    recoded: bool,
}

pub(crate) fn read_config_document(path: &Path) -> Result<ConfigDocument, String> {
    let source = read_config_source(path).map_err(|fault| fault.to_string())?;
    let (text, recoded) = source.map_or_else(
        || (String::new(), false),
        |source| (source.text, source.recoded),
    );
    let doc = text
        .parse::<toml_edit::DocumentMut>()
        .map_err(|e| ConfigFault::invalid(path, &text, e.span(), e.message()).to_string())?;
    Ok(ConfigDocument {
        before: doc.to_string(),
        doc,
        recoded,
    })
}

/// Where the original of a file that was not valid UTF-8 is kept.
pub fn backup_path(path: &Path) -> PathBuf {
    let mut buf = path.as_os_str().to_owned();
    buf.push(".bak");
    PathBuf::from(buf)
}

impl ConfigDocument {
    /// Write the document back, unless nothing changed.
    ///
    /// A file that was not valid UTF-8 is always rewritten, so it is read
    /// cleanly from then on, and its original bytes are kept beside it
    /// first. An earlier backup is left alone, and a backup that cannot be
    /// made fails the save instead of losing the original.
    pub(crate) fn write_if_changed(self, path: &Path) -> Result<(), String> {
        let after = self.doc.to_string();
        if self.recoded {
            let backup = backup_path(path);
            if !backup.exists() {
                std::fs::copy(path, &backup)
                    .map_err(|e| format!("could not back up {}: {e}", path.display()))?;
            }
        } else if after == self.before {
            return Ok(());
        }
        write_atomic(path, after.as_bytes())
            .map_err(|e| format!("could not write {}: {e}", path.display()))
    }
}

/// Set a string value, but only if it differs from what's already there —
/// leaves that key's original formatting/quoting untouched on a no-op save.
pub(crate) fn set_str(table: &mut toml_edit::Table, key: &str, value: &str) {
    if table.get(key).and_then(toml_edit::Item::as_str) != Some(value) {
        table.insert(key, toml_edit::value(value));
    }
}

pub(crate) fn set_bool(table: &mut toml_edit::Table, key: &str, value: bool) {
    if table.get(key).and_then(toml_edit::Item::as_bool) != Some(value) {
        table.insert(key, toml_edit::value(value));
    }
}

pub(crate) fn set_int(table: &mut toml_edit::Table, key: &str, value: i64) {
    if table.get(key).and_then(toml_edit::Item::as_integer) != Some(value) {
        table.insert(key, toml_edit::value(value));
    }
}

/// Set a string-array value (trimmed, empties dropped, order preserved, NOT
/// deduped — matches `normalize_string_list`'s read-side dedup being the
/// only place duplicates are actually collapsed), skipping the write when
/// the cleaned list already matches what's stored.
pub(crate) fn set_string_list(table: &mut toml_edit::Table, key: &str, values: &[String]) {
    let cleaned: Vec<&str> = values
        .iter()
        .map(|v| v.trim())
        .filter(|v| !v.is_empty())
        .collect();
    let unchanged = table
        .get(key)
        .and_then(toml_edit::Item::as_array)
        .is_some_and(|arr| {
            arr.len() == cleaned.len()
                && arr
                    .iter()
                    .zip(&cleaned)
                    .all(|(item, want)| item.as_str() == Some(*want))
        });
    if unchanged {
        return;
    }
    let mut arr = toml_edit::Array::new();
    for v in cleaned {
        arr.push(v);
    }
    table.insert(key, toml_edit::value(arr));
}

/// The background rows of `[settings]`. No image is no key at all.
fn set_background_settings(settings: &mut toml_edit::Table, mirror: &SettingsMirror<'_>) {
    let background_image = mirror.background_image.trim();
    if background_image.is_empty() {
        settings.remove("background_image");
    } else {
        set_str(settings, "background_image", background_image);
    }
    set_str(settings, "game_background", mirror.game_background.trim());
    set_int(
        settings,
        "background_blur",
        i64::from(mirror.background_blur.clamp(0, 100)),
    );
    set_int(settings, "background_dim", i64::from(mirror.background_dim));
    set_str(
        settings,
        "background_list_style",
        mirror.background_list_style.trim(),
    );
}

/// The header logo rows of `[settings]`. No image is no key at all.
fn set_screensaver_settings(settings: &mut toml_edit::Table, mirror: &SettingsMirror<'_>) {
    set_str(
        settings,
        "screensaver_timeout",
        mirror.screensaver_timeout.trim(),
    );
    set_str(
        settings,
        "screensaver_style",
        mirror.screensaver_style.trim(),
    );
    // Never chosen stays unwritten, so the first-load migration can still
    // tell it from an explicit choice.
    let bouncing = mirror.screensaver_bouncing.trim();
    if bouncing.is_empty() {
        settings.remove("screensaver_bouncing");
    } else {
        set_str(settings, "screensaver_bouncing", bouncing);
    }
    set_str(
        settings,
        "screensaver_games",
        mirror.screensaver_games.trim(),
    );
    set_str(
        settings,
        "screensaver_artwork",
        mirror.screensaver_artwork.trim(),
    );
}

fn set_header_logo_settings(settings: &mut toml_edit::Table, mirror: &SettingsMirror<'_>) {
    set_str(settings, "header_logo", mirror.header_logo.trim());
    let image = mirror.header_logo_image.trim();
    if image.is_empty() {
        settings.remove("header_logo_image");
    } else {
        set_str(settings, "header_logo_image", image);
    }
}

/// The music player's own choices.
fn set_music_settings(settings: &mut toml_edit::Table, mirror: &SettingsMirror<'_>) {
    set_bool(settings, "music_track_name", mirror.music_track_name);
    set_bool(settings, "music_visualizer", mirror.music_visualizer);
    set_str(
        settings,
        "music_visualizer_style",
        mirror.music_visualizer_style.trim(),
    );
}

/// What Left and Right do in a detailed list, and where its pane sits.
fn set_detailed_list_settings(settings: &mut toml_edit::Table, mirror: &SettingsMirror<'_>) {
    set_str(settings, "list_left_right", mirror.list_left_right.trim());
    set_str(settings, "detail_pane_side", mirror.detail_pane_side.trim());
    set_str(
        settings,
        "detail_pane_side_portrait",
        mirror.detail_pane_side_portrait.trim(),
    );
}

/// The analog output: its standard, shape and calibration.
fn set_crt_settings(settings: &mut toml_edit::Table, mirror: &SettingsMirror<'_>) {
    set_str(
        settings,
        "crt_video_standard",
        normalize_crt_video_standard(mirror.crt_video_standard),
    );
    set_str(
        settings,
        "crt_aspect",
        normalize_crt_aspect(mirror.crt_aspect),
    );
    let (crt_h, crt_v) = clamp_crt_offsets(mirror.crt_h_offset, mirror.crt_v_offset);
    set_int(settings, "crt_h_offset", i64::from(crt_h));
    set_int(settings, "crt_v_offset", i64::from(crt_v));
    set_int(
        settings,
        "crt_h_size",
        i64::from(clamp_crt_h_size(mirror.crt_h_size)),
    );
    let margins = CrtMargins::new(mirror.crt_margin_h, mirror.crt_margin_v);
    set_int(settings, "crt_margin_h", i64::from(margins.h));
    set_int(settings, "crt_margin_v", i64::from(margins.v));
}

pub fn save_settings_mirror(path: &Path, mirror: SettingsMirror<'_>) -> Result<(), String> {
    let mut file = read_config_document(path)?;
    let doc = &mut file.doc;

    let general = section_mut(doc, "general", path)?;
    set_str(
        general,
        "language",
        &normalize_language_override(mirror.language),
    );

    let video = section_mut(doc, "video", path)?;
    video.remove("backend");
    if let Some((width, height)) = parse_resolution_override(mirror.resolution) {
        set_int(video, "width", i64::from(width));
        set_int(video, "height", i64::from(height));
    } else {
        video.remove("width");
        video.remove("height");
    }

    let settings = section_mut(doc, "settings", path)?;
    set_str(
        settings,
        "interface_profile",
        mirror.interface_profile.trim(),
    );
    set_str(settings, "orientation", mirror.orientation.trim());
    set_bool(settings, "vertical_games_only", mirror.vertical_games_only);
    set_str(settings, "clock_format", mirror.clock_format.trim());
    // Round 10: retire the legacy single key the same way
    // `favorites_grouped` was retired below, in favor of the two
    // per-screen keys -- a fresh write never leaves a stale
    // `browse_layout` behind for a future load to second-guess.
    settings.remove("browse_layout");
    set_str(
        settings,
        "systems_browse_layout",
        mirror.systems_browse_layout.trim(),
    );
    set_str(
        settings,
        "games_browse_layout",
        mirror.games_browse_layout.trim(),
    );
    set_str(
        settings,
        "system_logo_style",
        mirror.system_logo_style.trim(),
    );
    set_str(settings, "color_scheme", mirror.color_scheme.trim());
    set_str(settings, "color_intensity", mirror.color_intensity.trim());
    set_str(settings, "metadata_scraper", mirror.metadata_scraper.trim());
    set_str(settings, "button_layout", mirror.button_layout.trim());
    set_bool(settings, "mouse_enabled", mirror.mouse_enabled);
    set_bool(settings, "reduce_motion", mirror.reduce_motion);
    set_str(settings, "menu_sounds", mirror.menu_sounds.trim());
    set_bool(settings, "screen_reader", mirror.screen_reader);
    set_str(settings, "speech_speed", mirror.speech_speed.trim());
    set_str(settings, "speech_pitch", mirror.speech_pitch.trim());
    set_str(settings, "speech_volume", mirror.speech_volume.trim());
    set_str(settings, "speech_detail", mirror.speech_detail.trim());
    set_bool(
        settings,
        "choose_profile_at_startup",
        mirror.choose_profile_at_startup,
    );
    set_bool(settings, "show_menu_row", mirror.show_menu_row);
    set_bool(settings, "show_help_bar", mirror.show_help_bar);
    set_background_settings(settings, &mirror);
    set_header_logo_settings(settings, &mirror);
    set_str(settings, "start_screen", mirror.start_screen.trim());
    set_screensaver_settings(settings, &mirror);
    set_str(settings, "media_image_type", mirror.media_image_type.trim());
    settings.remove("favorites_grouped");
    set_str(
        settings,
        "favorites_grouping",
        mirror.favorites_grouping.trim(),
    );
    set_bool(settings, "show_hidden", mirror.show_hidden);
    set_bool(
        settings,
        "show_original_filenames",
        mirror.show_original_filenames,
    );
    set_bool(settings, "show_tags", mirror.show_tags);
    set_music_settings(settings, &mirror);
    set_detailed_list_settings(settings, &mirror);
    set_str(settings, "hub_tile_size", mirror.hub_tile_size.trim());
    set_str(settings, "grid_tile_size", mirror.grid_tile_size.trim());
    set_bool(settings, "swap_confirm_cancel", mirror.swap_confirm_cancel);
    set_bool(settings, "swap_options_view", mirror.swap_options_view);
    set_str(settings, "region", mirror.region.trim());
    set_bool(settings, "mister_names", mirror.mister_names);
    set_crt_settings(settings, &mirror);

    let logging = section_mut(doc, "logging", path)?;
    set_bool(logging, "debug", mirror.debug_logging);

    file.write_if_changed(path)
}

/// Persist Favorites row order into `frontend.toml`.
///
/// Empty restores Core's default order and removes the optional key.
pub fn save_favorites_sort(path: &Path, sort: &str) -> Result<(), String> {
    save_optional_setting(path, "favorites_sort", sort)
}

/// Persist the deck the Hub is filtered by into `frontend.toml`, so it
/// survives a power cycle on `MiSTer`. Empty removes the key.
pub fn save_deck_filter(path: &Path, deck_id: &str) -> Result<(), String> {
    save_optional_setting(path, "deck_filter", deck_id)
}

/// Persist the order of a category's systems into `frontend.toml`.
///
/// Empty restores the default order and removes the optional key.
pub fn save_systems_sort(path: &Path, sort: &str) -> Result<(), String> {
    save_optional_setting(path, "systems_sort", sort)
}

/// The `[settings]` keys that keep the other lists' order and grouping.
pub const LIST_VIEW_KEYS: [&str; 7] = [
    "liked_sort",
    "liked_grouping",
    "play_later_sort",
    "play_later_grouping",
    "disliked_sort",
    "disliked_grouping",
    "top_played_grouping",
];

/// Persist one list's order or grouping (a `LIST_VIEW_KEYS` key) into
/// `frontend.toml`. Durable like Favorites' own, so `MiSTer`'s `/tmp`
/// state file must not carry it. Empty removes the key.
pub fn save_list_view(path: &Path, key: &str, value: &str) -> Result<(), String> {
    let key = LIST_VIEW_KEYS
        .into_iter()
        .find(|known| *known == key)
        .ok_or_else(|| format!("unknown list view key {key}"))?;
    save_optional_setting(path, key, value)
}

/// Set one `[settings]` string, or remove it when the value is empty.
fn save_optional_setting(path: &Path, key: &'static str, value: &str) -> Result<(), String> {
    let mut file = read_config_document(path)?;
    let doc = &mut file.doc;

    let settings = section_mut(doc, "settings", path)?;
    let normalized = value.trim();
    if normalized.is_empty() {
        settings.remove(key);
    } else {
        set_str(settings, key, normalized);
    }

    file.write_if_changed(path)
}

/// Persist hidden browse filters into `frontend.toml`.
///
/// Durable user preferences, not volatile navigation state, so `MiSTer`'s
/// `/tmp` state file must not carry them. `hidden_categories` no longer has
/// a live writer (Hub hide/unhide was retired — see `SettingsConfig`'s doc
/// comment on that field) but is still round-tripped here so an existing
/// user's list survives the next unrelated `hide_system`/`unhide_system`
/// call rather than silently vanishing from their config file.
pub fn save_hidden_browse_prefs(
    path: &Path,
    hidden_categories: &[String],
    hidden_system_ids: &[String],
) -> Result<(), String> {
    let mut file = read_config_document(path)?;
    let doc = &mut file.doc;

    let settings = section_mut(doc, "settings", path)?;
    set_string_list(settings, "hidden_categories", hidden_categories);
    set_string_list(settings, "hidden_system_ids", hidden_system_ids);

    file.write_if_changed(path)
}

/// Make or clear (`None`) one `[artwork]` choice, leaving every other
/// entry, unknown values included, as it is. An emptied table stays, so a
/// comment written above it is not lost. Durable, like the hidden-browse
/// prefs.
pub fn save_artwork_choice(path: &Path, key: &str, value: Option<&str>) -> Result<(), String> {
    let mut file = read_config_document(path)?;
    let doc = &mut file.doc;
    match value {
        Some(value) => set_str(section_mut(doc, "artwork", path)?, key, value),
        None => {
            if let Some(table) = doc
                .get_mut("artwork")
                .and_then(toml_edit::Item::as_table_mut)
            {
                table.remove(key);
            }
        }
    }
    file.write_if_changed(path)
}

/// Turn the `[[saved_tags]]` entries `before` into `after`, in its order. An
/// entry that is in both keeps its text and comments, and so does one that
/// changed but for what changed. An entry `before` does not hold (one that
/// could not be used) is left as the user wrote it, and one the user has
/// taken out of the file since stays out.
pub fn save_saved_tags(
    path: &Path,
    before: &[SavedTagsConfig],
    after: &[SavedTagsConfig],
) -> Result<(), String> {
    const KEY: &str = "saved_tags";
    let mut file = read_config_document(path)?;
    let tables = match file.doc.remove(KEY) {
        Some(toml_edit::Item::Value(toml_edit::Value::Array(list))) if list.is_empty() => {
            toml_edit::ArrayOfTables::new()
        }
        Some(item) => item
            .into_array_of_tables()
            .map_err(|_| format!("config key {KEY} in {} is not a list", path.display()))?,
        None => toml_edit::ArrayOfTables::new(),
    };

    // A table `before` holds leaves its slot empty for whichever entry comes
    // there in the new order.
    let mut old: Vec<&SavedTagsConfig> = before.iter().collect();
    let mut held: Vec<(SavedTagsConfig, toml_edit::Table)> = Vec::new();
    let mut slots: Vec<Option<toml_edit::Table>> = Vec::new();
    let mut positions = Vec::new();
    for table in tables {
        positions.push(table.position());
        let entry = saved_tags_from_table(&table);
        match old.iter().position(|known| **known == entry) {
            Some(at) => {
                old.remove(at);
                held.push((entry, table));
                slots.push(None);
            }
            None => slots.push(Some(table)),
        }
    }

    // The unchanged entries first, so that no changed one takes their table.
    let mut next: Vec<(&SavedTagsConfig, Option<toml_edit::Table>)> = Vec::new();
    for entry in after {
        let table = take_saved_tags(&mut held, |known| known == entry);
        if table.is_none() {
            // `old` is what the file no longer holds.
            if let Some(at) = old.iter().position(|gone| *gone == entry) {
                old.remove(at);
                continue;
            }
        }
        next.push((entry, table));
    }
    let mut written = Vec::with_capacity(next.len());
    for (entry, table) in next {
        written.push(table.unwrap_or_else(|| {
            let mut table = take_saved_tags(&mut held, |known| known.tags == entry.tags)
                .or_else(|| {
                    take_saved_tags(&mut held, |known| {
                        known.name.to_lowercase() == entry.name.to_lowercase()
                    })
                })
                .unwrap_or_default();
            write_saved_tags(&mut table, entry);
            table
        }));
    }

    let mut written = written.into_iter();
    let mut list: Vec<toml_edit::Table> = Vec::new();
    for slot in slots {
        list.extend(slot.or_else(|| written.next()));
    }
    list.extend(written);
    if !list.is_empty() {
        // Tables are written by position, not in the order they are held.
        let last = positions.last().copied().flatten();
        let mut tables = toml_edit::ArrayOfTables::new();
        for (index, mut table) in list.into_iter().enumerate() {
            table.set_position(positions.get(index).copied().unwrap_or(last));
            tables.push(table);
        }
        file.doc.insert(KEY, toml_edit::Item::ArrayOfTables(tables));
    }
    file.write_if_changed(path)
}

/// Take the first table whose entry `wanted` picks out of `held`.
fn take_saved_tags(
    held: &mut Vec<(SavedTagsConfig, toml_edit::Table)>,
    wanted: impl Fn(&SavedTagsConfig) -> bool,
) -> Option<toml_edit::Table> {
    let at = held.iter().position(|(entry, _)| wanted(entry))?;
    Some(held.remove(at).1)
}

fn write_saved_tags(table: &mut toml_edit::Table, entry: &SavedTagsConfig) {
    set_str(table, "name", &entry.name);
    set_string_list(table, "systems", &entry.systems);
    set_string_list(table, "tags", &entry.tags);
}

/// Persist a first-run notice acknowledgement into `frontend.toml`.
/// Mirrors `save_settings_mirror`'s atomic-write + section-preserving
/// pattern so unrelated keys in the file (core endpoint, video, input
/// bindings) survive untouched.
pub fn save_notice_ack(path: &Path, commercial_ack: bool) -> Result<(), String> {
    let mut file = read_config_document(path)?;
    let doc = &mut file.doc;

    let notice = section_mut(doc, "notice", path)?;
    set_bool(notice, "commercial_ack", commercial_ack);

    file.write_if_changed(path)
}

/// Offset ranges the Menu fork core honors before clamping in RTL
/// (`native_video_reader.sv`).
pub const CRT_H_OFFSET_MIN: i32 = -8;
pub const CRT_H_OFFSET_MAX: i32 = 8;
pub const CRT_V_OFFSET_MIN: i32 = -8;
pub const CRT_V_OFFSET_MAX: i32 = 2;
/// Analog H size (word2 width stretch) range honored by the Menu fork
/// core: steps of 1/64 pixel period, negative narrows toward -8, +2 is
/// the porch-limited wide end. Shared with Main's OSD Position page.
pub const CRT_H_SIZE_MIN: i32 = -8;
pub const CRT_H_SIZE_MAX: i32 = 2;

/// Room added to each side of the CRT safe area, in 240p pixels: 0 is the
/// layout's own inset, negative gives some of it back. The low ends reach the
/// edge of the picture, for a monitor that shows all of it.
pub const CRT_MARGIN_H_MIN: i32 = -6;
pub const CRT_MARGIN_H_MAX: i32 = 24;
pub const CRT_MARGIN_V_MIN: i32 = -12;
pub const CRT_MARGIN_V_MAX: i32 = 12;

/// The user's correction to the CRT safe area, in range.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CrtMargins {
    pub h: i32,
    pub v: i32,
}

impl CrtMargins {
    #[must_use]
    pub fn new(h: i32, v: i32) -> Self {
        Self {
            h: h.clamp(CRT_MARGIN_H_MIN, CRT_MARGIN_H_MAX),
            v: v.clamp(CRT_MARGIN_V_MIN, CRT_MARGIN_V_MAX),
        }
    }
}

/// Canonical native CRT video standard names. Anything unrecognised falls
/// back to `"ntsc"`.
pub fn normalize_crt_video_standard(value: &str) -> &'static str {
    let trimmed = value.trim();
    if trimmed.eq_ignore_ascii_case("pal") {
        "pal"
    } else if trimmed.eq_ignore_ascii_case("480i") {
        "480i"
    } else {
        "ntsc"
    }
}

/// The CRT screen shapes on offer. Anything unrecognised is 4:3.
pub fn normalize_crt_aspect(value: &str) -> &'static str {
    if value.trim() == "16:9" {
        "16:9"
    } else {
        "4:3"
    }
}

/// Whether a standard and screen shape use the wide raster. 480i would need
/// 960 pixels a line, more than a frame slot holds, so it stays 4:3.
#[must_use]
pub fn crt_wide(standard: &str, aspect: &str) -> bool {
    normalize_crt_aspect(aspect) == "16:9" && normalize_crt_video_standard(standard) != "480i"
}

/// Framebuffer geometry for a native CRT video standard. The Menu fork
/// core derives its mode from these exact shapes (352x240 -> mode 0,
/// 720x480 -> mode 1, 352x288 -> mode 2, and 468 wide for a 16:9 screen),
/// as does the C++ writer's fb0 validation.
#[must_use]
pub fn crt_video_dimensions(standard: &str, wide: bool) -> (u32, u32) {
    match (normalize_crt_video_standard(standard), wide) {
        ("480i", _) => (720, 480),
        ("pal", false) => (352, 288),
        ("pal", true) => (468, 288),
        (_, false) => (352, 240),
        (_, true) => (468, 240),
    }
}

/// DDR word1 mode id for a native CRT video standard. Same vocabulary
/// as the Menu fork core and the DDR presenter
/// (`rust/frontend/src/mister/ddr.rs`), and also byte 1 of
/// `zaparoo_launcher_crt.bin` so `Main_MiSTer` programs the matching
/// framebuffer geometry before spawning the frontend (Main's hardcoded
/// 352x240 plus its post-spawn re-assert would otherwise stomp a PAL
/// framebuffer).
pub fn crt_mode_id(standard: &str) -> u8 {
    match normalize_crt_video_standard(standard) {
        "480i" => 1,
        "pal" => 2,
        _ => 0,
    }
}

/// Clamp centering trims to the ranges the core honors, so persisted
/// values never depend on the hardware's saturating clamp.
pub fn clamp_crt_offsets(h_offset: i32, v_offset: i32) -> (i32, i32) {
    (
        h_offset.clamp(CRT_H_OFFSET_MIN, CRT_H_OFFSET_MAX),
        v_offset.clamp(CRT_V_OFFSET_MIN, CRT_V_OFFSET_MAX),
    )
}

/// Clamp the analog H size to the range the core honors, so persisted
/// values never depend on the hardware's saturating clamp.
#[must_use]
pub fn clamp_crt_h_size(h_size: i32) -> i32 {
    h_size.clamp(CRT_H_SIZE_MIN, CRT_H_SIZE_MAX)
}

fn normalize_language_override(value: &str) -> String {
    let trimmed = value.trim();
    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("auto") {
        "auto".into()
    } else {
        trimmed.into()
    }
}

fn parse_resolution_override(value: &str) -> Option<(u32, u32)> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return None;
    }
    let (width, height) = trimmed
        .split_once('x')
        .or_else(|| trimmed.split_once('X'))?;
    let width = width.trim().parse().ok()?;
    let height = height.trim().parse().ok()?;
    if width == 0 || height == 0 {
        return None;
    }
    Some((width, height))
}

fn write_atomic(path: &Path, contents: &[u8]) -> std::io::Result<()> {
    let parent = path
        .parent()
        .filter(|dir| !dir.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    std::fs::create_dir_all(parent)?;

    let tmp = tmp_sibling(path);
    let write_result = std::fs::File::create(&tmp).and_then(|mut file| {
        file.write_all(contents)?;
        file.sync_all()?;
        Ok(())
    });
    if let Err(e) = write_result {
        let _ = std::fs::remove_file(&tmp);
        return Err(e);
    }
    if let Err(e) = std::fs::rename(&tmp, path) {
        let _ = std::fs::remove_file(&tmp);
        return Err(e);
    }
    sync_parent_directory(parent)
}

#[cfg(unix)]
fn sync_parent_directory(parent: &Path) -> std::io::Result<()> {
    std::fs::File::open(parent)?.sync_all()
}

#[cfg(not(unix))]
fn sync_parent_directory(_parent: &Path) -> std::io::Result<()> {
    Ok(())
}

fn tmp_sibling(path: &Path) -> PathBuf {
    let pid = std::process::id();
    let tid = format!("{:?}", std::thread::current().id());
    let tid_clean: String = tid.chars().filter(char::is_ascii_alphanumeric).collect();
    let suffix = format!(".tmp.{pid}.{tid_clean}");
    let mut buf = path.as_os_str().to_owned();
    buf.push(&suffix);
    PathBuf::from(buf)
}

#[cfg(test)]
mod tests {
    #![allow(
        clippy::expect_used,
        clippy::unwrap_used,
        clippy::panic,
        reason = "tests should fail-fast on unexpected errors"
    )]

    use super::{
        backup_path, load_config, save_artwork_choice, save_deck_filter, save_favorites_sort,
        save_hidden_browse_prefs, save_list_view, save_notice_ack, save_saved_tags,
        save_settings_mirror, save_systems_sort, Config, ConfigFault, SavedTagsConfig,
        SettingsMirror,
    };
    use std::io::Write;

    fn write_tmp(contents: &str) -> tempfile::NamedTempFile {
        let mut f = tempfile::NamedTempFile::new().expect("tempfile");
        f.write_all(contents.as_bytes()).expect("write");
        f
    }

    fn canonical_settings_mirror() -> SettingsMirror<'static> {
        SettingsMirror {
            resolution: "1280x720",
            language: "en",
            interface_profile: "device",
            orientation: "horizontal",
            vertical_games_only: true,
            clock_format: "auto",
            systems_browse_layout: "grid",
            games_browse_layout: "grid",
            system_logo_style: "tinted",
            color_scheme: "zaparoo-dark",
            color_intensity: "subtle",
            metadata_scraper: "gamelist.xml",
            button_layout: "a",
            mouse_enabled: true,
            reduce_motion: false,
            menu_sounds: "quiet",
            screen_reader: true,
            speech_speed: "fast",
            speech_pitch: "high",
            speech_volume: "loud",
            speech_detail: "short",
            choose_profile_at_startup: false,
            start_screen: "hub",
            show_menu_row: true,
            show_help_bar: true,
            background_image: "",
            game_background: "off",
            background_blur: 100,
            background_dim: 0,
            background_list_style: "glass",
            header_logo: "zaparoo",
            header_logo_image: "",
            debug_logging: false,
            screensaver_timeout: "60",
            screensaver_style: "bouncing",
            screensaver_bouncing: "",
            screensaver_games: "",
            screensaver_artwork: "",
            media_image_type: "auto",
            favorites_grouping: "system",
            show_hidden: false,
            show_original_filenames: false,
            show_tags: true,
            music_track_name: true,
            music_visualizer: true,
            music_visualizer_style: "bars",
            list_left_right: "page",
            detail_pane_side: "right",
            detail_pane_side_portrait: "below",
            hub_tile_size: "medium",
            grid_tile_size: "medium",
            swap_confirm_cancel: false,
            swap_options_view: false,
            region: "auto",
            mister_names: false,
            crt_video_standard: "ntsc",
            crt_aspect: "4:3",
            crt_h_offset: 0,
            crt_v_offset: 0,
            crt_h_size: 0,
            crt_margin_h: 0,
            crt_margin_v: 0,
        }
    }

    fn assert_noop_preserves_file(
        path: &std::path::Path,
        save: impl FnOnce() -> Result<(), String>,
    ) {
        // `toml_edit::DocumentMut` preserves comments and formatting, so a
        // genuine no-op save must leave this comment (and the deliberately
        // non-reflexive NaN float — never a key any `set_*` helper reads or
        // writes) completely untouched, not merely "semantically equal."
        let mut file = std::fs::OpenOptions::new()
            .append(true)
            .open(path)
            .expect("open for marker");
        file.write_all(b"\nunrelated_nan = nan\n# preserve this comment\n")
            .expect("append marker");
        file.sync_all().expect("sync marker");
        drop(file);

        let before_contents = std::fs::read(path).expect("read before no-op");
        let before_metadata = std::fs::metadata(path).expect("metadata before no-op");
        let tmp = super::tmp_sibling(path);
        std::fs::create_dir(&tmp).expect("create temp-path blocker");

        save().expect("unchanged save should not touch temp path");

        assert_eq!(
            std::fs::read(path).expect("read after no-op"),
            before_contents
        );
        let after_metadata = std::fs::metadata(path).expect("metadata after no-op");
        assert_eq!(
            after_metadata.modified().expect("modified after no-op"),
            before_metadata.modified().expect("modified before no-op")
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            assert_eq!(after_metadata.ino(), before_metadata.ino());
        }
        assert!(
            std::fs::metadata(&tmp).expect("temp-path blocker").is_dir(),
            "no-op save must not replace or remove the temp-path blocker"
        );
        std::fs::remove_dir(tmp).expect("remove temp-path blocker");
    }

    // `load_config` consults the process-global ZAPAROO_CORE_ENDPOINT env var,
    // so any test that sets it or asserts on `core_endpoint` must hold this
    // lock to avoid cross-test pollution under threaded runners like plain
    // `cargo test` (nextest isolates each test in its own process).
    static ENV_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    fn env_guard() -> std::sync::MutexGuard<'static, ()> {
        ENV_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    #[test]
    fn defaults_match_production_values() {
        let cfg = Config::default();
        assert_eq!(cfg.core_endpoint, "ws://localhost:7497/api/v0.1");
        assert_eq!(cfg.video_width, 1920);
        assert_eq!(cfg.video_height, 1080);
        assert!(!cfg.debug_logging);
        assert_eq!(cfg.language, "");
        assert_eq!(cfg.settings.orientation, None);
        assert_eq!(cfg.settings.vertical_games_only, None);
        assert_eq!(cfg.settings.clock_format, None);
        assert_eq!(cfg.settings.systems_browse_layout, None);
        assert_eq!(cfg.settings.games_browse_layout, None);
        assert_eq!(cfg.settings.favorites_sort, None);
        assert_eq!(cfg.settings.favorites_grouping, None);
        assert_eq!(cfg.settings.button_layout, None);
        assert_eq!(cfg.settings.mouse_enabled, None);
        assert!(cfg.settings.hidden_categories.is_empty());
        assert!(cfg.settings.hidden_system_ids.is_empty());
        assert_eq!(cfg.settings.region, None);
        assert!(cfg.custom_dir.is_none());
        assert!(cfg.system_names.is_empty());
        assert!(!cfg.notice.commercial_ack);
        // Default keyboard bindings populate the map.
        assert!(!cfg.key_to_action.is_empty());
    }

    #[test]
    fn custom_dir_round_trips() {
        let f = write_tmp("[custom]\ndir = \"/mnt/art\"\n");
        let cfg = load_config(f.path());
        assert_eq!(cfg.custom_dir.as_deref(), Some("/mnt/art"));
    }

    #[test]
    fn custom_dir_absent_is_none() {
        let f = write_tmp("[core]\nendpoint = \"ws://example.com/api\"\n");
        let cfg = load_config(f.path());
        assert!(cfg.custom_dir.is_none());
    }

    #[test]
    fn custom_dir_empty_string_is_none() {
        let f = write_tmp("[custom]\ndir = \"   \"\n");
        let cfg = load_config(f.path());
        assert!(cfg.custom_dir.is_none());
    }

    #[test]
    fn insert_card_image_is_read_and_a_blank_one_is_none() {
        let f = write_tmp("[custom]\ninsert_card_image = \" /mnt/art/insert.png \"\n");
        assert_eq!(
            load_config(f.path()).insert_card_image.as_deref(),
            Some("/mnt/art/insert.png")
        );
        let f = write_tmp("[custom]\ninsert_card_image = \"  \"\n");
        assert!(load_config(f.path()).insert_card_image.is_none());
    }

    #[test]
    fn system_names_table_round_trips() {
        let f =
            write_tmp("[custom.system_names]\nSNES = \"Super Nintendo\"\nPSX = \"PlayStation\"\n");
        let cfg = load_config(f.path());
        assert_eq!(
            cfg.system_names.get("SNES").map(String::as_str),
            Some("Super Nintendo")
        );
        assert_eq!(
            cfg.system_names.get("PSX").map(String::as_str),
            Some("PlayStation")
        );
    }

    #[test]
    fn system_names_coexists_with_custom_dir() {
        // Both keys live under [custom]; setting one must not drop the other.
        let f = write_tmp(
            "[custom]\ndir = \"/mnt/art\"\n\n[custom.system_names]\nSNES = \"Super Nintendo\"\n",
        );
        let cfg = load_config(f.path());
        assert_eq!(cfg.custom_dir.as_deref(), Some("/mnt/art"));
        assert_eq!(
            cfg.system_names.get("SNES").map(String::as_str),
            Some("Super Nintendo")
        );
    }

    #[test]
    fn artwork_table_loads_string_values_only() {
        let f = write_tmp(
            "[artwork]\nArcade = \"titleshot\"\n\"SNES/SNES/Hacks\" = \"screenshot\"\nNES = 3\n",
        );
        let cfg = load_config(f.path());
        assert!(cfg.fault.is_none());
        assert_eq!(
            cfg.artwork.get("Arcade").map(String::as_str),
            Some("titleshot")
        );
        assert_eq!(
            cfg.artwork.get("SNES/SNES/Hacks").map(String::as_str),
            Some("screenshot")
        );
        assert!(!cfg.artwork.contains_key("NES"));
    }

    #[test]
    fn artwork_choice_saves_one_entry_and_keeps_the_rest() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("frontend.toml");
        std::fs::write(&path, "# mine\n[artwork]\nNES = \"hologram\"\n").expect("seed");
        save_artwork_choice(&path, "SNES/SNES/Hacks", Some("screenshot")).expect("save");
        let cfg = load_config(&path);
        assert_eq!(
            cfg.artwork.get("SNES/SNES/Hacks").map(String::as_str),
            Some("screenshot")
        );
        assert_eq!(cfg.artwork.get("NES").map(String::as_str), Some("hologram"));
        save_artwork_choice(&path, "SNES/SNES/Hacks", None).expect("clear");
        save_artwork_choice(&path, "NES", None).expect("clear");
        let text = std::fs::read_to_string(&path).expect("read");
        assert!(text.contains("# mine"));
        assert!(!text.contains("NES"));
        save_artwork_choice(&path, "GB", None).expect("clear absent");
    }

    #[test]
    fn sounds_table_sits_beside_the_other_custom_keys() {
        let f = write_tmp(
            "[custom]\ndir = \"/mnt/art\"\n\n[custom.system_names]\nSNES = \"Super Nintendo\"\n\n\
             [custom.sounds]\nmove = \" tick.wav \"\nback = \"none\"\nerror = \"\"\n",
        );
        let cfg = load_config(f.path());
        assert_eq!(cfg.custom_dir.as_deref(), Some("/mnt/art"));
        assert_eq!(cfg.system_names.len(), 1);
        assert_eq!(cfg.sounds.len(), 2, "a blank value is no value");
        assert_eq!(cfg.sounds.get("move").map(String::as_str), Some("tick.wav"));
        assert_eq!(cfg.sounds.get("back").map(String::as_str), Some("none"));
    }

    #[test]
    fn system_names_absent_is_empty() {
        let f = write_tmp("[core]\nendpoint = \"ws://example.com/api\"\n");
        let cfg = load_config(f.path());
        assert!(cfg.system_names.is_empty());
    }

    #[test]
    fn system_names_drops_blank_entries() {
        // A value that trims to empty must not register as an override, else
        // it would blank out the real display name for that system.
        let f = write_tmp("[custom.system_names]\nSNES = \"   \"\n");
        let cfg = load_config(f.path());
        assert!(cfg.system_names.is_empty());
    }

    #[test]
    fn region_setting_round_trips() {
        let f = write_tmp("[settings]\nregion = \"jp\"\n");
        let cfg = load_config(f.path());
        assert_eq!(cfg.settings.region.as_deref(), Some("jp"));
    }

    #[test]
    fn mister_names_setting_round_trips() {
        let f = write_tmp("[settings]\nmister_names = true\n");
        let cfg = load_config(f.path());
        assert_eq!(cfg.settings.mister_names, Some(true));
        let f = write_tmp("[settings]\nregion = \"jp\"\n");
        assert_eq!(load_config(f.path()).settings.mister_names, None);
    }

    #[test]
    fn favorites_sort_round_trips_from_settings() {
        let f = write_tmp("[settings]\nfavorites_sort = \"  name  \"\n");
        let cfg = load_config(f.path());
        assert_eq!(cfg.settings.favorites_sort.as_deref(), Some("name"));
    }

    #[test]
    fn favorites_grouping_round_trips_from_settings() {
        let f = write_tmp("[settings]\nfavorites_grouping = \"  system  \"\n");
        assert_eq!(
            load_config(f.path()).settings.favorites_grouping.as_deref(),
            Some("system")
        );
    }

    #[test]
    fn favorites_grouping_migrates_pre_release_boolean() {
        let grouped = write_tmp("[settings]\nfavorites_grouped = true\n");
        assert_eq!(
            load_config(grouped.path())
                .settings
                .favorites_grouping
                .as_deref(),
            Some("system")
        );

        let flat = write_tmp("[settings]\nfavorites_grouped = false\n");
        assert_eq!(
            load_config(flat.path())
                .settings
                .favorites_grouping
                .as_deref(),
            Some("none")
        );
    }

    #[test]
    fn explicit_favorites_grouping_wins_over_pre_release_boolean() {
        let f = write_tmp("[settings]\nfavorites_grouping = \"none\"\nfavorites_grouped = true\n");
        assert_eq!(
            load_config(f.path()).settings.favorites_grouping.as_deref(),
            Some("none")
        );
    }

    #[test]
    fn identical_config_saves_preserve_file_and_skip_temp_creation() {
        let dir = tempfile::tempdir().expect("tempdir");

        let settings_path = dir.path().join("settings.toml");
        save_settings_mirror(&settings_path, canonical_settings_mirror())
            .expect("initial settings save");
        assert_noop_preserves_file(&settings_path, || {
            save_settings_mirror(&settings_path, canonical_settings_mirror())
        });

        let favorites_path = dir.path().join("favorites.toml");
        save_favorites_sort(&favorites_path, "name").expect("initial favorites save");
        assert_noop_preserves_file(&favorites_path, || {
            save_favorites_sort(&favorites_path, " name ")
        });

        let hidden_path = dir.path().join("hidden.toml");
        let hidden_categories = vec!["Arcade".to_string(), "Consoles".to_string()];
        let hidden_system_ids = vec!["NES".to_string()];
        save_hidden_browse_prefs(&hidden_path, &hidden_categories, &hidden_system_ids)
            .expect("initial hidden prefs save");
        assert_noop_preserves_file(&hidden_path, || {
            save_hidden_browse_prefs(&hidden_path, &hidden_categories, &hidden_system_ids)
        });

        let notice_path = dir.path().join("notice.toml");
        save_notice_ack(&notice_path, true).expect("initial notice save");
        assert_noop_preserves_file(&notice_path, || save_notice_ack(&notice_path, true));
    }

    #[test]
    fn save_favorites_sort_preserves_other_config_and_removes_default() {
        let _env = env_guard();
        let f = write_tmp(
            "[core]\nendpoint = \"ws://example.com/api\"\n[settings]\nbutton_layout = \"b\"\n",
        );
        save_favorites_sort(f.path(), "name").expect("save name sort");
        let cfg = load_config(f.path());
        assert_eq!(cfg.core_endpoint, "ws://example.com/api");
        assert_eq!(cfg.settings.button_layout.as_deref(), Some("b"));
        assert_eq!(cfg.settings.favorites_sort.as_deref(), Some("name"));

        save_favorites_sort(f.path(), "added").expect("save added sort");
        let cfg = load_config(f.path());
        assert_eq!(cfg.settings.favorites_sort.as_deref(), Some("added"));

        save_favorites_sort(f.path(), "").expect("save default sort");
        let cfg = load_config(f.path());
        assert_eq!(cfg.settings.favorites_sort, None);
    }

    #[test]
    fn save_systems_sort_keeps_other_settings_and_removes_default() {
        let _env = env_guard();
        let f = write_tmp("[settings]\nfavorites_sort = \"name\"\n");
        save_systems_sort(f.path(), "manufacturer").expect("save systems sort");
        let cfg = load_config(f.path());
        assert_eq!(cfg.settings.systems_sort.as_deref(), Some("manufacturer"));
        assert_eq!(cfg.settings.favorites_sort.as_deref(), Some("name"));

        save_systems_sort(f.path(), "").expect("save default systems sort");
        let cfg = load_config(f.path());
        assert_eq!(cfg.settings.systems_sort, None);
        assert_eq!(cfg.settings.favorites_sort.as_deref(), Some("name"));
    }

    #[test]
    fn list_views_round_trip_and_keep_other_config() {
        let _env = env_guard();
        let f = write_tmp("[settings]\nbutton_layout = \"b\"\n");
        save_list_view(f.path(), "liked_sort", "name").expect("liked sort");
        save_list_view(f.path(), "liked_grouping", "system").expect("liked grouping");
        save_list_view(f.path(), "top_played_grouping", "none").expect("top grouping");
        let cfg = load_config(f.path());
        assert_eq!(cfg.settings.button_layout.as_deref(), Some("b"));
        assert_eq!(cfg.settings.liked_sort.as_deref(), Some("name"));
        assert_eq!(cfg.settings.liked_grouping.as_deref(), Some("system"));
        assert_eq!(cfg.settings.top_played_grouping.as_deref(), Some("none"));
        assert_eq!(cfg.settings.play_later_sort, None);

        save_list_view(f.path(), "liked_sort", "").expect("default sort");
        assert_eq!(load_config(f.path()).settings.liked_sort, None);
        assert!(save_list_view(f.path(), "favorites_grouping", "system").is_err());
    }

    #[test]
    fn the_deck_filter_round_trips_and_keeps_other_config() {
        let _env = env_guard();
        let f = write_tmp("[settings]\nbutton_layout = \"b\"\n");
        save_deck_filter(f.path(), "abc").expect("save filter");
        let cfg = load_config(f.path());
        assert_eq!(cfg.settings.deck_filter.as_deref(), Some("abc"));
        assert_eq!(cfg.settings.button_layout.as_deref(), Some("b"));

        save_deck_filter(f.path(), "").expect("clear filter");
        assert_eq!(load_config(f.path()).settings.deck_filter, None);
    }

    #[test]
    fn hidden_browse_prefs_round_trip_from_settings() {
        let f = write_tmp(
            "[settings]\nhidden_categories = [\"Arcade\", \"  Consoles  \", \"Arcade\", \"\"]\nhidden_system_ids = [\"NES\", \"SNES\"]\n",
        );
        let cfg = load_config(f.path());
        assert_eq!(cfg.settings.hidden_categories, vec!["Arcade", "Consoles"]);
        assert_eq!(cfg.settings.hidden_system_ids, vec!["NES", "SNES"]);
    }

    #[test]
    fn save_hidden_browse_prefs_preserves_other_config() {
        let _env = env_guard();
        let f = write_tmp(
            "[core]\nendpoint = \"ws://example.com/api\"\n[settings]\nbutton_layout = \"b\"\n",
        );
        save_hidden_browse_prefs(
            f.path(),
            &["Arcade".to_string(), "Consoles".to_string()],
            &["NES".to_string()],
        )
        .expect("save");
        let cfg = load_config(f.path());
        assert_eq!(cfg.core_endpoint, "ws://example.com/api");
        assert_eq!(cfg.settings.button_layout.as_deref(), Some("b"));
        assert_eq!(cfg.settings.hidden_categories, vec!["Arcade", "Consoles"]);
        assert_eq!(cfg.settings.hidden_system_ids, vec!["NES"]);
    }

    #[test]
    fn notice_commercial_ack_round_trips() {
        let f = write_tmp("[notice]\ncommercial_ack = true\n");
        let cfg = load_config(f.path());
        assert!(cfg.notice.commercial_ack);
    }

    #[test]
    fn save_notice_ack_creates_section_and_preserves_others() {
        let _env = env_guard();
        let f = write_tmp(
            "[core]\nendpoint = \"ws://example.com/api\"\n[settings]\nbutton_layout = \"b\"\n",
        );
        save_notice_ack(f.path(), true).expect("save");
        let cfg = load_config(f.path());
        assert!(cfg.notice.commercial_ack);
        assert_eq!(cfg.core_endpoint, "ws://example.com/api");
        assert_eq!(cfg.settings.button_layout.as_deref(), Some("b"));
    }

    #[test]
    fn save_notice_ack_can_unset() {
        let f = write_tmp("[notice]\ncommercial_ack = true\n");
        save_notice_ack(f.path(), false).expect("save");
        let cfg = load_config(f.path());
        assert!(!cfg.notice.commercial_ack);
    }

    #[test]
    fn language_auto_is_normalised_to_empty() {
        let f = write_tmp("[general]\nlanguage = \"auto\"\n");
        let cfg = load_config(f.path());
        assert_eq!(cfg.language, "");
    }

    #[test]
    fn language_auto_is_case_insensitive() {
        let f = write_tmp("[general]\nlanguage = \"AUTO\"\n");
        let cfg = load_config(f.path());
        assert_eq!(cfg.language, "");
    }

    #[test]
    fn language_explicit_code_passes_through() {
        let f = write_tmp("[general]\nlanguage = \"ja_JP\"\n");
        let cfg = load_config(f.path());
        assert_eq!(cfg.language, "ja_JP");
    }

    #[test]
    fn keyboard_override_replaces_default_for_that_action() {
        use crate::input_actions::{actions, qt_key_code};

        // `page_menu` defaults to Space, so unbind it here (empty list =
        // unbind) before reusing Space to demonstrate that an `accept`
        // override replaces accept's own defaults. Without freeing Space the
        // deterministic collision policy would hand it to `page_menu`.
        let toml = r#"
            [input.keyboard]
            accept = ["Space"]
            page_menu = []
        "#;
        let f = write_tmp(toml);
        let cfg = load_config(f.path());
        let space = qt_key_code("Space").unwrap();
        let enter = qt_key_code("Enter").unwrap();
        assert_eq!(
            cfg.key_to_action.get(&space).map(String::as_str),
            Some(actions::ACCEPT)
        );
        // Enter is no longer bound to accept: the user's list replaced
        // the default for this action entirely.
        assert!(!cfg.key_to_action.contains_key(&enter));
        // Cancel defaults survive untouched.
        let escape = qt_key_code("Escape").unwrap();
        assert_eq!(
            cfg.key_to_action.get(&escape).map(String::as_str),
            Some(actions::CANCEL)
        );
    }

    #[test]
    fn missing_file_returns_defaults() {
        let cfg = load_config(std::path::Path::new("/definitely/does/not/exist.toml"));
        assert_eq!(cfg.video_width, 1920);
    }

    #[test]
    fn video_explicit_tracks_section_presence() {
        // No [video] in file: not explicit.
        let f = write_tmp("[core]\nendpoint = \"ws://x/y\"\n");
        let cfg = load_config(f.path());
        assert!(!cfg.video_explicit);

        // [video] with width set: explicit.
        let f = write_tmp("[video]\nwidth = 384\n");
        let cfg = load_config(f.path());
        assert!(cfg.video_explicit);

        // [video] with height only: still explicit.
        let f = write_tmp("[video]\nheight = 224\n");
        let cfg = load_config(f.path());
        assert!(cfg.video_explicit);
    }

    #[test]
    fn video_fullscreen_reads_from_config() {
        // Absent: windowed, and the sizing keys stay independent of it.
        // Absent is not false: the frontend picks a default per runtime.
        let f = write_tmp("[video]\nwidth = 1280\n");
        let cfg = load_config(f.path());
        assert_eq!(cfg.video_fullscreen, None);
        assert!(cfg.video_explicit);

        let f = write_tmp("[video]\nfullscreen = true\n");
        let cfg = load_config(f.path());
        assert_eq!(cfg.video_fullscreen, Some(true));
        // fullscreen alone is not a size request.
        assert!(!cfg.video_explicit);

        let f = write_tmp("[video]\nfullscreen = false\n");
        let cfg = load_config(f.path());
        assert_eq!(cfg.video_fullscreen, Some(false));
    }

    #[test]
    fn malformed_toml_returns_defaults() {
        let _env = env_guard();
        let f = write_tmp("this is not = valid toml [[[");
        let cfg = load_config(f.path());
        assert_eq!(cfg.core_endpoint, Config::default().core_endpoint);
    }

    #[test]
    fn partial_config_merges_with_defaults() {
        let _env = env_guard();
        let f = write_tmp("[video]\nwidth = 1280\n");
        let cfg = load_config(f.path());
        assert_eq!(cfg.video_width, 1280);
        assert_eq!(cfg.video_height, 1080); // default preserved
        assert_eq!(cfg.core_endpoint, Config::default().core_endpoint);
    }

    #[test]
    fn full_config_overrides_all_fields() {
        let _env = env_guard();
        let toml = r#"
            [general]
            language = "it_IT"

            [core]
            endpoint = "ws://example.com/api"

            [video]
            width = 640
            height = 480

            [logging]
            debug = true

            [settings]
            orientation = "cw"
            clock_format = "12h"
            browse_layout = "list"
            system_logo_style = "color"
            button_layout = "c"
            mouse_enabled = false
        "#;
        let f = write_tmp(toml);
        let cfg = load_config(f.path());
        assert_eq!(cfg.language, "it_IT");
        assert_eq!(cfg.core_endpoint, "ws://example.com/api");
        assert_eq!(cfg.video_width, 640);
        assert_eq!(cfg.video_height, 480);
        assert!(cfg.debug_logging);
        assert_eq!(cfg.settings.orientation.as_deref(), Some("cw"));
        assert_eq!(cfg.settings.clock_format.as_deref(), Some("12h"));
        // Round 10: a legacy `browse_layout` key (no new per-screen keys
        // present) folds into both.
        assert_eq!(cfg.settings.systems_browse_layout.as_deref(), Some("list"));
        assert_eq!(cfg.settings.games_browse_layout.as_deref(), Some("list"));
        assert_eq!(cfg.settings.system_logo_style.as_deref(), Some("color"));
        assert_eq!(cfg.settings.button_layout.as_deref(), Some("c"));
        assert_eq!(cfg.settings.mouse_enabled, Some(false));
    }

    #[test]
    fn parse_resolution_override_accepts_lower_x() {
        use super::parse_resolution_override;
        assert_eq!(parse_resolution_override("1920x1080"), Some((1920, 1080)));
    }

    #[test]
    fn parse_resolution_override_accepts_upper_x() {
        use super::parse_resolution_override;
        assert_eq!(parse_resolution_override("640X480"), Some((640, 480)));
    }

    #[test]
    fn parse_resolution_override_trims_whitespace() {
        use super::parse_resolution_override;
        assert_eq!(parse_resolution_override("  1280x720 "), Some((1280, 720)));
    }

    #[test]
    fn parse_resolution_override_rejects_empty() {
        use super::parse_resolution_override;
        assert!(parse_resolution_override("").is_none());
        assert!(parse_resolution_override("   ").is_none());
    }

    #[test]
    fn parse_resolution_override_rejects_missing_separator() {
        use super::parse_resolution_override;
        assert!(parse_resolution_override("1920").is_none());
        assert!(parse_resolution_override("1920-1080").is_none());
    }

    #[test]
    fn parse_resolution_override_rejects_non_numeric() {
        use super::parse_resolution_override;
        assert!(parse_resolution_override("widexheight").is_none());
        assert!(parse_resolution_override("1920xfoo").is_none());
    }

    #[test]
    fn parse_resolution_override_rejects_zero_components() {
        use super::parse_resolution_override;
        assert!(parse_resolution_override("0x1080").is_none());
        assert!(parse_resolution_override("1920x0").is_none());
    }

    #[test]
    fn empty_file_returns_defaults() {
        let f = write_tmp("");
        let cfg = load_config(f.path());
        assert_eq!(cfg.video_width, Config::default().video_width);
    }

    /// A mirror with every setting off its default, for the save tests.
    fn full_mirror() -> SettingsMirror<'static> {
        SettingsMirror {
            resolution: "1280x720",
            language: "it_IT",
            interface_profile: "handheld",
            orientation: "cw",
            vertical_games_only: false,
            clock_format: "24h",
            systems_browse_layout: "list",
            games_browse_layout: "grid",
            system_logo_style: "color",
            color_scheme: "classic-purple",
            color_intensity: "subtle",
            metadata_scraper: "gamelist.xml",
            button_layout: "b",
            mouse_enabled: false,
            reduce_motion: true,
            menu_sounds: "quiet",
            screen_reader: true,
            speech_speed: "fast",
            speech_pitch: "high",
            speech_volume: "loud",
            speech_detail: "short",
            choose_profile_at_startup: false,
            start_screen: "hub",
            show_menu_row: false,
            show_help_bar: false,
            background_image: "/media/fat/Wallpapers/a.jpg",
            game_background: "screenshot",
            background_blur: 40,
            background_dim: -2,
            background_list_style: "solid",
            header_logo: "custom",
            header_logo_image: "/media/fat/logo.png",
            debug_logging: true,
            screensaver_timeout: "300",
            screensaver_style: "pipes",
            screensaver_bouncing: "clock",
            screensaver_games: "played",
            screensaver_artwork: "fanart",
            media_image_type: "auto",
            favorites_grouping: "system",
            show_hidden: true,
            show_original_filenames: true,
            show_tags: false,
            music_track_name: false,
            music_visualizer: false,
            music_visualizer_style: "mirror",
            list_left_right: "image",
            detail_pane_side: "left",
            detail_pane_side_portrait: "right",
            hub_tile_size: "small",
            grid_tile_size: "large",
            swap_confirm_cancel: true,
            swap_options_view: true,
            region: "us",
            mister_names: true,
            crt_video_standard: "pal",
            crt_aspect: "16:9",
            crt_h_offset: -3,
            crt_v_offset: 1,
            crt_h_size: 0,
            crt_margin_h: 0,
            crt_margin_v: 0,
        }
    }

    #[test]
    fn save_settings_mirror_creates_sections() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("frontend.toml");
        save_settings_mirror(&path, full_mirror()).expect("save");
        let cfg = load_config(&path);
        assert_eq!(cfg.language, "it_IT");
        assert_eq!(cfg.video_width, 1280);
        assert_eq!(cfg.video_height, 720);
        assert!(cfg.video_explicit);
        assert_eq!(cfg.settings.interface_profile.as_deref(), Some("handheld"));
        assert_eq!(cfg.settings.orientation.as_deref(), Some("cw"));
        assert_eq!(cfg.settings.vertical_games_only, Some(false));
        assert_eq!(cfg.settings.clock_format.as_deref(), Some("24h"));
        assert_eq!(cfg.settings.systems_browse_layout.as_deref(), Some("list"));
        assert_eq!(cfg.settings.games_browse_layout.as_deref(), Some("grid"));
        assert_eq!(cfg.settings.system_logo_style.as_deref(), Some("color"));
        assert_eq!(cfg.settings.color_scheme.as_deref(), Some("classic-purple"));
        assert_eq!(cfg.settings.button_layout.as_deref(), Some("b"));
        assert_eq!(cfg.settings.mouse_enabled, Some(false));
        assert_eq!(cfg.settings.show_menu_row, Some(false));
        assert_eq!(cfg.settings.show_help_bar, Some(false));
        assert_eq!(
            cfg.settings.background_image.as_deref(),
            Some("/media/fat/Wallpapers/a.jpg")
        );
        assert_eq!(cfg.settings.game_background.as_deref(), Some("screenshot"));
        assert_eq!(cfg.settings.background_blur, Some(40));
        assert_eq!(cfg.settings.background_dim, Some(-2));
        assert_eq!(cfg.settings.background_list_style.as_deref(), Some("solid"));
        assert_eq!(cfg.settings.header_logo.as_deref(), Some("custom"));
        assert_eq!(
            cfg.settings.header_logo_image.as_deref(),
            Some("/media/fat/logo.png")
        );
        assert_eq!(cfg.settings.reduce_motion, Some(true));
        assert_eq!(cfg.settings.menu_sounds.as_deref(), Some("quiet"));
        assert_eq!(cfg.settings.screen_reader, Some(true));
        assert_eq!(cfg.settings.speech_speed.as_deref(), Some("fast"));
        assert_eq!(cfg.settings.speech_pitch.as_deref(), Some("high"));
        assert_eq!(cfg.settings.speech_volume.as_deref(), Some("loud"));
        assert_eq!(cfg.settings.speech_detail.as_deref(), Some("short"));
        assert_eq!(cfg.settings.screensaver_timeout.as_deref(), Some("300"));
        assert_eq!(cfg.settings.screensaver_style.as_deref(), Some("pipes"));
        assert_eq!(cfg.settings.screensaver_bouncing.as_deref(), Some("clock"));
        assert_eq!(cfg.settings.screensaver_games.as_deref(), Some("played"));
        assert_eq!(cfg.settings.screensaver_artwork.as_deref(), Some("fanart"));
        assert_eq!(cfg.settings.favorites_grouping.as_deref(), Some("system"));
        assert_eq!(cfg.settings.show_hidden, Some(true));
        assert_eq!(cfg.settings.show_original_filenames, Some(true));
        assert_eq!(cfg.settings.show_tags, Some(false));
        assert_eq!(cfg.settings.music_track_name, Some(false));
        assert_eq!(cfg.settings.music_visualizer, Some(false));
        assert_eq!(
            cfg.settings.music_visualizer_style.as_deref(),
            Some("mirror")
        );
        assert_eq!(cfg.settings.list_left_right.as_deref(), Some("image"));
        assert_eq!(cfg.settings.detail_pane_side.as_deref(), Some("left"));
        assert_eq!(
            cfg.settings.detail_pane_side_portrait.as_deref(),
            Some("right")
        );
        assert_eq!(cfg.settings.hub_tile_size.as_deref(), Some("small"));
        assert_eq!(cfg.settings.grid_tile_size.as_deref(), Some("large"));
        assert_eq!(cfg.settings.swap_confirm_cancel, Some(true));
        assert_eq!(cfg.settings.swap_options_view, Some(true));
        assert_eq!(cfg.settings.region.as_deref(), Some("us"));
        assert_eq!(cfg.settings.mister_names, Some(true));
        assert_eq!(cfg.settings.crt_video_standard.as_deref(), Some("pal"));
        assert_eq!(cfg.settings.crt_aspect.as_deref(), Some("16:9"));
        assert_eq!(cfg.settings.crt_h_offset, Some(-3));
        assert_eq!(cfg.settings.crt_v_offset, Some(1));
        assert!(cfg.debug_logging);
    }

    #[test]
    fn save_settings_mirror_preserves_other_sections() {
        let _env = env_guard();
        let f = write_tmp(
            "[core]\nendpoint = \"ws://example.com/api\"\n[video]\nbackend = \"native-core-poc\"\nwidth = 1280\nheight = 720\n[settings]\nhidden_categories = [\"Arcade\"]\nhidden_system_ids = [\"NES\"]\n",
        );
        save_settings_mirror(
            f.path(),
            SettingsMirror {
                resolution: "1280x720",
                language: "en",
                interface_profile: "device",
                orientation: "horizontal",
                vertical_games_only: true,
                clock_format: "auto",
                systems_browse_layout: "grid",
                games_browse_layout: "grid",
                system_logo_style: "tinted",
                color_scheme: "zaparoo-dark",
                color_intensity: "subtle",
                metadata_scraper: "gamelist.xml",
                button_layout: "a",
                mouse_enabled: true,
                reduce_motion: false,
                menu_sounds: "quiet",
                screen_reader: true,
                speech_speed: "fast",
                speech_pitch: "high",
                speech_volume: "loud",
                speech_detail: "short",
                choose_profile_at_startup: false,
                start_screen: "hub",
                show_menu_row: true,
                show_help_bar: true,
                background_image: "",
                game_background: "off",
                background_blur: 100,
                background_dim: 0,
                background_list_style: "glass",
                header_logo: "zaparoo",
                header_logo_image: "",
                debug_logging: false,
                screensaver_timeout: "60",
                screensaver_style: "bouncing",
                screensaver_bouncing: "",
                screensaver_games: "",
                screensaver_artwork: "",
                media_image_type: "auto",
                favorites_grouping: "system",
                show_hidden: false,
                show_original_filenames: false,
                show_tags: true,
                music_track_name: true,
                music_visualizer: true,
                music_visualizer_style: "bars",
                list_left_right: "page",
                detail_pane_side: "right",
                detail_pane_side_portrait: "below",
                hub_tile_size: "medium",
                grid_tile_size: "medium",
                swap_confirm_cancel: false,
                swap_options_view: false,
                region: "auto",
                mister_names: false,
                crt_video_standard: "ntsc",
                crt_aspect: "4:3",
                crt_h_offset: 0,
                crt_v_offset: 0,
                crt_h_size: 0,
                crt_margin_h: 0,
                crt_margin_v: 0,
            },
        )
        .expect("save");
        let written = std::fs::read_to_string(f.path()).expect("read");
        assert!(!written.contains("backend"));
        let cfg = load_config(f.path());
        assert_eq!(cfg.language, "en");
        assert_eq!(cfg.core_endpoint, "ws://example.com/api");
        assert_eq!(cfg.video_width, 1280);
        assert_eq!(cfg.video_height, 720);
        assert_eq!(cfg.settings.orientation.as_deref(), Some("horizontal"));
        assert_eq!(cfg.settings.vertical_games_only, Some(true));
        assert_eq!(cfg.settings.clock_format.as_deref(), Some("auto"));
        assert_eq!(cfg.settings.systems_browse_layout.as_deref(), Some("grid"));
        assert_eq!(cfg.settings.games_browse_layout.as_deref(), Some("grid"));
        assert_eq!(cfg.settings.system_logo_style.as_deref(), Some("tinted"));
        assert_eq!(cfg.settings.color_scheme.as_deref(), Some("zaparoo-dark"));
        assert_eq!(cfg.settings.button_layout.as_deref(), Some("a"));
        assert_eq!(cfg.settings.mouse_enabled, Some(true));
        assert_eq!(cfg.settings.reduce_motion, Some(false));
        assert_eq!(cfg.settings.screensaver_timeout.as_deref(), Some("60"));
        assert_eq!(cfg.settings.screensaver_bouncing, None);
        assert_eq!(cfg.settings.favorites_grouping.as_deref(), Some("system"));
        assert_eq!(cfg.settings.hidden_categories, vec!["Arcade"]);
        assert_eq!(cfg.settings.hidden_system_ids, vec!["NES"]);
        assert!(!cfg.debug_logging);
    }

    #[test]
    fn save_settings_mirror_normalizes_auto() {
        let f = write_tmp("");
        let mirror = SettingsMirror {
            resolution: "",
            language: "",
            interface_profile: "standard",
            orientation: "ccw",
            vertical_games_only: true,
            clock_format: "12h",
            systems_browse_layout: "list",
            games_browse_layout: "list",
            system_logo_style: "color",
            color_scheme: "classic-purple",
            color_intensity: "subtle",
            metadata_scraper: "gamelist.xml",
            button_layout: "c",
            mouse_enabled: false,
            reduce_motion: false,
            menu_sounds: "quiet",
            choose_profile_at_startup: false,
            start_screen: "hub",
            show_menu_row: true,
            show_help_bar: true,
            background_image: "",
            game_background: "off",
            background_blur: 100,
            background_dim: 0,
            background_list_style: "glass",
            header_logo: "zaparoo",
            header_logo_image: "",
            debug_logging: true,
            screensaver_timeout: "off",
            screensaver_style: "life",
            screensaver_bouncing: "recent-game",
            screensaver_games: "library",
            screensaver_artwork: "mixed",
            media_image_type: "auto",
            favorites_grouping: "system",
            show_hidden: false,
            show_original_filenames: false,
            show_tags: true,
            music_track_name: true,
            music_visualizer: true,
            music_visualizer_style: "bars",
            list_left_right: "page",
            detail_pane_side: "right",
            detail_pane_side_portrait: "below",
            hub_tile_size: "medium",
            grid_tile_size: "medium",
            swap_confirm_cancel: false,
            swap_options_view: false,
            region: "auto",
            mister_names: false,
            // Out-of-range offsets and an unknown standard must be
            // normalised on the way to disk, not written verbatim.
            crt_video_standard: "secam",
            crt_aspect: "21:9",
            crt_h_offset: 99,
            crt_v_offset: -99,
            crt_h_size: -99,
            crt_margin_h: 99,
            crt_margin_v: -99,
            ..full_mirror()
        };
        save_settings_mirror(f.path(), mirror).expect("save");
        let written = std::fs::read_to_string(f.path()).expect("read");
        assert!(written.contains("language = \"auto\""));
        assert!(written.contains("interface_profile = \"standard\""));
        assert!(written.contains("orientation = \"ccw\""));
        assert!(written.contains("clock_format = \"12h\""));
        assert!(
            !written.contains("\nbrowse_layout ="),
            "legacy single key must be retired on write, not just left stale"
        );
        assert!(written.contains("systems_browse_layout = \"list\""));
        assert!(written.contains("games_browse_layout = \"list\""));
        assert!(written.contains("system_logo_style = \"color\""));
        assert!(written.contains("button_layout = \"c\""));
        assert!(written.contains("mouse_enabled = false"));
        assert!(written.contains("screensaver_timeout = \"off\""));
        assert!(written.contains("screensaver_style = \"life\""));
        assert!(written.contains("screensaver_bouncing = \"recent-game\""));
        assert!(written.contains("screensaver_games = \"library\""));
        assert!(written.contains("screensaver_artwork = \"mixed\""));
        assert!(written.contains("debug = true"));
        let cfg = load_config(f.path());
        assert_eq!(cfg.language, "");
        assert!(!cfg.video_explicit);
        assert_eq!(cfg.settings.orientation.as_deref(), Some("ccw"));
        assert_eq!(cfg.settings.clock_format.as_deref(), Some("12h"));
        assert_eq!(cfg.settings.systems_browse_layout.as_deref(), Some("list"));
        assert_eq!(cfg.settings.games_browse_layout.as_deref(), Some("list"));
        assert_eq!(cfg.settings.system_logo_style.as_deref(), Some("color"));
        assert_eq!(cfg.settings.button_layout.as_deref(), Some("c"));
        assert_eq!(cfg.settings.mouse_enabled, Some(false));
        assert_eq!(cfg.settings.reduce_motion, Some(false));
        assert_eq!(cfg.settings.screensaver_timeout.as_deref(), Some("off"));
        assert_eq!(cfg.settings.crt_video_standard.as_deref(), Some("ntsc"));
        assert_eq!(cfg.settings.crt_aspect.as_deref(), Some("4:3"));
        assert_eq!(cfg.settings.crt_h_offset, Some(8));
        assert_eq!(cfg.settings.crt_v_offset, Some(-8));
        assert!(cfg.debug_logging);

        // The first call migrated noncanonical inputs. Repeating those same
        // inputs must compare equal after normalization and avoid another write.
        assert_noop_preserves_file(f.path(), || save_settings_mirror(f.path(), mirror));
    }

    #[test]
    fn crt_video_standard_normalisation() {
        use super::normalize_crt_video_standard;
        assert_eq!(normalize_crt_video_standard("ntsc"), "ntsc");
        assert_eq!(normalize_crt_video_standard("PAL"), "pal");
        assert_eq!(normalize_crt_video_standard(" 480i "), "480i");
        assert_eq!(normalize_crt_video_standard(""), "ntsc");
        assert_eq!(normalize_crt_video_standard("secam"), "ntsc");
    }

    #[test]
    fn crt_video_dimensions_per_standard() {
        use super::crt_video_dimensions;
        assert_eq!(crt_video_dimensions("ntsc", false), (352, 240));
        assert_eq!(crt_video_dimensions("pal", false), (352, 288));
        assert_eq!(crt_video_dimensions("480i", false), (720, 480));
        assert_eq!(crt_video_dimensions("garbage", false), (352, 240));
        assert_eq!(crt_video_dimensions("ntsc", true), (468, 240));
        assert_eq!(crt_video_dimensions("pal", true), (468, 288));
        assert_eq!(crt_video_dimensions("480i", true), (720, 480));
    }

    #[test]
    fn crt_mode_ids_match_ddr_contract() {
        use super::crt_mode_id;
        assert_eq!(crt_mode_id("ntsc"), 0);
        assert_eq!(crt_mode_id("480i"), 1);
        assert_eq!(crt_mode_id("PAL"), 2);
        assert_eq!(crt_mode_id("garbage"), 0);
    }

    #[test]
    fn crt_offsets_clamp_to_core_ranges() {
        use super::clamp_crt_offsets;
        assert_eq!(clamp_crt_offsets(0, 0), (0, 0));
        assert_eq!(clamp_crt_offsets(-8, 2), (-8, 2));
        assert_eq!(clamp_crt_offsets(9, 3), (8, 2));
        assert_eq!(clamp_crt_offsets(-9, -9), (-8, -8));
    }

    #[test]
    fn only_the_240p_and_288p_standards_go_wide() {
        use super::{crt_wide, normalize_crt_aspect};
        assert!(crt_wide("ntsc", "16:9"));
        assert!(crt_wide("pal", " 16:9 "));
        assert!(!crt_wide("480i", "16:9"));
        assert!(!crt_wide("ntsc", "4:3"));
        assert_eq!(normalize_crt_aspect("21:9"), "4:3");
    }

    #[test]
    fn crt_h_size_clamps_to_core_range() {
        use super::clamp_crt_h_size;
        assert_eq!(clamp_crt_h_size(0), 0);
        assert_eq!(clamp_crt_h_size(-8), -8);
        assert_eq!(clamp_crt_h_size(2), 2);
        assert_eq!(clamp_crt_h_size(-99), -8);
        assert_eq!(clamp_crt_h_size(99), 2);
    }

    // Single test because std::env is process-global; splitting into
    // separate #[test]s would race against each other. The env_guard() lock
    // also serializes against the core_endpoint reader tests, which would
    // otherwise observe this env var under threaded `cargo test`.
    #[test]
    fn env_var_overrides_endpoint_and_empty_string_is_ignored() {
        const KEY: &str = "ZAPAROO_CORE_ENDPOINT";

        struct RestoreEnv {
            key: &'static str,
            prior: Option<String>,
        }

        impl Drop for RestoreEnv {
            fn drop(&mut self) {
                match &self.prior {
                    Some(v) => std::env::set_var(self.key, v),
                    None => std::env::remove_var(self.key),
                }
            }
        }

        let _env = env_guard();
        let _restore = RestoreEnv {
            key: KEY,
            prior: std::env::var(KEY).ok(),
        };
        let f = write_tmp("[core]\nendpoint = \"ws://example.com/api\"\n");

        std::env::set_var(KEY, "ws://localhost:27497/api/v0.1");
        assert_eq!(
            load_config(f.path()).core_endpoint,
            "ws://localhost:27497/api/v0.1"
        );

        // Empty value is treated as unset so accidentally exporting an
        // empty ZAPAROO_CORE_ENDPOINT in a shell rc file doesn't blank
        // out the user's frontend.toml.
        std::env::set_var(KEY, "");
        assert_eq!(load_config(f.path()).core_endpoint, "ws://example.com/api");

        // Regression: missing file used to early-return defaults before
        // the env-var override applied, so a first-run invocation like
        // `ZAPAROO_CORE_ENDPOINT=… just run` silently fell back to the
        // localhost default and the frontend sat in CONNECTING forever.
        std::env::set_var(KEY, "ws://10.0.0.115:7497/api/v0.1");
        assert_eq!(
            load_config(std::path::Path::new("/definitely/does/not/exist.toml")).core_endpoint,
            "ws://10.0.0.115:7497/api/v0.1"
        );

        // Same regression on a malformed file — fall through to the env
        // override rather than freezing on the localhost default.
        let bad = write_tmp("this is not = valid toml [[[");
        assert_eq!(
            load_config(bad.path()).core_endpoint,
            "ws://10.0.0.115:7497/api/v0.1"
        );
    }

    /// `name = "Pok<E9>mon"` as an editor on a Latin-1 machine saves it.
    const LATIN1: &[u8] = b"[settings]\ncolor_scheme = \"zaparoo-dark\"\n# caf\xE9\n\n[notice]\ncommercial_ack = true\n";

    fn write_bytes(dir: &tempfile::TempDir, contents: &[u8]) -> std::path::PathBuf {
        let path = dir.path().join("frontend.toml");
        std::fs::write(&path, contents).expect("write");
        path
    }

    #[test]
    fn a_file_that_is_not_utf8_still_loads_its_settings() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = write_bytes(&dir, LATIN1);
        let cfg = load_config(&path);
        assert_eq!(cfg.fault, None);
        assert!(cfg.recoded);
        assert_eq!(cfg.settings.color_scheme.as_deref(), Some("zaparoo-dark"));
        assert!(cfg.notice.commercial_ack);
        // Loading alone never touches the file.
        assert_eq!(std::fs::read(&path).expect("read"), LATIN1);
        assert!(!backup_path(&path).exists());
    }

    #[test]
    fn saving_a_file_that_is_not_utf8_rewrites_it_and_keeps_the_original() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = write_bytes(&dir, LATIN1);
        // Nothing changes in the document: the rewrite still has to happen.
        save_notice_ack(&path, true).expect("save");
        let written = std::fs::read(&path).expect("read");
        let text = String::from_utf8(written).expect("rewritten as UTF-8");
        assert!(text.contains("# caf\u{fffd}"));
        assert_eq!(std::fs::read(backup_path(&path)).expect("backup"), LATIN1);

        let cfg = load_config(&path);
        assert!(!cfg.recoded);
        assert_eq!(cfg.settings.color_scheme.as_deref(), Some("zaparoo-dark"));
    }

    #[test]
    fn an_earlier_backup_is_not_replaced() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = write_bytes(&dir, LATIN1);
        std::fs::write(backup_path(&path), b"earlier").expect("write backup");
        save_notice_ack(&path, true).expect("save");
        assert_eq!(
            std::fs::read(backup_path(&path)).expect("backup"),
            b"earlier"
        );
        assert!(String::from_utf8(std::fs::read(&path).expect("read")).is_ok());
    }

    #[test]
    fn a_byte_order_mark_does_not_stop_the_file_loading() {
        let f = write_tmp("\u{feff}[settings]\ncolor_scheme = \"zaparoo-dark\"\n");
        let cfg = load_config(f.path());
        assert_eq!(cfg.fault, None);
        assert!(!cfg.recoded);
        assert_eq!(cfg.settings.color_scheme.as_deref(), Some("zaparoo-dark"));
        save_notice_ack(f.path(), true).expect("save");
        assert!(load_config(f.path()).notice.commercial_ack);
    }

    #[test]
    fn a_syntax_error_reports_its_line_and_fails_the_save_untouched() {
        let src = "[settings]\ncolor_scheme = \"zaparoo-dark\"\nregion = = \"jp\"\n";
        let f = write_tmp(src);
        let cfg = load_config(f.path());
        match cfg.fault.as_ref().expect("fault") {
            ConfigFault::Invalid { path, line, .. } => {
                assert_eq!(path, f.path());
                assert_eq!(*line, 3);
            }
            other @ ConfigFault::Unreadable { .. } => panic!("unexpected fault: {other}"),
        }
        assert!(cfg
            .fault
            .as_ref()
            .is_some_and(|fault| fault.to_string().contains("at line 3")));
        assert_eq!(cfg.settings.color_scheme, None);

        let error = save_notice_ack(f.path(), true).expect_err("save must fail");
        assert!(error.contains("at line 3"), "{error}");
        assert_eq!(std::fs::read_to_string(f.path()).expect("read"), src);
    }

    #[test]
    fn a_wrongly_typed_value_is_a_fault_not_a_silent_reset() {
        let f = write_tmp("[settings]\nmouse_enabled = \"yes\"\n");
        let cfg = load_config(f.path());
        assert!(matches!(
            cfg.fault,
            Some(ConfigFault::Invalid { line: 2, .. })
        ));
    }

    #[test]
    fn a_hub_table_that_will_not_load_is_a_fault() {
        let f = write_tmp("[settings]\nregion = \"jp\"\n\n[[hub.items]]\ntype = 5\n");
        let cfg = load_config(f.path());
        assert!(matches!(
            cfg.fault,
            Some(ConfigFault::Invalid { line: 5, .. })
        ));
    }

    #[test]
    fn a_missing_file_is_not_a_fault() {
        let cfg = load_config(std::path::Path::new("/definitely/does/not/exist.toml"));
        assert_eq!(cfg.fault, None);
        assert!(!cfg.recoded);
    }

    #[test]
    fn an_unreadable_path_is_a_fault() {
        let dir = tempfile::tempdir().expect("tempdir");
        let cfg = load_config(dir.path());
        assert!(matches!(cfg.fault, Some(ConfigFault::Unreadable { .. })));
    }

    #[test]
    fn themes_keep_valid_entries_and_report_the_rest() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("frontend.toml");
        std::fs::write(
            &path,
            r##"
[[themes]]
name = "Midnight"
primary = "#120A1F"
accent = "b06cff"
text = "#f2eefb"

[[themes]]
name = "Midnight"
primary = "#000000"
accent = "#ffffff"
text = "#ffffff"

[[themes]]
name = "Broken"
primary = "#12"
accent = "#ffffff"
text = "#ffffff"

[[themes]]
primary = "#000000"
accent = "#ffffff"
text = "#ffffff"
"##,
        )
        .unwrap();
        let cfg = load_config(&path);
        assert!(cfg.fault.is_none());
        assert_eq!(
            cfg.themes,
            vec![super::ThemeConfig {
                name: "Midnight".into(),
                primary: "#120a1f".into(),
                accent: "#b06cff".into(),
                text: "#f2eefb".into(),
            }]
        );
        assert_eq!(cfg.theme_skips.len(), 3);
    }

    fn read(path: &std::path::Path) -> String {
        std::fs::read_to_string(path).expect("read")
    }

    fn saved_set(name: &str, systems: &[&str], tags: &[&str]) -> SavedTagsConfig {
        let strings = |values: &[&str]| values.iter().map(|v| (*v).to_string()).collect();
        SavedTagsConfig {
            name: name.into(),
            systems: strings(systems),
            tags: strings(tags),
        }
    }

    const SAVED_TAGS: &str = r#"# mine
[video]
width = 1280 # keep

# For the cabinet
[[saved_tags]]
name = "Shmups"
systems = ["Arcade"]
tags = ["genre:shmup", "players:1"] # solo

# Not finished
[[saved_tags]]
name = "Broken"
tags = "genre:rpg"

[[saved_tags]]
name = "RPGs"
systems = ["SNES", "Genesis"]
tags = ["genre:rpg"]

[settings]
language = "de"
"#;

    #[test]
    fn saved_tags_load_in_order_with_bad_keys_left_empty() {
        let f = write_tmp(SAVED_TAGS);
        let cfg = load_config(f.path());
        assert!(cfg.fault.is_none());
        assert_eq!(
            cfg.saved_tags,
            [
                saved_set("Shmups", &["Arcade"], &["genre:shmup", "players:1"]),
                saved_set("Broken", &[], &[]),
                saved_set("RPGs", &["SNES", "Genesis"], &["genre:rpg"]),
            ]
        );
    }

    #[test]
    fn saving_tags_edits_only_what_changed() {
        let f = write_tmp(SAVED_TAGS);
        let shmups = saved_set("Shmups", &["Arcade"], &["genre:shmup", "players:1"]);
        let rpgs = saved_set("RPGs", &["SNES", "Genesis"], &["genre:rpg"]);
        let before = [shmups.clone(), rpgs.clone()];

        save_saved_tags(f.path(), &before, &before).expect("save");
        assert_eq!(read(f.path()), SAVED_TAGS);

        let long = saved_set("Long ones", &["SNES", "Genesis"], &["genre:rpg"]);
        let new = saved_set("Racers", &["SNES"], &["~genre:racing", "~genre:sports"]);
        let after = [shmups.clone(), long.clone(), new.clone()];
        save_saved_tags(f.path(), &before, &after).expect("save");
        let text = read(f.path());
        for kept in [
            "width = 1280 # keep",
            "# For the cabinet",
            "# solo",
            "# Not finished",
            "tags = \"genre:rpg\"",
            "language = \"de\"",
        ] {
            assert!(text.contains(kept), "{kept} is gone from:\n{text}");
        }
        let broken = saved_set("Broken", &[], &[]);
        assert_eq!(
            load_config(f.path()).saved_tags,
            [shmups, broken.clone(), long, new]
        );

        save_saved_tags(f.path(), &after, &[]).expect("save");
        assert_eq!(load_config(f.path()).saved_tags, [broken]);
        assert!(read(f.path()).contains("width = 1280 # keep"));
    }

    #[test]
    fn saved_tags_are_written_in_their_order() {
        let set = |name: &str, tag: &str| saved_set(name, &["Arcade"], &[tag]);
        let (a, b, c) = (
            set("A", "genre:rpg"),
            set("B", "genre:shmup"),
            set("C", "genre:puzzle"),
        );
        let file = "# first\n[[saved_tags]]\nname = \"A\"\nsystems = [\"Arcade\"]\ntags = [\"genre:rpg\"]\n\n\
                    # second\n[[saved_tags]]\nname = \"B\"\nsystems = [\"Arcade\"]\ntags = [\"genre:shmup\"]\n\n\
                    # third\n[[saved_tags]]\nname = \"C\"\nsystems = [\"Arcade\"]\ntags = [\"genre:puzzle\"]\n\n\
                    [settings]\nlanguage = \"de\"\n";
        let before = [a.clone(), b.clone(), c.clone()];

        // C takes A's name: its own comment stays with it.
        let f = write_tmp(file);
        let over = [b.clone(), set("A", "genre:puzzle")];
        save_saved_tags(f.path(), &before, &over).expect("save");
        assert_eq!(load_config(f.path()).saved_tags, over);
        let text = read(f.path());
        assert!(!text.contains("# first"), "{text}");
        assert!(
            text.contains("# third\n[[saved_tags]]\nname = \"A\""),
            "{text}"
        );
        assert!(text.ends_with("[settings]\nlanguage = \"de\"\n"), "{text}");

        // An entry split in two stays ahead of the next one.
        let f = write_tmp(file);
        let split = [a, set("New", "genre:rpg"), b, c];
        save_saved_tags(f.path(), &before, &split).expect("save");
        assert_eq!(load_config(f.path()).saved_tags, split);
        assert!(read(f.path()).ends_with("[settings]\nlanguage = \"de\"\n"));
    }

    #[test]
    fn saved_tags_taken_out_of_the_file_by_hand_stay_out() {
        let f = write_tmp(SAVED_TAGS);
        let shmups = saved_set("Shmups", &["Arcade"], &["genre:shmup", "players:1"]);
        let rpgs = saved_set("RPGs", &["SNES", "Genesis"], &["genre:rpg"]);
        let gone = saved_set("Gone", &["SNES"], &["genre:puzzle"]);
        let new = saved_set("Racers", &["SNES"], &["genre:racing"]);
        save_saved_tags(
            f.path(),
            &[shmups.clone(), gone.clone(), rpgs.clone()],
            &[shmups.clone(), gone, rpgs.clone(), new.clone()],
        )
        .expect("save");
        assert_eq!(
            load_config(f.path()).saved_tags,
            [shmups, saved_set("Broken", &[], &[]), rpgs, new]
        );
    }

    #[test]
    fn a_list_with_a_value_that_is_not_text_is_not_read_in_part() {
        let text =
            "[[saved_tags]]\nname = \"RPGs\"\nsystems = [\"SNES\"]\ntags = [\"genre:rpg\", 42]\n";
        let f = write_tmp(text);
        assert_eq!(
            load_config(f.path()).saved_tags,
            [saved_set("RPGs", &["SNES"], &[])]
        );
        let new = saved_set("Racers", &["SNES"], &["genre:racing"]);
        save_saved_tags(f.path(), &[], &[new]).expect("save");
        assert!(read(f.path()).starts_with(text));
    }

    #[test]
    fn saved_tags_start_a_missing_file_and_take_an_inline_list() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("frontend.toml");
        let set = saved_set("RPGs", &["SNES"], &["genre:rpg"]);
        save_saved_tags(&path, &[], std::slice::from_ref(&set)).expect("save");
        assert_eq!(load_config(&path).saved_tags, std::slice::from_ref(&set));

        let f = write_tmp(
            "saved_tags = [{ name = \"RPGs\", systems = [\"SNES\"], tags = [\"genre:rpg\"] }]\n",
        );
        let more = saved_set("Racers", &["SNES"], &["genre:racing"]);
        let after = [set.clone(), more];
        save_saved_tags(f.path(), &[set], &after).expect("save");
        assert_eq!(load_config(f.path()).saved_tags, after);

        let f = write_tmp("saved_tags = []\n");
        save_saved_tags(f.path(), &[], &after).expect("save");
        assert_eq!(load_config(f.path()).saved_tags, after);
    }
}
