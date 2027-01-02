// Zaparoo Frontend
// Copyright (c) 2026 Wizzo Pty Ltd and the Zaparoo Project contributors.
// SPDX-License-Identifier: LicenseRef-PolyForm-Noncommercial-1.0.0
//
// Persistent UI state. MiSTer's parent process kills the frontend binary
// without notice; every user-visible navigation choice must round-trip
// through disk so the next boot resumes where the user was.
//
// Layout: a single TOML with one section per screen. Pre-release; if a
// schema needs to change, just change it and tell users to delete the
// state file. No version field, no migration code.
//
// Written synchronously on every mutation (write-through). Parent can
// SIGKILL between any two lines, so the loss window must be zero. File
// is tiny (<300 bytes) and lives on tmpfs on MiSTer; sync cost on the
// UI thread is microseconds.

use crate::platform_paths::state_file_path;
use serde::{Deserialize, Serialize};
use std::io::Write;
use std::path::{Path, PathBuf};
use tracing::warn;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PersistedState {
    pub active_screen: String,
    /// About scroll-range fraction (0..=1000); absent in older state files.
    pub about_scroll_milli: u32,
    /// The image type the detailed list's pane was last stepped to, shown for
    /// every game that has it. Empty for each game's own cover, and in older
    /// state files. Before the sections, because TOML writes tables last.
    pub detail_image_type: String,
    pub hub: HubState,
    pub systems: SystemsState,
    pub games: GamesState,
    pub favorites: FavoritesState,
    pub favorite_systems: FavoriteSystemsState,
    /// Favorites grouped by a tag: the group focused on its groups screen.
    pub favorite_groups: FavoriteGroupsState,
    /// The other built-in lists (Liked, Play later, Disliked), and which
    /// list the list screens show.
    pub lists: ListsState,
    pub recents: RecentsState,
    pub search: SearchState,
    pub settings: SettingsState,
    pub rename: RenameState,
    pub file_browser: FileBrowserState,
    pub decks: DecksState,
    pub deck: DeckState,
    /// The Top played screen and its systems: the same focus, order-free,
    /// as a built-in list keeps (`sort` stays unused).
    pub top_played: UserListState,
    /// The Recommended screen's focus; Core owns the list.
    pub recommended: RecentsState,
    pub music: MusicState,
    pub credits: CreditsState,
    pub hub_items: HubItemsState,
    /// The Readers, Profiles and System pages' focused row.
    pub settings_page: SettingsPageState,
    /// What the setup page of a host with folders to give keeps for itself.
    pub device_setup: DeviceSetupState,
}

/// Notes of the setup page's own, none of them a choice.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DeviceSetupState {
    /// The host had playtime access at some point, so losing it is worth
    /// saying; turning the offer down clears it.
    pub playtime_was_on: bool,
    /// The user changed the game folders and the index run for it has not
    /// started yet.
    pub folder_scan_owed: bool,
    /// Games with a cover, as Core last counted them.
    pub box_art_games: u32,
    /// Where covers for new games come from (`cover_sources`): a source's
    /// id, "off", or empty on a device that was never asked.
    pub covers: String,
    /// Games came in that covers have yet to be fetched for.
    pub covers_owed: bool,
    /// The problems the user has seen on the page, which its tile no longer
    /// counts.
    pub seen: Vec<String>,
}

/// The Settings page a kill returns to and the row it had focus on, by
/// the page's and the row's ids. Only Readers, Profiles and System are
/// kept; a page under one of them is kept as the row that opens it, so a
/// gated page never comes back unlocked. Empty: Settings opens at its
/// root.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SettingsPageState {
    pub page: String,
    pub row: String,
}

/// The Credits screen: the component selected in its list (by name, so a
/// dependency change seats on the same crate), the list's top row, and
/// whether its text was open, read to `scroll_milli` (0..=1000).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct CreditsState {
    pub selected: String,
    pub list_top: Option<usize>,
    pub reading: bool,
    pub scroll_milli: u32,
}

/// The Add item screen: which of its lists is open (empty for the main one,
/// `settings` for the Settings pages), the focused row's `<kind>:<id>` and
/// the list's top row.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct HubItemsState {
    pub page: String,
    pub selected: String,
    pub list_top: Option<usize>,
}

/// The Decks screen: the deck focused there.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DecksState {
    pub selected_deck: String,
    pub list_top: Option<usize>,
}

/// The Deck screen: the deck open on it, the item focused there (`#<id>`),
/// and whether a Hub tile opened it, which is where Back goes.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DeckState {
    pub deck_id: String,
    pub selected_item: String,
    pub list_top: Option<usize>,
    pub entered_from_hub: bool,
}

/// The Hub tile a rename or icon pick acts on: its visible layout position
/// and the `"<kind>:<id>"` it had there, checked again on restore so a
/// layout edited in between never renames the wrong tile.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct HubTarget {
    pub hub_index: u32,
    pub identity: String,
}

/// The rename screen: its tile, the text being typed and the caret.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RenameState {
    pub target: HubTarget,
    /// `new_deck` while naming a new deck (for `deck_system`/`deck_path`,
    /// or empty), `rename_deck` while renaming `deck_id`; empty for a Hub
    /// tile.
    pub purpose: String,
    pub deck_system: String,
    pub deck_path: String,
    pub deck_id: String,
    pub draft: String,
    /// Caret position in characters.
    pub caret: usize,
}

/// The file browser: its tile, what it lists, the folder on screen (empty
/// for Places) and the entry selected there (a name, or a Place's path).
/// The mode also says what the browser is for: `"images"` picks a tile's
/// icon, and `"folders"` picks a folder for a live folder tile, landing on
/// the Hub cell `target.hub_index` (its `identity` is empty then).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct FileBrowserState {
    pub target: HubTarget,
    /// `"plain"`, `"images"` or `"folders"`.
    pub mode: String,
    pub dir: String,
    pub selected: String,
    /// Set while picking a cover for this deck instead of a tile's icon.
    pub deck_id: String,
    /// Set while picking the header logo image (Settings > Appearance)
    /// instead of a tile's icon.
    pub header_logo: bool,
}

/// The music player: which page and control had focus, the playlist row
/// it was on, where it was opened from, and the library folder being
/// browsed with the selection at each level. Paths and ids only: what is
/// playing always comes from Core.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct MusicState {
    /// `"player"`, `"playlist"` or `"library"`; empty reads as the player.
    pub page: String,
    /// The focused transport control's token.
    pub control: String,
    /// The focused row of the playlist page, counted from 0, and its item's
    /// `ZapScript`,
    /// checked on restore so a playlist that changed in between seats on
    /// the current track instead.
    pub playlist_index: usize,
    pub playlist_item: String,
    /// A pinned Hub tile opened it, so Back returns to the Hub; otherwise
    /// Back returns to Settings.
    pub entered_from_hub: bool,
    /// The library folders opened, outermost first; empty at the top.
    pub library_path_stack: Vec<String>,
    /// The entry selected at each level, by path, top level first.
    pub library_selected_at_level: Vec<String>,
    pub library_list_top_at_level: Vec<usize>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct HubState {
    pub category: String,
    /// Which Hub row had focus on the last persisted move. 0 = top
    /// (categories), 1 = bottom (action tiles). Superseded by
    /// `selected_item` (round 6) as the authoritative restore source, but
    /// kept — with `selected_action` below — as the fallback a state.toml
    /// written by an older build restores from, since `#[serde(default)]`
    /// on this struct means `selected_item` simply reads empty on such a
    /// file rather than failing to deserialize.
    pub selected_row: u32,
    /// The bottom-row action tile that last had focus. One of
    /// `"favorites"`, `"recents"`, `"update"` or `"settings"`.
    /// Empty defaults to the leftmost action when restored.
    pub selected_action: String,
    /// The Hub item that last had focus, as `"<kind>:<id>"`: `kind` is
    /// `"category"` or `"action"`, `id` is the category id or action id.
    /// Authoritative when non-empty; see the Hub driver's restore. Empty on
    /// any state.toml predating this field, which is exactly the
    /// fallback-to-`selected_row`/`selected_action` case above.
    pub selected_item: String,
    /// The deck the Hub, the Systems screen and a system's games are
    /// filtered by, or empty for the whole library. Chosen to keep, so it
    /// lives in `frontend.toml` (`deck_filter`), which survives a power
    /// cycle on `MiSTer`, and is never written here.
    #[serde(skip)]
    pub deck_filter: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SystemsState {
    pub system_id: String,
    /// Slint list viewport; missing in older state files, which retain centered restoration.
    pub list_top: Option<usize>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct GamesState {
    pub system_id: String,
    pub path_stack: Vec<String>,
    pub selected_at_level: Vec<String>,
    /// One viewport per folder level, alongside its selected path. Empty in old files.
    pub list_top_at_level: Vec<usize>,
    /// True when this Games screen was entered directly from a Hub
    /// `system`/`folder` shortcut (skipping Systems), so Back should
    /// return to Hub instead of Systems — a screen the user never
    /// visited on that path. Persisted (not a plain in-memory flag) so
    /// it survives the `MiSTer` kill/relaunch cycle around a game launch;
    /// the games driver sets it on entry from the Hub and reads it on Back
    /// (see the routing contract in `AGENTS.md`).
    pub entered_from_hub: bool,
    /// The folders are read straight from disk (`media.browse` `live`),
    /// with no system: a live folder tile's. `path_stack[0]` is the pinned
    /// folder, the floor Back climbs to before returning to the Hub.
    /// False in older state files.
    pub live: bool,
    /// Where each recently browsed system was left, most recent first, so
    /// entering one from Systems returns to that folder and game. Bounded
    /// by `MAX_SYSTEM_FOCUS`; empty in older state files. After the plain
    /// values, because TOML writes arrays of tables after them.
    pub system_focus: Vec<SystemFocus>,
    /// The browse filter each recently filtered system was left with, most
    /// recent first. Bounded by `MAX_SYSTEM_FILTERS`; empty in older state
    /// files.
    pub filters: Vec<SystemFilter>,
}

/// Systems whose browse position is remembered.
pub const MAX_SYSTEM_FOCUS: usize = 32;

/// Systems whose browse filter is remembered.
pub const MAX_SYSTEM_FILTERS: usize = 32;

/// One system's browse filter: `type:value` tags. A type with one value is
/// written plain; one with several writes each with Core's `~` operator
/// (`~genre:rpg`), any of them matching.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SystemFilter {
    pub system_id: String,
    pub tags: Vec<String>,
}

/// One system's browse position: the same stacks `GamesState` keeps for
/// the system on screen.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SystemFocus {
    pub system_id: String,
    pub path_stack: Vec<String>,
    pub selected_at_level: Vec<String>,
    pub list_top_at_level: Vec<usize>,
}

