// Zaparoo Frontend
// Copyright (c) 2026 Wizzo Pty Ltd and the Zaparoo Project contributors.
// SPDX-License-Identifier: LicenseRef-PolyForm-Noncommercial-1.0.0
//
// Canned fixture data for mock-core. Response shapes mirror the
// upstream Core API: https://zaparoo.org/docs/core/api/methods/
// 3 categories x 10 systems x 5 games each = 50 games total,
// distributed so every system has content when the frontend drills
// into it.

use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::sync::{Mutex, OnceLock};

use crate::decks;
use crate::library::{self, Flag};

static SYSTEM_DEFAULTS: OnceLock<Mutex<Vec<SystemDefaultFixture>>> = OnceLock::new();
// Per-media launcher overrides set via `media.meta.update`, keyed by the
// same `(system, path)` pair `media_ref_key` derives for `media.meta`.
// Mirrors `SYSTEM_DEFAULTS`'s in-memory, process-lifetime pattern -- this
// is dev-server state, not a real database.
static LAUNCHER_OVERRIDES: OnceLock<Mutex<HashMap<(String, String), String>>> = OnceLock::new();

// Paths hidden via `media.tags.update`: a file's own, or a folder's, which
// leaves its parent's listing and takes what is under it out of search.
// Dev-server state like the two above.
static HIDDEN_PATHS: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();

// The global launcher preference set via `settings.update`. Dev-server
// state like the others.
static LAUNCHER_PREFERENCE: Mutex<Vec<String>> = Mutex::new(Vec::new());
/// Settings keys the mock stores as given: the readers, launch guard,
/// profile and media version keys, plus the plain flags below.
static STORED_SETTINGS: Mutex<Option<serde_json::Map<String, Value>>> = Mutex::new(None);

const STORED_KEYS: &[&str] = &[
    "debugLogging",
    "errorReporting",
    "audioScanFeedback",
    "readersAutoDetect",
    "readersScanMode",
    "readersScanExitDelay",
    "readersScanIgnoreSystems",
    "readersConnect",
];

fn stored_settings<T>(f: impl FnOnce(&mut serde_json::Map<String, Value>) -> T) -> T {
    let mut guard = STORED_SETTINGS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let map = guard.get_or_insert_with(|| {
        let mut map = crate::readers::settings_defaults();
        for (k, v) in [
            ("debugLogging", json!(false)),
            ("errorReporting", json!(false)),
            ("audioScanFeedback", json!(true)),
            ("readersAutoDetect", json!(true)),
            ("readersScanMode", json!("tap")),
            ("readersScanExitDelay", json!(0.0)),
            ("readersScanIgnoreSystems", json!([])),
            (
                "readersConnect",
                json!([{"driver": "simpleserial", "path": "/dev/ttyACM0"}]),
            ),
        ] {
            map.insert(k.into(), v);
        }
        map
    });
    f(map)
}

/// One stored setting's current value.
pub(crate) fn stored_setting(key: &str) -> Option<Value> {
    stored_settings(|stored| stored.get(key).cloned())
}

/// The folder every mock system lists as one game on several discs.
const DISC_FOLDER: &str = "Disc Game";
const DISC_COUNT: u64 = 2;

pub(crate) const MOCK_SYSTEMS: &[(&str, &str, &str)] = &[
    ("NES", "Nintendo Entertainment System", "Console"),
    ("SNES", "Super Nintendo", "Console"),
    ("Genesis", "Sega Genesis", "Console"),
    ("Nintendo64", "Nintendo 64", "Console"),
    ("Gameboy", "Game Boy", "Handheld"),
    ("GameboyColor", "Game Boy Color", "Handheld"),
    ("GBA", "Game Boy Advance", "Handheld"),
    ("NDS", "Nintendo DS", "Handheld"),
    ("MAME", "MAME", "Arcade"),
    ("NeoGeo", "Neo Geo", "Arcade"),
];

/// A system's release date and maker. MAME has neither, like a system Core
/// knows nothing more about.
fn system_metadata(id: &str) -> Option<(&'static str, &'static str)> {
    Some(match id {
        "NES" => ("1983-07-15", "Nintendo"),
        "SNES" => ("1990-11-21", "Nintendo"),
        "Genesis" => ("1988-10-29", "Sega"),
        "Nintendo64" => ("1996-06-23", "Nintendo"),
        "Gameboy" => ("1989-04-21", "Nintendo"),
        "GameboyColor" => ("1998-10-21", "Nintendo"),
        "GBA" => ("2001-03-21", "Nintendo"),
        "NDS" => ("2004-11-21", "Nintendo"),
        "NeoGeo" => ("1990-04-26", "SNK"),
        _ => return None,
    })
}

#[derive(Clone)]
struct SystemDefaultFixture {
    system: String,
    launcher: String,
    before_exit: String,
}

pub fn version_response() -> Value {
    json!({
        "version": "mock-0.1.0",
        "platform": "mock",
        "networkName": "mock-core",
    })
}

/// A linked account Online last checked successfully, entitled to a custom
/// header logo, so a dev run shows the Logo rows unlocked.
pub fn online_status_response() -> Value {
    json!({
        "linked": true,
        "features": ["cloud_backup", "custom_branding"],
        "featuresCheckedAt": "2026-01-01T00:00:00Z",
    })
}

/// The launchers, with the one the launcher preference picks for each system
/// marked as Core marks it.
pub fn launchers_response() -> Value {
    let mut response = launcher_fixtures();
    let preference = launcher_preference().clone();
    if let Some(launchers) = response["launchers"].as_array_mut() {
        let systems: HashSet<String> = launchers
            .iter()
            .filter_map(|l| l["systemId"].as_str().map(str::to_string))
            .collect();
        for system in systems {
            let picked = preference.iter().find_map(|entry| {
                launchers.iter().position(|l| {
                    l["systemId"] == *system
                        && l["available"] == true
                        && launcher_answers_to(l, entry)
                })
            });
            if let Some(picked) = picked {
                launchers[picked]["preferred"] = json!(true);
            }
        }
    }
    response
}

/// Whether a launcher's ID or one of its groups is `name`, in any case.
fn launcher_answers_to(launcher: &Value, name: &str) -> bool {
    let is = |value: &Value| value.as_str().is_some_and(|v| v.eq_ignore_ascii_case(name));
    is(&launcher["id"])
        || launcher["groups"]
            .as_array()
            .is_some_and(|groups| groups.iter().any(is))
}

/// The launcher a game of `system` starts with when it has no override: the
/// system's default, then the preferred one, then its first. A system without
/// launchers here goes by its own ID.
fn default_launcher(system: &str, launchers: &[Value]) -> String {
    let configured = system_defaults().lock().ok().and_then(|defaults| {
        defaults
            .iter()
            .find(|d| d.system == system && !d.launcher.is_empty())
            .map(|d| d.launcher.clone())
    });
    let usable = || {
        launchers
            .iter()
            .filter(|l| l["systemId"] == *system && l["available"] == true)
    };
    let found = match &configured {
        Some(name) => usable().find(|l| launcher_answers_to(l, name)),
        None => usable()
            .find(|l| l["preferred"] == true)
            .or_else(|| usable().next()),
    };
    found
        .and_then(|l| l["id"].as_str().map(str::to_string))
        .or(configured)
        .unwrap_or_else(|| system.to_string())
}

/// What `media.meta` says about a launcher.
fn describe_launcher(id: &str, launchers: &[Value]) -> Value {
    let known = launchers.iter().find(|l| l["id"] == *id);
    let mut out = json!({
        "id": id,
        "name": known.and_then(|l| l["name"].as_str()).unwrap_or(id),
    });
    if let Some(runs) = known.and_then(|l| l.get("runs")) {
        out["runs"] = runs.clone();
    }
    out
}

fn launcher_fixtures() -> Value {
    json!({
        "launchers": [
            { "id": "nestopia", "name": "RetroArch (Nestopia)", "runs": {"name": "nestopia", "file": "nestopia_libretro.so"}, "systemId": "NES",        "systemName": "Nintendo Entertainment System", "groups": ["libretro"], "available": true },
            { "id": "fceumm", "name": "RetroArch (FCEUmm)", "runs": {"name": "fceumm", "file": "fceumm_libretro.so"}, "systemId": "NES",        "systemName": "Nintendo Entertainment System", "groups": ["libretro"], "available": true },
            { "id": "snes9x", "name": "RetroArch (SNES9x)", "runs": {"name": "snes9x", "file": "snes9x_libretro.so"}, "systemId": "SNES",       "systemName": "Super Nintendo",                "groups": ["libretro"], "available": true },
            { "id": "bsnes", "name": "RetroArch (bsnes)", "runs": {"name": "bsnes", "file": "bsnes_libretro.so"}, "systemId": "SNES",       "systemName": "Super Nintendo",                "groups": ["libretro"], "available": true },
            { "id": "genesis-plus-gx",  "systemId": "Genesis",    "systemName": "Sega Genesis",                  "groups": ["libretro"], "available": true },
            { "id": "mupen64plus-next", "systemId": "Nintendo64", "systemName": "Nintendo 64",                   "groups": ["libretro"], "available": true },
            { "id": "gambatte",         "systemId": "Gameboy",    "systemName": "Game Boy",                      "groups": ["libretro"], "available": true },
            { "id": "mgba", "name": "RetroArch (mGBA)", "runs": {"name": "mgba", "file": "mgba_libretro.so"}, "systemId": "GBA",        "systemName": "Game Boy Advance",              "groups": ["libretro"], "available": true },
            { "id": "mame",             "systemId": "MAME",       "systemName": "MAME",                          "groups": ["arcade"], "available": true },
            { "id": "fbneo",            "systemId": "NeoGeo",     "systemName": "Neo Geo",                       "groups": ["arcade"], "available": true },
            { "id": "RANES", "name": "RetroAchievements", "runs": {"name": "RANES", "file": "NES.rbf"}, "systemId": "NES",        "systemName": "Nintendo Entertainment System", "groups": ["RetroAchievements"], "available": true },
            { "id": "RASNES", "name": "RetroAchievements", "runs": {"name": "RASNES", "file": "SNES.rbf"}, "systemId": "SNES",       "systemName": "Super Nintendo",                "groups": ["RetroAchievements"], "available": true },
            { "id": "RAMegaDrive", "name": "RetroAchievements", "runs": {"name": "RAMegaDrive", "file": "MegaDrive.rbf"}, "systemId": "Genesis",    "systemName": "Sega Genesis",                  "groups": ["RetroAchievements"], "available": true },
            { "id": "NESdb9", "name": "DB9", "systemId": "NES",        "systemName": "Nintendo Entertainment System", "groups": ["DB9"], "available": false, "availabilityCode": "launcher_component_missing", "availabilityReason": "the MiSTer core NES_DB9 is not installed" },
            { "id": "Dolphin",          "systemId": "GameCube",   "systemName": "Nintendo GameCube",             "groups": ["Dolphin"], "available": false, "detected": false, "availabilityReason": "app not installed", "downloadUrl": "https://dolphin-emu.org/download/" }
        ]
    })
}

/// Mirrors Core's `scrapers` result (`ScrapersResult` / `ScraperInfo`).
/// Without this the Source picker in the Get metadata modal is always
/// empty against mock-core and `refresh_scrapers` errors into the
/// "Source list unavailable" modal, so the whole metadata flow is
/// untestable off-device.
///
/// `supportedSystems` is left empty, which Core uses to mean "no
/// restriction" -- the frontend only reads `id` and `name` today.
pub fn scrapers_response() -> Value {
    json!({
        "scrapers": [
            { "id": "gamelist.xml", "name": "gamelist.xml", "supportedSystems": [] },
            { "id": "screenscraper", "name": "ScreenScraper", "supportedSystems": [] },
            { "id": "libretro-thumbnails", "name": "Libretro thumbnails", "supportedSystems": [] }
        ]
    })
}

