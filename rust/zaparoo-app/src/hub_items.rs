// Zaparoo Frontend
// Copyright (c) 2026 Wizzo Pty Ltd and the Zaparoo Project contributors.
// SPDX-License-Identifier: LicenseRef-PolyForm-Noncommercial-1.0.0

//! The Add item screen's rows: everything the Hub can hold that is not a
//! game, a system, a folder or a deck of the user's own, grouped, with the
//! rows already on the Hub ticked. The Settings pages are a list of their
//! own behind one row.

use crate::form_list::Role;
use crate::hub::{self, Live, Resolver};
use crate::settings::{page_glyph, MUSIC_PAGE};

/// Which list the screen shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Page {
    #[default]
    Main,
    /// The Settings pages, behind the main list's own row for them.
    Settings,
}

impl Page {
    /// The saved state's token; empty for the main list.
    pub fn token(self) -> &'static str {
        match self {
            Self::Main => "",
            Self::Settings => "settings",
        }
    }

    pub fn from_token(token: &str) -> Self {
        match token {
            "settings" => Self::Settings,
            _ => Self::Main,
        }
    }
}

/// A heading of the list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Group {
    Features,
    Collections,
    Categories,
    More,
}

impl Group {
    /// The heading's key in the view's vocabulary.
    pub fn key(self) -> &'static str {
        match self {
            Self::Features => "features",
            Self::Collections => "collections",
            Self::Categories => "categories",
            Self::More => "more",
        }
    }
}

/// What Accept does on a row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Item {
    /// A tile to put on the Hub or take off it.
    Tile { kind: hub::Kind, id: String },
    /// Opens the Settings pages.
    SettingsPages,
    /// Opens the file browser.
    BrowseFiles,
}

/// One row: a heading, or something to pick.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Row {
    Heading(Group),
    Entry(Entry),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub item: Item,
    /// Translatable label id, as on the Hub tile.
    pub label_key: String,
    /// The word for a category the catalogs have none for.
    pub name: String,
    pub glyph: String,
}

impl Entry {
    /// What the saved selection names the row by.
    pub fn key(&self) -> String {
        match &self.item {
            Item::Tile { kind, id } => format!("{}:{id}", kind.as_str()),
            Item::SettingsPages => "more:settings".to_string(),
            Item::BrowseFiles => "more:browse".to_string(),
        }
    }
}

impl Row {
    pub fn entry(&self) -> Option<&Entry> {
        match self {
            Self::Heading(_) => None,
            Self::Entry(entry) => Some(entry),
        }
    }
}

/// The Hub's own actions, by group, in the order they read.
const FEATURES: [&str; 6] = [
    "resume",
    "search",
    "music",
    "switchprofile",
    "update",
    "settings",
];
const COLLECTIONS: [&str; 8] = [
    "favorites",
    "recents",
    "liked",
    "playlater",
    "decks",
    "topplayed",
    "recommended",
    "disliked",
];

fn tile(entry: hub::Entry) -> Option<Row> {
    Some(Row::Entry(Entry {
        item: Item::Tile {
            kind: entry.kind?,
            id: entry.id,
        },
        label_key: entry.label_key,
        name: entry.name,
        glyph: entry.fallback_cover_key,
    }))
}

fn push_group(rows: &mut Vec<Row>, group: Group, entries: impl IntoIterator<Item = Row>) {
    let mut entries = entries.into_iter().peekable();
    if entries.peek().is_some() {
        rows.push(Row::Heading(group));
        rows.extend(entries);
    }
}