impl Default for GamesState {
    fn default() -> Self {
        Self {
            system_id: String::new(),
            path_stack: vec![String::new()],
            selected_at_level: vec![String::new()],
            list_top_at_level: Vec::new(),
            entered_from_hub: false,
            live: false,
            system_focus: Vec::new(),
            filters: Vec::new(),
        }
    }
}

impl GamesState {
    /// The browse filter saved for `system_id`; empty when it has none.
    pub fn filter_for(&self, system_id: &str) -> &[String] {
        self.filters
            .iter()
            .find(|f| f.system_id == system_id)
            .map_or(&[], |f| f.tags.as_slice())
    }

    /// Save `tags` as the filter for `system_id`, most recent first. An
    /// empty list clears it, and the oldest entry past the bound is dropped.
    pub fn set_filter(&mut self, system_id: &str, tags: Vec<String>) {
        if system_id.is_empty() {
            return;
        }
        self.filters.retain(|f| f.system_id != system_id);
        if tags.is_empty() {
            return;
        }
        self.filters.insert(
            0,
            SystemFilter {
                system_id: system_id.to_string(),
                tags,
            },
        );
        self.filters.truncate(MAX_SYSTEM_FILTERS);
    }

    /// Record where the system on screen was left, as its most recent
    /// entry. A position at the root with nothing selected is not worth
    /// an entry and clears any older one.
    pub fn remember_system_focus(&mut self) {
        if self.system_id.is_empty() {
            return;
        }
        self.system_focus.retain(|f| f.system_id != self.system_id);
        let at_root_untouched = self.path_stack.len() <= 1
            && self.selected_at_level.iter().all(String::is_empty)
            && self.list_top_at_level.iter().all(|top| *top == 0);
        if at_root_untouched {
            return;
        }
        self.system_focus.insert(
            0,
            SystemFocus {
                system_id: self.system_id.clone(),
                path_stack: self.path_stack.clone(),
                selected_at_level: self.selected_at_level.clone(),
                list_top_at_level: self.list_top_at_level.clone(),
            },
        );
        self.system_focus.truncate(MAX_SYSTEM_FOCUS);
    }

    /// Make `system_id` the system on screen, at the position it was
    /// last left in, or at its root with nothing selected. True when a
    /// remembered position was restored.
    pub fn recall_system_focus(&mut self, system_id: &str) -> bool {
        self.system_id = system_id.to_string();
        let saved = self
            .system_focus
            .iter()
            .find(|f| f.system_id == system_id)
            .filter(|f| !f.path_stack.is_empty() && f.selected_at_level.len() == f.path_stack.len())
            .cloned();
        if let Some(focus) = saved {
            self.path_stack = focus.path_stack;
            self.selected_at_level = focus.selected_at_level;
            self.list_top_at_level = focus.list_top_at_level;
            self.list_top_at_level.truncate(self.path_stack.len());
            true
        } else {
            self.path_stack = vec![String::new()];
            self.selected_at_level = vec![String::new()];
            self.list_top_at_level.clear();
            false
        }
    }

    /// The remembered position for `system_id` led nowhere (its folder is
    /// gone): forget it and start that system at its root.
    pub fn forget_system_focus(&mut self, system_id: &str) {
        self.system_focus.retain(|f| f.system_id != system_id);
        if self.system_id == system_id {
            self.path_stack = vec![String::new()];
            self.selected_at_level = vec![String::new()];
            self.list_top_at_level.clear();
        }
    }
}

/// Recently-played selection state. The list itself is owned by Core
/// (`media.history`); we just remember which entry the user was on so
/// a kill-resume keeps focus.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RecentsState {
    pub selected_path: String,
    pub list_top: Option<usize>,
}

/// Favorite-games selection state. The list itself is owned by Core
/// (`media.search` with `user:favorite`); we just remember focus.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct FavoritesState {
    pub selected_path: String,
    pub list_top: Option<usize>,
}

/// The list a list screen shows: `favorite` (also when empty, as every
/// state file before the other lists was), `liked`, `playlater` or
/// `disliked`, the value of the list's `user` tag.
pub const LIST_FAVORITE: &str = "favorite";

/// The built-in lists after Favorites, which keeps its older sections
/// (`favorites`, `favorite_systems`). Every list's order and grouping are
/// in the config, not here.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ListsState {
    /// The list on the list screens. Empty reads as Favorites.
    pub active: String,
    pub liked: UserListState,
    pub play_later: UserListState,
    pub disliked: UserListState,
}

/// One list's focus on both of its screens, its order and its grouping.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct UserListState {
    pub selected_path: String,
    pub list_top: Option<usize>,
    /// `name`, `added` or empty for the list's default order. A durable
    /// preference: it lives in `frontend.toml` (`<list>_sort`), which
    /// survives a power cycle on `MiSTer`, and is never written here.
    #[serde(skip)]
    pub sort: String,
    /// `system`, `publisher`, `developer`, `genre`, `year`, `none` or
    /// empty for none. Kept in `frontend.toml` (`<list>_grouping`) like
    /// `sort`.
    #[serde(skip)]
    pub grouping: String,
    /// The system focused on the list's systems screen, which is also the
    /// system a grouped list was entered for.
    pub system_id: String,
    pub systems_list_top: Option<usize>,
    /// The group focused on the list's groups screen, which is also the
    /// group a list grouped by a tag was entered for, as a
    /// `zaparoo_app::list_groups::GroupKey` token (`publisher:capcom`,
    /// `untagged:publisher`).
    pub group: String,
    pub groups_list_top: Option<usize>,
}

/// Searches kept for the Search screen's recent list.
pub const MAX_RECENT_SEARCHES: usize = 10;

/// The Search screen: the search being edited or shown, where its results
/// were left, and the recent searches.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "SearchStateRepr")]
pub struct SearchState {
    pub query: String,
    /// Empty searches every system. The Search screen picks at most one; a
    /// saved search's Hub tile can name several.
    pub systems: Vec<String>,
    /// `type:value` tags: from the Search screen one value per type plain,
    /// or several each with `~` (any of them); as written from a saved
    /// search's Hub tile.
    pub tags: Vec<String>,
    /// True when "Search here" opened the search, which fixes its scope
    /// and returns to where it was opened on Back.
    pub scoped: bool,
    /// What a scoped search is limited to, as a `SEARCH_SCOPE_*` token:
    /// the system on a browse screen, a category of systems, or the
    /// favorites. Empty when not scoped.
    pub scope_kind: String,
    /// The category a category scope covers.
    pub scope_category: String,
    /// The folder a browse scope is limited to; empty at a system's top
    /// level.
    pub scope_path: String,
    /// The folder's display name, for the scope row.
    pub scope_name: String,
    pub selected_path: String,
    pub list_top: Option<usize>,
    /// True when a Hub tile opened the search, so Back from the results
    /// returns to the Hub and the tags are sent as the tile wrote them.
    pub from_hub: bool,
    /// Most recent first. After the plain values, because TOML writes
    /// arrays of tables after them.
    pub recent: Vec<RecentSearch>,
}

/// One remembered search.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "RecentSearchRepr")]
pub struct RecentSearch {
    pub query: String,
    pub systems: Vec<String>,
    pub tags: Vec<String>,
}

/// `SearchState` as a state file holds it, including the single
/// `system_id` written before a search could cover several systems.
#[derive(Default, Deserialize)]
#[serde(default)]
struct SearchStateRepr {
    query: String,
    system_id: String,
    systems: Vec<String>,
    tags: Vec<String>,
    scoped: bool,
    scope_kind: String,
    scope_category: String,
    scope_path: String,
    scope_name: String,
    selected_path: String,
    list_top: Option<usize>,
    from_hub: bool,
    recent: Vec<RecentSearch>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct RecentSearchRepr {
    query: String,
    system_id: String,
    systems: Vec<String>,
    tags: Vec<String>,
}

/// The systems of a search read from disk: the list, or the one legacy
/// `system_id` when the file predates it.
fn systems_from_disk(systems: Vec<String>, system_id: String) -> Vec<String> {
    if systems.is_empty() && !system_id.is_empty() {
        vec![system_id]
    } else {
        systems
    }
}

/// "Search here" on a system's games, limited to it and maybe a folder.
pub const SEARCH_SCOPE_BROWSE: &str = "browse";
/// "Search here" on a category's systems.
pub const SEARCH_SCOPE_CATEGORY: &str = "category";
/// "Search here" on the favorites list, maybe within one system.
pub const SEARCH_SCOPE_FAVORITES: &str = "favorites";
/// "Search here" on the systems that hold favorites.
pub const SEARCH_SCOPE_FAVORITE_SYSTEMS: &str = "favorite_systems";
/// The same two for the other lists: `liked`, `liked_systems`, and so on.
pub const SEARCH_SCOPE_LISTS: [&str; 6] = [
    "liked",
    "liked_systems",
    "playlater",
    "playlater_systems",
    "disliked",
    "disliked_systems",
];

/// The scope a state file holds. A file written before there was more
/// than one kind only ever scoped a browse screen; a kind this build does
/// not know leaves the search unscoped.
fn scope_from_disk(scoped: bool, kind: String) -> (bool, String) {
    match kind.as_str() {
        _ if !scoped => (false, String::new()),
        "" => (true, SEARCH_SCOPE_BROWSE.to_string()),
        SEARCH_SCOPE_BROWSE
        | SEARCH_SCOPE_CATEGORY
        | SEARCH_SCOPE_FAVORITES
        | SEARCH_SCOPE_FAVORITE_SYSTEMS => (true, kind),
        other if SEARCH_SCOPE_LISTS.contains(&other) => (true, kind),
        _ => (false, String::new()),
    }
}

impl From<SearchStateRepr> for SearchState {
    fn from(repr: SearchStateRepr) -> Self {
        let (scoped, scope_kind) = scope_from_disk(repr.scoped, repr.scope_kind);
        Self {
            query: repr.query,
            systems: systems_from_disk(repr.systems, repr.system_id),
            tags: repr.tags,
            scoped,
            scope_kind,
            scope_category: repr.scope_category,
            scope_path: repr.scope_path,
            scope_name: repr.scope_name,
            selected_path: repr.selected_path,
            list_top: repr.list_top,
            from_hub: repr.from_hub,
            recent: repr.recent,
        }
    }
}

impl From<RecentSearchRepr> for RecentSearch {
    fn from(repr: RecentSearchRepr) -> Self {
        Self {
            query: repr.query,
            systems: systems_from_disk(repr.systems, repr.system_id),
            tags: repr.tags,
        }
    }
}

impl SearchState {
    /// Record the current search as the most recent one. A folder search
    /// is tied to where it was opened and is not recorded.
    pub fn remember(&mut self) {
        let query = self.query.trim();
        if self.scoped || (query.is_empty() && self.systems.is_empty() && self.tags.is_empty()) {
            return;
        }
        let recent = RecentSearch {
            query: query.to_string(),
            systems: self.systems.clone(),
            tags: self.tags.clone(),
        };
        self.recent.retain(|r| !r.matches(&recent));
        self.recent.insert(0, recent);
        self.recent.truncate(MAX_RECENT_SEARCHES);
    }

