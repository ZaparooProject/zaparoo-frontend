// Zaparoo Frontend
// Copyright (c) 2026 Wizzo Pty Ltd and the Zaparoo Project contributors.
// SPDX-License-Identifier: LicenseRef-PolyForm-Noncommercial-1.0.0
//
// How the persisted `[[hub.items]]` layout becomes the flat list of tiles
// one paged grid renders, which tile the persisted state restores focus to,
// what a focus move persists, and the board-model helpers a Move session
// needs. The layout records intent (this tile exists, here); each resolver
// folds in the live rule its kind needs, and a tile whose precondition is
// not met stays in place with `disabled` set instead of vanishing.
//
// Toolkit-free and Core-free: the caller hands in the visible layout
// items, the live state, and a resolver for system names and art.

use crate::media_list::StandIn;
use crate::paged_grid::{self, Fit, Insets};
use crate::sizing::{Derived, Inputs, Tier};

/// The built-in action ids in their seed order (`hub_layout.rs`).
pub const BUILT_IN_ACTIONS: [&str; 11] = [
    "resume",
    "favorites",
    "liked",
    "playlater",
    "decks",
    "recents",
    "topplayed",
    "recommended",
    "search",
    "update",
    "settings",
];

/// One visible `[[hub.items]]` entry, as the layout stores it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LayoutItem {
    pub kind: String,
    pub id: String,
    pub path: String,
    /// Core's launcher-relative path for a pinned game or folder.
    pub relative: String,
    pub script: String,
    pub name: String,
    pub icon: String,
    pub system: String,
    /// A saved search's text, systems and tags.
    pub query: String,
    pub systems: Vec<String>,
    pub tags: Vec<String>,
    /// A `folder` read straight from disk instead of from Core's index.
    pub live: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Category,
    Action,
    System,
    Folder,
    ZapScript,
    /// A saved search, which opens its results.
    Search,
    /// A deck pinned to the Hub, which opens it.
    Collection,
    /// A Settings root tile pinned to the Hub; its id is the page id.
    Setting,
    /// A blank cell: a persisted spacer or the last page's tail padding.
    Empty,
}

impl Kind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Category => "category",
            Self::Action => "action",
            Self::System => "system",
            Self::Folder => "folder",
            Self::ZapScript => "zapscript",
            Self::Search => "search",
            Self::Collection => "collection",
            Self::Setting => "setting",
            Self::Empty => "empty",
        }
    }
}

/// Why a tile is disabled; the view words it (docs/style.md, "Hidden and
/// disabled tiles").
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Reason {
    #[default]
    None,
    NoRecentGames,
    NoInternet,
    NotAvailable,
    /// A pinned deck Core no longer has.
    DeckMissing,
}

impl Reason {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::None => "",
            Self::NoRecentGames => "no-recent-games",
            Self::NoInternet => "no-internet",
            Self::NotAvailable => "not-available",
            Self::DeckMissing => "deck-missing",
        }
    }
}

/// A grid-ready tile.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Entry {
    pub kind: Option<Kind>,
    pub id: String,
    pub path: String,
    /// Core's launcher-relative path for a pinned game.
    pub relative: String,
    pub script: String,
    /// Owning system of a folder shortcut, carried through to Accept.
    pub system: String,
    /// A folder read straight from disk; it opens without a system.
    pub live: bool,
    /// A saved search's text, systems and tags, carried through to Accept.
    /// Its folder limit travels in `path`.
    pub query: String,
    pub systems: Vec<String>,
    pub tags: Vec<String>,
    /// Translatable label id (`category:Arcade`, `action:favorites`), or
    /// empty when `name` is free text.
    pub label_key: String,
    /// Free-text name, or the resumable game's name for `action:resume`.
    pub name: String,
    /// The user's own name for a category or action tile. It replaces the
    /// translated word; Resume keeps its game after it.
    pub custom_name: String,
    /// Resource path of the art: `categories/...`, `icons/...`,
    /// `systems/<id>`, or a media cover key the host resolves.
    pub cover_key: String,
    /// Original built-in art while a user override is preparing or rejected.
    pub fallback_cover_key: String,
    pub disabled: bool,
    pub reason: Reason,
    /// The entry's real position in the layout, or -1 for the bootstrap
    /// placeholders and the tail padding.
    pub hub_index: i32,
}

impl Entry {
    pub fn is_empty(&self) -> bool {
        self.kind == Some(Kind::Empty)
    }

    fn blank(hub_index: i32) -> Self {
        Self {
            kind: Some(Kind::Empty),
            hub_index,
            ..Self::default()
        }
    }
}

/// Live state the resolvers read.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[allow(
    clippy::struct_excessive_bools,
    reason = "one flag per live fact: categories loaded, resume state, update, internet"
)]
pub struct Live<'a> {
    /// Core has answered with a category list this launch.
    pub categories_loaded: bool,
    /// Categories Core currently lists (canonical ids).
    pub confirmed_categories: &'a [String],
    /// Resume may read Core history (false on the first-paint path).
    pub resume_enabled: bool,
    pub resume_name: &'a str,
    /// Resolved cover key for the resumable game; empty for the glyph.
    pub resume_cover_key: &'a str,
    /// Core history confirmed there is nothing to resume.
    pub resume_known_unavailable: bool,
    /// This build carries the Update screen.
    pub update_enabled: bool,
    pub internet_available: bool,
    /// Core's kiosk lock: a locked device drops the tiles that lead out of
    /// what it allows (`crate::kiosk`).
    pub kiosk: crate::kiosk::Kiosk,
    /// What the deck the Hub is filtered by holds; a tile for anything
    /// else in the library is left out.
    pub deck: Option<&'a crate::deck_filter::Scope>,
}

/// What the caller knows about a pinned deck.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum DeckLookup {
    /// The deck list has not arrived yet.
    #[default]
    Unknown,
    /// Core answered and has no such deck.
    Missing,
    /// Its name, and its cover's key or empty for the deck glyph.
    Found { name: String, cover_key: String },
}

/// The glyph a deck without a cover shows.
pub const DECK_GLYPH: &str = "icons/Deck";

/// Name and art lookups the caller owns.
pub trait Resolver {
    /// A pinned deck, by its id.
    fn deck(&self, _id: &str) -> DeckLookup {
        DeckLookup::Unknown
    }
    fn system_name(&self, id: &str) -> String;
    fn system_cover_key(&self, id: &str) -> String;
    /// `relative` is Core's launcher-relative path, empty when unknown;
    /// the folder's artwork choice is resolved from it.
    fn media_cover_key(&self, system: &str, path: &str, relative: &str) -> String;
    /// A user override from the `custom/hub/` folder for `id`, if any.
    fn hub_override(&self, _id: &str) -> Option<String> {
        None
    }
}

fn hub_cover_key(resolver: &dyn Resolver, id: &str, fallback: &str) -> String {
    resolver
        .hub_override(id)
        .filter(|key| !key.is_empty())
        .unwrap_or_else(|| fallback.to_string())
}

/// The art for a tile's own `icon`: a built-in icon or system logo, an
/// absolute image path read as given, or else a file matched in the custom
/// `hub` folder. A built-in icon no longer in the set falls back to the
/// tile's own glyph.
fn icon_cover_key(resolver: &dyn Resolver, icon: &str, fallback: &str) -> String {
    use crate::icon_library::{self, Choice};
    if let Some(choice) = icon_library::parse_value(icon) {
        return match choice {
            Choice::Icon(name) if icon_library::folder_of(name).is_some() => {
                icon_library::glyph_key(name)
            }
            Choice::System(stem) if !stem.is_empty() => format!("systems/{stem}"),
            Choice::Icon(_) | Choice::System(_) => fallback.to_string(),
        };
    }
    if crate::customization::is_absolute_icon(icon) {
        format!("{}{icon}", crate::customization::PATH_ICON_PREFIX)
    } else {
        hub_cover_key(resolver, icon, fallback)
    }
}

/// A built-in tile's name and icon from its layout entry. The tile's own
/// `icon` wins over a `custom/hub/<id>` file, which wins over the glyph.
fn with_overrides(resolver: &dyn Resolver, item: &LayoutItem, mut entry: Entry) -> Entry {
    let name = item.name.trim();
    if !name.is_empty() {
        entry.custom_name = name.to_string();
    }
    if !item.icon.is_empty() {
        entry.cover_key = icon_cover_key(resolver, &item.icon, &entry.cover_key);
    }
    entry
}

/// Canonicalizes a category id, folding the plural spellings older configs
/// used onto the singular ids Core sends.
pub fn canonical_category(id: &str) -> &str {
    match id {
        "Computers" => "Computer",
        "Consoles" => "Console",
        "Handhelds" => "Handheld",
        other => other,
    }
}

/// The categories with art of their own.
const CATEGORY_ART: [&str; 7] = [
    "Arcade", "Computer", "Console", "Handheld", "Media", "Other", "Software",
];

/// The glyph of a category without art of its own: Core's config can
/// declare any name.
pub const CUSTOM_CATEGORY_GLYPH: &str = "icons/Shapes";

/// The cover-art key for a category id.
pub fn category_cover_key(id: &str) -> String {
    let canonical = canonical_category(id);
    if CATEGORY_ART.contains(&canonical) {
        format!("categories/{canonical}")
    } else {
        CUSTOM_CATEGORY_GLYPH.to_string()
    }
}

fn action_entry(
    resolver: &dyn Resolver,
    id: &str,
    fallback_cover: &str,
    disabled: bool,
    reason: Reason,
) -> Entry {
    Entry {
        kind: Some(Kind::Action),
        id: id.to_string(),
        label_key: format!("action:{id}"),
        cover_key: hub_cover_key(resolver, id, fallback_cover),
        fallback_cover_key: fallback_cover.to_string(),
        disabled,
        reason,
        hub_index: -1,
        ..Entry::default()
    }
}