pub fn settings_response() -> Value {
    let defaults = system_defaults()
        .lock()
        .map(|defaults| defaults.clone())
        .unwrap_or_default();
    let system_defaults: Vec<Value> = defaults
        .into_iter()
        .map(|default| {
            json!({
                "system": default.system,
                "launcher": default.launcher,
                "beforeExit": default.before_exit,
            })
        })
        .collect();
    let mut out = json!({
        "runZapScript": true,
        "systemDefaults": system_defaults,
        "launcherPreference": launcher_preference().clone(),
        "audioMusicVolume": crate::music::settings().0,
        "audioMusicAutoplay": crate::music::settings().1,
        "audioMusicPauseOnLaunch": crate::music::settings().2,
        // Zaparoo Online's consent settings, all off, so Settings > Online
        // opens on an unlinked device.
        "playtimeSyncEnabled": false,
        "remoteControlEnabled": false,
        "librarySyncEnabled": false,
        "backupRemoteEnabled": false,
        "backupRemoteSchedule": "daily",
        "backupRemoteAutoBackup": true,
    });
    stored_settings(|stored| {
        if let Some(out) = out.as_object_mut() {
            out.extend(stored.clone());
        }
    });
    out
}

fn launcher_preference() -> std::sync::MutexGuard<'static, Vec<String>> {
    LAUNCHER_PREFERENCE
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Core's check for a new `launcherPreference`: an entry already stored
/// passes, so a stored list can always be reordered; any other must name a
/// launcher or a group, in any case. The whole list is refused otherwise.
fn validate_launcher_preference(next: &[String]) -> Result<(), String> {
    let stored = launcher_preference().clone();
    let launchers = launchers_response();
    let known = launchers["launchers"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    for entry in next {
        if entry.is_empty() {
            return Err("launcherPreference entries must not be empty".to_string());
        }
        if stored.iter().any(|s| s.eq_ignore_ascii_case(entry)) {
            continue;
        }
        let names = known.iter().any(|l| launcher_answers_to(l, entry));
        if !names {
            return Err(format!("unknown launcher {entry:?} in launcherPreference"));
        }
    }
    Ok(())
}

pub fn settings_update_response(params: &Value) -> Result<Value, String> {
    crate::music::update_settings(params)?;
    stored_settings(|stored| {
        let Some(params) = params.as_object() else {
            return;
        };
        for (k, v) in params {
            if STORED_KEYS.contains(&k.as_str()) || stored.contains_key(k) {
                stored.insert(k.clone(), v.clone());
            }
        }
    });
    if let Some(items) = params.get("launcherPreference").and_then(Value::as_array) {
        let next: Vec<String> = items
            .iter()
            .map(|item| item.as_str().unwrap_or_default().to_string())
            .collect();
        validate_launcher_preference(&next)?;
        *launcher_preference() = next;
    }
    if let Some(items) = params.get("systemDefaults").and_then(Value::as_array) {
        let next = items
            .iter()
            .filter_map(|item| {
                let system = item.get("system").and_then(Value::as_str)?;
                Some(SystemDefaultFixture {
                    system: system.to_string(),
                    launcher: item
                        .get("launcher")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_string(),
                    before_exit: item
                        .get("beforeExit")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_string(),
                })
            })
            .collect();
        if let Ok(mut defaults) = system_defaults().lock() {
            *defaults = next;
        }
    }
    Ok(Value::Null)
}

fn system_defaults() -> &'static Mutex<Vec<SystemDefaultFixture>> {
    SYSTEM_DEFAULTS.get_or_init(|| {
        Mutex::new(vec![SystemDefaultFixture {
            system: "SNES".into(),
            launcher: "snes9x".into(),
            before_exit: String::new(),
        }])
    })
}

fn hidden_paths() -> std::sync::MutexGuard<'static, HashSet<String>> {
    HIDDEN_PATHS
        .get_or_init(|| Mutex::new(HashSet::new()))
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// `media.tags.update` for `user:hidden` on a path. Returns whether the
/// path is hidden afterwards.
pub fn set_hidden(path: &str, hidden: bool) -> bool {
    let mut paths = hidden_paths();
    if hidden {
        paths.insert(path.to_string());
    } else {
        paths.remove(path);
    }
    hidden
}

/// Hidden itself, as a file or folder Core was told to hide.
fn hidden_itself(path: &str) -> bool {
    hidden_paths().contains(path)
}

/// `hidden_itself` for the user-flag store, which reports `user:hidden`
/// beside the other user tags.
pub(crate) fn is_hidden_itself(path: &str) -> bool {
    hidden_itself(path)
}

/// Hidden itself or by a folder above it: what a search leaves out. A
/// listing asks only `hidden_itself`, so a hidden folder still browses by
/// its own path.
fn hidden(path: &str) -> bool {
    hidden_paths().iter().any(|folder| under_path(path, folder))
}

fn include_hidden(params: &Value) -> bool {
    params
        .get("includeHidden")
        .and_then(Value::as_bool)
        .unwrap_or(false)
}

fn hidden_tag() -> Value {
    json!({ "type": "user", "tag": "hidden" })
}

/// Apply Core's visibility to the entries `is_hidden` picks out: they are
/// dropped, or kept and tagged when the caller asked for them.
fn apply_visibility(
    entries: Vec<Value>,
    include_hidden: bool,
    is_hidden: fn(&str) -> bool,
) -> Vec<Value> {
    entries
        .into_iter()
        .filter_map(|mut entry| {
            let path = entry
                .get("path")
                .and_then(Value::as_str)
                .unwrap_or_default();
            if !is_hidden(path) {
                return Some(entry);
            }
            if !include_hidden {
                return None;
            }
            if hidden_itself(path) {
                match entry.get_mut("tags").and_then(Value::as_array_mut) {
                    Some(tags) => tags.push(hidden_tag()),
                    None => entry["tags"] = json!([hidden_tag()]),
                }
            }
            Some(entry)
        })
        .collect()
}

fn launcher_overrides() -> &'static Mutex<HashMap<(String, String), String>> {
    LAUNCHER_OVERRIDES.get_or_init(|| Mutex::new(HashMap::new()))
}

/// The `(system, path)` identity a media ref stands for, whichever way the
/// caller sent it: a `mediaId` is a library game's position, from 1, and a
/// launcher-relative path is its canonical one. An id the library does not
/// hold gets a synthetic `/mock/media/<id>` path, and an absent `system`
/// is `"Mock"`.
fn media_ref_key(reference: &Value) -> (String, String) {
    let system = reference.get("system").and_then(Value::as_str);
    let Some(path) = reference.get("path").and_then(Value::as_str) else {
        let id = reference.get("mediaId").and_then(Value::as_i64);
        let id = id.unwrap_or_default();
        return usize::try_from(id - 1)
            .ok()
            .and_then(library_entry)
            .map_or_else(
                || (system.unwrap_or("Mock").into(), format!("/mock/media/{id}")),
                |(_, system, path)| (system.into(), path),
            );
    };
    let system = system.unwrap_or("Mock");
    let path = match path.strip_prefix(&format!("{system}/")) {
        Some(rest) => format!("/mock/games/{system}/{rest}"),
        None => path.to_string(),
    };
    (system.to_string(), path)
}

pub fn systems_response(params: &Value) -> Value {
    systems_response_for_count(params, crate::media_state::indexed_system_count())
}

fn systems_response_for_count(params: &Value, indexed_systems: usize) -> Value {
    let tags = params
        .get("tags")
        .and_then(Value::as_array)
        .map(|values| values.iter().filter_map(Value::as_str).collect::<Vec<_>>())
        .unwrap_or_default();
    let systems = MOCK_SYSTEMS
        .iter()
        .take(indexed_systems)
        .copied()
        .filter_map(|(id, name, category)| {
            let media_count = ALL_GAMES
                .iter()
                .enumerate()
                .filter(|(index, (_, file, system))| {
                    *system == id
                        && game_matches(&json!({ "tags": tags_for(*index, file, system) }), &tags)
                })
                .count();
            if !tags.is_empty() && media_count == 0 {
                return None;
            }
            let mut system = json!({
                "id": id,
                "name": name,
                "category": category,
                "mediaCount": media_count,
            });
            if let Some((date, maker)) = system_metadata(id) {
                system["releaseDate"] = date.into();
                system["manufacturer"] = maker.into();
            }
            Some(system)
        })
        .collect::<Vec<_>>();
    json!({ "systems": systems })
}

/// Order a search's matches by its `sort`, as Core does.
fn sort_matching(matching: &mut [Value], sort: Option<&str>, tags: &[&str]) -> Result<(), String> {
    match sort {
        Some("name-asc") => matching.sort_by_key(|game| {
            game.get("name")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_lowercase()
        }),
        Some("name-desc") => matching.sort_by_key(|game| {
            std::cmp::Reverse(
                game.get("name")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_lowercase(),
            )
        }),
        Some("added-desc") => {
            // The first user list filter names the flag whose set time
            // orders the rows.
            let flag = tags
                .iter()
                .find_map(|tag| tag.strip_prefix("user:").and_then(Flag::from_tag))
                .ok_or_else(|| {
                    "invalid params: sort added-desc needs a user:favorite, user:liked, \
                     user:disliked or user:playlater tag filter"
                        .to_string()
                })?;
            sort_by_added(matching, flag);
        }
        _ => {}
    }
    Ok(())
}

pub fn media_search_response(params: &Value) -> Result<Value, String> {
    let systems = params
        .get("systems")
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(Value::as_str).collect::<Vec<_>>())
        .unwrap_or_default();
    let tags = params
        .get("tags")
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(Value::as_str).collect::<Vec<_>>())
        .unwrap_or_default();
    let max = params
        .get("maxResults")
        .and_then(Value::as_u64)
        .unwrap_or(100) as usize;
    // Cursor is opaque to clients, so the mock uses the row offset as its
    // own cursor format. Real Core's cursors are keyset tokens.
    let offset = params
        .get("cursor")
        .and_then(Value::as_str)
        .and_then(|c| c.parse::<usize>().ok())
        .unwrap_or(0);

    // A title's versions ignore the query and systems, as Core's do.
    let title = params.get("titleId").and_then(Value::as_i64);
    let systems = if title.is_some() { Vec::new() } else { systems };
    let words: Vec<String> = params
        .get("query")
        .and_then(Value::as_str)
        .filter(|_| title.is_none())
        .unwrap_or_default()
        .split_whitespace()
        .map(slug)
        .filter(|word| !word.is_empty())
        .collect();
    let path_prefix = params
        .get("pathPrefix")
        .and_then(Value::as_str)
        .unwrap_or_default();

    let untagged = str_list(params, "untagged");
    // Only a search for flagged games lists a multi-disc game as one result.
    let flagged = title.is_none() && tags.iter().any(|tag| tag.starts_with("user:"));
    let disc_sets = if flagged {
        mock_disc_set_results(&systems)
    } else {
        Vec::new()
    };
    let matching: Vec<Value> = games_for_systems(&systems)
        .chain(disc_sets)
        .filter(|game| game_matches(game, &tags))
        .filter(|game| untagged.iter().all(|kind| !game_has_type(game, kind)))
        .filter(|game| {
            let name = slug(game.get("name").and_then(Value::as_str).unwrap_or_default());
            words.iter().all(|word| name.contains(word.as_str()))
        })
        .filter(|game| {
            under_path(
                game.get("path").and_then(Value::as_str).unwrap_or_default(),
                path_prefix,
            )
        })
        .filter(|game| {
            title.is_none_or(|id| game.get("titleId").and_then(Value::as_i64) == Some(id))
        })
        .collect();
    // Search and browse name a game by the same path, so one hidden from a
    // listing leaves the search too. A mock folder is a view of its whole
    // system, though, so hiding one takes no game out of the search.
    let mut matching = apply_visibility(matching, include_hidden(params), hidden);
    sort_matching(
        &mut matching,
        params.get("sort").and_then(Value::as_str),
        &tags,
    )?;
    if params.get("groupBy").and_then(Value::as_str) == Some("title") {
        matching = group_by_title(matching);
        // Core marks a multi-disc game only in a search that is not grouped.
        for row in matching.iter_mut().filter_map(Value::as_object_mut) {
            row.remove("multiDisc");
        }
    }
    let total = matching.len();
    let results: Vec<Value> = matching.into_iter().skip(offset).take(max).collect();
    let next_offset = offset.saturating_add(results.len());
    // A zero-length page would hand back the same cursor with hasNextPage
    // still true, so a client draining pages would spin forever. Real Core
    // rejects maxResults=0 outright; the mock just terminates the chain.
    let has_next_page = !results.is_empty() && next_offset < total;

    // Real Core keeps this deprecated field for compatibility, but it is only
    // the current page length. Clients must use the pagination envelope.
    let page_total = results.len();
    let mut pagination = json!({
        "hasNextPage": has_next_page,
        "pageSize": max,
    });
    if has_next_page {
        pagination["nextCursor"] = json!(next_offset.to_string());
    }
    Ok(json!({
        "results": results,
        "total": page_total,
        "pagination": pagination,
    }))
}