    /// Start an empty search, keeping the recent list.
    pub fn reset(&mut self) {
        *self = Self {
            recent: std::mem::take(&mut self.recent),
            ..Self::default()
        };
    }
}

impl RecentSearch {
    /// The same search however the query was cased or the systems and tags
    /// ordered.
    fn matches(&self, other: &Self) -> bool {
        let sorted = |values: &[String]| {
            let mut values = values.to_vec();
            values.sort();
            values
        };
        self.query.to_lowercase() == other.query.to_lowercase()
            && sorted(&self.systems) == sorted(&other.systems)
            && sorted(&self.tags) == sorted(&other.tags)
    }
}

/// Favorites grouped by a tag: the group its groups screen has focus on,
/// which is also the group the list was entered for (a
/// `zaparoo_app::list_groups::GroupKey` token).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct FavoriteGroupsState {
    pub selected_group: String,
    pub list_top: Option<usize>,
}

/// Favorite-systems selection state. Mirrors `FavoritesState` but stays
/// separate so the favorite-systems screen can resume independently.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct FavoriteSystemsState {
    pub selected_path: String,
    pub list_top: Option<usize>,
}

/// Per-frontend Settings selections. `resolution` is `"WxH"` (e.g.
/// `"1920x1080"`); empty means Automatic and removes explicit `[video]`
/// dimensions from `frontend.toml`.
/// `language` mirrors `[general].language` in `frontend.toml` so the UI
/// settings snapshot stays coherent with the config-backed startup path.
/// `clock_format` is `auto`, `12h`, `24h`, or `off`; `auto` follows the
/// effective UI locale, and `off` hides the header clock.
#[allow(
    clippy::struct_excessive_bools,
    reason = "flat settings mirror; each bool is an independent user-visible toggle"
)]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SettingsState {
    pub resolution: String,
    pub language: String,
    #[serde(default = "default_clock_format")]
    pub clock_format: String,
    #[serde(default = "default_interface_profile")]
    pub interface_profile: String,
    #[serde(default = "default_orientation")]
    pub orientation: String,
    /// While the interface is rotated, arcade lists show only the games
    /// Core tags as vertical.
    #[serde(default = "default_vertical_games_only")]
    pub vertical_games_only: bool,
    // Round 10: split into `systems_browse_layout`/`games_browse_layout`
    // below. Kept (not removed) purely so an existing user's pre-round-10
    // `state.toml` still deserializes and its value can seed both new
    // fields once -- see `migrate_browse_layout`. No longer written by
    // any setter; a fresh install never populates it.
    #[serde(default = "default_browse_layout")]
    pub browse_layout: String,
    #[serde(default = "default_browse_layout")]
    pub systems_browse_layout: String,
    #[serde(default = "default_browse_layout")]
    pub games_browse_layout: String,
    #[serde(default = "default_favorites_grouping")]
    pub favorites_grouping: String,
    #[serde(default = "default_system_logo_style")]
    pub system_logo_style: String,
    #[serde(default = "default_color_scheme")]
    pub color_scheme: String,
    /// How strongly the preset's accent shows in resting chrome and surfaces
    /// — `subtle` (the shipped look) or `vivid`. Only ambient accent scales;
    /// focus, selection, the favorite marker and the logo ramps are fixed.
    /// See `zaparoo_app::palette`.
    #[serde(default = "default_color_intensity")]
    pub color_intensity: String,
    /// Which of Core's scrapers metadata imports run with. Persisted so the
    /// choice made in the metadata setup modal is the one every later "Get
    /// metadata" action uses: those used to hardcode `gamelist.xml`, which
    /// silently reverted the user's pick on every context-menu scrape.
    /// Not validated against a fixed list: Core reports its scrapers at
    /// runtime, so a stale id is reconciled by the modal against the
    /// scraper list Core returns instead.
    #[serde(default = "default_metadata_scraper")]
    pub metadata_scraper: String,
    #[serde(default = "default_button_layout")]
    pub button_layout: String,
    #[serde(default = "default_mouse_enabled")]
    pub mouse_enabled: bool,
    #[serde(default)]
    pub reduce_motion: bool,
    /// How loud the menu sounds are: `off`, `quiet`, `normal` or `loud`.
    #[serde(default = "default_menu_sounds")]
    pub menu_sounds: String,
    /// The menus are read aloud by a voice of our own or the host's.
    #[serde(default)]
    pub screen_reader: bool,
    /// How fast: `slow`, `normal`, `fast`, `faster` or `fastest`.
    #[serde(default = "default_speech_level")]
    pub speech_speed: String,
    /// How high: `low`, `normal` or `high`.
    #[serde(default = "default_speech_level")]
    pub speech_pitch: String,
    /// How loud: `quiet`, `normal` or `loud`.
    #[serde(default = "default_speech_level")]
    pub speech_volume: String,
    /// How much is said: `full` or `short`.
    #[serde(default = "default_speech_detail")]
    pub speech_detail: String,
    /// Open on "Who is playing?" at a fresh start (a power-on on `MiSTer`,
    /// every start on desktop). A state file from before the setting
    /// existed reads as off.
    #[serde(default)]
    pub choose_profile_at_startup: bool,
    /// The Menu chip row above 240p. Off, the Menu button opens the Menu
    /// list at every tier. A state file from before the setting existed
    /// keeps the row.
    #[serde(default = "default_show_menu_row")]
    pub show_menu_row: bool,
    /// The help bar along the bottom of every screen. Off, it is hidden and
    /// the screens take its height back. A state file from before the
    /// setting existed keeps the bar.
    #[serde(default = "default_show_help_bar")]
    pub show_help_bar: bool,
    /// The custom background: an image file, or a folder to pick a random
    /// image from once per power cycle. Empty is none.
    #[serde(default)]
    pub background_image: String,
    /// Which art the focused game in a game list puts behind the screen:
    /// `off`, or one of Core's image types (see
    /// `zaparoo_app::background::GAME_BACKGROUND_TYPES`).
    #[serde(default = "default_game_background")]
    pub game_background: String,
    /// Background blur, 0 to 100 percent.
    #[serde(default = "default_background_blur")]
    pub background_blur: i32,
    /// Background dimming, in steps relative to the readable level: 0 is
    /// readable, negative is lighter, positive darker.
    #[serde(default)]
    pub background_dim: i32,
    /// The browse list card over a background image: `glass` or `solid`.
    #[serde(default = "default_background_list_style")]
    pub background_list_style: String,
    /// The header logo: `zaparoo`, `custom` (the image in
    /// `header_logo_image`) or `none`. Anything else reads as `zaparoo`.
    #[serde(default = "default_header_logo")]
    pub header_logo: String,
    /// The image file the `custom` header logo shows. Empty is none.
    #[serde(default)]
    pub header_logo_image: String,
    /// What shows at startup and after a game: `hub`, `insert-card` or
    /// `blank`. Anything else reads as `hub`.
    #[serde(default = "default_start_screen")]
    pub start_screen: String,
    #[serde(default)]
    pub debug_logging: bool,
    #[serde(default = "default_screensaver_timeout")]
    pub screensaver_timeout: String,
    /// The screensaver style (`zaparoo_app::screensaver::STYLES`).
    /// Anything unknown (empty included) reads as `random`.
    #[serde(default = "default_screensaver_style")]
    pub screensaver_style: String,
    /// What the Bouncing style bounces: `logo`, `clock` or `recent-game`.
    /// Empty (never chosen) reads as `logo`; the first load turns it into
    /// `clock` where the header logo was already hidden.
    #[serde(default)]
    pub screensaver_bouncing: String,
    /// Which games the art styles draw from: `library` (random games from
    /// the whole library) or `played`. Anything else reads as `library`.
    #[serde(default = "default_screensaver_games")]
    pub screensaver_games: String,
    /// The Artwork slideshow's art: `mixed` or one image type
    /// (`zaparoo_app::screensaver::ARTWORKS`). Anything else reads as
    /// `mixed`.
    #[serde(default = "default_screensaver_artwork")]
    pub screensaver_artwork: String,
    #[serde(default = "default_media_image_type")]
    pub media_image_type: String,
    /// When true, hidden systems and categories reappear in the browse UI
    /// dimmed with a "Hidden" badge and the options menu offers "Unhide".
    #[serde(default)]
    pub show_hidden: bool,
    /// When true, game items display their original filename (without the
    /// extension) instead of Core's cleaned display name, everywhere a game
    /// name is shown.
    #[serde(default)]
    pub show_original_filenames: bool,
    /// The short region, revision and other tags after a game's name. A
    /// state file from before the setting existed keeps them.
    #[serde(default = "default_show_tags")]
    pub show_tags: bool,
    /// What Left and Right do in the detailed list: `"page"` turns a page as
    /// L and R do, `"image"` steps the detail pane through the game's images.
    #[serde(default = "default_list_left_right")]
    pub list_left_right: String,
    /// Which side of the landscape detailed list the detail pane takes:
    /// `"right"` (default) or `"left"`.
    #[serde(default = "default_detail_pane_side")]
    pub detail_pane_side: String,
    /// Where a rotated screen's detailed list puts its detail pane:
    /// `"below"` the rows (default), or beside them on the `"right"` or
    /// `"left"`.
    #[serde(default = "default_detail_pane_side_portrait")]
    pub detail_pane_side_portrait: String,
    /// How big the Hub's tiles are, and so how many a page holds:
    /// `"small"`, `"medium"` (default) or `"large"`
    /// (`zaparoo_app::sizing::TileSize`).
    #[serde(default = "default_tile_size")]
    pub hub_tile_size: String,
    /// How big the tiles of the system and game grids are, in the same
    /// three sizes.
    #[serde(default = "default_tile_size")]
    pub grid_tile_size: String,
    /// When true, flips which physical button accepts vs cancels at the
    /// key->action dispatch seam (see the frontend's `input.rs`),
    /// compensating for a misconfigured OK/Cancel swap in `Main_MiSTer`'s own
    /// OSD without the user having to fix it there. Never applies while the
    /// keyboard is the active input source: Enter/Escape are fixed keys. The
    /// help-bar glyphs flip in lockstep via `zaparoo_app::buttons::resolve`.
    #[serde(default)]
    pub swap_confirm_cancel: bool,
    /// When true, flips which physical button opens Options vs View at the
    /// same key->action dispatch seam (see the frontend's `input.rs`). A
    /// controller whose X/Y (or equivalent) mapping is backwards is common
    /// enough that this is usually the actual fix, independent of the
    /// confirm/cancel swap above. Never applies while the keyboard is the
    /// active input source: Tab/Space are fixed keys. The help-bar glyphs
    /// flip in lockstep.
    #[serde(default)]
    pub swap_options_view: bool,
    /// Region variant for system names and logos. `"auto"` (default) derives
    /// the region from the effective UI locale: `en` → US, `ja` → JP, all
    /// others → EU. Explicit values are `"us"`, `"eu"`, `"jp"`.
    #[serde(default = "default_region")]
    pub region: String,
    /// `MiSTer` only: system names from Main's `/media/fat/names.txt`
    /// where it has one, ahead of the regional names. Off by default.
    #[serde(default)]
    pub mister_names: bool,
    /// Native CRT video standard: `"ntsc"` (352x240@60), `"pal"`
    /// (352x288@50), or `"480i"` (720x480@60i). Restart-applied; only
    /// meaningful when the frontend runs with `--crt`.
    #[serde(default = "default_crt_video_standard")]
    pub crt_video_standard: String,
    /// Shape of the CRT's screen: `"4:3"`, or `"16:9"` for the 468-pixel
    /// rasters. 480i has no wide raster and ignores it.
    #[serde(default = "default_crt_aspect")]
    pub crt_aspect: String,
    /// Native CRT centering trims in pixels/lines, within the Menu
    /// fork core's honored ranges (-8..=8 horizontal, -8..=2 vertical).
    #[serde(default)]
    pub crt_h_offset: i32,
    #[serde(default)]
    pub crt_v_offset: i32,
    /// Analog H size (width stretch) in the Menu fork core's honored
    /// range (-8..=2, 1/64-pixel-period steps, 0 = unity).
    #[serde(default)]
    pub crt_h_size: i32,
    /// Room added to each side of the CRT safe area (`config::CrtMargins`).
    #[serde(default)]
    pub crt_margin_h: i32,
    #[serde(default)]
    pub crt_margin_v: i32,
    /// The music player's visualizer over the art box, drawn from Core's
    /// level feed where Core has one.
    #[serde(default = "default_music_visualizer")]
    pub music_visualizer: bool,
    /// The visualizer's look (`zaparoo_app::music::VisualizerStyle`):
    /// `bars` or `mirror`. Anything unknown reads as `bars`.
    #[serde(default = "default_music_visualizer_style")]
    pub music_visualizer_style: String,
    /// The playing track's name in the CRT header's status row, while the
    /// row has nothing else to say.
    #[serde(default = "default_music_track_name")]
    pub music_track_name: bool,
}