/// The outline glyph of a built-in list's tile.
fn list_icon(id: &str) -> &'static str {
    match id {
        "liked" => "icons/ThumbsUpOutline",
        "playlater" => "icons/BookmarkOutline",
        "disliked" => "icons/ThumbsDownOutline",
        _ => "icons/HeartOutline",
    }
}

fn resolve_action(live: &Live, resolver: &dyn Resolver, id: &str) -> Option<Entry> {
    if !crate::kiosk::shows_action(live.kiosk, id) {
        return None;
    }
    match id {
        "resume" => {
            let name = if live.resume_enabled {
                live.resume_name
            } else {
                ""
            };
            let fallback = if live.resume_enabled && !live.resume_cover_key.is_empty() {
                live.resume_cover_key
            } else {
                "icons/PlayOutline"
            };
            let mut entry = action_entry(
                resolver,
                id,
                fallback,
                live.resume_known_unavailable,
                if live.resume_known_unavailable {
                    Reason::NoRecentGames
                } else {
                    Reason::None
                },
            );
            entry.name = name.to_string();
            Some(entry)
        }
        "update" => {
            if !live.update_enabled {
                return None;
            }
            Some(action_entry(
                resolver,
                id,
                "icons/RefreshCw",
                !live.internet_available,
                if live.internet_available {
                    Reason::None
                } else {
                    Reason::NoInternet
                },
            ))
        }
        _ => plain_icon(id).map(|icon| action_entry(resolver, id, icon, false, Reason::None)),
    }
}

/// The icon of an action tile that is always available.
fn plain_icon(id: &str) -> Option<&'static str> {
    Some(match id {
        "favorites" | "liked" | "playlater" | "disliked" => list_icon(id),
        "decks" => DECK_GLYPH,
        "recents" => "icons/History",
        "topplayed" => "icons/Trophy",
        "recommended" => "icons/Sparkles",
        "search" => "icons/Search",
        "settings" => "icons/Tools",
        // Offered by "Add item…", never seeded.
        "music" => "icons/Music",
        "switchprofile" => "icons/Users",
        _ => return None,
    })
}

fn resolve_category(live: &Live, resolver: &dyn Resolver, id: &str) -> Entry {
    // The layout's id is canonicalized (an older build may have written
    // a plural), then compared against Core's list as Core spells it. Core
    // sends the canonical singular ids (`Console`, `Handheld`, ...).
    let canonical = canonical_category(id);
    let unconfirmed =
        live.categories_loaded && !live.confirmed_categories.iter().any(|c| c == canonical);
    Entry {
        kind: Some(Kind::Category),
        id: canonical.to_string(),
        // The id doubles as the free-text fallback for a category the
        // catalogs have no word for.
        name: canonical.to_string(),
        label_key: format!("category:{canonical}"),
        cover_key: hub_cover_key(resolver, canonical, &category_cover_key(canonical)),
        fallback_cover_key: category_cover_key(canonical),
        disabled: unconfirmed,
        reason: if unconfirmed {
            Reason::NotAvailable
        } else {
            Reason::None
        },
        hub_index: -1,
        ..Entry::default()
    }
}

fn resolve_system(resolver: &dyn Resolver, item: &LayoutItem) -> Option<Entry> {
    if item.id.is_empty() {
        return None;
    }
    Some(Entry {
        kind: Some(Kind::System),
        id: item.id.clone(),
        name: if item.name.is_empty() {
            resolver.system_name(&item.id)
        } else {
            item.name.clone()
        },
        cover_key: if item.icon.is_empty() {
            resolver.system_cover_key(&item.id)
        } else {
            icon_cover_key(resolver, &item.icon, &resolver.system_cover_key(&item.id))
        },
        fallback_cover_key: resolver.system_cover_key(&item.id),
        hub_index: -1,
        ..Entry::default()
    })
}

/// The path's final segment, the way a folder row is named: decoded when it
/// is a virtual path's percent-escaped segment.
pub fn folder_name_for_path(path: &str) -> String {
    let trimmed = path.trim_end_matches('/');
    let segment = trimmed.rsplit('/').next().unwrap_or(trimmed);
    if trimmed.contains("://") {
        return crate::media_list::percent_decoded(segment);
    }
    segment.to_string()
}

fn resolve_folder(resolver: &dyn Resolver, item: &LayoutItem) -> Option<Entry> {
    if item.path.is_empty() {
        return None;
    }
    Some(Entry {
        kind: Some(Kind::Folder),
        id: item.path.clone(),
        path: item.path.clone(),
        system: item.system.clone(),
        live: item.live,
        name: if item.name.is_empty() {
            folder_name_for_path(&item.path)
        } else {
            item.name.clone()
        },
        cover_key: if item.icon.is_empty() {
            hub_cover_key(resolver, &item.path, "icons/Folder")
        } else {
            icon_cover_key(resolver, &item.icon, "icons/Folder")
        },
        fallback_cover_key: "icons/Folder".into(),
        hub_index: -1,
        ..Entry::default()
    })
}

fn resolve_zapscript(resolver: &dyn Resolver, item: &LayoutItem) -> Option<Entry> {
    if item.script.is_empty() {
        return None;
    }
    let glyph = if item.path.is_empty() {
        StandIn::Script.glyph()
    } else {
        StandIn::Game.glyph()
    };
    let cover_key = if !item.icon.is_empty() {
        icon_cover_key(resolver, &item.icon, glyph)
    } else if !item.system.is_empty() && !item.path.is_empty() {
        resolver.media_cover_key(&item.system, &item.path, &item.relative)
    } else if !item.system.is_empty() {
        resolver.system_cover_key(&item.system)
    } else {
        glyph.to_string()
    };
    Some(Entry {
        kind: Some(Kind::ZapScript),
        id: item.script.clone(),
        path: item.path.clone(),
        relative: item.relative.clone(),
        script: item.script.clone(),
        name: if item.name.is_empty() {
            item.script.clone()
        } else {
            item.name.clone()
        },
        cover_key,
        fallback_cover_key: glyph.into(),
        hub_index: -1,
        ..Entry::default()
    })
}

/// A saved search's identity for focus restore: the same string for the
/// same search however its query is cased or its lists are ordered.
fn search_key(item: &LayoutItem) -> String {
    let set = |values: &[String]| {
        let mut values: Vec<String> = values.iter().map(|v| v.trim().to_string()).collect();
        values.retain(|v| !v.is_empty());
        values.sort();
        values.dedup();
        values.join(",")
    };
    [
        item.query.trim().to_lowercase(),
        set(&item.systems),
        set(&item.tags),
        item.path.clone(),
    ]
    .join("\u{1f}")
}

/// A saved search needs something to search on: text, a system, a tag or a
/// folder. Unnamed, it is called by the first of those it has.
fn resolve_search(resolver: &dyn Resolver, item: &LayoutItem) -> Option<Entry> {
    let query = item.query.trim();
    if query.is_empty() && item.systems.is_empty() && item.tags.is_empty() && item.path.is_empty() {
        return None;
    }
    let name = if !item.name.is_empty() {
        item.name.clone()
    } else if !query.is_empty() {
        query.to_string()
    } else if let Some(system) = item.systems.first() {
        resolver.system_name(system)
    } else if let Some(tag) = item.tags.first() {
        tag.clone()
    } else {
        folder_name_for_path(&item.path)
    };
    Some(Entry {
        kind: Some(Kind::Search),
        id: search_key(item),
        path: item.path.clone(),
        query: query.to_string(),
        systems: item.systems.clone(),
        tags: item.tags.clone(),
        name,
        cover_key: if item.icon.is_empty() {
            "icons/Search".to_string()
        } else {
            icon_cover_key(resolver, &item.icon, "icons/Search")
        },
        fallback_cover_key: "icons/Search".into(),
        hub_index: -1,
        ..Entry::default()
    })
}

/// A pinned deck: its name and cover while Core has it, disabled once Core
/// says it is gone. Until the deck list arrives it shows the glyph and the
/// name it was given, if any.
fn resolve_collection(resolver: &dyn Resolver, item: &LayoutItem) -> Option<Entry> {
    if item.id.trim().is_empty() {
        return None;
    }
    let (name, cover, reason) = match resolver.deck(&item.id) {
        DeckLookup::Found { name, cover_key } => (name, cover_key, Reason::None),
        DeckLookup::Missing => (String::new(), String::new(), Reason::DeckMissing),
        DeckLookup::Unknown => (String::new(), String::new(), Reason::None),
    };
    let cover = if cover.is_empty() {
        DECK_GLYPH.to_string()
    } else {
        cover
    };
    Some(Entry {
        kind: Some(Kind::Collection),
        id: item.id.clone(),
        name,
        cover_key: if item.icon.is_empty() {
            cover
        } else {
            icon_cover_key(resolver, &item.icon, &cover)
        },
        fallback_cover_key: DECK_GLYPH.into(),
        custom_name: item.name.trim().to_string(),
        disabled: reason != Reason::None,
        reason,
        hub_index: -1,
        ..Entry::default()
    })
}

/// What a pinned game tile sends to Core, in the order it is tried: the
/// launcher-relative path (survives a move to another drive), the title
/// command (survives a reorganized folder), then the absolute path. Every
/// value is one Core reported for the game; a hand-written tile has only its
/// script. Empty and repeated values are dropped.
pub fn launch_candidates(relative: &str, script: &str, path: &str) -> Vec<String> {
    let mut candidates: Vec<String> = Vec::with_capacity(3);
    for value in [relative, script, path] {
        if !value.trim().is_empty() && !candidates.iter().any(|seen| seen == value) {
            candidates.push(value.to_string());
        }
    }
    candidates
}

/// Whether a failed launch should move on to the tile's next candidate.
/// Only a failure that says this identifier did not resolve qualifies. Any
/// other failure (busy, blocked, a playtime limit, a launcher that needs
/// repair, a timeout) would fail the same way again or may already have
/// started something, so it ends the attempt.
pub fn should_try_next(category: Option<&str>) -> bool {
    matches!(category, Some("media_not_found" | "invalid_script"))
}

