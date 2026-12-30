// Zaparoo Frontend
// Copyright (c) 2026 Wizzo Pty Ltd and the Zaparoo Project contributors.
// SPDX-License-Identifier: LicenseRef-PolyForm-Noncommercial-1.0.0
//
// The TATE vertical filter: while the screen is rotated and Settings >
// Display > Vertical games only is on, a list of arcade games asks Core
// for the vertical ones only. Core tags a vertical game `search:tate:cw`
// or `search:tate:ccw`; `~` tags OR inside one tag type, so the pair
// matches either rotation in one request and ANDs with every other filter.
//
// A request applies the filter only when every system it covers is an
// arcade system. A horizontal game carries no tag to exclude, so a list
// that mixes arcade and console systems cannot ask for "consoles, or
// vertical arcade" and stays unfiltered.

use std::collections::HashMap;
use std::hash::BuildHasher;

use crate::systems::CatalogSystem;

/// The tags that narrow a request to vertical games.
pub const VERTICAL_TAGS: [&str; 2] = ["~search:tate:cw", "~search:tate:ccw"];

/// Whether the filter is on at all: the screen is rotated and the setting
/// is on.
#[must_use]
pub const fn active(rotated: bool, enabled: bool) -> bool {
    rotated && enabled
}

/// Whether a system category is Core's arcade category.
#[must_use]
pub fn is_arcade(category: &str) -> bool {
    category.trim().eq_ignore_ascii_case("arcade")
}

/// Whether a request over `scope` applies the filter: it is `active`, the
/// scope names at least one system, and every system in it is an arcade
/// system. Each item is a system's category, `None` for a system the
/// catalog does not know. An empty scope means every system, so it never
/// applies.
#[must_use]
pub fn applies<'a>(active: bool, scope: impl IntoIterator<Item = Option<&'a str>>) -> bool {
    if !active {
        return false;
    }
    let mut any = false;
    for category in scope {
        match category {
            Some(category) if is_arcade(category) => any = true,
            _ => return false,
        }
    }
    any
}

/// `tags` with the vertical pair after them when `applies`.
#[must_use]
pub fn with_vertical(mut tags: Vec<String>, applies: bool) -> Vec<String> {
    if applies {
        tags.extend(VERTICAL_TAGS.iter().map(|tag| (*tag).to_string()));
    }
    tags
}

/// Why a system's browse list is empty.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Empty {
    /// The system has no games.
    NoneInSystem,
    /// The browse filter matched none.
    NoMatch,
    /// The vertical filter left none.
    NoVertical,
}

/// Why an empty browse list is empty: the browse filter (`filtered`) is
/// the user's own and named first, then the vertical filter.
#[must_use]
pub const fn empty(filtered: bool, vertical: bool) -> Empty {
    if filtered {
        Empty::NoMatch
    } else if vertical {
        Empty::NoVertical
    } else {
        Empty::NoneInSystem
    }
}

/// The vertical game counts a count overlay reads.
#[derive(Debug, Clone, Copy)]
pub enum Counts<'a> {
    /// The filter is off: every count is the system's own.
    Off,
    /// The filter is on and Core has not answered yet.
    Loading,
    /// Core's vertical count per system id. A system missing from the
    /// answer has none.
    Ready(&'a HashMap<String, u32>),
}

/// The count a system shows: its own `total` while the filter is off or
/// for a system that is not arcade, else its vertical count (unknown
/// while loading).
#[must_use]
pub fn count(counts: Counts<'_>, id: &str, category: &str, total: Option<u32>) -> Option<u32> {
    if !is_arcade(category) {
        return total;
    }
    match counts {
        Counts::Off => total,
        Counts::Loading => None,
        Counts::Ready(vertical) => Some(vertical.get(id).copied().unwrap_or(0)),
    }
}

/// Core's counts for a tagged `systems` answer, by system id.
#[must_use]
pub fn counts_by_id<'a>(
    systems: impl IntoIterator<Item = (&'a str, Option<u32>)>,
) -> HashMap<String, u32> {
    systems
        .into_iter()
        .map(|(id, count)| (id.to_string(), count.unwrap_or(0)))
        .collect()
}