impl Default for SettingsState {
    fn default() -> Self {
        Self {
            resolution: String::new(),
            language: String::new(),
            clock_format: default_clock_format(),
            interface_profile: default_interface_profile(),
            orientation: default_orientation(),
            vertical_games_only: default_vertical_games_only(),
            browse_layout: default_browse_layout(),
            systems_browse_layout: default_browse_layout(),
            games_browse_layout: default_browse_layout(),
            favorites_grouping: default_favorites_grouping(),
            system_logo_style: default_system_logo_style(),
            color_scheme: default_color_scheme(),
            color_intensity: default_color_intensity(),
            metadata_scraper: default_metadata_scraper(),
            button_layout: default_button_layout(),
            mouse_enabled: default_mouse_enabled(),
            reduce_motion: false,
            menu_sounds: default_menu_sounds(),
            screen_reader: false,
            speech_speed: default_speech_level(),
            speech_pitch: default_speech_level(),
            speech_volume: default_speech_level(),
            speech_detail: default_speech_detail(),
            choose_profile_at_startup: false,
            show_menu_row: default_show_menu_row(),
            show_help_bar: default_show_help_bar(),
            background_image: String::new(),
            game_background: default_game_background(),
            background_blur: default_background_blur(),
            background_dim: 0,
            background_list_style: default_background_list_style(),
            header_logo: default_header_logo(),
            header_logo_image: String::new(),
            start_screen: default_start_screen(),
            debug_logging: false,
            screensaver_timeout: default_screensaver_timeout(),
            screensaver_style: default_screensaver_style(),
            screensaver_bouncing: String::new(),
            screensaver_games: default_screensaver_games(),
            screensaver_artwork: default_screensaver_artwork(),
            media_image_type: default_media_image_type(),
            show_hidden: false,
            show_original_filenames: false,
            show_tags: default_show_tags(),
            list_left_right: default_list_left_right(),
            detail_pane_side: default_detail_pane_side(),
            detail_pane_side_portrait: default_detail_pane_side_portrait(),
            hub_tile_size: default_tile_size(),
            grid_tile_size: default_tile_size(),
            swap_confirm_cancel: false,
            swap_options_view: false,
            region: default_region(),
            mister_names: false,
            crt_video_standard: default_crt_video_standard(),
            crt_aspect: default_crt_aspect(),
            crt_h_offset: 0,
            crt_v_offset: 0,
            crt_h_size: 0,
            crt_margin_h: 0,
            crt_margin_v: 0,
            music_visualizer: default_music_visualizer(),
            music_visualizer_style: default_music_visualizer_style(),
            music_track_name: default_music_track_name(),
        }
    }
}

fn default_music_visualizer() -> bool {
    true
}

fn default_music_track_name() -> bool {
    true
}

fn default_music_visualizer_style() -> String {
    "bars".into()
}

fn default_interface_profile() -> String {
    "device".into()
}

fn default_region() -> String {
    "auto".into()
}

fn default_crt_aspect() -> String {
    "4:3".into()
}

fn default_crt_video_standard() -> String {
    "ntsc".into()
}

fn default_clock_format() -> String {
    "auto".into()
}

fn default_orientation() -> String {
    "horizontal".into()
}

fn default_vertical_games_only() -> bool {
    true
}

fn default_browse_layout() -> String {
    "grid".into()
}

fn default_favorites_grouping() -> String {
    "none".into()
}

/// The start screen token for state saved before the setting existed.
fn default_start_screen() -> String {
    "hub".into()
}

/// The header logo token for state saved before the setting existed.
fn default_header_logo() -> String {
    "zaparoo".into()
}

fn default_system_logo_style() -> String {
    "tinted".into()
}

fn default_color_scheme() -> String {
    "zaparoo-dark".into()
}

/// The default color intensity. Deliberately the shipped look, so
/// an existing install's appearance is unchanged by the upgrade that adds
/// this key.
fn default_color_intensity() -> String {
    "subtle".into()
}

fn default_menu_sounds() -> String {
    "normal".into()
}

fn default_speech_level() -> String {
    "normal".into()
}

fn default_speech_detail() -> String {
    "full".into()
}

/// Core ships this scraper in-tree and it supports every system, so it stays
/// the fallback whenever nothing has been chosen yet.
fn default_metadata_scraper() -> String {
    "gamelist.xml".into()
}

fn default_button_layout() -> String {
    // Auto-detect the connected controller's family from the controller
    // report. `zaparoo_app::buttons::resolve` treats any value that is not
    // a `style_x` id (the old single-letter ids and the older platform
    // aliases included) as `auto`, so this default only applies to
    // brand-new state files.
    "auto".into()
}

fn default_mouse_enabled() -> bool {
    true
}

fn default_show_menu_row() -> bool {
    true
}

fn default_show_tags() -> bool {
    true
}

fn default_list_left_right() -> String {
    "page".into()
}

fn default_detail_pane_side() -> String {
    "right".into()
}

fn default_detail_pane_side_portrait() -> String {
    "below".into()
}

fn default_tile_size() -> String {
    "medium".into()
}

fn default_show_help_bar() -> bool {
    true
}

fn default_game_background() -> String {
    "off".into()
}

fn default_background_blur() -> i32 {
    50
}

fn default_background_list_style() -> String {
    "glass".into()
}

fn default_screensaver_timeout() -> String {
    "300".into()
}

fn default_screensaver_style() -> String {
    "random".into()
}

fn default_screensaver_games() -> String {
    "library".into()
}

fn default_screensaver_artwork() -> String {
    "mixed".into()
}

fn default_media_image_type() -> String {
    "auto".into()
}

pub fn load() -> PersistedState {
    load_from(&state_file_path())
}

/// Whether an earlier run left state to restore. False on the first start
/// after a boot wherever the state file lives in a temporary directory.
pub fn has_saved_state() -> bool {
    state_file_path().is_file()
}

/// When an earlier run last saved its state, if it did.
pub fn saved_at() -> Option<std::time::SystemTime> {
    std::fs::metadata(state_file_path())
        .and_then(|meta| meta.modified())
        .ok()
}

pub fn save(state: &PersistedState) {
    let started = std::time::Instant::now();
    save_to(&state_file_path(), state);
    let elapsed = started.elapsed();
    if elapsed > std::time::Duration::from_millis(16) {
        tracing::debug!(
            duration_us = elapsed.as_micros() as u64,
            "persisted state save exceeded frame budget"
        );
    }
}

fn load_from(path: &Path) -> PersistedState {
    let Ok(src) = std::fs::read_to_string(path) else {
        return PersistedState::default();
    };
    match toml::from_str(&src) {
        Ok(s) => migrate_browse_layout(s),
        Err(e) => {
            warn!("persist state parse error in {}: {e}", path.display());
            PersistedState::default()
        }
    }
}

/// One-time migration: an existing `state.toml` from before round 10 has
/// only the single `browse_layout` field, which the new
/// `systems_browse_layout`/`games_browse_layout` fields default away from
/// (both to `default_browse_layout()`, same as the legacy field's own
/// default). If the legacy field carries a real, non-default choice
/// (i.e. "list") while both new fields are still sitting at their
/// compiled default, seed both from it -- otherwise an existing user who
/// picked list view would silently reset to grid on upgrade. Only fires
/// once in practice: the first save after this runs writes real values
/// into both new fields, so `systems_browse_layout`/`games_browse_layout`
/// stop being "both still at default" on every later load. The
/// `frontend.toml` side of this same migration lives in
/// `config::settings_config_from_raw`.
fn migrate_browse_layout(mut state: PersistedState) -> PersistedState {
    let default = default_browse_layout();
    if state.settings.systems_browse_layout == default
        && state.settings.games_browse_layout == default
        && state.settings.browse_layout != default
    {
        let legacy = state.settings.browse_layout.clone();
        state.settings.systems_browse_layout.clone_from(&legacy);
        state.settings.games_browse_layout = legacy;
    }
    state
}

fn save_to(path: &Path, state: &PersistedState) {
    let serialized = match toml::to_string(state) {
        Ok(s) => s,
        Err(e) => {
            warn!("persist state serialisation failed: {e}");
            return;
        }
    };
    // Reprojection and repeated focus events can save the same snapshot.
    // Compare with disk, not a process cache: deleted or externally replaced
    // files must still be repaired. Changed state retains write-through sync.
    if std::fs::read_to_string(path).is_ok_and(|previous| previous == serialized) {
        return;
    }
    if let Some(parent) = path.parent() {
        if let Err(e) = std::fs::create_dir_all(parent) {
            warn!("could not create {}: {e}", parent.display());
            return;
        }
    }
    // Atomic replace: write to a unique sibling temp file, then rename. A
    // crash mid-write leaves the temp behind but never a torn state.toml.
    let tmp = tmp_sibling(path);
    match std::fs::File::create(&tmp).and_then(|mut f| {
        f.write_all(serialized.as_bytes())?;
        f.sync_all()?;
        Ok(())
    }) {
        Ok(()) => {}
        Err(e) => {
            warn!("persist state write to {} failed: {e}", tmp.display());
            let _ = std::fs::remove_file(&tmp);
            return;
        }
    }
    if let Err(e) = std::fs::rename(&tmp, path) {
        warn!(
            "persist state rename {} → {} failed: {e}",
            tmp.display(),
            path.display()
        );
        let _ = std::fs::remove_file(&tmp);
    }
}