/// How the background refresh treats a tile.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refresh {
    Game,
    Folder,
}

/// Tiles "Add to Hub" made, which the refresh keeps pointed at Core's
/// current row. A hand-written `zapscript` tile (a script that is not the
/// tile's own path, and no relative path) is never touched.
pub fn refresh_kind(item: &LayoutItem) -> Option<Refresh> {
    if item.live || item.system.is_empty() || item.path.is_empty() {
        return None;
    }
    match item.kind.as_str() {
        "folder" => Some(Refresh::Folder),
        "zapscript" if !item.relative.is_empty() || item.script == item.path => Some(Refresh::Game),
        _ => None,
    }
}

/// Where Core says a tile's game or folder is now. An empty field means
/// Core did not report that identifier.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Located {
    pub path: String,
    pub relative: String,
    pub script: String,
}

/// The tile with Core's current identifiers folded in, or `None` when
/// nothing changes. An identifier Core did not report keeps its stored
/// value, except that a script which was just the old path follows the
/// path.
pub fn with_located(item: &LayoutItem, found: &Located) -> Option<LayoutItem> {
    let mut next = item.clone();
    if !found.path.is_empty() {
        next.path.clone_from(&found.path);
    }
    if !found.relative.is_empty() {
        next.relative.clone_from(&found.relative);
    }
    if item.kind == "zapscript" {
        if !found.script.is_empty() {
            next.script.clone_from(&found.script);
        } else if item.script == item.path {
            next.script.clone_from(&next.path);
        }
    }
    (next != *item).then_some(next)
}

/// Whether two media paths name the same file, whatever folder each is
/// in. The check a title match must pass before it may replace a tile's
/// stored path.
pub fn same_file_name(a: &str, b: &str) -> bool {
    let name = |path: &str| {
        path.rsplit(['/', '\\'])
            .next()
            .unwrap_or_default()
            .to_string()
    };
    let (a, b) = (name(a), name(b));
    !a.is_empty() && a == b
}

/// A pinned Settings tile: the root tile's glyph and words. A page this
/// build does not have is left out.
fn resolve_setting(resolver: &dyn Resolver, item: &LayoutItem) -> Option<Entry> {
    let glyph = crate::settings::page_glyph(&item.id)?;
    Some(with_overrides(
        resolver,
        item,
        Entry {
            kind: Some(Kind::Setting),
            id: item.id.clone(),
            label_key: format!("setting:{}", item.id),
            cover_key: glyph.to_string(),
            fallback_cover_key: glyph.to_string(),
            hub_index: -1,
            ..Entry::default()
        },
    ))
}

/// Whether the deck filter keeps a tile. It narrows the library only: the
/// lists, the settings, the decks themselves and a hand-written script are
/// not part of one, and Resume stays whatever its game is.
fn in_deck(live: &Live, item: &LayoutItem) -> bool {
    let Some(deck) = live.deck else {
        return true;
    };
    match item.kind.as_str() {
        "category" => deck.has_category(&item.id),
        "system" => deck.has_system(&item.id),
        "folder" => deck.has_folder(&item.path),
        "zapscript" if !item.system.is_empty() && !item.path.is_empty() => {
            deck.has_game(&item.system, &item.path)
        }
        _ => true,
    }
}

fn resolve_item(
    live: &Live,
    resolver: &dyn Resolver,
    index: usize,
    item: &LayoutItem,
) -> Option<Entry> {
    let hub_index = i32::try_from(index).unwrap_or(-1);
    if item.kind == "blank" {
        return Some(Entry::blank(hub_index));
    }
    let mut entry = match item.kind.as_str() {
        "category" => Some(with_overrides(
            resolver,
            item,
            resolve_category(live, resolver, &item.id),
        )),
        "action" => resolve_action(live, resolver, &item.id)
            .map(|entry| with_overrides(resolver, item, entry)),
        "system" => resolve_system(resolver, item),
        "folder" => resolve_folder(resolver, item),
        "zapscript" => resolve_zapscript(resolver, item),
        "search" => resolve_search(resolver, item),
        "collection" => resolve_collection(resolver, item),
        "setting" if crate::kiosk::shows_setting_tile(live.kiosk) => {
            resolve_setting(resolver, item)
        }
        _ => None,
    }?;
    // A tile the deck filter hides leaves its place empty, so the others
    // stay where the user put them. It is not a gap of the layout's, so
    // nothing can act on it.
    if !in_deck(live, item) {
        return Some(Entry::blank(-1));
    }
    entry.hub_index = hub_index;
    Some(entry)
}

/// The name a pinned tile shows without a `name` of its own, for the rename
/// screen to start from and to fall back to. `None` for a built-in tile,
/// which the view words, and for a script, which has no name but its text.
pub fn default_name(resolver: &dyn Resolver, item: &LayoutItem) -> Option<String> {
    let item = LayoutItem {
        name: String::new(),
        ..item.clone()
    };
    match item.kind.as_str() {
        "system" => resolve_system(resolver, &item),
        "folder" => resolve_folder(resolver, &item),
        "search" => resolve_search(resolver, &item),
        "collection" => resolve_collection(resolver, &item).filter(|entry| !entry.name.is_empty()),
        _ => None,
    }
    .map(|entry| entry.name)
}

/// The placeholder categories the bootstrap window shows before Core has
/// ever answered.
pub const PLACEHOLDER_CATEGORIES: [&str; 5] =
    ["Arcade", "Computer", "Console", "Handheld", "Other"];

/// Pad the end of the list up to a full page so the last page's remainder
/// renders as deliberate empty slots. `min_pages` is a floor on the page
/// count (a Move session reserves one extra page).
pub fn pad_to_page_size(mut list: Vec<Entry>, page_size: usize, min_pages: usize) -> Vec<Entry> {
    if page_size == 0 {
        return list;
    }
    let natural_pages = if list.is_empty() {
        1
    } else {
        list.len().div_ceil(page_size)
    };
    let target = natural_pages.max(min_pages) * page_size;
    while list.len() < target {
        list.push(Entry::blank(-1));
    }
    list
}

/// The flat item list the grid renders: the layout in the user's own
/// order once seeded, or the bootstrap placeholders (Resume, the five
/// categories, the remaining actions) while it is not.
pub fn entries(
    items: &[LayoutItem],
    unseeded: bool,
    live: &Live,
    resolver: &dyn Resolver,
    page_size: usize,
    min_pages: usize,
) -> Vec<Entry> {
    let mut list = Vec::new();
    if unseeded {
        if let Some(resume) = resolve_action(live, resolver, BUILT_IN_ACTIONS[0]) {
            list.push(resume);
        }
        for id in PLACEHOLDER_CATEGORIES {
            let mut entry = resolve_category(live, resolver, id);
            entry.disabled = false;
            entry.reason = Reason::None;
            list.push(entry);
        }
        for id in &BUILT_IN_ACTIONS[1..] {
            if let Some(entry) = resolve_action(live, resolver, id) {
                list.push(entry);
            }
        }
    } else {
        for (i, item) in items.iter().enumerate() {
            if let Some(entry) = resolve_item(live, resolver, i, item) {
                list.push(entry);
            }
        }
        // Places hidden past the last tile left need no page of their own.
        list.truncate(first_pad_flat_index(&list));
    }
    pad_to_page_size(list, page_size, min_pages)
}

/// Flat index of the first entry of `kind`.
pub fn first_index_of_kind(entries: &[Entry], kind: Kind) -> Option<usize> {
    entries.iter().position(|e| e.kind == Some(kind))
}

/// Flat index of the first entry matching (`kind`, `id`).
pub fn index_for(entries: &[Entry], kind: Kind, id: &str) -> Option<usize> {
    entries
        .iter()
        .position(|e| e.kind == Some(kind) && e.id == id)
}

/// The action with `id`, else the first action, else 0.
pub fn action_index_for_id(entries: &[Entry], id: &str) -> usize {
    index_for(entries, Kind::Action, id)
        .or_else(|| first_index_of_kind(entries, Kind::Action))
        .unwrap_or(0)
}

/// The category tile with `id`, else whichever category tile is on screen.
pub fn flat_index_for_category(entries: &[Entry], id: &str) -> Option<usize> {
    index_for(entries, Kind::Category, id).or_else(|| first_index_of_kind(entries, Kind::Category))
}

/// Flat index of the entry backed by layout position `hub_index`.
pub fn flat_index_for_hub_index(entries: &[Entry], hub_index: i32) -> Option<usize> {
    if hub_index < 0 {
        return None;
    }
    entries.iter().position(|e| e.hub_index == hub_index)
}

/// The persisted Hub state the restore reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Saved<'a> {
    pub category: &'a str,
    pub selected_row: u32,
    pub selected_action: &'a str,
    /// `"<kind>:<id>"`, authoritative when non-empty.
    pub selected_item: &'a str,
}