/// Core's `added-desc`: newest set time first, then rows whose flag has no
/// recorded time, by name.
fn sort_by_added(rows: &mut [Value], flag: Flag) {
    let name = |row: &Value| {
        row.get("name")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_lowercase()
    };
    let added = |row: &Value| {
        row.get("path")
            .and_then(Value::as_str)
            .and_then(|path| library::set_time(path, flag))
    };
    rows.sort_by(|a, b| match (added(a), added(b)) {
        (Some(a), Some(b)) => b.cmp(&a),
        (Some(_), None) => std::cmp::Ordering::Less,
        (None, Some(_)) => std::cmp::Ordering::Greater,
        (None, None) => name(a).cmp(&name(b)),
    });
}

/// Core's `groupBy: "title"`: one row per title, the first of its
/// versions standing for it, with how many matched.
fn group_by_title(rows: Vec<Value>) -> Vec<Value> {
    let mut grouped: Vec<Value> = Vec::new();
    for row in rows {
        let id = row.get("titleId").and_then(Value::as_i64);
        let existing = grouped
            .iter_mut()
            .find(|group| group.get("titleId").and_then(Value::as_i64) == id);
        if let Some(group) = existing {
            let count = group
                .get("versionCount")
                .and_then(Value::as_u64)
                .unwrap_or(1);
            group["versionCount"] = json!(count + 1);
        } else {
            let mut row = row;
            row["versionCount"] = json!(1);
            grouped.push(row);
        }
    }
    grouped
}

/// Core matches each query word as a substring of the title's slug:
/// lowercased, punctuation dropped.
fn slug(text: &str) -> String {
    text.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

/// Core's `pathPrefix`: at or below the folder, never a sibling that
/// merely starts with its name.
fn under_path(path: &str, prefix: &str) -> bool {
    let prefix = prefix.trim_end_matches('/');
    prefix.is_empty()
        || path
            .strip_prefix(prefix)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

/// Whether a search row matches `filters` as Core reads them: a plain or
/// `+` tag is required, a `-` tag excluded, and `~` tags of one type are
/// alternatives, at least one of each type required.
fn game_matches(game: &Value, filters: &[&str]) -> bool {
    let mut any_of: Vec<(&str, bool)> = Vec::new();
    for filter in filters {
        if let Some(rest) = filter.strip_prefix('~') {
            let tag_type = rest.split_once(':').map_or(rest, |(t, _)| t);
            let hit = game_has_tag(game, rest);
            match any_of.iter_mut().find(|(t, _)| *t == tag_type) {
                Some((_, matched)) => *matched |= hit,
                None => any_of.push((tag_type, hit)),
            }
        } else if let Some(rest) = filter.strip_prefix('-') {
            if game_has_tag(game, rest) {
                return false;
            }
        } else if !game_has_tag(game, filter.strip_prefix('+').unwrap_or(filter)) {
            return false;
        }
    }
    any_of.iter().all(|(_, matched)| *matched)
}

/// The strings of the array `params[key]`, empty when absent.
fn str_list<'a>(params: &'a Value, key: &str) -> Vec<&'a str> {
    params
        .get(key)
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default()
}

/// Whether a search row carries any tag of `kind`, what Core's `untagged`
/// filter leaves out.
fn game_has_type(game: &Value, kind: &str) -> bool {
    game.get("tags")
        .and_then(Value::as_array)
        .is_some_and(|tags| {
            tags.iter()
                .any(|tag| tag.get("type").and_then(Value::as_str) == Some(kind))
        })
}

/// Match one `type:value` tag against a search row's `tags` array, the
/// same shape Core returns.
fn game_has_tag(game: &Value, filter: &str) -> bool {
    let Some((want_type, want_value)) = filter.split_once(':') else {
        return false;
    };
    game.get("tags")
        .and_then(Value::as_array)
        .is_some_and(|tags| {
            tags.iter().any(|tag| {
                tag.get("type").and_then(Value::as_str) == Some(want_type)
                    && tag.get("tag").and_then(Value::as_str) == Some(want_value)
            })
        })
}

/// Media rows for `system` under `path_prefix`, filtered by `filters` and
/// sorted by display name -- the shared core of every `media.browse`
/// shape below.
fn matching_media_rows(path_prefix: &str, systems: &[&str], filters: &[&str]) -> Vec<Value> {
    let mut matching: Vec<Value> = ALL_GAMES
        .iter()
        .enumerate()
        .filter(|(_, (_, _, system))| systems.is_empty() || systems.contains(system))
        .filter_map(|(index, (name, file, system))| {
            let mut row = json!({
                "name": listed_name(name, system, file),
                "path": format!("{path_prefix}/{file}"),
                "type": "media",
                "systemId": system,
                "zapScript": format!("@{system}/{file}"),
                "relativePath": format!("{system}/{file}"),
                "tags": tags_for(index, file, system),
                "disambiguatingTags": disambiguating_tags_for(file),
                "hasCover": true,
                "versionCount": version_indices(name, system).count(),
            });
            with_cover_color(&mut row, index);
            game_matches(&row, filters).then_some(row)
        })
        .collect();
    matching.sort_by_key(|entry| {
        entry
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_lowercase()
    });
    matching
}

fn mock_directory_entry(
    system: &str,
    name: &str,
    path: &str,
    file_count: u64,
    has_cover: bool,
) -> Value {
    json!({
        "name": name,
        "path": path,
        "type": "directory",
        "fileCount": file_count,
        "systemIds": [system],
        "relativePath": format!("{system}/{name}"),
        "hasCover": has_cover,
    })
}

fn disc_file(folder: &str, disc: u64) -> String {
    format!("{folder}/{DISC_FOLDER} (Disc {disc}).chd")
}

/// The folder of the multi-disc game `path` belongs to: `path` itself for the
/// folder, its parent for one of the discs.
pub(crate) fn disc_set_folder(path: &str) -> Option<&str> {
    let (parent, name) = path.rsplit_once('/')?;
    if name == DISC_FOLDER {
        return Some(path);
    }
    let in_folder = parent.rsplit('/').next() == Some(DISC_FOLDER);
    (in_folder && name.starts_with(&format!("{DISC_FOLDER} (Disc "))).then_some(parent)
}

/// A disc's tags: which disc it is, then the flags its whole game shares.
fn disc_tags(path: &str, disc: u64) -> Vec<Value> {
    let mut tags = vec![json!({ "type": "disc", "tag": disc.to_string() })];
    tags.extend(
        library::flags_for(path)
            .into_iter()
            .map(|flag| json!({ "type": "user", "tag": flag.tag() })),
    );
    tags
}

/// The multi-disc games a flagged search finds. Each is one result standing
/// for the whole set, whose path is the disc it launches.
fn mock_disc_set_results(systems: &[&str]) -> Vec<Value> {
    library::flagged_disc_folders()
        .into_iter()
        .filter_map(|folder| {
            let system = folder.rsplit('/').nth(1)?.to_string();
            if !systems.is_empty() && !systems.contains(&system.as_str()) {
                return None;
            }
            let mut tags = disc_tags(&folder, 1);
            if hidden_itself(&folder) {
                tags.push(hidden_tag());
            }
            Some(json!({
                "name": DISC_FOLDER,
                "path": disc_file(&folder, 1),
                "system": {"id": &system, "name": system_display_for(&system)},
                "zapScript": format!("@{system}/{DISC_FOLDER} (disc:1)"),
                "relativePath": format!("{system}/{}", disc_file(DISC_FOLDER, 1)),
                "tags": tags,
                "hasCover": true,
                "multiDisc": true,
                "titleId": title_id(DISC_FOLDER, &system),
            }))
        })
        .collect()
}

/// A folder of one game's discs, collapsed to a single launchable entry
/// as Core does: its launch fields are the first disc's, whose `disc` tag
/// stays in `tags` and leaves `disambiguatingTags`.
fn mock_multi_disc_entry(system: &str, path: &str) -> Value {
    json!({
        "name": DISC_FOLDER,
        "path": path,
        "type": "directory",
        "fileCount": DISC_COUNT,
        "systemId": system,
        "systemIds": [system],
        "zapScript": format!("@{system}/{DISC_FOLDER} (disc:1)"),
        "relativePath": format!("{system}/{}", disc_file(DISC_FOLDER, 1)),
        "tags": disc_tags(path, 1),
        "hasCover": true,
        "multiDisc": true,
    })
}

/// The discs inside a multi-disc folder, or None when `path` is not one.
fn mock_disc_rows(path: &str, systems: &[&str]) -> Option<Vec<Value>> {
    let system = path
        .strip_suffix(&format!("/{DISC_FOLDER}"))
        .and_then(|root| root.rsplit('/').next())?;
    if !systems.is_empty() && !systems.contains(&system) {
        return None;
    }
    Some(
        (1..=DISC_COUNT)
            .map(|disc| {
                let tag = json!({ "type": "disc", "tag": disc.to_string() });
                json!({
                    "name": DISC_FOLDER,
                    "path": disc_file(path, disc),
                    "type": "media",
                    "systemId": system,
                    "zapScript": format!("@{system}/{DISC_FOLDER} (disc:{disc})"),
                    "relativePath": format!("{system}/{}", disc_file(DISC_FOLDER, disc)),
                    "tags": disc_tags(path, disc),
                    "disambiguatingTags": [tag],
                    "hasCover": true,
                })
            })
            .collect(),
    )
}

/// A virtual-scheme route. Core never merges these into a system's
/// contents view (`rootView: "contents"`) -- it prepends them ahead of
/// the merged directories, and only on the page a cursor is absent from.
fn mock_virtual_root_entry(system: &str) -> Value {
    json!({
        "name": "Mock Arcade",
        "path": "mock-arcade://",
        "type": "root",
        "group": "mock",
        "systemId": system,
        "systemIds": [system],
        "hasCover": false,
    })
}

fn mock_route_root_entry(path: &str, system: &str, file_count: u64) -> Value {
    json!({
        // Real launcher routes are commonly named after the system
        // itself, so two configured folders collide on name -- this is
        // the shape `root_distinguishers`' fallback exists to label.
        "name": system,
        "path": path,
        "type": "root",
        "systemId": system,
        "systemIds": [system],
        "relativePath": system,
        "fileCount": file_count,
        "hasCover": false,
    })
}

/// Core's merged system-root view (`rootView: "contents"`): a virtual
/// route (first page only), the mock directories, then the system's
/// media, all under one pathless response. Mirrors
/// `browseSystemRootContents` in zaparoo-core's `media_browse.go`.
fn media_browse_root_contents_response(
    system: &str,
    filters: &[&str],
    max: usize,
    offset: usize,
    cursor_present: bool,
    include_hidden: bool,
) -> Value {
    let path_prefix = format!("/mock/games/{system}");
    let folder = |name: &str| format!("{path_prefix}/{name}");
    let all_dirs = apply_visibility(
        vec![
            // Only Extras has artwork of its own.
            mock_directory_entry(system, "Favorites", &folder("Favorites"), 1, false),
            mock_directory_entry(system, "Extras", &folder("Extras"), 1, true),
            mock_multi_disc_entry(system, &folder(DISC_FOLDER)),
        ],
        include_hidden,
        hidden_itself,
    );
    let total_dirs = all_dirs.len();
    let dirs = if cursor_present { Vec::new() } else { all_dirs };
    let remaining = max.saturating_sub(dirs.len());
    let matching = apply_visibility(
        matching_media_rows(&path_prefix, &[system], filters),
        include_hidden,
        hidden_itself,
    );
    let total_files = matching.len();
    let media_page: Vec<Value> = matching.into_iter().skip(offset).take(remaining).collect();
    let next_offset = offset.saturating_add(media_page.len());
    let has_next_page = !media_page.is_empty() && next_offset < total_files;
    let mut entries = Vec::new();
    if !cursor_present {
        entries.push(mock_virtual_root_entry(system));
    }
    entries.extend(dirs);
    entries.extend(media_page);
    let mut pagination = json!({
        "hasNextPage": has_next_page,
        "pageSize": max,
    });
    if has_next_page {
        pagination["nextCursor"] = json!(next_offset.to_string());
    }
    json!({
        "path": "",
        "entries": entries,
        // Virtual roots are excluded, mirroring Core: `totalDirs` counts
        // merged physical directories only.
        "totalDirs": total_dirs,
        "totalFiles": total_files,
        "pagination": pagination,
    })
}