fn tmp_sibling(path: &Path) -> PathBuf {
    // Per-process-and-thread suffix keeps concurrent writers from
    // clobbering each other's temp file and then racing on rename. The
    // final rename is still atomic; only the last one wins, which is the
    // desired semantics.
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
        load_from, save_to, CreditsState, DeckState, DecksState, DeviceSetupState,
        FavoriteGroupsState, FavoriteSystemsState, FavoritesState, FileBrowserState, GamesState,
        HubItemsState, HubState, HubTarget, ListsState, MusicState, PersistedState, RecentSearch,
        RecentsState, RenameState, SearchState, SettingsPageState, SettingsState, SystemFilter,
        SystemFocus, SystemsState, UserListState, MAX_RECENT_SEARCHES, MAX_SYSTEM_FILTERS,
        MAX_SYSTEM_FOCUS, SEARCH_SCOPE_BROWSE, SEARCH_SCOPE_FAVORITES,
    };
    use std::thread;

    #[test]
    fn detail_image_type_defaults_for_old_state_and_round_trips() {
        let old: PersistedState = toml::from_str("active_screen = 'games'").unwrap();
        assert_eq!(old.detail_image_type, "");
        let state = PersistedState {
            detail_image_type: "screenshot".into(),
            ..old
        };
        let decoded: PersistedState = toml::from_str(&toml::to_string(&state).unwrap()).unwrap();
        assert_eq!(decoded, state);
    }

    #[test]
    fn about_scroll_defaults_for_old_state_and_round_trips() {
        let old: PersistedState = toml::from_str("active_screen = 'about'").unwrap();
        assert_eq!(old.about_scroll_milli, 0);
        let state = PersistedState {
            about_scroll_milli: 1234,
            ..old
        };
        let decoded: PersistedState = toml::from_str(&toml::to_string(&state).unwrap()).unwrap();
        assert_eq!(decoded, state);
    }

    #[test]
    fn credits_state_defaults_for_old_state_and_round_trips() {
        let old: PersistedState = toml::from_str("active_screen = 'settings'").unwrap();
        assert_eq!(old.credits, CreditsState::default());
        let state = PersistedState {
            active_screen: "credits".into(),
            credits: CreditsState {
                selected: "serde".into(),
                list_top: Some(12),
                reading: true,
                scroll_milli: 400,
            },
            ..old
        };
        let decoded: PersistedState = toml::from_str(&toml::to_string(&state).unwrap()).unwrap();
        assert_eq!(decoded, state);
    }

    #[test]
    fn old_browse_state_keeps_selection_without_requiring_viewport_fields() {
        let old: PersistedState = toml::from_str(
            "active_screen = 'games'\n[systems]\nsystem_id = 'NES'\n[games]\nsystem_id = 'NES'\npath_stack = ['', '/nes']\nselected_at_level = ['/nes', '/nes/game.nes']\n[favorites]\nselected_path = '/nes/game.nes'\n[recents]\nselected_path = '/snes/game.sfc'\n[favorite_systems]\nselected_path = 'SNES'",
        ).unwrap();
        assert_eq!(old.systems.system_id, "NES");
        assert_eq!(old.games.selected_at_level[1], "/nes/game.nes");
        assert_eq!(old.favorites.selected_path, "/nes/game.nes");
        assert_eq!(old.recents.selected_path, "/snes/game.sfc");
        assert_eq!(old.favorite_systems.selected_path, "SNES");
        assert_eq!(old.systems.list_top, None);
        assert_eq!(old.favorites.list_top, None);
        assert_eq!(old.recents.list_top, None);
        assert_eq!(old.favorite_systems.list_top, None);
        assert_eq!(old.lists, ListsState::default());
        assert!(old.games.list_top_at_level.is_empty());
    }

    #[test]
    fn load_returns_default_on_missing_file() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("missing.toml");
        let state = load_from(&path);
        assert_eq!(state, PersistedState::default());
    }

    #[test]
    fn save_then_load_round_trips_all_sections() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("state.toml");
        let original = every_section();
        save_to(&path, &original);
        let loaded = load_from(&path);
        assert_eq!(loaded, original);
    }

    /// Every key `state.toml` may hold. On `MiSTer` the file is in `/tmp` and
    /// a power cycle wipes it, so it is for where the user is: screen,
    /// selection, scroll, focus, drafts, a browse filter. What the user
    /// chose (a setting, a list's sort or grouping, a layout) belongs in
    /// `frontend.toml` through `config`. Add a key here only if it is the
    /// first kind. `settings.*` is the one exception: a snapshot that
    /// `frontend.toml` overrides at startup.
    const APPROVED_STATE_KEYS: &[&str] = &[
        "about_scroll_milli",
        "active_screen",
        "credits.list_top",
        "credits.reading",
        "credits.scroll_milli",
        "credits.selected",
        "deck.deck_id",
        "deck.entered_from_hub",
        "deck.list_top",
        "deck.selected_item",
        "decks.list_top",
        "decks.selected_deck",
        // The setup page's own notes, only written on a host with folders
        // to give, whose storage keeps them.
        "detail_image_type",
        "device_setup.box_art_games",
        "device_setup.covers",
        "device_setup.covers_owed",
        "device_setup.folder_scan_owed",
        "device_setup.playtime_was_on",
        "device_setup.seen",
        "favorite_groups.list_top",
        "favorite_groups.selected_group",
        "favorite_systems.list_top",
        "favorite_systems.selected_path",
        "favorites.list_top",
        "favorites.selected_path",
        "file_browser.deck_id",
        "file_browser.dir",
        "file_browser.header_logo",
        "file_browser.mode",
        "file_browser.selected",
        "file_browser.target.hub_index",
        "file_browser.target.identity",
        "games.entered_from_hub",
        "games.filters[].system_id",
        "games.filters[].tags",
        "games.list_top_at_level",
        "games.live",
        "games.path_stack",
        "games.selected_at_level",
        "games.system_focus[].list_top_at_level",
        "games.system_focus[].path_stack",
        "games.system_focus[].selected_at_level",
        "games.system_focus[].system_id",
        "games.system_id",
        "hub.category",
        "hub.selected_action",
        "hub.selected_item",
        "hub.selected_row",
        "hub_items.list_top",
        "hub_items.page",
        "hub_items.selected",
        "lists.active",
        "lists.disliked.group",
        "lists.disliked.groups_list_top",
        "lists.disliked.selected_path",
        "lists.disliked.system_id",
        "lists.liked.group",
        "lists.liked.groups_list_top",
        "lists.liked.list_top",
        "lists.liked.selected_path",
        "lists.liked.system_id",
        "lists.liked.systems_list_top",
        "lists.play_later.group",
        "lists.play_later.groups_list_top",
        "lists.play_later.list_top",
        "lists.play_later.selected_path",
        "lists.play_later.system_id",
        "music.control",
        "music.entered_from_hub",
        "music.library_list_top_at_level",
        "music.library_path_stack",
        "music.library_selected_at_level",
        "music.page",
        "music.playlist_index",
        "music.playlist_item",
        "recents.list_top",
        "recents.selected_path",
        "recommended.list_top",
        "recommended.selected_path",
        "rename.caret",
        "rename.deck_id",
        "rename.deck_path",
        "rename.deck_system",
        "rename.draft",
        "rename.purpose",
        "rename.target.hub_index",
        "rename.target.identity",
        "search.from_hub",
        "search.list_top",
        "search.query",
        "search.recent[].query",
        "search.recent[].systems",
        "search.recent[].tags",
        "search.scope_category",
        "search.scope_kind",
        "search.scope_name",
        "search.scope_path",
        "search.scoped",
        "search.selected_path",
        "search.systems",
        "search.tags",
        "settings_page.page",
        "settings_page.row",
        "systems.list_top",
        "systems.system_id",
        "top_played.group",
        "top_played.groups_list_top",
        "top_played.list_top",
        "top_played.selected_path",
        "top_played.system_id",
        "top_played.systems_list_top",
    ];

    /// Every key path in a TOML table: `section.key`, with `[]` for an
    /// array of tables.
    fn key_paths(table: &toml::Table, prefix: &str, out: &mut Vec<String>) {
        for (key, value) in table {
            let path = if prefix.is_empty() {
                key.clone()
            } else {
                format!("{prefix}.{key}")
            };
            match value {
                toml::Value::Table(inner) => key_paths(inner, &path, out),
                toml::Value::Array(items) if items.first().is_some_and(toml::Value::is_table) => {
                    let path = format!("{path}[]");
                    for item in items {
                        if let toml::Value::Table(inner) = item {
                            key_paths(inner, &path, out);
                        }
                    }
                }
                _ => out.push(path),
            }
        }
    }

    #[test]
    fn state_file_keys_are_approved() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("state.toml");
        save_to(&path, &every_section());
        let text = std::fs::read_to_string(&path).expect("read state");
        let mut keys = Vec::new();
        key_paths(&text.parse().expect("parse state"), "", &mut keys);
        keys.sort();
        keys.dedup();
        let unapproved: Vec<&String> = keys
            .iter()
            .filter(|key| !key.starts_with("settings."))
            .filter(|key| !APPROVED_STATE_KEYS.contains(&key.as_str()))
            .collect();
        assert!(
            unapproved.is_empty(),
            "state.toml gained keys {unapproved:#?}. It is wiped on a MiSTer power cycle: \\
             keep a user's choice in frontend.toml (zaparoo_core::config) instead, or add \\
             the key to APPROVED_STATE_KEYS if it is where the user is (AGENTS.md)."
        );
    }

    /// A state with every section and field filled. Fill a new field here,
    /// an `Option` with `Some`: a `None` is not written, so
    /// `state_file_keys_are_approved` could not see it.
    #[allow(
        clippy::too_many_lines,
        reason = "one fixture fills every persisted section"
    )]
    fn every_section() -> PersistedState {
        PersistedState {
            about_scroll_milli: 1234,
            detail_image_type: "screenshot".into(),
            device_setup: DeviceSetupState {
                playtime_was_on: true,
                folder_scan_owed: true,
                box_art_games: 12,
                covers: "libretro-thumbnails".into(),
                covers_owed: true,
                seen: vec!["folder:ROMs".into()],
            },
            active_screen: "games".into(),
            hub_items: HubItemsState {
                page: "settings".into(),
                selected: "setting:pageOnline".into(),
                list_top: Some(1),
            },
            hub: HubState {
                category: "Console".into(),
                selected_row: 1,
                selected_action: "settings".into(),
                selected_item: "action:settings".into(),
                deck_filter: String::new(),
            },
            systems: SystemsState {
                system_id: "NES".into(),
                list_top: Some(7),
            },
            games: GamesState {
                system_id: "NES".into(),
                path_stack: vec![String::new(), "/roms/nes/mario".into()],
                selected_at_level: vec!["/roms/nes/mario".into(), "/roms/nes/mario/smb.nes".into()],
                list_top_at_level: vec![4, 9],
                entered_from_hub: true,
                live: true,
                system_focus: vec![SystemFocus {
                    system_id: "SNES".into(),
                    path_stack: vec![String::new(), "/roms/snes/rpg".into()],
                    selected_at_level: vec![
                        "/roms/snes/rpg".into(),
                        "/roms/snes/rpg/zelda.sfc".into(),
                    ],
                    list_top_at_level: vec![0, 2],
                }],
                filters: vec![SystemFilter {
                    system_id: "SNES".into(),
                    tags: vec!["genre:rpg".into(), "region:us".into()],
                }],
            },
            recents: RecentsState {
                selected_path: "/roms/nes/mario/smb.nes".into(),
                list_top: Some(3),
            },
            favorites: FavoritesState {
                selected_path: "/roms/nes/zelda.nes".into(),
                list_top: Some(5),
            },
            favorite_systems: FavoriteSystemsState {
                selected_path: "NES".into(),
                list_top: Some(2),
            },
            favorite_groups: FavoriteGroupsState {
                selected_group: "publisher:capcom".into(),
                list_top: Some(1),
            },
            lists: ListsState {
                active: "playlater".into(),
                liked: UserListState {
                    selected_path: "/roms/snes/mario.sfc".into(),
                    list_top: Some(4),
                    system_id: "SNES".into(),
                    systems_list_top: Some(1),
                    group: "genre:action".into(),
                    groups_list_top: Some(2),
                    ..UserListState::default()
                },
                play_later: UserListState {
                    list_top: Some(7),
                    group: "untagged:publisher".into(),
                    groups_list_top: Some(3),
                    ..UserListState::default()
                },
                disliked: UserListState {
                    group: "year:1991".into(),
                    groups_list_top: Some(0),
                    ..UserListState::default()
                },
            },
            search: SearchState {
                query: "mario".into(),
                systems: vec!["NES".into(), "SNES".into()],
                tags: vec!["genre:platformer".into()],
                scoped: false,
                scope_kind: String::new(),
                scope_category: String::new(),
                scope_path: String::new(),
                scope_name: String::new(),
                selected_path: "/roms/nes/mario/smb.nes".into(),
                list_top: Some(1),
                from_hub: true,
                recent: vec![RecentSearch {
                    query: "zelda".into(),
                    systems: vec!["SNES".into()],
                    tags: Vec::new(),
                }],
            },
            settings_page: SettingsPageState {
                page: "readers".into(),
                row: "readerTypes".into(),
            },
            settings: SettingsState {
                resolution: "1920x1080".into(),
                language: "it_IT".into(),
                clock_format: "24h".into(),
                interface_profile: "handheld".into(),
                orientation: "cw".into(),
                vertical_games_only: false,
                browse_layout: "list".into(),
                systems_browse_layout: "list".into(),
                games_browse_layout: "grid".into(),
                favorites_grouping: "system".into(),
                system_logo_style: "color".into(),
                color_scheme: "classic-purple".into(),
                color_intensity: "subtle".into(),
                metadata_scraper: "gamelist.xml".into(),
                button_layout: "b".into(),
                mouse_enabled: false,
                reduce_motion: true,
                menu_sounds: "quiet".into(),
                screen_reader: true,
                speech_speed: "fast".into(),
                speech_pitch: "high".into(),
                speech_volume: "loud".into(),
                speech_detail: "short".into(),
                choose_profile_at_startup: true,
                show_menu_row: true,
                show_help_bar: true,
                background_image: "/media/fat/Wallpapers".into(),
                game_background: "screenshot".into(),
                background_blur: 40,
                background_dim: -2,
                background_list_style: "solid".into(),
                header_logo: "custom".into(),
                header_logo_image: "/media/fat/logo.png".into(),
                start_screen: "blank".into(),
                debug_logging: true,
                screensaver_timeout: "300".into(),
                screensaver_style: "maze".into(),
                screensaver_bouncing: "clock".into(),
                screensaver_games: "played".into(),
                screensaver_artwork: "fanart".into(),
                media_image_type: "auto".into(),
                show_hidden: true,
                show_original_filenames: true,
                show_tags: false,
                list_left_right: "image".into(),
                detail_pane_side: "left".into(),
                detail_pane_side_portrait: "right".into(),
                hub_tile_size: "small".into(),
                grid_tile_size: "large".into(),
                swap_confirm_cancel: true,
                swap_options_view: true,
                region: "us".into(),
                mister_names: true,
                crt_video_standard: "pal".into(),
                crt_aspect: "16:9".into(),
                crt_h_offset: -3,
                crt_v_offset: 2,
                crt_h_size: -5,
                crt_margin_h: 7,
                crt_margin_v: -4,
                music_visualizer: false,
                music_visualizer_style: "mirror".into(),
                music_track_name: false,
            },
            rename: RenameState {
                target: HubTarget {
                    hub_index: 2,
                    identity: "action:settings".into(),
                },
                purpose: "new_deck".into(),
                deck_system: "SNES".into(),
                deck_path: "/snes/mario.sfc".into(),
                deck_id: String::new(),
                draft: "Setup".into(),
                caret: 5,
            },
            file_browser: FileBrowserState {
                target: HubTarget {
                    hub_index: 2,
                    identity: "action:settings".into(),
                },
                mode: "images".into(),
                dir: "/media/fat".into(),
                selected: "art".into(),
                deck_id: "0k3v9x2rq7bm".into(),
                header_logo: false,
            },
            decks: DecksState {
                selected_deck: "0k3v9x2rq7bm".into(),
                list_top: Some(2),
            },
            deck: DeckState {
                deck_id: "0k3v9x2rq7bm".into(),
                selected_item: "#4".into(),
                list_top: Some(1),
                entered_from_hub: true,
            },
            top_played: UserListState {
                selected_path: "/games/snes/mario.sfc".into(),
                list_top: Some(3),
                system_id: "SNES".into(),
                systems_list_top: Some(1),
                group: "untagged:year".into(),
                groups_list_top: Some(4),
                ..UserListState::default()
            },
            recommended: RecentsState {
                selected_path: "/games/nes/contra.nes".into(),
                list_top: Some(4),
            },
            music: MusicState {
                page: "player".into(),
                control: "play-pause".into(),
                playlist_index: 2,
                playlist_item: "/music/a.mp3".into(),
                entered_from_hub: false,
                library_path_stack: vec!["/music".into()],
                library_selected_at_level: vec!["/music/a.mp3".into()],
                library_list_top_at_level: vec![0],
            },
            credits: CreditsState {
                selected: "tokio".into(),
                list_top: Some(3),
                reading: true,
                scroll_milli: 250,
            },
        }
    }

    #[test]
    fn list_order_and_grouping_stay_out_of_the_state_file() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("state.toml");
        let mut state = PersistedState::default();
        state.lists.liked.sort = "name".into();
        state.lists.liked.grouping = "system".into();
        state.lists.liked.selected_path = "/roms/snes/mario.sfc".into();
        state.top_played.grouping = "system".into();
        save_to(&path, &state);
        let text = std::fs::read_to_string(&path).expect("read state");
        let doc: toml::Table = text.parse().expect("parse state");
        let liked = doc["lists"]["liked"].as_table().expect("liked table");
        let top = doc["top_played"].as_table().expect("top played table");
        assert!(!liked.contains_key("sort") && !liked.contains_key("grouping"));
        assert!(!top.contains_key("grouping"));
        let loaded = load_from(&path);
        assert_eq!(loaded.lists.liked.selected_path, "/roms/snes/mario.sfc");
        assert_eq!(loaded.lists.liked.sort, "");
        assert_eq!(loaded.top_played.grouping, "");

        // A state file written before the move still loads its positions.
        std::fs::write(
            &path,
            "[lists.liked]\nselected_path = \"/a.nes\"\nsort = \"name\"\ngrouping = \"system\"\n",
        )
        .expect("write old state");
        let loaded = load_from(&path);
        assert_eq!(loaded.lists.liked.selected_path, "/a.nes");
        assert_eq!(loaded.lists.liked.grouping, "");
    }

    #[test]
    #[cfg(unix)]
    fn identical_save_keeps_file_and_changed_save_replaces_it() {
        use std::os::unix::fs::MetadataExt;
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("state.toml");
        let mut state = PersistedState::default();
        save_to(&path, &state);
        // Keep the old inode alive so it cannot be reused by a replacement.
        let original = dir.path().join("original.toml");
        std::fs::hard_link(&path, &original).expect("retain original inode");
        let inode = std::fs::metadata(&path).expect("metadata").ino();
        save_to(&path, &state);
        assert_eq!(std::fs::metadata(&path).expect("metadata").ino(), inode);
        state.active_screen = "games".into();
        save_to(&path, &state);
        assert_ne!(std::fs::metadata(&path).expect("metadata").ino(), inode);
        assert_eq!(load_from(&path), state);
    }

    #[test]
    fn save_repairs_deleted_or_externally_modified_state() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("state.toml");
        let state = PersistedState {
            active_screen: "systems".into(),
            ..Default::default()
        };
        save_to(&path, &state);
        std::fs::remove_file(&path).expect("remove state");
        save_to(&path, &state);
        assert_eq!(load_from(&path), state);
        std::fs::write(&path, "active_screen = 'hub'\n").expect("external write");
        save_to(&path, &state);
        assert_eq!(load_from(&path), state);
    }

    #[test]
    fn new_settings_fields_default_on_old_state_file() {
        // Forward-compat: a state file written before newer settings fields were
        // added must load cleanly with defaults.
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("state.toml");
        let on_disk = r#"[hub]
category = "Console"

[systems]
system_id = "NES"

[settings]
resolution = "1920x1080"
"#;
        std::fs::write(&path, on_disk).expect("write");
        let state = load_from(&path);
        assert!(!state.settings.show_hidden);
        assert_eq!(state.settings.favorites_grouping, "none");
        assert_eq!(state.settings.color_scheme, "zaparoo-dark");
        assert_eq!(state.favorite_systems, FavoriteSystemsState::default());
        // reduce_motion absent from an older state file defaults to false.
        assert!(!state.settings.reduce_motion);
        // choose_profile_at_startup absent from an older state file is off.
        assert!(!state.settings.choose_profile_at_startup);
        // mister_names absent from an older state file defaults to false.
        assert!(!state.settings.mister_names);
        // swap_confirm_cancel absent from an older state file defaults to false.
        assert!(!state.settings.swap_confirm_cancel);
        // swap_options_view absent from an older state file defaults to false.
        assert!(!state.settings.swap_options_view);
        // entered_from_hub absent from an older state file defaults to
        // false — the ordinary Systems-entered back-routing behaviour.
        assert!(!state.games.entered_from_hub);
    }

    // Round 10: a pre-round-10 state file only ever has the single
    // `browse_layout` key. A user who had picked list view must not
    // silently reset to grid on upgrade -- both new fields seed from it.
    #[test]
    fn pre_round_10_browse_layout_seeds_both_new_fields() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("state.toml");
        let on_disk = r#"[settings]