/// `restoreFromCategoriesReset`: which flat entry the persisted state
/// seats focus on. `category_ids` is Core's current list (canonical),
/// `fallback_action` the action an empty catalog lands on (`update` when
/// available with internet, else `settings`).
pub fn restore_index(
    entries: &[Entry],
    saved: &Saved,
    category_ids: &[String],
    resume_visible: bool,
    fallback_action: &str,
) -> usize {
    let saved_category = canonical_category(saved.category);
    let idx = if saved_category.is_empty() {
        None
    } else {
        category_ids.iter().position(|c| c == saved_category)
    };
    let chosen_category = if idx.is_some() {
        saved_category.to_string()
    } else {
        category_ids.first().cloned().unwrap_or_default()
    };
    let category_seat = || flat_index_for_category(entries, &chosen_category).unwrap_or(0);

    if !saved.selected_item.is_empty() {
        // Split on the first ':' only: a folder path or script body can
        // itself contain one.
        let (kind, id) = saved.selected_item.split_once(':').unwrap_or(("", ""));
        let kind = match kind {
            "category" => Some(Kind::Category),
            "action" => Some(Kind::Action),
            "system" => Some(Kind::System),
            "folder" => Some(Kind::Folder),
            "zapscript" => Some(Kind::ZapScript),
            "search" => Some(Kind::Search),
            "collection" => Some(Kind::Collection),
            "setting" => Some(Kind::Setting),
            _ => None,
        };
        if let Some(restored) = kind.and_then(|k| index_for(entries, k, id)) {
            return restored;
        }
        if idx.is_some() {
            return category_seat();
        }
        if resume_visible {
            return action_index_for_id(entries, "resume");
        }
        if category_ids.is_empty() {
            return action_index_for_id(entries, fallback_action);
        }
        return category_seat();
    }
    if saved.selected_row == 1 && !saved.selected_action.is_empty() {
        return action_index_for_id(entries, saved.selected_action);
    }
    if idx.is_some() {
        return category_seat();
    }
    if resume_visible {
        return action_index_for_id(entries, "resume");
    }
    if category_ids.is_empty() {
        return action_index_for_id(entries, fallback_action);
    }
    category_seat()
}

/// What a focus move persists.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Commit {
    pub selected_item: String,
    pub selected_row: u32,
    /// Set for a category tile with an id.
    pub category: Option<String>,
    /// Set for every non-category tile.
    pub selected_action: Option<String>,
}

pub fn commit(entry: &Entry) -> Option<Commit> {
    let kind = entry.kind.filter(|k| *k != Kind::Empty)?;
    let selected_item = format!("{}:{}", kind.as_str(), entry.id);
    if kind == Kind::Category {
        Some(Commit {
            selected_item,
            selected_row: 0,
            category: (!entry.id.is_empty()).then(|| entry.id.clone()),
            selected_action: None,
        })
    } else {
        Some(Commit {
            selected_item,
            selected_row: 1,
            category: None,
            selected_action: Some(entry.id.clone()),
        })
    }
}

/// Flat index of the first synthetic tail-padding entry, or the length.
/// The place of a tile the deck filter hides, between two others, is not
/// padding.
pub fn first_pad_flat_index(entries: &[Entry]) -> usize {
    entries
        .iter()
        .rposition(|e| e.hub_index >= 0)
        .map_or(0, |last| last + 1)
}

/// Where focus goes when the focused tile is gone: removing the last tile
/// takes the layout's trailing gap with it, leaving `current` on padding or
/// past the end. Focus then lands on the last real tile. A tile the deck
/// filter hid passes it to the nearest one left. None leaves it be.
pub fn focus_in_range(entries: &[Entry], current: usize) -> Option<usize> {
    let end = first_pad_flat_index(entries);
    if end > 0 && current >= end {
        return Some(end - 1);
    }
    entries
        .get(current)
        .filter(|entry| entry.is_empty() && entry.hub_index < 0)?;
    (0..end)
        .filter(|&flat| !entries[flat].is_empty())
        .min_by_key(|&flat| flat.abs_diff(current))
}

/// The layout position placing a tile at flat index `flat` means: the
/// entry's own position when it is backed by the layout, else the
/// position the tail padding would create, offset from `item_count`.
pub fn real_index_for_flat(entries: &[Entry], flat: usize, item_count: usize) -> Option<usize> {
    let entry = entries.get(flat)?;
    if entry.hub_index >= 0 {
        return usize::try_from(entry.hub_index).ok();
    }
    let first_pad = first_pad_flat_index(entries);
    if first_pad >= entries.len() {
        return None;
    }
    Some(item_count + (flat - first_pad))
}

/// Page floor for a Move session: the current real content's pages plus
/// one reserve page. It is the last page, so a held tile wrapping up from
/// the first page lands on it.
pub fn move_armed_total_pages(item_count: usize, page_size: usize) -> usize {
    item_count.div_ceil(page_size.max(1)).max(1) + 1
}

/// One row of the "Add item" picker.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AddEntry {
    /// `"<kind>:<id>"`.
    pub id: String,
    pub label_key: String,
}

/// The Add item row that picks a folder from disk for a live folder tile.
pub const CUSTOM_FOLDER_ENTRY: &str = "custom_folder:";

/// Entries for View > Add item: every known category or action not in
/// the layout. Resume always offers its plain label. Once categories have
/// loaded, a category Core does not list is left out: adding it back would
/// only make a "Not available" tile. Where folders can be picked, a last
/// row opens the folder picker for a live folder tile.
pub fn add_entries(
    available: &[(String, String)],
    live: &Live,
    resolver: &dyn Resolver,
) -> Vec<AddEntry> {
    let mut entries: Vec<AddEntry> = available
        .iter()
        .filter_map(|(kind, id)| {
            let label_key = match kind.as_str() {
                "action" if id == "resume" => "action:resume".to_string(),
                "category" => {
                    let entry = resolve_category(live, resolver, id);
                    if entry.disabled {
                        return None;
                    }
                    entry.label_key
                }
                "action" => resolve_action(live, resolver, id)?.label_key,
                "setting" => {
                    crate::settings::page_glyph(id)?;
                    format!("setting:{id}")
                }
                _ => return None,
            };
            Some(AddEntry {
                id: format!("{kind}:{id}"),
                label_key,
            })
        })
        .collect();
    // Browsing Core's drives for a folder or one item in it.
    entries.push(AddEntry {
        id: CUSTOM_FOLDER_ENTRY.to_string(),
        label_key: "hub_add:folder".to_string(),
    });
    entries
}

/// The Hub's vertical composition: the grid band between the header and
/// the help bar, the caption row under it, and the equal gaps that
/// separate them (or the compact 240p footer).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Geometry {
    pub compact_footer: bool,
    pub columns: i32,
    pub rows: i32,
    pub insets: Insets,
    pub fit: Fit,
    pub grid_y: i32,
    pub grid_height: i32,
    pub label_y: i32,
    pub label_height: i32,
    pub vertical_gap: i32,
}

pub fn geometry(inputs: &Inputs, d: &Derived) -> Geometry {
    let compact = d.tier == Tier::T240;
    let insets = Insets {
        left: d.hub_grid_side_inset,
        right: d.hub_grid_side_inset,
        top: d.hub_grid_top_inset,
        bottom: d.hub_grid_bottom_inset,
        column_gap: d.hub_grid_column_gap,
        row_gap: d.hub_grid_row_gap,
    };
    let height = inputs.screen_height as i32;
    let width = inputs.screen_width as i32;
    // The Menu chip row sits under the header; the sizing budget has
    // already given up its band. `menu_row_block` is zero where there is
    // no row: at 240p, or with the setting off.
    let row = d.menu_row_block;
    let mut fit = paged_grid::fit(
        d.hub_grid_columns,
        d.hub_grid_rows,
        width,
        height,
        Some(d.hub_grid_height_budget),
        !compact,
        &insets,
    );
    let grid_height = insets.top
        + insets.bottom
        + d.hub_grid_rows * fit.cell_height
        + (d.hub_grid_rows - 1) * insets.row_gap;
    // The grid item is sized to exactly its own content plus insets, so its
    // vertical centering has no slack to hand out: the rows start at the top
    // of the grid and the band's leftover room is spent on `vertical_gap`
    // above and below instead. The screen height above is only the reference
    // for the width fit; centering the block against it would push every row
    // down by half the band.
    fit.available_height = (grid_height - insets.top - insets.bottom).max(0);
    fit.block_offset_y = 0;
    let vertical_band = (height - d.header_bottom - row - d.help_bar_height).max(0);
    let vertical_gap = ((f64::from(vertical_band - grid_height - d.hub_active_label_height) / 3.0)
        .round() as i32)
        .max(0);
    let grid_y = d.header_bottom
        + row
        + if compact {
            inputs.pct_h(1.0)
        } else {
            vertical_gap
        };
    let footer_y = height - d.help_bar_height - d.hub_active_label_height;
    Geometry {
        compact_footer: compact,
        columns: d.hub_grid_columns,
        rows: d.hub_grid_rows,
        insets,
        fit,
        grid_y,
        grid_height,
        label_y: if compact {
            footer_y
        } else {
            grid_y + grid_height + vertical_gap
        },
        label_height: d.hub_active_label_height,
        vertical_gap,
    }
}

#[cfg(test)]
#[allow(
    clippy::expect_used,
    reason = "tests should fail fast on an unexpected None"
)]
mod tests {
    use super::*;
    use crate::paged_grid::Grid;

    struct Names;
    impl Resolver for Names {
        fn system_name(&self, id: &str) -> String {
            format!("Name of {id}")
        }
        fn system_cover_key(&self, id: &str) -> String {
            format!("systems/{id}")
        }
        fn media_cover_key(&self, system: &str, path: &str, _relative: &str) -> String {
            format!("media-image/{system}/{path}")
        }
    }

    fn item(kind: &str, id: &str) -> LayoutItem {
        LayoutItem {
            kind: kind.into(),
            id: id.into(),
            ..LayoutItem::default()
        }
    }

    struct Decks;
    impl Resolver for Decks {
        fn system_name(&self, id: &str) -> String {
            id.into()
        }
        fn system_cover_key(&self, id: &str) -> String {
            format!("systems/{id}")
        }
        fn media_cover_key(&self, system: &str, path: &str, _relative: &str) -> String {
            format!("media-image/{system}/{path}")
        }
        fn deck(&self, id: &str) -> DeckLookup {
            match id {
                "couch" => DeckLookup::Found {
                    name: "Couch co-op".into(),
                    cover_key: "media:deck".into(),
                },
                "plain" => DeckLookup::Found {
                    name: "Weekend".into(),
                    cover_key: String::new(),
                },
                "gone" => DeckLookup::Missing,
                _ => DeckLookup::Unknown,
            }
        }
    }