/// A list's systems with their arcade counts narrowed to vertical games
/// (`vertical` is Core's answer for the list's tag plus the pair). An
/// arcade system with no vertical games in the list drops out, as any
/// system with nothing in the list does.
#[must_use]
pub fn narrow_list<S: BuildHasher>(
    systems: Vec<CatalogSystem>,
    vertical: &HashMap<String, u32, S>,
) -> Vec<CatalogSystem> {
    systems
        .into_iter()
        .filter_map(|mut system| {
            if !is_arcade(&system.category) {
                return Some(system);
            }
            let count = vertical.get(&system.id).copied().unwrap_or(0);
            (count > 0).then(|| {
                system.media_count = Some(count);
                system
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn system(id: &str, category: &str, count: u32) -> CatalogSystem {
        CatalogSystem {
            id: id.into(),
            name: id.into(),
            category: category.into(),
            media_count: Some(count),
            ..CatalogSystem::default()
        }
    }

    #[test]
    fn the_filter_needs_rotation_and_the_setting() {
        assert!(active(true, true));
        assert!(!active(true, false));
        assert!(!active(false, true));
    }

    #[test]
    fn arcade_is_matched_without_case() {
        assert!(is_arcade("Arcade"));
        assert!(is_arcade(" arcade "));
        assert!(!is_arcade("Console"));
        assert!(!is_arcade(""));
    }

    #[test]
    fn only_an_all_arcade_scope_applies() {
        assert!(applies(true, [Some("Arcade")]));
        assert!(applies(true, [Some("Arcade"), Some("arcade")]));
        assert!(!applies(false, [Some("Arcade")]));
        assert!(!applies(true, [Some("Arcade"), Some("Console")]));
        assert!(!applies(true, [Some("Arcade"), None]));
        assert!(!applies(true, std::iter::empty()));
    }

    #[test]
    fn the_pair_follows_the_request_tags() {
        let tags = vec!["~genre:shooter".to_string()];
        assert_eq!(
            with_vertical(tags.clone(), true),
            vec!["~genre:shooter", "~search:tate:cw", "~search:tate:ccw"]
        );
        assert_eq!(with_vertical(tags.clone(), false), tags);
    }

    #[test]
    fn the_browse_filter_names_an_empty_list_first() {
        assert_eq!(empty(true, true), Empty::NoMatch);
        assert_eq!(empty(true, false), Empty::NoMatch);
        assert_eq!(empty(false, true), Empty::NoVertical);
        assert_eq!(empty(false, false), Empty::NoneInSystem);
    }

    #[test]
    fn arcade_counts_follow_the_filter() {
        let vertical = HashMap::from([("MAME".to_string(), 7)]);
        assert_eq!(count(Counts::Off, "MAME", "Arcade", Some(40)), Some(40));
        assert_eq!(count(Counts::Loading, "MAME", "Arcade", Some(40)), None);
        assert_eq!(
            count(Counts::Ready(&vertical), "MAME", "Arcade", Some(40)),
            Some(7)
        );
        assert_eq!(
            count(Counts::Ready(&vertical), "NeoGeo", "Arcade", Some(9)),
            Some(0)
        );
        assert_eq!(
            count(Counts::Ready(&vertical), "SNES", "Console", Some(12)),
            Some(12)
        );
        assert_eq!(
            count(Counts::Loading, "SNES", "Console", Some(12)),
            Some(12)
        );
    }

    #[test]
    fn a_list_drops_arcade_systems_without_vertical_games() {
        let vertical = HashMap::from([("MAME".to_string(), 2)]);
        let narrowed = narrow_list(
            vec![
                system("MAME", "Arcade", 5),
                system("NeoGeo", "Arcade", 3),
                system("SNES", "Console", 4),
            ],
            &vertical,
        );
        let ids: Vec<(&str, Option<u32>)> = narrowed
            .iter()
            .map(|s| (s.id.as_str(), s.media_count))
            .collect();
        assert_eq!(ids, vec![("MAME", Some(2)), ("SNES", Some(4))]);
    }

    #[test]
    fn counts_key_by_system() {
        let counts = counts_by_id([("MAME", Some(3)), ("NeoGeo", None)]);
        assert_eq!(counts.get("MAME"), Some(&3));
        assert_eq!(counts.get("NeoGeo"), Some(&0));
    }
}