browse_layout = "list"
"#;
        std::fs::write(&path, on_disk).expect("write");
        let state = load_from(&path);
        assert_eq!(state.settings.systems_browse_layout, "list");
        assert_eq!(state.settings.games_browse_layout, "list");
    }

    // A state file already carrying the new fields (post-migration, or a
    // user who genuinely wants different layouts per screen) must never
    // have the legacy field overwrite them.
    #[test]
    fn migration_never_overwrites_already_set_new_fields() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("state.toml");
        let on_disk = r#"[settings]
browse_layout = "list"
systems_browse_layout = "grid"
games_browse_layout = "list"
"#;
        std::fs::write(&path, on_disk).expect("write");
        let state = load_from(&path);
        assert_eq!(state.settings.systems_browse_layout, "grid");
        assert_eq!(state.settings.games_browse_layout, "list");
    }

    // A fresh install (no legacy key at all) must not migrate anything --
    // both new fields simply take their own compiled default.
    #[test]
    fn no_legacy_browse_layout_leaves_new_fields_at_default() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("state.toml");
        let on_disk = r#"[settings]
resolution = "1920x1080"
"#;
        std::fs::write(&path, on_disk).expect("write");
        let state = load_from(&path);
        assert_eq!(state.settings.systems_browse_layout, "grid");
        assert_eq!(state.settings.games_browse_layout, "grid");
    }

    #[test]
    fn load_from_malformed_toml_returns_default() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("state.toml");
        std::fs::write(&path, "this is = not [ valid toml").expect("write");
        let state = load_from(&path);
        assert_eq!(state, PersistedState::default());
    }

    #[test]
    fn save_creates_parent_directories() {
        let dir = tempfile::tempdir().expect("tempdir");
        let nested = dir.path().join("deeper").join("sub").join("state.toml");
        save_to(&nested, &PersistedState::default());
        assert!(nested.exists(), "state file was not created at {nested:?}");
    }

    #[test]
    fn save_is_atomic_under_concurrent_writes() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("state.toml");
        let handles: Vec<_> = (0..8)
            .map(|i| {
                let path = path.clone();
                thread::spawn(move || {
                    for j in 0..20 {
                        let state = PersistedState {
                            detail_image_type: "screenshot".into(),
                            about_scroll_milli: 0,
                            active_screen: format!("screen-{i}"),
                            hub: HubState {
                                category: format!("cat-{i}-{j}"),
                                selected_row: 0,
                                selected_action: String::new(),
                                selected_item: String::new(),
                                deck_filter: String::new(),
                            },
                            systems: SystemsState {
                                system_id: format!("sys-{i}-{j}"),
                                ..Default::default()
                            },
                            games: GamesState {
                                system_id: format!("sys-{i}-{j}"),
                                path_stack: vec![String::new()],
                                selected_at_level: vec![format!("/roms/{i}/{j}.rom")],
                                list_top_at_level: vec![0],
                                entered_from_hub: false,
                                live: false,
                                system_focus: Vec::new(),
                                filters: Vec::new(),
                            },
                            device_setup: DeviceSetupState::default(),
                            favorites: FavoritesState::default(),
                            favorite_systems: FavoriteSystemsState::default(),
                            favorite_groups: FavoriteGroupsState::default(),
                            lists: ListsState::default(),
                            recents: RecentsState::default(),
                            search: SearchState::default(),
                            settings: SettingsState::default(),
                            rename: RenameState::default(),
                            file_browser: FileBrowserState::default(),
                            decks: DecksState::default(),
                            deck: DeckState::default(),
                            top_played: UserListState::default(),
                            recommended: RecentsState::default(),
                            music: MusicState::default(),
                            hub_items: HubItemsState::default(),
                            credits: CreditsState::default(),
                            settings_page: SettingsPageState::default(),
                        };
                        save_to(&path, &state);
                    }
                })
            })
            .collect();
        for h in handles {
            h.join().expect("thread join");
        }
        let final_state = load_from(&path);
        assert!(final_state.active_screen.starts_with("screen-"));
        assert!(final_state.hub.category.starts_with("cat-"));
        assert!(final_state.systems.system_id.starts_with("sys-"));
    }

    #[test]
    fn empty_sections_deserialise_via_default() {
        // A file with only `active_screen` — every section should
        // populate from `Default`.
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("state.toml");
        std::fs::write(&path, "active_screen = \"hub\"\n").expect("write");
        let state = load_from(&path);
        assert_eq!(state.active_screen, "hub");
        assert_eq!(state.hub, HubState::default());
        assert_eq!(state.systems, SystemsState::default());
        assert_eq!(state.games, GamesState::default());
        assert_eq!(state.favorites, FavoritesState::default());
        assert_eq!(state.favorite_systems, FavoriteSystemsState::default());
        assert_eq!(state.recents, RecentsState::default());
        assert_eq!(state.settings, SettingsState::default());
    }

    // Round 6, item 7: a state.toml written by a build predating
    // `selected_item` still loads, with the field defaulting empty and the
    // legacy fields intact — this is exactly the shape
    // the Hub restore falls back on.
    #[test]
    fn hub_state_without_selected_item_falls_back_to_legacy_fields() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("state.toml");
        std::fs::write(
            &path,
            "[hub]\ncategory = \"Arcade\"\nselected_row = 1\nselected_action = \"favorites\"\n",
        )
        .expect("write");
        let state = load_from(&path);
        assert_eq!(state.hub.category, "Arcade");
        assert_eq!(state.hub.selected_row, 1);
        assert_eq!(state.hub.selected_action, "favorites");
        assert_eq!(state.hub.selected_item, "");
    }

    #[test]
    fn hub_state_round_trips_selected_item() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("state.toml");
        let mut state = PersistedState::default();
        state.hub.selected_item = "action:resume".into();
        save_to(&path, &state);
        let loaded = load_from(&path);
        assert_eq!(loaded.hub.selected_item, "action:resume");
    }

    #[test]
    fn missing_settings_fields_default_to_current_behavior() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("state.toml");
        std::fs::write(&path, "[settings]\nresolution = \"1920x1080\"\n").expect("write");
        let state = load_from(&path);
        assert_eq!(state.settings.resolution, "1920x1080");
        assert_eq!(state.settings.language, "");
        assert_eq!(state.settings.clock_format, "auto");
        assert_eq!(state.settings.browse_layout, "grid");
        assert_eq!(state.settings.color_scheme, "zaparoo-dark");
        assert_eq!(state.settings.button_layout, "auto");
        assert!(state.settings.mouse_enabled);
        assert!(!state.settings.debug_logging);
        assert_eq!(state.settings.crt_video_standard, "ntsc");
        assert_eq!(state.settings.crt_aspect, "4:3");
        assert_eq!(state.settings.crt_h_offset, 0);
        assert_eq!(state.settings.crt_v_offset, 0);
        assert_eq!(state.settings.crt_h_size, 0);
        assert_eq!(state.settings.crt_margin_h, 0);
        assert_eq!(state.settings.crt_margin_v, 0);
        assert!(state.settings.show_tags);
        assert_eq!(state.settings.list_left_right, "page");
        assert_eq!(state.settings.detail_pane_side, "right");
        assert_eq!(state.settings.detail_pane_side_portrait, "below");
        assert_eq!(state.settings.hub_tile_size, "medium");
        assert_eq!(state.settings.grid_tile_size, "medium");
        assert!(state.settings.music_visualizer);
        assert_eq!(state.settings.music_visualizer_style, "bars");
        assert!(state.settings.music_track_name);
    }

    #[test]
    fn unknown_field_in_section_is_ignored() {
        // Forward-compat: adding a new field in a future version then
        // downgrading should not wipe state. Serde default drops
        // unknown fields silently.
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("state.toml");
        let on_disk = r#"[hub]
category = "Arcade"
future_field = "ignored"

[systems]
system_id = "NES"
future_field = "ignored"

[games]
system_id = "NES"
path_stack = [""]
selected_at_level = ["/x.rom"]
future_field = "ignored"
"#;
        std::fs::write(&path, on_disk).expect("write");
        let state = load_from(&path);
        assert_eq!(state.hub.category, "Arcade");
        assert_eq!(state.systems.system_id, "NES");
        assert_eq!(state.games.path_stack, vec![""]);
        assert_eq!(state.games.selected_at_level, vec!["/x.rom"]);
    }

    #[test]
    fn each_system_keeps_its_own_browse_position() {
        let mut games = GamesState {
            system_id: "NES".into(),
            path_stack: vec![String::new(), "/nes/rpg".into()],
            selected_at_level: vec!["/nes/rpg".into(), "/nes/rpg/b.nes".into()],
            list_top_at_level: vec![0, 3],
            ..GamesState::default()
        };
        games.remember_system_focus();
        // A system never browsed starts at its root.
        assert!(!games.recall_system_focus("SNES"));
        assert_eq!(games.path_stack, vec![String::new()]);
        assert_eq!(games.selected_at_level, vec![String::new()]);
        assert!(games.list_top_at_level.is_empty());
        games.selected_at_level = vec!["/snes/a.sfc".into()];
        games.remember_system_focus();
        // Back to NES: its folder, game and viewport return.
        assert!(games.recall_system_focus("NES"));
        assert_eq!(games.system_id, "NES");
        assert_eq!(
            games.path_stack,
            vec![String::new(), "/nes/rpg".to_string()]
        );
        assert_eq!(games.selected_at_level[1], "/nes/rpg/b.nes");
        assert_eq!(games.list_top_at_level, vec![0, 3]);
        // Most recent first.
        assert_eq!(games.system_focus[0].system_id, "SNES");
        // A folder that is gone falls back to the root and is forgotten.
        games.forget_system_focus("NES");
        assert_eq!(games.path_stack, vec![String::new()]);
        assert!(!games.recall_system_focus("NES"));
    }

    #[test]
    fn system_focus_is_bounded_and_survives_a_round_trip() {
        let mut games = GamesState::default();
        for i in 0..(MAX_SYSTEM_FOCUS + 5) {
            games.system_id = format!("sys{i}");
            games.selected_at_level = vec![format!("/g/{i}")];
            games.remember_system_focus();
        }
        assert_eq!(games.system_focus.len(), MAX_SYSTEM_FOCUS);
        assert_eq!(
            games.system_focus[0].system_id,
            format!("sys{}", MAX_SYSTEM_FOCUS + 4)
        );
        assert!(!games.system_focus.iter().any(|f| f.system_id == "sys0"));
        // Malformed entries (stacks out of step) restore the root.
        games.system_focus.insert(
            0,
            SystemFocus {
                system_id: "bad".into(),
                path_stack: vec![String::new(), "/x".into()],
                selected_at_level: vec![String::new()],
                list_top_at_level: Vec::new(),
            },
        );
        assert!(!games.recall_system_focus("bad"));
        let state = PersistedState {
            games,
            ..PersistedState::default()
        };
        let decoded: PersistedState = toml::from_str(&toml::to_string(&state).unwrap()).unwrap();
        assert_eq!(decoded, state);
        // Older files have no entries.
        let old: PersistedState = toml::from_str("[games]\nsystem_id = 'NES'").unwrap();
        assert!(old.games.system_focus.is_empty());
    }

    #[test]
    fn browse_filters_are_per_system_bounded_and_survive_a_round_trip() {
        let mut games = GamesState::default();
        assert!(games.filter_for("NES").is_empty());
        games.set_filter("NES", vec!["genre:action".into()]);
        games.set_filter("SNES", vec!["year:1994".into()]);
        assert_eq!(games.filter_for("NES"), ["genre:action".to_string()]);
        // Most recent first; replacing an entry moves it to the front.
        games.set_filter(
            "NES",
            vec![
                "~genre:rpg".into(),
                "~genre:action".into(),
                "year:1994".into(),
            ],
        );
        assert_eq!(games.filters[0].system_id, "NES");
        assert_eq!(games.filters.len(), 2);
        // An empty list clears it, and a blank system id is ignored.
        let state = PersistedState {
            games: games.clone(),
            ..PersistedState::default()
        };
        let decoded: PersistedState = toml::from_str(&toml::to_string(&state).unwrap()).unwrap();
        assert_eq!(decoded.games.filter_for("NES"), games.filter_for("NES"));
        games.set_filter("SNES", Vec::new());
        assert!(games.filter_for("SNES").is_empty());
        games.set_filter("", vec!["genre:rpg".into()]);
        assert_eq!(games.filters.len(), 1);
        for i in 0..(MAX_SYSTEM_FILTERS + 5) {
            games.set_filter(&format!("sys{i}"), vec!["genre:action".into()]);
        }
        assert_eq!(games.filters.len(), MAX_SYSTEM_FILTERS);
        assert!(games.filter_for("NES").is_empty());
        let state = PersistedState {
            games,
            ..PersistedState::default()
        };
        let decoded: PersistedState = toml::from_str(&toml::to_string(&state).unwrap()).unwrap();
        assert_eq!(decoded, state);
    }

    #[test]
    fn a_search_saved_with_one_system_id_loads_as_a_list_and_is_rewritten_as_one() {
        let old: PersistedState = toml::from_str(
            "[search]\nquery = 'mario'\nsystem_id = 'SNES'\n\n[[search.recent]]\nquery = 'zelda'\nsystem_id = 'NES'\n\n[[search.recent]]\nquery = 'kart'\n",
        )
        .unwrap();
        assert_eq!(old.search.systems, ["SNES"]);
        assert!(!old.search.from_hub);
        assert_eq!(old.search.recent[0].systems, ["NES"]);
        assert!(old.search.recent[1].systems.is_empty());

        let written = toml::to_string(&old).unwrap();
        assert!(!written.contains("system_id = \"SNES\""), "{written}");
        assert!(written.contains("systems = [\"SNES\"]"), "{written}");
        let reread: PersistedState = toml::from_str(&written).unwrap();
        assert_eq!(reread.search, old.search);
    }

    #[test]
    fn a_search_scope_from_an_older_file_is_a_browse_scope() {
        let old: PersistedState =
            toml::from_str("[search]\nscoped = true\nscope_path = '/roms/SNES/RPG'\n").unwrap();
        assert!(old.search.scoped);
        assert_eq!(old.search.scope_kind, SEARCH_SCOPE_BROWSE);

        let favorites: PersistedState =
            toml::from_str("[search]\nscoped = true\nscope_kind = 'favorites'\n").unwrap();
        assert_eq!(favorites.search.scope_kind, SEARCH_SCOPE_FAVORITES);
        let reread: PersistedState = toml::from_str(&toml::to_string(&favorites).unwrap()).unwrap();
        assert_eq!(reread.search, favorites.search);

        let unknown: PersistedState =
            toml::from_str("[search]\nscoped = true\nscope_kind = 'decks'\n").unwrap();
        assert!(!unknown.search.scoped);
        assert!(unknown.search.scope_kind.is_empty());

        let unscoped: PersistedState =
            toml::from_str("[search]\nscope_kind = 'category'\n").unwrap();
        assert!(!unscoped.search.scoped);
        assert!(unscoped.search.scope_kind.is_empty());
    }

    #[test]
    fn recent_searches_ignore_the_order_of_their_systems() {
        let mut search = SearchState {
            systems: vec!["SNES".into(), "Genesis".into()],
            ..SearchState::default()
        };
        search.remember();
        search.systems = vec!["Genesis".into(), "SNES".into()];
        search.remember();
        assert_eq!(search.recent.len(), 1);
    }

    #[test]
    fn recent_searches_dedupe_cap_and_round_trip() {
        let mut search = SearchState {
            query: " Mario ".into(),
            ..SearchState::default()
        };
        search.remember();
        search.query = "zelda".into();
        search.systems = vec!["SNES".into()];
        search.tags = vec!["year:1991".into(), "genre:rpg".into()];
        search.remember();
        // Same search, different case and tag order: moves to the front.
        search.query = "mario".into();
        search.systems.clear();
        search.tags.clear();
        search.remember();
        assert_eq!(
            search.recent,
            vec![
                RecentSearch {
                    query: "mario".into(),
                    ..RecentSearch::default()
                },
                RecentSearch {
                    query: "zelda".into(),
                    systems: vec!["SNES".into()],
                    tags: vec!["year:1991".into(), "genre:rpg".into()],
                },
            ]
        );
        search.query = "ZELDA".into();
        search.systems = vec!["SNES".into()];
        search.tags = vec!["genre:rpg".into(), "year:1991".into()];
        search.remember();
        assert_eq!(search.recent.len(), 2);
        assert_eq!(search.recent[0].query, "ZELDA");

        // Nothing to search on, or a folder search: not recorded.
        search.reset();
        assert_eq!(search.recent.len(), 2);
        assert!(search.query.is_empty() && search.systems.is_empty());
        search.remember();
        search.query = "kart".into();
        search.scoped = true;
        search.remember();
        assert_eq!(search.recent.len(), 2);

        search.scoped = false;
        for i in 0..(MAX_RECENT_SEARCHES + 3) {
            search.query = format!("game {i}");
            search.remember();
        }
        assert_eq!(search.recent.len(), MAX_RECENT_SEARCHES);
        assert_eq!(search.recent[0].query, "game 12");

        search.scoped = true;
        search.scope_kind = SEARCH_SCOPE_BROWSE.into();
        search.scope_path = "/roms/SNES/RPG".into();
        search.scope_name = "RPG".into();
        search.selected_path = "/roms/SNES/RPG/ct.sfc".into();
        search.list_top = Some(4);
        let state = PersistedState {
            search,
            ..PersistedState::default()
        };
        let decoded: PersistedState = toml::from_str(&toml::to_string(&state).unwrap()).unwrap();
        assert_eq!(decoded, state);
        let old: PersistedState = toml::from_str("active_screen = 'hub'").unwrap();
        assert_eq!(old.search, SearchState::default());
    }

    #[test]
    fn rename_and_file_browser_sections_round_trip_and_default_when_absent() {
        let state = PersistedState {
            active_screen: "file-browser".into(),
            rename: RenameState {
                target: HubTarget {
                    hub_index: 3,
                    identity: "category:Arcade".into(),
                },
                draft: "Coin-op".into(),
                caret: 4,
                ..RenameState::default()
            },
            file_browser: FileBrowserState {
                target: HubTarget {
                    hub_index: 3,
                    identity: "category:Arcade".into(),
                },
                mode: "images".into(),
                dir: "/media/usb0/art".into(),
                selected: "arcade.png".into(),
                ..FileBrowserState::default()
            },
            ..PersistedState::default()
        };
        let decoded: PersistedState = toml::from_str(&toml::to_string(&state).unwrap()).unwrap();
        assert_eq!(decoded, state);
        let old: PersistedState = toml::from_str("active_screen = 'hub'").unwrap();
        assert_eq!(old.rename, RenameState::default());
        assert_eq!(old.file_browser, FileBrowserState::default());
        assert_eq!(old.decks, DecksState::default());
        assert_eq!(old.deck, DeckState::default());
    }

    #[test]
    fn the_settings_page_section_round_trips_and_defaults_when_absent() {
        let state = PersistedState {
            active_screen: "settings".into(),
            settings_page: SettingsPageState {
                page: "pageReaders".into(),
                row: "mappings".into(),
            },
            ..PersistedState::default()
        };
        let text = toml::to_string(&state).expect("serialize");
        let back: PersistedState = toml::from_str(&text).expect("parse");
        assert_eq!(back.settings_page, state.settings_page);
        let old: PersistedState = toml::from_str("active_screen = \"settings\"\n").expect("parse");
        assert_eq!(old.settings_page, SettingsPageState::default());
    }

    #[test]
    fn the_music_section_round_trips_and_defaults_when_absent() {
        let state = PersistedState {
            active_screen: "music".into(),
            music: MusicState {
                page: "library".into(),
                control: "next".into(),
                playlist_index: 4,
                playlist_item: "/media/fat/Music/Crises/05 Taurus 3.mp3".into(),
                entered_from_hub: true,
                library_path_stack: vec![
                    "/media/fat/Music".into(),
                    "/media/fat/Music/Crises".into(),
                ],
                library_selected_at_level: vec![
                    "/media/fat/Music".into(),
                    "/media/fat/Music/Crises".into(),
                    "/media/fat/Music/Crises/03 Moonlight Shadow.mp3".into(),
                ],
                library_list_top_at_level: vec![0, 2, 1],
            },
            ..PersistedState::default()
        };
        let decoded: PersistedState = toml::from_str(&toml::to_string(&state).unwrap()).unwrap();
        assert_eq!(decoded, state);
        let old: PersistedState = toml::from_str("active_screen = 'hub'").unwrap();
        assert_eq!(old.music, MusicState::default());
    }

    #[test]
    fn legacy_favorites_filter_key_is_ignored() {
        let old: PersistedState =
            toml::from_str("[games]\nsystem_id = 'NES'\nfavorites_filter = true").unwrap();
        assert_eq!(old.games.system_id, "NES");
        assert!(old.games.filters.is_empty());
    }
}