    #[test]
    fn focus_moves_back_onto_the_last_tile_when_it_went_past_the_end() {
        // Three tiles, then the page's padding.
        let entries = [
            Entry::blank(0),
            Entry::blank(1),
            Entry::blank(2),
            Entry::blank(-1),
            Entry::blank(-1),
        ];
        assert_eq!(focus_in_range(&entries, 3), Some(2));
        assert_eq!(focus_in_range(&entries, 4), Some(2));
        assert_eq!(focus_in_range(&entries, 9), Some(2));
        assert_eq!(focus_in_range(&entries, 1), None);
        assert_eq!(focus_in_range(&entries, 2), None);
        // Nothing left to focus.
        assert_eq!(focus_in_range(&[Entry::blank(-1)], 0), None);
    }

    #[test]
    fn a_pinned_deck_shows_its_name_and_cover_and_is_disabled_once_gone() {
        let couch =
            resolve_item(&live(&[]), &Decks, 0, &item("collection", "couch")).expect("couch");
        assert_eq!(couch.kind, Some(Kind::Collection));
        assert_eq!(
            (couch.name.as_str(), couch.cover_key.as_str()),
            ("Couch co-op", "media:deck")
        );
        assert!(!couch.disabled);
        let plain =
            resolve_item(&live(&[]), &Decks, 1, &item("collection", "plain")).expect("plain");
        assert_eq!(plain.cover_key, DECK_GLYPH);
        let gone = resolve_item(&live(&[]), &Decks, 2, &item("collection", "gone")).expect("gone");
        assert!(gone.disabled);
        assert_eq!(gone.reason, Reason::DeckMissing);
        let pending =
            resolve_item(&live(&[]), &Decks, 3, &item("collection", "later")).expect("pending");
        assert!(!pending.disabled);
        assert_eq!(pending.cover_key, DECK_GLYPH);
        assert!(resolve_item(&live(&[]), &Decks, 4, &item("collection", " ")).is_none());
        assert_eq!(
            default_name(&Decks, &item("collection", "couch")).as_deref(),
            Some("Couch co-op")
        );
    }