/// Core's default, unmerged system-root view: one `root` entry per
/// configured launcher route. Reachable in dev by omitting `rootView` on
/// a pathless, system-scoped request -- the older-Core fallback path the
/// frontend's `dedup_roots_drop_ancestors` / `root_distinguishers` still
/// cover. The live frontend never sends this shape itself once
/// `rootView: "contents"` is wired up, since a pathless single-system
/// browse always includes it.
fn media_browse_route_roots_response(systems: &[&str]) -> Value {
    let entries: Vec<Value> = systems
        .iter()
        .flat_map(|system| {
            let count = ALL_GAMES.iter().filter(|(_, _, s)| s == system).count() as u64;
            vec![
                mock_route_root_entry(&format!("/mock/games/{system}"), system, count),
                mock_route_root_entry(&format!("/mock/usb0/{system}"), system, 0),
            ]
        })
        .collect();
    json!({
        "path": "",
        "entries": entries,
        "totalFiles": 0,
        "totalDirs": 0,
    })
}

/// `live: true`: a folder read from disk, as a `MiSTer` menu folder lists.
/// Two subfolders under the browsed folder and its parent's, then `.mgl`
/// and `.rbf` files whose `zapScript` launches their own path, with no
/// system, media id or tags, as Core sends a file its index has not matched.
fn media_browse_live_response(path: &str, max: usize, offset: usize) -> Value {
    let path = path.trim_end_matches('/');
    let depth = path.matches('/').count();
    let mut entries = Vec::new();
    if depth < 4 {
        for name in ["_Arcade", "_Computer"] {
            entries.push(json!({
                "name": name,
                "path": format!("{path}/{name}"),
                "type": "directory",
            }));
        }
    }
    for (index, ext) in ["mgl", "rbf", "mgl", "rbf", "mgl"].iter().enumerate() {
        let file = format!("{path}/Entry{index}.{ext}");
        entries.push(json!({
            "name": format!("Entry{index}"),
            "path": file,
            "type": "media",
            "zapScript": format!("**launch:{file}"),
            "hasCover": false,
        }));
    }
    let total = entries.len();
    let page: Vec<Value> = entries.into_iter().skip(offset).take(max).collect();
    let next_offset = offset.saturating_add(page.len());
    let has_next_page = !page.is_empty() && next_offset < total;
    let mut pagination = json!({ "hasNextPage": has_next_page, "pageSize": max });
    if has_next_page {
        pagination["nextCursor"] = json!(next_offset.to_string());
    }
    json!({
        "path": path,
        "entries": page,
        "totalFiles": 5,
        "totalDirs": total - 5,
        "pagination": pagination,
    })
}

/// `live: true` with no path: Core's browse roots, the folders a live
/// browse starts from, as a `MiSTer` with one USB drive lists them.
fn media_browse_live_roots() -> Value {
    let entries: Vec<Value> = ["/media/fat", "/media/usb0"]
        .iter()
        .map(|path| {
            json!({
                "name": path.rsplit('/').next().unwrap_or(path),
                "path": path,
                "type": "root",
            })
        })
        .collect();
    json!({
        "path": "",
        "totalFiles": 0,
        "totalDirs": entries.len(),
        "entries": entries,
    })
}

/// A saved row's page, or a page by position, as Core serves them.
fn browse_position(
    params: &Value,
    matching: &[Value],
    offset: usize,
    max: usize,
) -> (usize, Option<usize>) {
    let anchor_index = params
        .get("anchorPath")
        .and_then(Value::as_str)
        .and_then(|anchor| {
            matching
                .iter()
                .position(|row| row.get("path").and_then(Value::as_str) == Some(anchor))
        });
    let offset = anchor_index.map_or_else(
        || {
            params
                .get("offset")
                .and_then(Value::as_u64)
                .map_or(offset, |position| position as usize)
        },
        |index| index / max.max(1) * max.max(1),
    );
    (offset, anchor_index)
}

/// The games a browse of `path` lists.
fn browse_matches(
    path: &str,
    systems: &[&str],
    filters: &[&str],
    include_hidden: bool,
    recursive: bool,
) -> Vec<Value> {
    let mut matching = apply_visibility(
        mock_disc_rows(path, systems)
            .filter(|_| !recursive)
            .unwrap_or_else(|| matching_media_rows(path, systems, filters)),
        include_hidden,
        hidden_itself,
    );
    if recursive {
        matching.dedup_by(|a, b| a["name"] == b["name"] && a["systemId"] == b["systemId"]);
    }
    matching
}

pub fn media_browse_response(params: &Value) -> Value {
    let path = params.get("path").and_then(Value::as_str).unwrap_or("");
    if params.get("live").and_then(Value::as_bool) == Some(true) {
        let max = params
            .get("maxResults")
            .and_then(Value::as_u64)
            .unwrap_or(100) as usize;
        let offset = params
            .get("cursor")
            .and_then(Value::as_str)
            .and_then(|cursor| cursor.parse::<usize>().ok())
            .unwrap_or(0);
        if path.is_empty() {
            return media_browse_live_roots();
        }
        return media_browse_live_response(path, max, offset);
    }
    let systems = params
        .get("systems")
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(Value::as_str).collect::<Vec<_>>())
        .unwrap_or_default();
    let filters = params
        .get("tags")
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(Value::as_str).collect::<Vec<_>>())
        .unwrap_or_default();
    let max = params
        .get("maxResults")
        .and_then(Value::as_u64)
        .unwrap_or(100) as usize;
    let cursor = params.get("cursor").and_then(Value::as_str);
    let offset = cursor
        .and_then(|cursor| cursor.parse::<usize>().ok())
        .unwrap_or(0);
    // Every match from the folder down, or in the whole system, as one
    // list of games: no folders, and one row a title.
    let recursive = params.get("recursive").and_then(Value::as_bool) == Some(true);
    let system_root = format!("/mock/games/{}", systems.first().unwrap_or(&""));
    let whole_system = recursive && path.is_empty() && systems.len() == 1;
    let path = if whole_system { &system_root } else { path };
    if path.is_empty() {
        let root_view = params.get("rootView").and_then(Value::as_str);
        if root_view == Some("contents") {
            if systems.len() == 1 {
                return media_browse_root_contents_response(
                    systems[0],
                    &filters,
                    max,
                    offset,
                    cursor.is_some(),
                    include_hidden(params),
                );
            }
        } else if !systems.is_empty() {
            return media_browse_route_roots_response(&systems);
        }
    }
    // A launcher-relative path (`NES/Favorites`) browses the folder it
    // names under the mock's first root, as Core resolves it.
    let resolved;
    let path = if is_relative_browse_path(path) {
        resolved = format!("/mock/games/{path}");
        resolved.as_str()
    } else {
        path
    };
    // A hidden folder still lists by its own path; only what is hidden
    // inside it is left out.
    let matching = browse_matches(path, &systems, &filters, include_hidden(params), recursive);
    let total_files = matching.len();
    let (offset, anchor_index) = browse_position(params, &matching, offset, max);
    let entries: Vec<Value> = matching.into_iter().skip(offset).take(max).collect();
    let next_offset = offset.saturating_add(entries.len());
    let has_next_page = !entries.is_empty() && next_offset < total_files;
    let mut pagination = json!({
        "hasNextPage": has_next_page,
        "pageSize": max,
    });
    if has_next_page {
        pagination["nextCursor"] = json!(next_offset.to_string());
    }
    if cursor.is_none() {
        pagination["offset"] = json!(offset);
    }
    if let Some(index) = anchor_index {
        pagination["anchorIndex"] = json!(index);
    }
    let mut result = json!({
        "path": path,
        "entries": entries,
        "totalFiles": total_files,
        // Mock browse returns only media entries (no subdirectories) for
        // an ordinary path browse.
        "totalDirs": 0,
        "pagination": pagination,
    });
    // Core reports the browsed folder's own relative path for a
    // single-system browse under that system's launcher folder.
    if let [system] = systems.as_slice() {
        let root = format!("/mock/games/{system}");
        if path == root {
            result["relativePath"] = json!(system);
        } else if let Some(rest) = path.strip_prefix(&format!("{root}/")) {
            result["relativePath"] = json!(format!("{system}/{rest}"));
        }
    }
    result
}

/// Whether `path` has Core's launcher-relative shape: a known system id,
/// optionally followed by a path below that system's launcher folder.
fn is_relative_browse_path(path: &str) -> bool {
    if path.is_empty() || path.starts_with('/') || path.contains("://") {
        return false;
    }
    let system = path.split('/').next().unwrap_or_default();
    MOCK_SYSTEMS.iter().any(|(id, ..)| *id == system)
}

pub fn media_meta_response(params: &Value) -> Value {
    fn media_for(reference: &Value) -> Value {
        let (system, path) = media_ref_key(reference);
        let file = path.rsplit('/').next().unwrap_or_default().to_string();
        let name = path
            .rsplit('/')
            .next()
            .unwrap_or("Mock Game")
            .split('.')
            .next()
            .unwrap_or("Mock Game")
            .to_string();
        let launcher_override = launcher_overrides()
            .lock()
            .ok()
            .and_then(|overrides| overrides.get(&(system.clone(), path.clone())).cloned());
        let mut media = json!({
            "path": path,
            "relativePath": format!("{system}/{file}"),
            "zapScript": format!("@{system}/{file}"),
            "parentDir": "/mock",
            "isMissing": false,
            "tags": [{"type": "region", "tag": "world"}],
            "properties": {},
            "availableImageTypes": [],
            "title": {
                "slug": name.to_lowercase(),
                "name": name,
                "slugLength": name.len(),
                "slugWordCount": name.split_whitespace().count(),
                "system": {"id": &system, "name": system_display_for(&system)},
                "tags": [
                    {"type": "year", "tag": "1994"},
                    {"type": "developer", "tag": "Mock Studio"}
                ],
                "properties": {
                    "property:description": {
                        "text": format!("Mock metadata for {name}."),
                        "contentType": ""
                    },
                    // Core reports the manual's path; `media.asset` serves it.
                    "property:manual": {
                        "text": format!("/mock/manuals/{name}.pdf"),
                        "contentType": ""
                    }
                },
                "availableImageTypes": []
            }
        });
        if let Some(tags) = media["tags"].as_array_mut() {
            tags.extend(library::utility_tags(&path));
        }
        if disc_set_folder(&path).is_some_and(|folder| folder != path) {
            media["multiDisc"] = json!(true);
        }
        if reference.get("includeLauncher") == Some(&Value::Bool(true)) {
            let response = launchers_response();
            let launchers = response["launchers"]
                .as_array()
                .map_or(&[][..], Vec::as_slice);
            let default = default_launcher(&system, launchers);
            let launcher = launcher_override.as_deref().unwrap_or(&default);
            media["launcher"] = describe_launcher(launcher, launchers);
            media["defaultLauncher"] = describe_launcher(&default, launchers);
        }
        if let Some(launcher_override) = launcher_override {
            media["launcherOverride"] = json!(launcher_override);
        }
        apply_edits(&mut media, &edits_of(&system, &path));
        media
    }

    if let Some(items) = params.get("items").and_then(Value::as_array) {
        return json!({
            "items": items
                .iter()
                .map(|item| json!({"media": media_for(item)}))
                .collect::<Vec<_>>()
        });
    }
    json!({"media": media_for(params)})
}

/// Mirrors Core's `media.meta.update`: sets or clears the per-media
/// launcher override, validated against `launchers_response()`'s known
/// launchers for the row's system, then returns the same shape
/// `media.meta` would (via `media_meta_response`) so the caller sees its
/// own write reflected immediately.
/// The user's own details of a game: one flat key per field, as
/// `userEdited` names it, and the value sent for it.
type DetailEdits = std::collections::BTreeMap<String, Value>;