/// The main list. `known_categories` are the layout's own: they stand in
/// until Core has listed its categories, and one Core no longer lists stays
/// while its tile is on the Hub (`on_hub`), so it can still come off.
pub fn main_rows(
    live: &Live,
    resolver: &dyn Resolver,
    known_categories: &[String],
    on_hub: &dyn Fn(&str) -> bool,
) -> Vec<Row> {
    // The plain words: Resume without the game it would open.
    let live = Live {
        resume_enabled: false,
        ..*live
    };
    let actions = |ids: &'static [&'static str]| {
        ids.iter()
            .filter_map(|id| hub::resolve_action(&live, resolver, id))
            .filter_map(tile)
    };
    let mut categories: Vec<&str> = Vec::new();
    for id in live.confirmed_categories.iter().chain(known_categories) {
        let id = hub::canonical_category(id);
        if !categories.contains(&id) {
            categories.push(id);
        }
    }
    let categories = categories.into_iter().filter_map(|id| {
        let entry = hub::resolve_category(&live, resolver, id);
        (!entry.disabled || on_hub(id)).then(|| tile(entry))?
    });

    let mut rows = Vec::new();
    push_group(&mut rows, Group::Features, actions(&FEATURES));
    push_group(&mut rows, Group::Collections, actions(&COLLECTIONS));
    push_group(&mut rows, Group::Categories, categories);
    push_group(
        &mut rows,
        Group::More,
        [
            Row::Entry(Entry {
                item: Item::SettingsPages,
                label_key: "hub_items:settings".to_string(),
                name: String::new(),
                glyph: "icons/Tools".to_string(),
            }),
            Row::Entry(Entry {
                item: Item::BrowseFiles,
                label_key: "hub_items:browse".to_string(),
                name: String::new(),
                glyph: "icons/Folder".to_string(),
            }),
        ],
    );
    rows
}

/// The Settings pages `pages` names, in their own order. Music is left to
/// the main list, where it is a feature. No heading: the screen's title is
/// theirs.
pub fn settings_rows<'a>(pages: impl IntoIterator<Item = &'a str>) -> Vec<Row> {
    pages
        .into_iter()
        .filter(|id| *id != MUSIC_PAGE)
        .filter_map(|id| {
            Some(Row::Entry(Entry {
                item: Item::Tile {
                    kind: hub::Kind::Setting,
                    id: id.to_string(),
                },
                label_key: format!("setting:{id}"),
                name: String::new(),
                glyph: page_glyph(id)?.to_string(),
            }))
        })
        .collect()
}

/// The rows as the cursor rules read them.
pub fn roles(rows: &[Row]) -> Vec<Role> {
    rows.iter()
        .map(|row| match row {
            Row::Heading(_) => Role::Header,
            Row::Entry(_) => Role::Option,
        })
        .collect()
}

/// The row `key` names, else the first that takes focus.
pub fn index_of(rows: &[Row], key: &str) -> usize {
    rows.iter()
        .position(|row| row.entry().is_some_and(|entry| entry.key() == key))
        .unwrap_or_else(|| crate::form_list::first(&roles(rows)))
}