    fn live(confirmed: &[String]) -> Live<'_> {
        Live {
            categories_loaded: true,
            confirmed_categories: confirmed,
            resume_enabled: true,
            resume_name: "Sonic",
            resume_cover_key: "",
            resume_known_unavailable: false,
            update_enabled: true,
            internet_available: false,
            kiosk: crate::kiosk::Kiosk::default(),
            deck: None,
        }
    }

    #[test]
    fn seeded_layout_resolves_in_order_and_pads_the_last_page() {
        let confirmed = vec!["Arcade".to_string()];
        let items = vec![
            item("action", "resume"),
            item("category", "Arcade"),
            item("category", "Consoles"),
            LayoutItem {
                kind: "blank".into(),
                ..LayoutItem::default()
            },
            LayoutItem {
                kind: "folder".into(),
                path: "/media/fat/games/SNES/Homebrew/".into(),
                system: "SNES".into(),
                ..LayoutItem::default()
            },
            item("future-kind", "x"),
            item("action", "update"),
        ];
        let out = entries(&items, false, &live(&confirmed), &Names, 4, 0);
        assert_eq!(out.len(), 8);
        assert_eq!(out[0].label_key, "action:resume");
        assert_eq!(out[0].name, "Sonic");
        assert_eq!(out[0].cover_key, "icons/PlayOutline");
        assert_eq!((out[1].id.as_str(), out[1].disabled), ("Arcade", false));
        assert_eq!(out[1].cover_key, "categories/Arcade");
        assert_eq!(
            (out[2].id.as_str(), out[2].disabled, out[2].reason),
            ("Console", true, Reason::NotAvailable)
        );
        assert!(out[3].is_empty());
        assert_eq!(out[3].hub_index, 3);
        assert_eq!(
            (out[4].kind, out[4].name.as_str(), out[4].system.as_str()),
            (Some(Kind::Folder), "Homebrew", "SNES")
        );
        assert_eq!(out[4].hub_index, 4);
        assert_eq!(
            (out[5].id.as_str(), out[5].disabled, out[5].reason),
            ("update", true, Reason::NoInternet)
        );
        assert_eq!(out[5].hub_index, 6);
        assert!(out[6].is_empty() && out[6].hub_index == -1);
        assert!(out[7].is_empty());
    }

    #[test]
    fn a_locked_hub_drops_the_tiles_that_lead_out() {
        use crate::kiosk::{Kiosk, Lock};
        let items = vec![
            item("action", "settings"),
            item("action", "update"),
            item("action", "switchprofile"),
            item("setting", crate::settings::LANGUAGE_PAGE),
            item("action", "favorites"),
        ];
        let mut l = live(&[]);
        l.internet_available = true;
        l.kiosk = Kiosk {
            lock: Lock::Locked,
            ..Kiosk::default()
        };
        let ids = |l: &Live| -> Vec<String> {
            entries(&items, false, l, &Names, 0, 0)
                .into_iter()
                .map(|e| e.id)
                .collect()
        };
        assert_eq!(ids(&l), ["favorites"]);
        l.kiosk.profile_switching = true;
        assert_eq!(ids(&l), ["switchprofile", "favorites"]);
        l.kiosk.lock = Lock::Unlocked;
        assert_eq!(ids(&l).len(), 5);
    }

    #[test]
    fn a_system_tile_shows_its_stored_name_before_the_catalog_name() {
        let items = vec![
            LayoutItem {
                kind: "system".into(),
                id: "ge5jjso5lvkdfgsywmdqjpa5ye".into(),
                name: "DVD Player".into(),
                ..LayoutItem::default()
            },
            item("system", "SNES"),
        ];
        let out = entries(&items, false, &live(&[]), &Names, 4, 0);
        assert_eq!(out[0].name, "DVD Player");
        assert_eq!(out[1].name, "Name of SNES");
    }

    #[test]
    fn list_and_deck_actions_resolve() {
        let confirmed: Vec<String> = Vec::new();
        let l = live(&confirmed);
        for (id, icon) in [
            ("liked", "icons/ThumbsUpOutline"),
            ("playlater", "icons/BookmarkOutline"),
            ("disliked", "icons/ThumbsDownOutline"),
        ] {
            let entry = resolve_action(&l, &Names, id).expect("list action");
            assert_eq!(entry.fallback_cover_key, icon);
            assert!(!entry.disabled);
        }
        let decks = resolve_action(&l, &Names, "decks").expect("decks");
        assert!(!decks.disabled);
        assert_eq!(decks.fallback_cover_key, DECK_GLYPH);
        let top = resolve_action(&l, &Names, "topplayed").expect("top played");
        assert!(!top.disabled);
        assert_eq!(top.fallback_cover_key, "icons/Trophy");
        let recommended = resolve_action(&l, &Names, "recommended").expect("recommended");
        assert!(!recommended.disabled);
        assert_eq!(recommended.fallback_cover_key, "icons/Sparkles");
    }

    #[test]
    fn bootstrap_window_seeds_resume_categories_then_actions() {
        let confirmed: Vec<String> = Vec::new();
        let mut l = live(&confirmed);
        l.update_enabled = false;
        let out = entries(&[], true, &l, &Names, 15, 0);
        let keys: Vec<&str> = out.iter().map(|e| e.label_key.as_str()).collect();
        assert_eq!(
            keys,
            [
                "action:resume",
                "category:Arcade",
                "category:Computer",
                "category:Console",
                "category:Handheld",
                "category:Other",
                "action:favorites",
                "action:liked",
                "action:playlater",
                "action:decks",
                "action:recents",
                "action:topplayed",
                "action:recommended",
                "action:search",
                "action:settings",
            ]
        );
        assert!(out.iter().all(|e| e.hub_index == -1));
        assert!(!out[1].disabled);
    }

    #[test]
    fn resume_and_update_stay_present_but_disabled() {
        let confirmed: Vec<String> = Vec::new();
        let mut l = live(&confirmed);
        l.resume_known_unavailable = true;
        l.resume_cover_key = "media-image/x";
        let out = entries(
            &[item("action", "resume"), item("action", "update")],
            false,
            &l,
            &Names,
            2,
            0,
        );
        assert_eq!(
            (out[0].disabled, out[0].reason),
            (true, Reason::NoRecentGames)
        );
        assert_eq!(out[0].cover_key, "media-image/x");
        assert_eq!((out[1].disabled, out[1].reason), (true, Reason::NoInternet));
        l.update_enabled = false;
        let out = entries(&[item("action", "update")], false, &l, &Names, 2, 0);
        assert!(out.iter().all(Entry::is_empty));
    }

    #[test]
    fn padding_honours_the_page_floor() {
        let list: Vec<Entry> = (0..3)
            .map(|i| Entry {
                hub_index: i,
                ..Entry::default()
            })
            .collect();
        assert_eq!(pad_to_page_size(list.clone(), 4, 0).len(), 4);
        assert_eq!(pad_to_page_size(list.clone(), 4, 3).len(), 12);
        assert_eq!(pad_to_page_size(Vec::new(), 4, 0).len(), 4);
        assert_eq!(pad_to_page_size(list, 0, 0).len(), 3);
    }

    #[test]
    fn a_deck_filter_keeps_only_the_library_tiles_the_deck_holds() {
        let confirmed = vec!["Arcade".to_string(), "Console".to_string()];
        let game = |system: &str, path: &str| LayoutItem {
            system: system.into(),
            path: path.into(),
            script: path.into(),
            ..item("zapscript", "")
        };
        let folder = |path: &str| LayoutItem {
            path: path.into(),
            ..item("folder", "")
        };
        let items = [
            item("action", "resume"),
            item("category", "Arcade"),
            item("category", "Console"),
            item("blank", ""),
            item("system", "SNES"),
            item("system", "NES"),
            game("SNES", "/g/SNES/a.sfc"),
            game("SNES", "/g/SNES/b.sfc"),
            folder("/g/SNES"),
            folder("/g/NES"),
            item("action", "settings"),
        ];
        let deck = crate::deck_filter::Scope::new(
            [("SNES", "Console", 1)],
            Some(vec![("SNES".into(), "/g/SNES/a.sfc".into())]),
        );
        let mut l = live(&confirmed);
        let kept = |l: &Live| -> Vec<i32> {
            entries(&items, false, l, &Names, 0, 0)
                .iter()
                .map(|entry| entry.hub_index)
                .collect()
        };
        assert_eq!(kept(&l).len(), items.len());
        l.deck = Some(&deck);
        // Every tile left keeps its place, the layout's gap and Resume too;
        // a hidden one's is empty and backed by nothing.
        assert_eq!(kept(&l), [0, -1, 2, 3, 4, -1, 6, -1, 8, -1, 10]);
        let filtered = entries(&items, false, &l, &Names, 4, 0);
        assert!(filtered[1].is_empty() && filtered[3].is_empty());
        assert_eq!(filtered.len(), 12);
        assert_eq!(first_pad_flat_index(&filtered), 11);
        // Focus leaves a hidden tile for the nearest one, and only then.
        assert_eq!(focus_in_range(&filtered, 1), Some(0));
        assert_eq!(focus_in_range(&filtered, 5), Some(4));
        assert_eq!(focus_in_range(&filtered, 4), None);
        assert_eq!(focus_in_range(&filtered, 11), Some(10));
        // Places hidden at the end add no empty page.
        let ends = [item("action", "resume"), item("system", "NES")];
        assert_eq!(entries(&ends, false, &l, &Names, 1, 0).len(), 1);
    }

    fn board() -> Vec<Entry> {
        let confirmed = vec!["Arcade".to_string(), "Console".to_string()];
        entries(
            &[
                item("action", "resume"),
                item("category", "Arcade"),
                item("category", "Console"),
                item("action", "favorites"),
                item("action", "settings"),
            ],
            false,
            &live(&confirmed),
            &Names,
            4,
            0,
        )
    }

    #[test]
    fn restore_prefers_the_selected_item_then_the_fallbacks() {
        let b = board();
        let cats = vec!["Arcade".to_string(), "Console".to_string()];
        let saved = Saved {
            category: "Arcade",
            selected_row: 1,
            selected_action: "settings",
            selected_item: "category:Console",
        };
        assert_eq!(restore_index(&b, &saved, &cats, true, "settings"), 2);

        let saved = Saved {
            selected_item: "system:Missing",
            category: "Consoles",
            ..Saved::default()
        };
        assert_eq!(restore_index(&b, &saved, &cats, true, "settings"), 2);

        let saved = Saved {
            selected_item: "system:Missing",
            category: "",
            ..Saved::default()
        };
        assert_eq!(restore_index(&b, &saved, &cats, true, "settings"), 0);
        assert_eq!(restore_index(&b, &saved, &cats, false, "settings"), 1);
        assert_eq!(restore_index(&b, &saved, &[], false, "settings"), 4);

        let saved = Saved {
            selected_row: 1,
            selected_action: "favorites",
            ..Saved::default()
        };
        assert_eq!(restore_index(&b, &saved, &cats, true, "settings"), 3);

        let saved = Saved::default();
        assert_eq!(restore_index(&b, &saved, &cats, false, "settings"), 1);
        assert_eq!(restore_index(&b, &saved, &cats, true, "settings"), 0);
    }

    #[test]
    fn commit_records_the_kind_and_the_fallback_fields() {
        let b = board();
        let c = commit(&b[1]).expect("category commits");
        assert_eq!(c.selected_item, "category:Arcade");
        assert_eq!((c.selected_row, c.category.as_deref()), (0, Some("Arcade")));
        let c = commit(&b[3]).expect("action commits");
        assert_eq!(c.selected_item, "action:favorites");
        assert_eq!(
            (c.selected_row, c.selected_action.as_deref()),
            (1, Some("favorites"))
        );
        assert!(commit(&b[7]).is_none());
    }

    #[test]
    fn real_index_maps_padding_past_the_layout_end() {
        let b = board();
        assert_eq!(real_index_for_flat(&b, 2, 5), Some(2));
        assert_eq!(real_index_for_flat(&b, 5, 5), Some(5));
        assert_eq!(real_index_for_flat(&b, 7, 5), Some(7));
        assert_eq!(real_index_for_flat(&b, 8, 5), None);
        assert_eq!(first_pad_flat_index(&b), 5);
        assert_eq!(move_armed_total_pages(5, 4), 3);
        assert_eq!(move_armed_total_pages(0, 4), 2);
    }

    #[test]
    fn a_held_tile_wraps_onto_and_off_the_reserve_page() {
        // 5 tiles on a 4x2 grid: one content page plus the reserve page,
        // padded to full pages, with blanks reachable as in a Move session.
        let pages = move_armed_total_pages(5, 8);
        assert_eq!(pages, 2);
        let mut g = Grid::new(4, 2);
        g.set_item_count(pages * 8);
        g.skip_empty_cells = false;

        assert!(g.move_selection(0, -1), "Up from the first row wraps");
        assert_eq!(
            g.current_index(),
            12,
            "reserve page, bottom row, same column"
        );
        assert!(g.move_selection(0, 1), "Down from the last row wraps");
        assert_eq!(g.current_index(), 0);

        assert!(g.page_by(-1), "Previous page from the first page wraps");
        assert_eq!(g.current_page(), 1);
        assert!(g.page_by(1), "Next page from the last page wraps");
        assert_eq!(g.current_page(), 0);

        assert!(g.move_selection(-1, 0), "Left wraps within the row");
        assert_eq!(g.current_index(), 3);
        assert!(g.move_selection(1, 0), "Right wraps within the row");
        assert_eq!(g.current_index(), 0);
    }

    #[test]
    fn add_entries_resolve_labels_and_keep_resume_plain() {
        let confirmed = vec!["Handheld".to_string()];
        let available = vec![
            ("action".to_string(), "resume".to_string()),
            ("category".to_string(), "Handhelds".to_string()),
            ("action".to_string(), "update".to_string()),
            ("blank".to_string(), String::new()),
        ];
        let mut l = live(&confirmed);
        l.update_enabled = false;
        let out = add_entries(&available, &l, &Names);
        assert_eq!(out.len(), 3, "with Browse… last");
        assert_eq!(
            (out[0].id.as_str(), out[0].label_key.as_str()),
            ("action:resume", "action:resume")
        );
        assert_eq!(
            (out[1].id.as_str(), out[1].label_key.as_str()),
            ("category:Handhelds", "category:Handheld")
        );
    }

    #[test]
    fn a_pinned_setting_takes_its_root_tile_and_an_unknown_page_drops() {
        let confirmed = Vec::new();
        let l = live(&confirmed);
        let music = resolve_item(&l, &Names, 3, &item("setting", "pageMusic")).expect("an entry");
        assert_eq!(music.kind, Some(Kind::Setting));
        assert_eq!(music.label_key, "setting:pageMusic");
        assert_eq!(music.cover_key, "icons/Music");
        assert_eq!(music.hub_index, 3);
        assert!(resolve_item(&l, &Names, 0, &item("setting", "pageNope")).is_none());
        let available = vec![
            ("setting".to_string(), "pageMusic".to_string()),
            ("setting".to_string(), "pageNope".to_string()),
        ];
        let out = add_entries(&available, &l, &Names);
        assert_eq!(out.len(), 2, "with Browse… last");
        assert_eq!(
            (out[0].id.as_str(), out[0].label_key.as_str()),
            ("setting:pageMusic", "setting:pageMusic")
        );
    }

    #[test]
    fn add_entries_leave_out_a_category_core_does_not_list() {
        let confirmed = vec!["Console".to_string()];
        let available = vec![
            ("category".to_string(), "Other".to_string()),
            ("category".to_string(), "Console".to_string()),
        ];
        let mut l = live(&confirmed);
        let out = add_entries(&available, &l, &Names);
        let ids: Vec<&str> = out.iter().map(|e| e.id.as_str()).collect();
        assert_eq!(ids, ["category:Console", CUSTOM_FOLDER_ENTRY]);

        // Before Core answers, nothing is known to be missing.
        l.categories_loaded = false;
        let out = add_entries(&available, &l, &Names);
        let ids: Vec<&str> = out.iter().map(|e| e.id.as_str()).collect();
        assert_eq!(
            ids,
            ["category:Other", "category:Console", CUSTOM_FOLDER_ENTRY]
        );
    }

    #[test]
    fn add_entries_end_with_the_browser() {
        let confirmed = vec!["Console".to_string()];
        let available = vec![("category".to_string(), "Console".to_string())];
        let l = live(&confirmed);
        let out = add_entries(&available, &l, &Names);
        assert_eq!(
            (out[1].id.as_str(), out[1].label_key.as_str()),
            (CUSTOM_FOLDER_ENTRY, "hub_add:folder")
        );
        // Nothing else to add: the browser row still is.
        let out = add_entries(&[], &l, &Names);
        assert_eq!(out.len(), 1);
    }

    #[test]
    fn a_live_folder_opens_without_a_system_and_is_never_refreshed() {
        let folder = LayoutItem {
            kind: "folder".into(),
            path: "/media/fat/_RA_Cores".into(),
            live: true,
            ..LayoutItem::default()
        };
        let out = entries(
            std::slice::from_ref(&folder),
            false,
            &live(&[]),
            &Names,
            4,
            0,
        );
        assert_eq!(out[0].kind, Some(Kind::Folder));
        assert!(out[0].live);
        assert!(out[0].system.is_empty());
        assert_eq!(out[0].name, "_RA_Cores");
        assert_eq!(
            refresh_kind(&LayoutItem {
                system: "SNES".into(),
                ..folder
            }),
            None
        );
    }

    #[test]
    fn folder_names_use_the_last_segment() {
        assert_eq!(
            folder_name_for_path("/media/fat/games/SNES/Homebrew/"),
            "Homebrew"
        );
        assert_eq!(folder_name_for_path("Homebrew"), "Homebrew");
        assert_eq!(
            folder_name_for_path("source://abc/Music/Toby%20Fox/"),
            "Toby Fox"
        );
    }

    #[test]
    fn a_layout_id_confirms_against_the_ids_core_sends() {
        // Core sends the canonical singular ids; a layout entry written
        // by an older build may be plural. The plural is canonicalized
        // before the comparison, so both confirm - an unconfirmed
        // category mutes the tile and empties the screen behind it.
        let resolver = Names;
        for (layout_id, core_id) in [
            ("Consoles", "Console"),
            ("Console", "Console"),
            ("Handhelds", "Handheld"),
            ("Arcade", "Arcade"),
        ] {
            let live = Live {
                categories_loaded: true,
                confirmed_categories: &[core_id.to_string()],
                resume_enabled: false,
                resume_name: "",
                resume_cover_key: "",
                resume_known_unavailable: false,
                update_enabled: false,
                internet_available: true,
                ..Live::default()
            };
            let entry = resolve_category(&live, &resolver, layout_id);
            assert!(
                !entry.disabled,
                "{layout_id} against {core_id} read as unavailable"
            );
        }
        // A category Core really does not list still reads unavailable.
        let live = Live {
            categories_loaded: true,
            confirmed_categories: &["Console".to_string()],
            resume_enabled: false,
            resume_name: "",
            resume_cover_key: "",
            resume_known_unavailable: false,
            update_enabled: false,
            internet_available: true,
            ..Live::default()
        };
        assert!(resolve_category(&live, &resolver, "Arcade").disabled);
    }

    #[test]
    fn the_grid_block_starts_at_the_top_of_its_own_band() {
        // The grid item is sized to its content plus insets, so the grid has
        // no slack to center within: row 0 sits at the top of the grid, and
        // the band's spare room becomes the gaps above the grid and around
        // the label. Centering the block against the screen instead drops
        // every row half a band down.
        for (w, h) in [(1280.0, 720.0), (1920.0, 1080.0), (960.0, 540.0)] {
            let inputs = Inputs {
                screen_width: w,
                screen_height: h,
                ..Inputs::default()
            };
            let d = crate::sizing::derive(&inputs);
            let g = geometry(&inputs, &d);
            assert_eq!(g.fit.block_offset_y, 0, "{w}x{h}");
            let first_row = paged_grid::cell_rect(&g.fit, &g.insets, 0, 0);
            assert_eq!(first_row.y, g.insets.top, "{w}x{h}");
            let last_row_bottom =
                paged_grid::cell_rect(&g.fit, &g.insets, g.rows - 1, 0).y + g.fit.cell_height;
            assert!(
                last_row_bottom + g.insets.bottom <= g.grid_height,
                "{w}x{h}: rows overflow the grid item"
            );
        }
    }

    #[test]
    fn geometry_matches_the_sizing_tile_size() {
        let inputs = Inputs {
            screen_width: 1280.0,
            screen_height: 720.0,
            ..Inputs::default()
        };
        let d = crate::sizing::derive(&inputs);
        let g = geometry(&inputs, &d);
        assert_eq!(g.fit.cell_width, d.hub_tile_width);
        assert_eq!(g.fit.cell_height, d.hub_tile_height);
        assert_eq!(g.columns * g.rows, d.hub_grid_columns * d.hub_grid_rows);
        assert!(g.grid_y >= d.header_bottom);
        assert!(g.label_y + g.label_height <= 720 - d.help_bar_height + 1);
        assert!(!g.compact_footer);

        let crt = Inputs {
            screen_width: 320.0,
            screen_height: 216.0,
            crt_native_path: true,
            bitmap_type: true,
            ..Inputs::default()
        };
        let d = crate::sizing::derive(&crt);
        let g = geometry(&crt, &d);
        assert!(g.compact_footer);
        assert_eq!(g.fit.cell_width, d.hub_tile_width);
        assert_eq!(g.fit.cell_height, d.hub_tile_height);
    }
    fn game(relative: &str, script: &str, path: &str) -> LayoutItem {
        LayoutItem {
            kind: "zapscript".into(),
            system: "NES".into(),
            relative: relative.into(),
            script: script.into(),
            path: path.into(),
            ..LayoutItem::default()
        }
    }

    #[test]
    fn a_game_tile_launches_by_relative_path_then_script_then_absolute_path() {
        assert_eq!(
            launch_candidates(
                "NES/Zelda.nes",
                "@NES/Zelda",
                "/media/fat/games/NES/Zelda.nes"
            ),
            [
                "NES/Zelda.nes",
                "@NES/Zelda",
                "/media/fat/games/NES/Zelda.nes"
            ]
        );
        // A tile pinned before Core reported the portable forms.
        assert_eq!(
            launch_candidates("", "/g/Zelda.nes", "/g/Zelda.nes"),
            ["/g/Zelda.nes"]
        );
        // A hand-written tile is only ever its script.
        assert_eq!(
            launch_candidates("", "**launch.random:NES", ""),
            ["**launch.random:NES"]
        );
        // A multi-disc folder pins without a relative path: script first.
        assert_eq!(
            launch_candidates("", "@PSX/Game", "/g/PSX/Game"),
            ["@PSX/Game", "/g/PSX/Game"]
        );
        assert!(launch_candidates("", " ", "").is_empty());
    }

    #[test]
    fn only_an_unresolved_identifier_moves_on_to_the_next_candidate() {
        assert!(should_try_next(Some("media_not_found")));
        assert!(should_try_next(Some("invalid_script")));
        for category in [
            "busy",
            "blocked",
            "disabled",
            "playtime_limit",
            "launch_repair",
            "timeout",
            "cancelled",
            "unavailable",
            "execution_failed",
        ] {
            assert!(!should_try_next(Some(category)), "{category}");
        }
        assert!(!should_try_next(None));
    }

    fn search(query: &str, systems: &[&str], tags: &[&str]) -> LayoutItem {
        LayoutItem {
            kind: "search".into(),
            query: query.into(),
            systems: systems.iter().map(ToString::to_string).collect(),
            tags: tags.iter().map(ToString::to_string).collect(),
            ..LayoutItem::default()
        }
    }

    #[test]
    fn a_search_tile_carries_the_whole_search_to_accept() {
        let items = vec![LayoutItem {
            name: "RPGs".into(),
            path: "/g/SNES/Homebrew".into(),
            ..search(
                " final ",
                &["SNES", "Genesis"],
                &["genre:rpg", "genre:action"],
            )
        }];
        let out = entries(&items, false, &live(&[]), &Names, 4, 0);
        assert_eq!(out[0].kind, Some(Kind::Search));
        assert_eq!(out[0].name, "RPGs");
        assert_eq!(out[0].query, "final");
        assert_eq!(out[0].systems, ["SNES", "Genesis"]);
        assert_eq!(out[0].tags, ["genre:rpg", "genre:action"]);
        assert_eq!(out[0].path, "/g/SNES/Homebrew");
        assert_eq!(out[0].cover_key, "icons/Search");
        assert_eq!(out[0].hub_index, 0);
        assert_eq!(refresh_kind(&items[0]), None);
    }

    #[test]
    fn a_search_tile_is_named_by_what_it_searches_and_skipped_when_it_searches_nothing() {
        let folder = LayoutItem {
            path: "/g/SNES/Homebrew/".into(),
            ..search("", &[], &[])
        };
        let items = vec![
            search("mario", &["SNES"], &[]),
            search("", &["SNES"], &["genre:rpg"]),
            search("", &[], &["genre:rpg"]),
            folder,
            search("  ", &[], &[]),
        ];
        let out = entries(&items, false, &live(&[]), &Names, 8, 0);
        let names: Vec<&str> = out
            .iter()
            .filter(|e| e.kind == Some(Kind::Search))
            .map(|e| e.name.as_str())
            .collect();
        assert_eq!(names, ["mario", "Name of SNES", "genre:rpg", "Homebrew"]);
    }

    #[test]
    fn a_search_tile_takes_a_custom_icon_and_restores_focus_by_its_search() {
        struct Custom;
        impl Resolver for Custom {
            fn system_name(&self, id: &str) -> String {
                id.to_string()
            }
            fn system_cover_key(&self, id: &str) -> String {
                format!("systems/{id}")
            }
            fn media_cover_key(&self, _system: &str, _path: &str, _relative: &str) -> String {
                String::new()
            }
            fn hub_override(&self, id: &str) -> Option<String> {
                (id == "rpgs").then(|| "custom:rpgs".to_string())
            }
        }
        let items = vec![
            item("action", "search"),
            search("zelda", &[], &[]),
            LayoutItem {
                icon: "rpgs".into(),
                ..search("Final", &["SNES", "Genesis"], &["year:1994", "genre:rpg"])
            },
        ];
        let out = entries(&items, false, &live(&[]), &Custom, 4, 0);
        assert_eq!(out[2].cover_key, "custom:rpgs");
        assert_eq!(out[2].fallback_cover_key, "icons/Search");

        let selected_item = commit(&out[2]).expect("commit").selected_item;
        // The same search written another way lands on the same tile.
        let rewritten = vec![
            item("action", "search"),
            search("final", &["Genesis", "SNES"], &["genre:rpg", "year:1994"]),
            search("zelda", &[], &[]),
        ];
        let moved = entries(&rewritten, false, &live(&[]), &Custom, 4, 0);
        let saved = Saved {
            selected_item: &selected_item,
            ..Saved::default()
        };
        assert_eq!(restore_index(&moved, &saved, &[], false, "settings"), 1);
    }

    #[test]
    fn built_in_tiles_take_a_name_and_an_icon_from_their_layout_entry() {
        struct Custom;
        impl Resolver for Custom {
            fn system_name(&self, id: &str) -> String {
                id.to_string()
            }
            fn system_cover_key(&self, id: &str) -> String {
                format!("systems/{id}")
            }
            fn media_cover_key(&self, _system: &str, _path: &str, _relative: &str) -> String {
                String::new()
            }
            fn hub_override(&self, id: &str) -> Option<String> {
                (id == "Arcade" || id == "coins").then(|| format!("custom:{id}"))
            }
        }
        let items = vec![
            LayoutItem {
                name: "  Coin-op ".into(),
                icon: "/media/usb0/art/arcade.png".into(),
                ..item("category", "Arcade")
            },
            LayoutItem {
                icon: "coins".into(),
                ..item("action", "favorites")
            },
            item("category", "Arcade"),
            LayoutItem {
                name: "Continue".into(),
                ..item("action", "resume")
            },
            LayoutItem {
                icon: "/art/rpg.png".into(),
                ..search("final", &[], &[])
            },
            LayoutItem {
                icon: "icon:trophy".into(),
                ..item("action", "favorites")
            },
            LayoutItem {
                icon: "system:SNES.jp".into(),
                ..item("category", "Arcade")
            },
            LayoutItem {
                icon: "icon:gone-from-the-set".into(),
                ..item("category", "Arcade")
            },
        ];
        let out = entries(&items, false, &live(&[]), &Custom, 8, 0);
        assert_eq!(out[0].custom_name, "Coin-op");
        assert_eq!(
            out[0].label_key, "category:Arcade",
            "the word stays the fallback"
        );
        assert_eq!(out[0].cover_key, "custom-path:/media/usb0/art/arcade.png");
        assert_eq!(out[0].fallback_cover_key, "categories/Arcade");
        assert_eq!(out[1].custom_name, "");
        assert_eq!(
            out[1].cover_key, "custom:coins",
            "the tile's icon beats its id"
        );
        assert_eq!(
            out[2].cover_key, "custom:Arcade",
            "an id file still applies"
        );
        assert_eq!(out[3].custom_name, "Continue");
        assert_eq!(out[3].label_key, "action:resume");
        assert_eq!(out[4].cover_key, "custom-path:/art/rpg.png");
        assert_eq!(out[5].cover_key, "library/trophy");
        assert_eq!(out[6].cover_key, "systems/SNES.jp");
        assert_eq!(
            out[7].cover_key, "custom:Arcade",
            "an icon gone from the set shows what the tile would without it"
        );
    }

    #[test]
    fn a_pinned_tile_names_itself_without_its_custom_name() {
        let system = LayoutItem {
            name: "Super Nintendo".into(),
            ..item("system", "SNES")
        };
        assert_eq!(
            default_name(&Names, &system).as_deref(),
            Some("Name of SNES")
        );
        let folder = LayoutItem {
            path: "/g/SNES/RPG".into(),
            name: "RPGs".into(),
            ..item("folder", "")
        };
        assert_eq!(default_name(&Names, &folder).as_deref(), Some("RPG"));
        assert_eq!(default_name(&Names, &item("category", "Arcade")), None);
        let script = LayoutItem {
            script: "**launch.random:snes".into(),
            ..item("zapscript", "")
        };
        assert_eq!(default_name(&Names, &script), None);
    }

    #[test]
    fn a_folder_path_is_never_read_as_an_image_path() {
        let items = vec![LayoutItem {
            path: "/g/SNES".into(),
            ..item("folder", "")
        }];
        let out = entries(&items, false, &live(&[]), &Names, 4, 0);
        assert_eq!(out[0].cover_key, "icons/Folder");
    }

    #[test]
    fn no_tile_is_left_without_an_icon() {
        assert_eq!(category_cover_key("Software"), "categories/Software");
        assert_eq!(category_cover_key("Consoles"), "categories/Console");
        assert_eq!(category_cover_key("Racing"), CUSTOM_CATEGORY_GLYPH);

        let mut tile = LayoutItem {
            kind: "zapscript".into(),
            script: "**stop".into(),
            ..LayoutItem::default()
        };
        let script = resolve_zapscript(&Names, &tile).expect("script");
        assert_eq!(script.cover_key, StandIn::Script.glyph());
        assert_eq!(script.fallback_cover_key, StandIn::Script.glyph());
        // A game whose own icon cannot be shown is still a game.
        tile.system = "SNES".into();
        tile.path = "SNES/a.sfc".into();
        tile.icon = "/gone.png".into();
        let game = resolve_zapscript(&Names, &tile).expect("game");
        assert_eq!(game.fallback_cover_key, StandIn::Game.glyph());
        // A system tile falls back to its logo.
        let mut tile = item("system", "SNES");
        tile.icon = "/gone.png".into();
        let system = resolve_system(&Names, &tile).expect("system");
        assert_eq!(system.fallback_cover_key, "systems/SNES");
    }

    #[test]
    fn a_zapscript_tile_carries_every_identifier_to_accept() {
        let items = vec![game("NES/Zelda.nes", "@NES/Zelda", "/g/NES/Zelda.nes")];
        let out = entries(&items, false, &live(&[]), &Names, 4, 0);
        assert_eq!(out[0].relative, "NES/Zelda.nes");
        assert_eq!(out[0].script, "@NES/Zelda");
        assert_eq!(out[0].path, "/g/NES/Zelda.nes");
        assert_eq!(out[0].cover_key, "media-image/NES//g/NES/Zelda.nes");
    }

    #[test]
    fn the_refresh_covers_pinned_games_and_folders_but_not_hand_written_tiles() {
        assert_eq!(
            refresh_kind(&game("NES/Zelda.nes", "@NES/Zelda", "/g/Zelda.nes")),
            Some(Refresh::Game)
        );
        assert_eq!(
            refresh_kind(&game("", "/g/Zelda.nes", "/g/Zelda.nes")),
            Some(Refresh::Game),
            "a pin from before the relative path existed"
        );
        assert_eq!(
            refresh_kind(&game("", "**launch.random:NES", "/g/Zelda.nes")),
            None,
            "a hand-written script with a cover hint"
        );
        assert_eq!(refresh_kind(&game("", "**launch.random:NES", "")), None);
        let folder = LayoutItem {
            kind: "folder".into(),
            system: "SNES".into(),
            path: "/g/SNES/USA".into(),
            ..LayoutItem::default()
        };
        assert_eq!(refresh_kind(&folder), Some(Refresh::Folder));
        assert_eq!(
            refresh_kind(&LayoutItem {
                system: String::new(),
                ..folder
            }),
            None
        );
        assert_eq!(refresh_kind(&item("category", "Arcade")), None);
    }

    #[test]
    fn located_identifiers_upgrade_an_old_pin_and_heal_a_moved_one() {
        let old_pin = game("", "/g/Zelda.nes", "/g/Zelda.nes");
        let upgraded = with_located(
            &old_pin,
            &Located {
                path: "/g/Zelda.nes".into(),
                relative: "NES/Zelda.nes".into(),
                script: "@NES/Zelda".into(),
            },
        )
        .expect("upgraded");
        assert_eq!(
            upgraded,
            game("NES/Zelda.nes", "@NES/Zelda", "/g/Zelda.nes")
        );

        let moved = with_located(
            &upgraded,
            &Located {
                path: "/usb/Zelda.nes".into(),
                relative: "NES/Zelda.nes".into(),
                script: "@NES/Zelda".into(),
            },
        )
        .expect("moved");
        assert_eq!(moved.path, "/usb/Zelda.nes");
        assert_eq!(moved.relative, "NES/Zelda.nes");

        // Nothing new from Core is no change at all.
        assert_eq!(
            with_located(
                &moved,
                &Located {
                    path: "/usb/Zelda.nes".into(),
                    ..Located::default()
                }
            ),
            None
        );
        // A Core that reports no portable form leaves the tile as it was.
        assert_eq!(
            with_located(
                &old_pin,
                &Located {
                    path: "/g/Zelda.nes".into(),
                    ..Located::default()
                }
            ),
            None
        );
    }

    #[test]
    fn a_script_that_was_the_path_follows_the_path_when_core_sends_no_script() {
        let healed = with_located(
            &game("", "/g/Zelda.nes", "/g/Zelda.nes"),
            &Located {
                path: "/usb/Zelda.nes".into(),
                relative: "NES/Zelda.nes".into(),
                script: String::new(),
            },
        )
        .expect("healed");
        assert_eq!(healed.script, "/usb/Zelda.nes");
    }

    #[test]
    fn a_located_folder_keeps_no_script() {
        let folder = LayoutItem {
            kind: "folder".into(),
            system: "SNES".into(),
            path: "/g/SNES/USA".into(),
            ..LayoutItem::default()
        };
        let healed = with_located(
            &folder,
            &Located {
                path: "/usb/SNES/USA".into(),
                relative: "SNES/USA".into(),
                script: "ignored".into(),
            },
        )
        .expect("healed");
        assert_eq!(healed.path, "/usb/SNES/USA");
        assert_eq!(healed.relative, "SNES/USA");
        assert!(healed.script.is_empty());
    }

    #[test]
    fn a_title_match_must_name_the_same_file() {
        assert!(same_file_name(
            "/fat/NES/Zelda (USA).nes",
            "/usb/games/NES/Zelda (USA).nes"
        ));
        assert!(same_file_name("C:\\roms\\Zelda.nes", "/usb/Zelda.nes"));
        assert!(!same_file_name(
            "/fat/NES/Zelda (USA).nes",
            "/usb/NES/Zelda (Europe).nes"
        ));
        assert!(!same_file_name("", ""));
        assert!(!same_file_name("/fat/NES/", "/usb/NES/"));
    }
}