static DETAIL_EDITS: OnceLock<Mutex<HashMap<(String, String), DetailEdits>>> = OnceLock::new();

fn detail_edits() -> &'static Mutex<HashMap<(String, String), DetailEdits>> {
    DETAIL_EDITS.get_or_init(|| Mutex::new(HashMap::new()))
}

/// What the user set by hand on the game at `system`/`path`.
fn edits_of(system: &str, path: &str) -> DetailEdits {
    detail_edits()
        .lock()
        .ok()
        .and_then(|edits| edits.get(&(system.to_string(), path.to_string())).cloned())
        .unwrap_or_default()
}

/// The name a list shows for a library game: the user's own, or its own.
fn listed_name(name: &str, system: &str, file: &str) -> String {
    edits_of(system, &format!("/mock/games/{system}/{file}"))
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or(name)
        .to_string()
}

/// Replace the tags of every kind the user set by hand.
fn edit_tags(tags: &mut Vec<Value>, edits: &DetailEdits) {
    for (key, value) in edits {
        let Some(kind) = key.strip_prefix("tags.") else {
            continue;
        };
        tags.retain(|tag| tag["type"] != kind);
        tags.extend(
            value
                .as_array()
                .into_iter()
                .flatten()
                .map(|tag| json!({"type": kind, "tag": tag})),
        );
    }
}

/// The detail fields of a `media.meta.update` patch under their
/// `userEdited` keys.
fn patch_fields(patch: &Value) -> DetailEdits {
    let mut fields = DetailEdits::new();
    for key in ["name", "description"] {
        if let Some(value) = patch.get(key) {
            fields.insert(key.to_string(), value.clone());
        }
    }
    for group in ["tags", "images"] {
        for (kind, value) in patch
            .get(group)
            .and_then(Value::as_object)
            .into_iter()
            .flatten()
        {
            fields.insert(format!("{group}.{kind}"), value.clone());
        }
    }
    fields
}

fn apply_edits(media: &mut Value, edits: &DetailEdits) {
    let mut of_title = Vec::new();
    let mut of_media = Vec::new();
    if let Some(tags) = media["title"]["tags"].as_array_mut() {
        edit_tags(tags, edits);
    }
    for (key, value) in edits {
        if let Some(kind) = key.strip_prefix("images.") {
            media["properties"][format!("property:image-{kind}")] = json!({"contentType": ""});
            if let Some(kinds) = media["availableImageTypes"].as_array_mut() {
                kinds.push(json!(kind));
            }
            of_media.push(key);
            continue;
        }
        let title = &mut media["title"];
        if key == "description" {
            title["properties"]["property:description"]["text"] = value.clone();
        } else if key == "name" {
            title["name"] = value.clone();
        }
        of_title.push(key);
    }
    // Core leaves the list out when it is empty.
    if !of_title.is_empty() {
        media["title"]["userEdited"] = json!(of_title);
    }
    if !of_media.is_empty() {
        media["userEdited"] = json!(of_media);
    }
}

pub fn media_meta_update_response(params: &Value) -> Result<Value, String> {
    let key = media_ref_key(params);
    let patch = params.get("media").cloned().unwrap_or_default();
    let fields = patch_fields(&patch);
    if !fields.is_empty() {
        if let Ok(mut edits) = detail_edits().lock() {
            let edits = edits.entry(key.clone()).or_default();
            for (field, value) in fields {
                if value.is_null() {
                    edits.remove(&field);
                } else {
                    edits.insert(field, value);
                }
            }
        }
        if patch.get("launcherOverride").is_none() {
            return Ok(media_meta_response(params));
        }
    }
    let Some(field) = patch.get("launcherOverride") else {
        return Err("no supported media updates provided".to_string());
    };
    if field.is_null() {
        if let Ok(mut overrides) = launcher_overrides().lock() {
            overrides.remove(&key);
        }
    } else if let Some(launcher_id) = field.as_str() {
        let (system, _path) = &key;
        let known = launchers_response()["launchers"]
            .as_array()
            .is_some_and(|launchers| {
                launchers.iter().any(|launcher| {
                    launcher
                        .get("id")
                        .and_then(Value::as_str)
                        .is_some_and(|id| id.eq_ignore_ascii_case(launcher_id))
                        && launcher
                            .get("systemId")
                            .and_then(Value::as_str)
                            .is_some_and(|system_id| system_id.eq_ignore_ascii_case(system))
                })
            });
        if !known {
            return Err(format!("launcher not found: {launcher_id}"));
        }
        if let Ok(mut overrides) = launcher_overrides().lock() {
            overrides.insert(key.clone(), launcher_id.to_string());
        }
    } else {
        return Err("media.launcherOverride must be a string or null".to_string());
    }
    Ok(media_meta_response(params))
}

pub fn media_browse_index_response(params: &Value) -> Value {
    let mut browse_params = params.clone();
    browse_params["maxResults"] = json!(1000);
    browse_params
        .as_object_mut()
        .map(|object| object.remove("cursor"));
    let browse = media_browse_response(&browse_params);
    let entries = browse["entries"].as_array().cloned().unwrap_or_default();
    // Bucket by first character over media entries only. A merged-root
    // page's leading `directory`/`root` entries aren't part of the
    // ordered file list Core's `offset` describes ("excludes any
    // directory entries the listing shows before files" -- see
    // `media.browse.index`'s documented `offset` semantics), so they
    // must not shift the file-position math below.
    let media_entries: Vec<&Value> = entries
        .iter()
        .filter(|entry| entry["type"] == "media")
        .collect();
    // A scope with no media files of its own (a system whose games each
    // live in their own folder) is bucketed over its directory entries
    // instead, with offsets counted among those, and says so.
    let directories = media_entries.is_empty();
    let indexed: Vec<&Value> = if directories {
        entries
            .iter()
            .filter(|entry| entry["type"] == "directory")
            .collect()
    } else {
        media_entries
    };
    let mut groups: Vec<Value> = Vec::new();
    for (offset, entry) in indexed.iter().enumerate() {
        let first = entry["name"]
            .as_str()
            .and_then(|name| name.chars().next())
            .unwrap_or('#');
        let key = if first.is_ascii_alphabetic() {
            first.to_ascii_uppercase().to_string()
        } else if first.is_ascii_digit() {
            "0-9".to_string()
        } else {
            "#".to_string()
        };
        if let Some(group) = groups.last_mut().filter(|group| group["key"] == key) {
            let count = group["count"].as_u64().unwrap_or(0) + 1;
            group["count"] = json!(count);
        } else {
            groups.push(json!({
                "key": key.clone(),
                "label": key,
                "count": 1,
                "cursor": if offset == 0 { String::new() } else { offset.to_string() },
                "offset": offset,
            }));
        }
    }
    json!({
        "scheme": "latin",
        "entryType": if directories && !groups.is_empty() { "directory" } else { "media" },
        "groups": groups,
    })
}

/// Mirrors Core's `media.lookup`: the game in `system` whose name matches
/// `name`, in the `media.search` row shape, or a null match.
pub fn media_lookup_response(params: &Value) -> Value {
    let system = params.get("system").and_then(Value::as_str).unwrap_or("");
    let name = params.get("name").and_then(Value::as_str).unwrap_or("");
    let matched = games_for_systems(&[system]).find(|game| {
        game.get("name")
            .and_then(Value::as_str)
            .is_some_and(|candidate| candidate.eq_ignore_ascii_case(name))
    });
    match matched {
        Some(mut game) => {
            game["confidence"] = json!(1.0);
            json!({ "match": game })
        }
        None => json!({ "match": null }),
    }
}

pub fn media_history_latest_response() -> Value {
    let (name, file, system) = ALL_GAMES[0];
    json!({
        "entry": {
            "systemId": system,
            "systemName": system_display_for(system),
            "mediaName": listed_name(name, system, file),
            "mediaPath": format!("/mock/games/{system}/{file}"),
            "relativePath": format!("{system}/{file}"),
            "launcherId": system,
            "startedAt": "2026-04-29T23:00:00Z",
        }
    })
}

pub fn media_history_response(params: &Value) -> Value {
    let systems = params
        .get("systems")
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(Value::as_str).collect::<Vec<_>>())
        .unwrap_or_default();
    let limit = params
        .get("limit")
        .and_then(Value::as_u64)
        .unwrap_or(25)
        .min(100) as usize;
    let offset = params
        .get("cursor")
        .and_then(Value::as_str)
        .and_then(|cursor| cursor.parse::<usize>().ok())
        .unwrap_or(0);
    let distinct_media = params
        .get("distinctMedia")
        .and_then(Value::as_bool)
        .unwrap_or(false);

    // Synthesize newest-first play sessions. Non-distinct history repeats the
    // newest game once so tests can prove `distinctMedia` changes semantics;
    // distinct history exposes one row per `(systemId, mediaPath)` before the
    // cursor is applied, matching Core's pagination contract.
    // The oldest session is the second disc of a multi-disc game.
    let played_disc = disc_file(DISC_FOLDER, 2);
    let disc_session = (DISC_FOLDER, played_disc.as_str(), "SNES");
    let mut sessions: Vec<_> = ALL_GAMES
        .iter()
        .copied()
        .chain([disc_session])
        .filter(|(_, _, system)| systems.is_empty() || systems.contains(system))
        .collect();
    if !distinct_media {
        if let Some(newest) = sessions.first().copied() {
            sessions.insert(1, newest);
        }
    }
    let total = sessions.len();
    let entries: Vec<Value> = sessions
        .into_iter()
        .enumerate()
        .skip(offset)
        .take(limit)
        .map(|(i, (name, file, system))| {
            let started = format!("2026-04-29T{:02}:00:00Z", 23 - i.min(23));
            let ended = format!("2026-04-29T{:02}:30:00Z", 23 - i.min(23));
            let mut entry = json!({
                "systemId": system,
                "systemName": system_display_for(system),
                "mediaName": listed_name(name, system, file),
                "mediaPath": format!("/mock/games/{system}/{file}"),
                "relativePath": format!("{system}/{file}"),
                "zapScript": format!("@{system}/{file}"),
                "launcherId": system,
                "hasCover": true,
                "startedAt": started,
                "endedAt": ended,
                "playTime": 1800,
            });
            with_cover_color(&mut entry, i);
            if file == played_disc {
                let path = format!("/mock/games/{system}/{file}");
                entry["tags"] = json!(disc_tags(&path, 2));
                entry["multiDisc"] = json!(true);
            }
            entry
        })
        .collect();
    // Core's docs say `pagination` is only present when entries are
    // returned; mirror that so the frontend's MediaHistoryResult
    // deserialiser hits the same edges in mock as on real Core.
    let has_entries = !entries.is_empty();
    let next_offset = offset.saturating_add(entries.len());
    let mut response = json!({ "entries": entries });
    if has_entries {
        let has_next_page = next_offset < total;
        response["pagination"] = json!({
            "hasNextPage": has_next_page,
            "pageSize": limit,
        });
        if has_next_page {
            response["pagination"]["nextCursor"] = json!(next_offset.to_string());
        }
    }
    response
}

/// `media.history.top`: the most played games, most total play time first,
/// at most `limit` (Core caps it at 100), optionally of some systems.
/// Play times are a deterministic spread: under a minute, minutes, and
/// hours with and without spare minutes, so every way Top played shows a
/// time has a row.
pub fn media_history_top_response(params: &Value) -> Value {
    let systems = params
        .get("systems")
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(Value::as_str).collect::<Vec<_>>())
        .unwrap_or_default();
    let limit = params
        .get("limit")
        .and_then(Value::as_u64)
        .unwrap_or(25)
        .clamp(1, 100) as usize;
    // Every third game has been played; each play time is unique, so the
    // ranking is total.
    let mut played: Vec<(u64, usize)> = ALL_GAMES
        .iter()
        .enumerate()
        .filter(|(index, (_, _, system))| {
            index % 3 == 0 && (systems.is_empty() || systems.contains(system))
        })
        .map(|(index, _)| (top_play_seconds(index), index))
        .collect();
    played.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    let entries: Vec<Value> = played
        .into_iter()
        .take(limit)
        .map(|(seconds, index)| {
            let (name, file, system) = ALL_GAMES[index];
            json!({
                "mediaId": index + 1,
                "systemId": system,
                "systemName": system_display_for(system),
                "mediaName": listed_name(name, system, file),
                "mediaPath": format!("/mock/games/{system}/{file}"),
                "relativePath": format!("{system}/{file}"),
                "zapScript": format!("@{system}/{file}"),
                "totalPlayTime": seconds,
                "sessionCount": 1 + index % 7,
                "lastPlayedAt": format!("2026-04-{:02}T20:00:00Z", 1 + index % 28),
                "tags": tags_for(index, file, system),
            })
        })
        .collect();
    json!({ "entries": entries })
}