/// The list's top row before the scroll rule runs: a group's first row
/// brings its heading with it.
pub fn top_with_heading(rows: &[Row], index: usize, top: usize) -> usize {
    match index.checked_sub(1) {
        Some(above) if matches!(rows.get(above), Some(Row::Heading(_))) => top.min(above),
        _ => top,
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::expect_used, reason = "tests should fail fast")]

    use super::*;

    struct Plain;
    impl Resolver for Plain {
        fn system_name(&self, id: &str) -> String {
            id.to_string()
        }
        fn system_cover_key(&self, _id: &str) -> String {
            String::new()
        }
        fn media_cover_key(&self, _system: &str, _path: &str, _relative: &str) -> String {
            String::new()
        }
    }

    fn live(confirmed: &[String]) -> Live<'_> {
        Live {
            categories_loaded: true,
            confirmed_categories: confirmed,
            update_enabled: true,
            ..Live::default()
        }
    }

    fn keys(rows: &[Row]) -> Vec<String> {
        rows.iter()
            .map(|row| match row {
                Row::Heading(group) => format!("# {group:?}"),
                Row::Entry(entry) => entry.key(),
            })
            .collect()
    }

    fn strings(ids: &[&str]) -> Vec<String> {
        ids.iter().map(ToString::to_string).collect()
    }

    #[test]
    fn the_main_list_groups_everything_the_hub_can_hold() {
        let confirmed = strings(&["Arcade", "Console"]);
        let rows = main_rows(&live(&confirmed), &Plain, &[], &|_| false);
        assert_eq!(
            keys(&rows),
            [
                "# Features",
                "action:resume",
                "action:search",
                "action:music",
                "action:switchprofile",
                "action:update",
                "action:settings",
                "# Collections",
                "action:favorites",
                "action:recents",
                "action:liked",
                "action:playlater",
                "action:decks",
                "action:topplayed",
                "action:recommended",
                "action:disliked",
                "# Categories",
                "category:Arcade",
                "category:Console",
                "# More",
                "more:settings",
                "more:browse",
            ]
        );
    }

    /// Every action a layout seeds has a row, so nothing seeded can be
    /// taken off the Hub and not found again.
    #[test]
    fn every_seeded_action_has_a_row() {
        for id in hub::BUILT_IN_ACTIONS {
            assert!(FEATURES.contains(&id) || COLLECTIONS.contains(&id), "{id}");
        }
    }

    #[test]
    fn update_shows_only_where_the_build_has_it() {
        let mut live = live(&[]);
        live.update_enabled = false;
        let rows = main_rows(&live, &Plain, &[], &|_| false);
        assert!(!keys(&rows).contains(&"action:update".to_string()));
    }

    #[test]
    fn a_missing_category_stays_only_while_it_is_on_the_hub() {
        let confirmed = strings(&["Console"]);
        // The layout can still spell a category the old plural way.
        let known = strings(&["Consoles", "Arcade", "Other"]);
        let categories = |live: &Live| -> Vec<String> {
            keys(&main_rows(live, &Plain, &known, &|id| id == "Arcade"))
                .into_iter()
                .filter(|key| key.starts_with("category:"))
                .collect()
        };
        let mut live = live(&confirmed);
        assert_eq!(categories(&live), ["category:Console", "category:Arcade"]);
        // Before Core answers, nothing is known to be missing.
        live.categories_loaded = false;
        assert_eq!(
            categories(&live),
            ["category:Console", "category:Arcade", "category:Other"]
        );
    }

    #[test]
    fn a_group_with_nothing_in_it_has_no_heading() {
        let rows = main_rows(&live(&[]), &Plain, &[], &|_| false);
        assert!(!rows.contains(&Row::Heading(Group::Categories)));
        assert!(settings_rows(["pageNope"]).is_empty());
    }

    #[test]
    fn the_settings_list_leaves_music_to_the_features() {
        let rows = settings_rows(crate::settings::root_pages(true, true).map(|page| page.id));
        let keys = keys(&rows);
        assert_eq!(keys.len(), crate::settings::PAGES.len() - 1);
        assert!(!keys.contains(&format!("setting:{MUSIC_PAGE}")));
    }

    #[test]
    fn a_saved_row_is_found_and_a_lost_one_falls_to_the_first() {
        let confirmed = strings(&["Arcade"]);
        let rows = main_rows(&live(&confirmed), &Plain, &[], &|_| false);
        assert_eq!(index_of(&rows, "action:music"), 3);
        assert_eq!(index_of(&rows, "category:Gone"), 1, "past the heading");
        assert_eq!(index_of(&rows, ""), 1);
    }

    #[test]
    fn a_groups_first_row_brings_its_heading() {
        let rows = main_rows(&live(&[]), &Plain, &[], &|_| false);
        assert_eq!(top_with_heading(&rows, 1, 1), 0);
        assert_eq!(top_with_heading(&rows, 8, 8), 7);
        assert_eq!(top_with_heading(&rows, 9, 9), 9);
        assert_eq!(top_with_heading(&rows, 8, 2), 2);
    }

    #[test]
    fn pages_read_back_from_their_tokens() {
        for page in [Page::Main, Page::Settings] {
            assert_eq!(Page::from_token(page.token()), page);
        }
        assert_eq!(Page::from_token("later"), Page::Main);
    }
}