/// `media.artwork.random`: random games that have one of the requested
/// image types. The mock serves art of every type for every game, so each
/// item has all the requested types.
pub fn media_artwork_random_response(params: &Value) -> Result<Value, String> {
    const TYPES: &[&str] = &[
        "image",
        "thumbnail",
        "boxart",
        "boxart3d",
        "screenshot",
        "wheel",
        "titleshot",
        "map",
        "marquee",
        "fanart",
        "boxartside",
        "boxartback",
    ];
    let types: Vec<&str> = params
        .get("imageTypes")
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    if types.is_empty() || types.len() > 12 || types.iter().any(|t| !TYPES.contains(t)) {
        return Err("invalid params: imageTypes".into());
    }
    let limit = params
        .get("limit")
        .and_then(Value::as_u64)
        .unwrap_or(10)
        .clamp(1, 50) as usize;
    let exclude: Vec<i64> = params
        .get("excludeIds")
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(Value::as_i64).collect())
        .unwrap_or_default();
    let systems: Vec<&str> = params
        .get("systems")
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    let mut indices: Vec<usize> = (0..ALL_GAMES.len())
        .filter(|&i| {
            let id = i64::try_from(i + 1).unwrap_or(i64::MAX);
            !exclude.contains(&id) && (systems.is_empty() || systems.contains(&ALL_GAMES[i].2))
        })
        .collect();
    // A clock-seeded shuffle: the mock has no random source of its own.
    let mut state = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(1, |d| d.as_nanos() as u64)
        | 1;
    for i in (1..indices.len()).rev() {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        indices.swap(i, (state % (i as u64 + 1)) as usize);
    }
    let items: Vec<Value> = indices
        .into_iter()
        .take(limit)
        .map(|index| {
            let (name, file, system) = ALL_GAMES[index];
            let (system_name, category) = system_meta(system);
            json!({
                "mediaId": index + 1,
                "system": { "id": system, "name": system_name, "category": category },
                "name": listed_name(name, system, file),
                "path": format!("/mock/games/{system}/{file}"),
                "imageTypes": types,
            })
        })
        .collect();
    Ok(json!({ "items": items }))
}

/// A played game's total play time: from 40 seconds to about 60 hours.
fn top_play_seconds(index: usize) -> u64 {
    match index {
        0 => 40,
        3 => 45 * 60,
        6 => 3 * 3600,
        _ => {
            let i = index as u64;
            (i * 7919) % (60 * 3600) + i
        }
    }
}

/// Core's `coverColor`: the average colour of a sized cover. Every fifth
/// game has none yet, the way Core omits it for covers it has not sized.
fn with_cover_color(row: &mut Value, index: usize) {
    const COLORS: [&str; 6] = [
        "#8a2f2a", "#2c4f7c", "#3d6b3a", "#7a622b", "#5b3a6e", "#2f6a6a",
    ];
    if index % 5 != 4 {
        row["coverColor"] = json!(COLORS[index % COLORS.len()]);
    }
}

// Mirrors the display names in `systems_response`. The history fixture
// only has the system *id* in scope (via `ALL_GAMES`), so this lookup
// surfaces the same human-readable label Core would return.
fn system_display_for(id: &str) -> &str {
    match id {
        "NES" => "Nintendo Entertainment System",
        "SNES" => "Super Nintendo",
        "Genesis" => "Sega Genesis",
        "Nintendo64" => "Nintendo 64",
        "Gameboy" => "Game Boy",
        "GameboyColor" => "Game Boy Color",
        "GBA" => "Game Boy Advance",
        "NDS" => "Nintendo DS",
        "MAME" => "MAME",
        "NeoGeo" => "Neo Geo",
        _ => id,
    }
}

fn games_for_systems<'a>(systems: &'a [&'a str]) -> impl Iterator<Item = Value> + 'a {
    ALL_GAMES
        .iter()
        .enumerate()
        .filter_map(move |(index, (name, file, system))| {
            if !systems.is_empty() && !systems.contains(system) {
                return None;
            }
            let (system_name, category) = system_meta(system);
            let mut item = json!({
                "name": listed_name(name, system, file),
                "path": format!("/mock/games/{system}/{file}"),
                "relativePath": format!("{system}/{file}"),
                "zapScript": format!("@{system}/{file}"),
                "system": { "id": system, "name": system_name, "category": category },
                "tags": tags_for(index, file, system),
                "disambiguatingTags": disambiguating_tags_for(file),
                "hasCover": true,
                "titleId": title_id(name, system),
            });
            with_cover_color(&mut item, index);
            Some(item)
        })
}

/// The games that are versions of one title, as `media.versions` sees
/// them: the same name on the same system.
fn version_indices<'a>(name: &'a str, system: &'a str) -> impl Iterator<Item = usize> + 'a {
    ALL_GAMES
        .iter()
        .enumerate()
        .filter(move |(_, (n, _, s))| *n == name && *s == system)
        .map(|(index, _)| index)
}

/// `media.versions`: every version of the game named by `mediaId` (its
/// position in the library, from 1) or `system` and `path`, the game
/// itself included and marked `current`. A game the library does not
/// hold is an error, as in Core.
pub fn media_versions_response(params: &Value) -> Result<Value, String> {
    let media_id = params.get("mediaId").and_then(Value::as_u64);
    let system = params.get("system").and_then(Value::as_str).unwrap_or("");
    let path = params.get("path").and_then(Value::as_str).unwrap_or("");
    if media_id.is_none() && (system.is_empty() || path.is_empty()) {
        return Err("invalid params: mediaId or system/path is required".into());
    }
    let file = path.rsplit('/').next().unwrap_or_default();
    let current = match media_id {
        Some(id) => usize::try_from(id)
            .ok()
            .and_then(|id| id.checked_sub(1))
            .filter(|index| *index < ALL_GAMES.len()),
        None => ALL_GAMES
            .iter()
            .position(|(_, f, s)| *f == file && *s == system),
    }
    .ok_or_else(|| "media not found".to_string())?;
    let (name, _, system) = ALL_GAMES[current];
    let max = params
        .get("maxResults")
        .and_then(Value::as_u64)
        .unwrap_or(100)
        .min(100) as usize;
    let all: Vec<usize> = version_indices(name, system).collect();
    let versions: Vec<Value> = all
        .iter()
        .take(max)
        .map(|&index| {
            let (name, file, system) = ALL_GAMES[index];
            let (system_name, category) = system_meta(system);
            let mut item = json!({
                "mediaId": index + 1,
                "name": listed_name(name, system, file),
                "path": format!("/mock/games/{system}/{file}"),
                "relativePath": format!("{system}/{file}"),
                "zapScript": format!("@{system}/{file}"),
                "system": { "id": system, "name": system_name, "category": category },
                "tags": tags_for(index, file, system),
                "disambiguatingTags": disambiguating_tags_for(file),
                "hasCover": true,
                "titleId": title_id(name, system),
                "reason": "title",
                "sources": [],
                "current": index == current,
            });
            with_cover_color(&mut item, index);
            item
        })
        .collect();
    Ok(json!({
        "versions": versions,
        "total": all.len(),
        "pagination": { "hasNextPage": all.len() > max, "pageSize": max },
    }))
}

/// A game of `ALL_GAMES` as Core sends a Media object.
fn media_object(index: usize) -> Value {
    let (name, file, system) = ALL_GAMES[index];
    let (system_name, category) = system_meta(system);
    let mut item = json!({
        "mediaId": index + 1,
        "name": listed_name(name, system, file),
        "path": format!("/mock/games/{system}/{file}"),
        "relativePath": format!("{system}/{file}"),
        "zapScript": format!("@{system}/{file}"),
        "system": { "id": system, "name": system_name, "category": category },
        "tags": tags_for(index, file, system),
        "disambiguatingTags": disambiguating_tags_for(file),
        "hasCover": true,
        "titleId": title_id(name, system),
    });
    with_cover_color(&mut item, index);
    item
}

/// Games like the one asked about: the other titles on its system, each
/// with a reason or two, strongest first. An unknown code is mixed in,
/// as a newer Core may send one.
pub fn media_similar_response(params: &Value) -> Result<Value, String> {
    const CODES: [&str; 5] = ["series", "genre", "developer", "mood", "decade"];
    let media_id = params.get("mediaId").and_then(Value::as_u64);
    let system = params.get("system").and_then(Value::as_str).unwrap_or("");
    let path = params.get("path").and_then(Value::as_str).unwrap_or("");
    if media_id.is_none() && (system.is_empty() || path.is_empty()) {
        return Err("invalid params: mediaId or system/path is required".into());
    }
    let file = path.rsplit('/').next().unwrap_or_default();
    let (name, system) = if media_id.is_none() && disc_set_folder(path).is_some() {
        (DISC_FOLDER, system)
    } else {
        let current = match media_id {
            Some(id) => usize::try_from(id)
                .ok()
                .and_then(|id| id.checked_sub(1))
                .filter(|index| *index < ALL_GAMES.len()),
            None => ALL_GAMES
                .iter()
                .position(|(_, f, s)| *f == file && *s == system),
        }
        .ok_or_else(|| "media not found".to_string())?;
        let (name, _, system) = ALL_GAMES[current];
        (name, system)
    };
    let max = params
        .get("maxResults")
        .and_then(Value::as_u64)
        .unwrap_or(20)
        .min(50) as usize;
    let results: Vec<Value> = ALL_GAMES
        .iter()
        .enumerate()
        .filter(|(_, (n, _, s))| *s == system && *n != name)
        .take(max)
        .enumerate()
        .map(|(rank, (index, _))| {
            let mut item = media_object(index);
            item["reasons"] = json!([
                { "code": CODES[rank % CODES.len()] },
                { "code": "decade" },
            ]);
            item
        })
        .collect();
    Ok(json!({ "results": results }))
}

/// The profile's queue: games across systems, each with the interest
/// that put it there and the game that interest was in.
pub fn media_recommended_response(params: &Value) -> Value {
    const SIGNALS: [&str; 5] = ["played", "favorite", "liked", "deck", "playLater"];
    let max = params
        .get("maxResults")
        .and_then(Value::as_u64)
        .unwrap_or(30)
        .min(30) as usize;
    let items: Vec<Value> = (0..ALL_GAMES.len())
        .step_by(7)
        .take(max)
        .enumerate()
        .map(|(rank, index)| {
            let mut item = media_object(index);
            let signal = SIGNALS[rank % SIGNALS.len()];
            item["reasons"] = json!([{ "code": "genre" }]);
            item["signal"] = json!(signal);
            if signal != "playLater" {
                item["seed"] = media_object((index + 3) % ALL_GAMES.len());
            }
            item
        })
        .collect();
    json!({ "sections": [{ "kind": "queue", "items": items }] })
}

/// One title per name and system, as Core's grouped search sees it: the
/// position of the first game with that name on that system. The multi-disc
/// game is no entry of `ALL_GAMES`, so its titles come after them, one per
/// system.
fn title_id(name: &str, system: &str) -> i64 {
    if name == DISC_FOLDER {
        let at = MOCK_SYSTEMS.iter().position(|(id, _, _)| *id == system);
        return at.map_or(0, |at| (ALL_GAMES.len() + at) as i64 + 1);
    }
    ALL_GAMES
        .iter()
        .position(|(n, _, s)| *n == name && *s == system)
        .map_or(0, |index| index as i64 + 1)
}

/// Display name and category for a mock system id. Unknown ids use an
/// `Unknown` display name and an empty category.
fn system_meta(system: &str) -> (&'static str, &'static str) {
    MOCK_SYSTEMS
        .iter()
        .find_map(|(id, name, category)| (*id == system).then_some((*name, *category)))
        .unwrap_or(("Unknown", ""))
}

/// Canonical paths of the library's games, in fixture order.
pub(crate) fn library_paths() -> impl Iterator<Item = String> {
    ALL_GAMES
        .iter()
        .map(|(_, file, system)| format!("/mock/games/{system}/{file}"))
}

/// The library game at `index`: `(name, system, canonical path)`.
pub(crate) fn library_entry(index: usize) -> Option<(&'static str, &'static str, String)> {
    ALL_GAMES
        .get(index)
        .map(|(name, file, system)| (*name, *system, format!("/mock/games/{system}/{file}")))
}

/// The display name of the library game at `system`/`path`, or None when
/// the library has no such game.
pub(crate) fn library_game(system: &str, path: &str) -> Option<&'static str> {
    ALL_GAMES.iter().find_map(|(name, file, game_system)| {
        (*game_system == system && path == format!("/mock/games/{game_system}/{file}"))
            .then_some(*name)
    })
}

/// Full tag list for a search row: the disambiguation tags, the user's
/// flags on the game (see `library`), the membership tag of every deck
/// holding it, then the filterable categories. The flags' deterministic
/// seed spreads Favorites over several systems, which is what the
/// favorites sort and system-filter paths need to exercise.
fn tags_for(index: usize, file: &str, system: &str) -> Value {
    // A deterministic spread of the filterable categories, so the browse
    // filter has genres (flat and nested), years, player counts and
    // developers to pick from.
    const GENRES: [&str; 5] = ["action", "action:platformer", "rpg", "puzzle", "sports"];
    const DEVELOPERS: [&str; 4] = ["Nintendo", "Capcom", "Konami", "Sega"];
    const PLAYERS: [&str; 3] = ["1", "2", "4"];
    const PUBLISHERS: [&str; 3] = ["Nintendo", "Capcom", "Electronic Arts"];
    let mut tags = disambiguating_tags_for(file)
        .as_array()
        .cloned()
        .unwrap_or_default();
    let path = format!("/mock/games/{system}/{file}");
    for flag in library::flags_for(&path) {
        tags.push(json!({ "tag": flag.tag(), "type": "user" }));
    }
    for deck_id in decks::deck_ids_containing(system, &path) {
        tags.push(json!({ "tag": format!("deck:{deck_id}"), "type": "user" }));
    }
    if let Some(rotation) = vertical_rotation(file) {
        tags.push(json!({ "tag": format!("tate:{rotation}"), "type": "search" }));
    }
    tags.push(json!({ "tag": GENRES[index % GENRES.len()], "type": "genre" }));
    tags.push(json!({ "tag": (1985 + index % 12).to_string(), "type": "year" }));
    tags.push(json!({ "tag": PLAYERS[(index + 1) % PLAYERS.len()], "type": "players" }));
    tags.push(json!({ "tag": DEVELOPERS[index % DEVELOPERS.len()], "type": "developer" }));
    // Every fifth game has no publisher, so grouping by publisher has an
    // Unknown group to show.
    if index % 5 != 4 {
        tags.push(json!({ "tag": PUBLISHERS[index % PUBLISHERS.len()], "type": "publisher" }));
    }
    edit_tags(&mut tags, &edits_of(system, &path));
    Value::Array(tags)
}

/// The monitor rotation Core's scrapers tag a vertical arcade game with
/// (`search:tate:cw` or `search:tate:ccw`), so the TATE filter has games
/// to keep and games to drop on the arcade systems.
fn vertical_rotation(file: &str) -> Option<&'static str> {
    match file {
        "pacman.zip" | "galaga.zip" | "mspacman.zip" => Some("ccw"),
        "dkong.zip" => Some("cw"),
        _ => None,
    }
}

/// `media.tags`: every tag on the games of the requested systems (all
/// systems when none are named) with its game count, most used first. Core
/// labels some tags and not others, so the mock labels the nested genre only.
///
/// With `tags` or `untagged` set the call is scoped, as Core's is: only the
/// games a `media.search` with the same filters returns are counted, hidden
/// ones left out, rows sorted by type then value, and `types` also asks for
/// the per-type count of matching games carrying no tag of it. `rollup`
/// counts a nested value under its first segment, a game once per parent.
pub fn media_tags_response(params: &Value) -> Result<Value, String> {
    let systems = str_list(params, "systems");
    let filters = str_list(params, "tags");
    let untagged = str_list(params, "untagged");
    let types = str_list(params, "types");
    let rollup = params
        .get("rollup")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let scoped = !filters.is_empty() || !untagged.is_empty();
    if rollup && !scoped {
        return Err("invalid params: rollup needs tags or untagged".to_string());
    }
    let games: Vec<Value> = games_for_systems(&systems)
        .filter(|game| game_matches(game, &filters))
        .filter(|game| untagged.iter().all(|kind| !game_has_type(game, kind)))
        .collect();
    let games = if scoped {
        apply_visibility(games, include_hidden(params), hidden)
    } else {
        games
    };
    let counts = tag_counts(&games, &types, rollup);
    let mut missing: std::collections::BTreeMap<String, u64> =
        types.iter().map(|kind| ((*kind).to_string(), 0)).collect();
    if scoped {
        for game in &games {
            for (kind, count) in &mut missing {
                if !game_has_type(game, kind) {
                    *count += 1;
                }
            }
        }
    }
    let mut rows: Vec<((String, String), u64)> = counts.into_iter().collect();
    if !scoped {
        rows.sort_by(|a, b| {
            a.0 .0
                .cmp(&b.0 .0)
                .then(b.1.cmp(&a.1))
                .then(a.0 .1.cmp(&b.0 .1))
        });
    }
    let tags: Vec<Value> = rows
        .into_iter()
        .map(|((tag_type, value), count)| {
            let mut row = json!({ "type": tag_type, "tag": value, "count": count });
            if tag_type == "genre" && value == "action:platformer" {
                row["label"] = json!("Platformer");
            }
            row
        })
        .collect();
    let mut response = json!({ "tags": tags });
    if scoped && !missing.is_empty() {
        response["untagged"] = json!(missing);
    }
    Ok(response)
}

/// How many games carry each (type, value), each game counted once per
/// value; `types` keeps only those types when not empty. `rollup` counts a
/// nested value under its first segment, so a game tagged with a parent
/// and its child counts once under the parent.
fn tag_counts(
    games: &[Value],
    types: &[&str],
    rollup: bool,
) -> std::collections::BTreeMap<(String, String), u64> {
    let mut counts = std::collections::BTreeMap::new();
    for game in games {
        let mut seen = std::collections::BTreeSet::new();
        for tag in game
            .get("tags")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let (Some(tag_type), Some(value)) = (
                tag.get("type").and_then(Value::as_str),
                tag.get("tag").and_then(Value::as_str),
            ) else {
                continue;
            };
            if !types.is_empty() && !types.contains(&tag_type) {
                continue;
            }
            let value = if rollup {
                value.split_once(':').map_or(value, |(head, _)| head)
            } else {
                value
            };
            if seen.insert((tag_type.to_string(), value.to_string())) {
                *counts
                    .entry((tag_type.to_string(), value.to_string()))
                    .or_default() += 1;
            }
        }
    }
    counts
}

// Synthesize disambiguating tags for a handful of mock entries so the
// variant-badge UI has something to render in `just run-dev`. Keyed on the
// filename so the same game always gets the same badges. Real Core derives
// these at index time from filename metadata across same-named siblings.
fn disambiguating_tags_for(file: &str) -> Value {
    match file {
        "smb.nes" | "pang_u.zip" => json!([{ "tag": "us", "type": "region" }]),
        "zelda.nes" => json!([{ "tag": "eu", "type": "region" }, { "tag": "1", "type": "rev" }]),
        "metroid.nes" => json!([{ "tag": "us,eu", "type": "region" }]),
        "sonic1.md" => json!([{ "tag": "1", "type": "disc" }]),
        "sonic2.md" => json!([{ "tag": "2", "type": "disc" }, { "tag": "ja", "type": "region" }]),
        // Arcade variants. `edition` is Core's catch-all for unrecognized
        // qualifiers, so the messy normalized values arrive there.
        "crossbow_joy.zip" => json!([{ "tag": "atari-joystick", "type": "edition" }]),
        "crossbow_gun.zip" => json!([{ "tag": "atari-lightgun", "type": "edition" }]),
        "arkanoid_uls.zip" => json!([{ "tag": "unl-lives-slow", "type": "edition" }]),
        "arkanoid_ul.zip" => json!([{ "tag": "unl-lives", "type": "edition" }]),
        "pang_w.zip" => json!([{ "tag": "world", "type": "region" }]),
        "aliensyn_s4.zip" => json!([{ "tag": "set-4-system-1", "type": "edition" }]),
        "aliensyn_s2.zip" => json!([{ "tag": "set-2-system-1", "type": "edition" }]),
        _ => json!([]),
    }
}

// (display name, filename, system id)
const ALL_GAMES: &[(&str, &str, &str)] = &[
    // NES
    ("Super Mario Bros.", "smb.nes", "NES"),
    ("The Legend of Zelda", "zelda.nes", "NES"),
    ("Metroid", "metroid.nes", "NES"),
    ("Mega Man 2", "mm2.nes", "NES"),
    ("Castlevania", "castlevania.nes", "NES"),
    // SNES
    ("Super Mario World", "smw.sfc", "SNES"),
    ("A Link to the Past", "alttp.sfc", "SNES"),
    ("Super Metroid", "sm.sfc", "SNES"),
    ("Chrono Trigger", "ct.sfc", "SNES"),
    ("F-Zero", "fzero.sfc", "SNES"),
    // Genesis
    ("Sonic the Hedgehog", "sonic1.md", "Genesis"),
    ("Sonic the Hedgehog 2", "sonic2.md", "Genesis"),
    ("Streets of Rage 2", "sor2.md", "Genesis"),
    ("Gunstar Heroes", "gunstar.md", "Genesis"),
    ("Ecco the Dolphin", "ecco.md", "Genesis"),
    // Nintendo 64
    ("Super Mario 64", "sm64.z64", "Nintendo64"),
    ("Ocarina of Time", "oot.z64", "Nintendo64"),
    ("GoldenEye 007", "goldeneye.z64", "Nintendo64"),
    ("Mario Kart 64", "mk64.z64", "Nintendo64"),
    ("Perfect Dark", "pd.z64", "Nintendo64"),
    // Game Boy
    ("Tetris", "tetris.gb", "Gameboy"),
    ("Pokemon Red", "pokered.gb", "Gameboy"),
    ("Link's Awakening", "la.gb", "Gameboy"),
    ("Super Mario Land", "sml.gb", "Gameboy"),
    ("Metroid II", "metroid2.gb", "Gameboy"),
    // Game Boy Color
    ("Pokemon Crystal", "pokecrystal.gbc", "GameboyColor"),
    (
        "Zelda: Oracle of Ages",
        "oracle_of_ages.gbc",
        "GameboyColor",
    ),
    ("Wario Land 3", "wl3.gbc", "GameboyColor"),
    ("Dragon Warrior III", "dw3.gbc", "GameboyColor"),
    ("Shantae", "shantae.gbc", "GameboyColor"),
    // Game Boy Advance
    ("Metroid Fusion", "fusion.gba", "GBA"),
    ("Castlevania: Aria of Sorrow", "aos.gba", "GBA"),
    ("Pokemon Emerald", "emerald.gba", "GBA"),
    ("Advance Wars", "aw.gba", "GBA"),
    ("Golden Sun", "gs.gba", "GBA"),
    // Nintendo DS
    ("Super Mario 64 DS", "sm64ds.nds", "NDS"),
    ("Mario Kart DS", "mkds.nds", "NDS"),
    ("Phoenix Wright", "pw.nds", "NDS"),
    ("Pokemon Diamond", "diamond.nds", "NDS"),
    ("The World Ends With You", "twewy.nds", "NDS"),
    // MAME
    ("Pac-Man", "pacman.zip", "MAME"),
    ("Donkey Kong", "dkong.zip", "MAME"),
    ("Galaga", "galaga.zip", "MAME"),
    ("Street Fighter II", "sf2.zip", "MAME"),
    ("Ms. Pac-Man", "mspacman.zip", "MAME"),
    // Same-named arcade variants (kept adjacent) to exercise the sibling-diff +
    // width policy: shared-prefix values, length-difference values, region
    // world->w, and a long value that must not hide the title.
    ("Crossbow", "crossbow_joy.zip", "MAME"),
    ("Crossbow", "crossbow_gun.zip", "MAME"),
    ("Arkanoid", "arkanoid_uls.zip", "MAME"),
    ("Arkanoid", "arkanoid_ul.zip", "MAME"),
    ("Pang", "pang_w.zip", "MAME"),
    ("Pang", "pang_u.zip", "MAME"),
    ("Alien Syndrome", "aliensyn_s4.zip", "MAME"),
    ("Alien Syndrome", "aliensyn_s2.zip", "MAME"),
    // Neo Geo
    ("Metal Slug", "mslug.neo", "NeoGeo"),
    ("The King of Fighters '98", "kof98.neo", "NeoGeo"),
    ("Samurai Shodown", "samsho.neo", "NeoGeo"),
    ("Fatal Fury", "fatfury.neo", "NeoGeo"),
    ("Garou: Mark of the Wolves", "garou.neo", "NeoGeo"),
];

/// `media.image` fixture: a deterministic placeholder cover so the frontend
/// cover pipeline can be exercised without a real Core. The color derives
/// from the media ref, the size honors `maxSize`, and a border frame plus
/// diagonal banding make scaling artifacts visible at a glance. Validates
/// the media ref the way Core does: `mediaId` or a `(system, path)` pair,
/// never both, never a bare path.
/// Mirrors Core's `media.asset`: one bounded base64 chunk of a game's PDF
/// manual. Every mock game has one, generated from its file name, three
/// pages long so page turns can be tried.
pub fn media_asset_response(params: &Value) -> Result<Value, String> {
    use base64::Engine as _;
    const MAX_CHUNK: u64 = 131_072;
    let media_id = params.get("mediaId").and_then(Value::as_i64);
    let system = params.get("system").and_then(Value::as_str).unwrap_or("");
    let path = params.get("path").and_then(Value::as_str).unwrap_or("");
    if media_id.is_none() && (system.is_empty() || path.is_empty()) {
        return Err("invalid params: mediaId or system/path is required".into());
    }
    if params.get("assetType").and_then(Value::as_str) != Some("manual") {
        return Err("invalid params: unsupported assetType".into());
    }
    let name = if path.is_empty() {
        format!("Mock Game {}", media_id.unwrap_or_default())
    } else {
        path.rsplit('/')
            .next()
            .unwrap_or("Mock Game")
            .split('.')
            .next()
            .unwrap_or("Mock Game")
            .to_string()
    };
    let pdf = mock_manual_pdf(&name);
    let size = pdf.len() as u64;
    let etag = format!("mock-{size:x}");
    let offset = params.get("offset").and_then(Value::as_u64).unwrap_or(0);
    if offset > 0 && params.get("etag").and_then(Value::as_str) != Some(etag.as_str()) {
        return Err("invalid params: etag mismatch".into());
    }
    if offset > size {
        return Err("invalid params: offset past end".into());
    }
    let length = params
        .get("length")
        .and_then(Value::as_u64)
        .unwrap_or(MAX_CHUNK)
        .min(MAX_CHUNK);
    let end = (offset + length).min(size);
    let data = &pdf[offset as usize..end as usize];
    let complete = end == size;
    let mut result = json!({
        "assetType": "manual",
        "typeTag": "property:manual",
        "contentType": "application/pdf",
        "extension": "pdf",
        "size": size,
        "etag": etag,
        "offset": offset,
        "length": data.len(),
        "data": base64::engine::general_purpose::STANDARD.encode(data),
        "complete": complete,
    });
    if !complete {
        result["nextOffset"] = json!(end);
    }
    Ok(result)
}

/// A small valid PDF: a few US Letter pages of Helvetica text naming the game.
fn mock_manual_pdf(name: &str) -> Vec<u8> {
    use std::fmt::Write as _;
    const PAGES: usize = 3;
    let escape = |text: &str| {
        text.chars()
            .filter(char::is_ascii)
            .flat_map(|c| match c {
                '(' | ')' | '\\' => vec!['\\', c],
                c => vec![c],
            })
            .collect::<String>()
    };
    let title = escape(name);
    let mut objects: Vec<String> = vec![
        "<< /Type /Catalog /Pages 2 0 R >>".into(),
        format!(
            "<< /Type /Pages /Kids [{}] /Count {PAGES} >>",
            (0..PAGES)
                .map(|i| format!("{} 0 R", 4 + i * 2))
                .collect::<Vec<_>>()
                .join(" ")
        ),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".into(),
    ];
    for page in 0..PAGES {
        let mut text = format!(
            "BT /F1 28 Tf 72 700 Td ({title}) Tj ET\nBT /F1 14 Tf 72 670 Td (Mock manual, page {} of {PAGES}) Tj ET\n",
            page + 1
        );
        for line in 0..30 {
            let _ = writeln!(
                text,
                "BT /F1 12 Tf 72 {} Td (Line {} of the instructions for {title}.) Tj ET",
                630 - line * 18,
                line + 1
            );
        }
        objects.push(format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F1 3 0 R >> >> /Contents {} 0 R >>",
            5 + page * 2
        ));
        objects.push(format!(
            "<< /Length {} >>\nstream\n{text}endstream",
            text.len()
        ));
    }
    let mut out = b"%PDF-1.4\n".to_vec();
    let mut offsets = Vec::with_capacity(objects.len());
    for (i, object) in objects.iter().enumerate() {
        offsets.push(out.len());
        out.extend_from_slice(format!("{} 0 obj\n{object}\nendobj\n", i + 1).as_bytes());
    }
    let xref = out.len();
    out.extend_from_slice(
        format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1).as_bytes(),
    );
    for offset in offsets {
        out.extend_from_slice(format!("{offset:010} 00000 n \n").as_bytes());
    }
    out.extend_from_slice(
        format!(
            "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n",
            objects.len() + 1
        )
        .as_bytes(),
    );
    out
}

/// The image the user picked for the kind a `media.image` request prefers.
/// Every game has art of every kind here, so that is the first one named.
fn picked_image(params: &Value) -> Option<Value> {
    let (system, path) = media_ref_key(params);
    let kind = params["imageTypes"][0].as_str()?;
    let mut source = edits_of(&system, &path).remove(&format!("images.{kind}"))?;
    if let Some(max_size) = params.get("maxSize") {
        source["maxSize"] = max_size.clone();
    }
    let mut image = crate::files::image(&source).ok()?;
    image["typeTag"] = json!(format!("property:image-{kind}"));
    Some(image)
}

pub fn media_image_response(params: &Value) -> Result<Value, String> {
    use base64::Engine as _;
    let media_id = params.get("mediaId").and_then(Value::as_i64);
    let system = params.get("system").and_then(Value::as_str).unwrap_or("");
    let path = params.get("path").and_then(Value::as_str).unwrap_or("");
    if media_id.is_none() && (system.is_empty() || path.is_empty()) {
        return Err("invalid params: mediaId or system/path is required".into());
    }
    if media_id.is_some() && (!system.is_empty() || !path.is_empty()) {
        return Err("invalid params: mediaId cannot be mixed with system/path".into());
    }
    if let Some(image) = picked_image(params) {
        return Ok(image);
    }
    let max_size = params
        .get("maxSize")
        .and_then(Value::as_u64)
        .unwrap_or(256)
        .clamp(32, 768) as u32;
    let height = max_size;
    let width = (max_size * 3 / 4).max(1);

    // FNV-1a over the media ref for a stable per-game color.
    let seed = if path.is_empty() {
        media_id.unwrap_or_default().to_string()
    } else {
        path.to_string()
    };
    let mut h: u32 = 2_166_136_261;
    for b in seed.bytes() {
        h = (h ^ u32::from(b)).wrapping_mul(16_777_619);
    }
    let base = [
        (h >> 16) as u8 | 0x40,
        (h >> 8) as u8 | 0x40,
        h as u8 | 0x40,
    ];

    let mut rgb = Vec::with_capacity((width * height * 3) as usize);
    for y in 0..height {
        for x in 0..width {
            let edge = x < 4 || y < 4 || x >= width - 4 || y >= height - 4;
            let band = ((x + y) / 24) % 2 == 0;
            let px = if edge {
                [16, 20, 24]
            } else if band {
                base
            } else {
                [base[0] / 2, base[1] / 2, base[2] / 2]
            };
            rgb.extend_from_slice(&px);
        }
    }

    let mut png_bytes = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut png_bytes, width, height);
        encoder.set_color(png::ColorType::Rgb);
        encoder.set_depth(png::BitDepth::Eight);
        let encoded = encoder
            .write_header()
            .and_then(|mut writer| writer.write_image_data(&rgb));
        if let Err(e) = encoded {
            tracing::warn!("media.image fixture encode failed: {e}");
            png_bytes.clear();
        }
    }

    Ok(json!({
        "contentType": "image/png",
        "extension": "png",
        "data": base64::engine::general_purpose::STANDARD.encode(&png_bytes),
    }))
}

#[cfg(test)]
#[allow(clippy::expect_used, reason = "tests fail fast on malformed fixtures")]
mod tests {
    use super::*;

    #[test]
    fn rolled_up_counts_take_a_game_with_parent_and_child_once() {
        let games = [
            json!({ "tags": [
                { "type": "genre", "tag": "action" },
                { "type": "genre", "tag": "action:platformer" },
                { "type": "publisher", "tag": "capcom" },
            ] }),
            json!({ "tags": [{ "type": "genre", "tag": "action:platformer" }] }),
        ];
        let count = |counts: &std::collections::BTreeMap<(String, String), u64>, value: &str| {
            counts
                .get(&("genre".to_string(), value.to_string()))
                .copied()
                .unwrap_or(0)
        };
        let flat = tag_counts(&games, &["genre"], false);
        assert_eq!(count(&flat, "action"), 1);
        assert_eq!(count(&flat, "action:platformer"), 2);
        assert_eq!(flat.len(), 2, "types keeps genre only: {flat:?}");
        let rolled = tag_counts(&games, &["genre"], true);
        assert_eq!(count(&rolled, "action"), 2);
        assert_eq!(count(&rolled, "action:platformer"), 0);
    }

    #[test]
    fn empty_mock_catalog_grows_before_indexing_finishes() {
        let empty = systems_response_for_count(&json!({}), 0);
        assert!(empty["systems"]
            .as_array()
            .expect("systems array")
            .is_empty());
        let partial = systems_response_for_count(&json!({}), 2);
        let systems = partial["systems"].as_array().expect("systems array");
        assert_eq!(systems.len(), 2);
        assert!(systems
            .iter()
            .all(|system| system["mediaCount"].as_u64().is_some_and(|count| count > 0)));
        assert!(systems.len() < MOCK_SYSTEMS.len());
    }

    #[test]
    fn a_recursive_browse_lists_games_and_no_folders() {
        let request = |recursive: bool| {
            media_browse_response(&json!({
                "systems": ["SNES"],
                "rootView": "contents",
                "tags": ["genre:rpg"],
                "recursive": recursive,
            }))
        };
        let folders = |result: &Value| {
            let entries = result["entries"].as_array().cloned().unwrap_or_default();
            entries.iter().filter(|e| e["type"] != "media").count()
        };
        assert!(folders(&request(false)) > 0);

        let flat = request(true);
        assert_eq!(folders(&flat), 0);
        assert_eq!(flat["totalDirs"], 0);
        let entries = flat["entries"].as_array().cloned().unwrap_or_default();
        assert_eq!(flat["totalFiles"], entries.len());
        let mut names: Vec<&Value> = entries.iter().map(|e| &e["name"]).collect();
        let listed = names.len();
        names.dedup();
        assert_eq!(names.len(), listed, "one row a game");

        // The letters count the same list.
        let index = media_browse_index_response(&json!({
            "systems": ["SNES"],
            "rootView": "contents",
            "tags": ["genre:rpg"],
            "recursive": true,
        }));
        assert_eq!(index["entryType"], "media");
        let counted: u64 = index["groups"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|group| group["count"].as_u64())
            .sum();
        assert_eq!(counted, listed as u64);
    }
}
