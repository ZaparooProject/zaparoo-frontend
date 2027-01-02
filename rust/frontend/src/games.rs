// Zaparoo Frontend
// Copyright (c) 2026 Wizzo Pty Ltd and the Zaparoo Project contributors.
// SPDX-License-Identifier: LicenseRef-PolyForm-Noncommercial-1.0.0
//
// The games-style screen driver (Games, Favorites, Recently played,
// Search results):
// fills the rows from Core, drives the cursor through `paged_grid`, runs
// the page swoop, the folder stack, the selection persist debounce, the
// focused-detail debounce and the Options menu, and paints the current
// page into the `GamesView` global. The rules live in
// `zaparoo_app::media_list`.

use std::sync::{Arc, OnceLock};
use std::time::Duration;

use crate::stand_in::Filled;
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};
use tokio::runtime::Handle;
use zaparoo_app::layouts::{self, Body, ThemeId, View};
use zaparoo_app::list_groups::{self as groups, Group, GroupKey, ListGrouping};
use zaparoo_app::media_list::{
    self as rules, CoverSettle, CoverSettleStep, CoverState, DetailStep, EntryType, FocusedDetail,
    LinearMove, SelectionPersist, StandIn, State,
};
use zaparoo_app::options_menu as menu;
use zaparoo_app::paged_grid::{self, Grid, Insets, PageDirection};
use zaparoo_app::row_store::{PagePlan, RowStore};
use zaparoo_app::showcase::View as Showcase;
use zaparoo_app::user_flags::{Flag, Flags};
use zaparoo_core::collections::DecksParams;
use zaparoo_core::endpoints::decks::{DeckEndpoint, DecksEndpoint};
use zaparoo_core::endpoints::list_groups::{ListGroupsArgs, ListGroupsEndpoint, ListGroupsResult};
use zaparoo_core::endpoints::media_browse::{BrowseArgs, MediaBrowseEndpoint};
use zaparoo_core::endpoints::media_history::{HistoryArgs, MediaHistoryEndpoint};
use zaparoo_core::endpoints::media_history_top::{MediaHistoryTopEndpoint, TopArgs};
use zaparoo_core::endpoints::media_recommended::MediaRecommendedEndpoint;
use zaparoo_core::endpoints::media_search::MediaSearchEndpoint;
use zaparoo_core::endpoints::media_user_list::{MediaUserListEndpoint, UserListArgs};
use zaparoo_core::input_actions::actions;
use zaparoo_core::media_types::{
    merged_root_view, BrowseEntry, MediaBrowseParams, MediaBrowseResult, MediaHistoryEntry,
    MediaHistoryParams, MediaHistoryTopEntry, MediaItem, MediaMeta, MediaMetaParams,
    MediaSearchParams, MediaSearchResult, MediaTagsUpdateParams, MediaTagsUpdateResult,
    SuggestedMedia, SystemInfo, TagInfo,
};
use zaparoo_core::persist::RecentsState;
use zaparoo_core::remote_resource::ResourceStatus;
use zaparoo_core::store::{Endpoint, Store, Tag};

use crate::media_cache::{MediaCache, MediaKey};
use crate::navigation::EntryMode;
use crate::router::{lock, Ctx, Shared};
use crate::sounds::paging;
use crate::{App, GamesInput, GamesView, GridCell};

const HIDDEN_TAG: &str = "user:hidden";
const FOLDER_GLYPH: &str = "icons/Folder";
const ARCADE_SYSTEM_ID: &str = "Arcade";
/// What a positional list may hold in rows before it drops the furthest.
const ROW_BUDGET_BYTES: usize = 4 * 1024 * 1024;
/// How many rows it drops at a time.
const EVICT_STEP: usize = 50;

/// Which list the screen shows; the mode picks the fill source, the
/// copy, the persisted selection slot and the back route.
pub use crate::GamesMode;

impl GamesMode {
    pub fn screen(self) -> crate::Screen {
        match self {
            Self::Browse => crate::Screen::Games,
            Self::Favorites => crate::Screen::Favorites,
            Self::Recents => crate::Screen::Recents,
            Self::Search => crate::Screen::SearchResults,
            Self::Deck => crate::Screen::Deck,
            Self::Decks => crate::Screen::Decks,
            Self::TopPlayed => crate::Screen::TopPlayed,
            Self::Recommended => crate::Screen::Recommended,
            Self::ListGroups => crate::Screen::ListGroups,
            Self::TopPlayedGroups => crate::Screen::TopPlayedGroups,
        }
    }
}

/// One row as the screen and its menus see it.
#[derive(Debug, Clone)]
#[allow(
    clippy::struct_excessive_bools,
    reason = "Core row capabilities and user preference flags are independent"
)]
pub struct GameRow {
    pub media_id: Option<i64>,
    /// Core's cleaned title.
    pub name: String,
    pub path: String,
    pub entry_type: EntryType,
    pub file_count: u32,
    pub system_id: String,
    /// Core's system name (the flat lists' tile top label).
    pub system_name: String,
    pub zap_script: String,
    /// Core's launcher-relative path, empty when Core derived none.
    pub relative_path: String,
    /// Compact disambiguation token labels (pre sibling diff).
    pub tag_labels: Vec<String>,
    /// `false` only when Core confirmed no cover exists.
    pub has_cover: bool,
    /// Core's average cover colour, painted in the art slot until the
    /// art itself lands.
    pub cover_color: Option<[u8; 3]>,
    /// Its Favorite, Like, Dislike and Play later flags.
    pub flags: Flags,
    pub is_hidden: bool,
    /// Core reported the row's tags, so `flags` and `is_hidden` are its
    /// real state. False for history Core could no longer resolve.
    pub tags_known: bool,
    pub media_capable: bool,
    /// The game is a folder of several discs. Where the row stands for the
    /// folder, Accept launches the disc Core chose; a history row or a Hub
    /// tile keeps its own. The menu lists the rest, and hides them all.
    pub multi_disc: bool,
    /// The title a grouped search result stands for, which its versions
    /// page asks Core for.
    pub title_id: Option<i64>,
    /// How many versions of the game Core holds, the row included: from
    /// a browse, a grouped search (the versions the search matched), or
    /// asked for when the menu opened. `None` until Core has said.
    pub version_count: Option<u32>,
    /// `version_count` includes hidden versions: Core answered the menu's
    /// ask, which always includes them. A browse count made without hidden
    /// entries does not (`zaparoo_app::title_versions::ask_count`).
    pub versions_with_hidden: bool,
    /// The roots page distinguisher, when siblings share a name.
    pub root_distinguisher: String,
    /// The metadata rows Core sent with the row (the detail pane's
    /// immediate peek before media.meta answers).
    pub detail_rows: Vec<(&'static str, String)>,
    /// Display fields, recomputed when the naming settings change.
    pub display: String,
    pub suffix: String,
    /// Set on the Deck screen: which of the deck's items the row is.
    pub deck_item: Option<DeckItemRow>,
    /// Set on the Decks screen: the deck the row is.
    pub deck_entry: Option<DeckEntryRow>,
    /// Set on a list's groups screen: the group the row is.
    pub group: Option<Group>,
    /// Set on Top played: the game's total play time, in seconds.
    pub play_seconds: Option<u64>,
    /// Set on Recommended: why Core recommends the game.
    pub pick: Option<zaparoo_app::suggestions::Pick>,
}

/// A row that is one deck on the Decks screen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeckEntryRow {
    pub deck_id: String,
    /// Who a saved deck is from; empty for the user's own.
    pub owner: String,
    /// The user cannot change it: a saved copy or a locked deck.
    pub locked: bool,
    pub item_count: u32,
    /// The deck's `updatedAt`, which its cover is asked for by.
    pub revision: i64,
}

/// A row that is one item of the deck on the Deck screen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeckItemRow {
    pub id: i64,
    /// 1-based, what `start` names when the deck plays from here.
    pub position: u32,
    pub kind: zaparoo_core::collections::DeckItemKind,
    /// A game item whose file this device has: it launches, has art and
    /// can be the deck's cover.
    pub game: bool,
    /// A card item with art Core serves through `decks.image`.
    pub card_art: bool,
    /// The deck and its revision, which a card's art is asked for by.
    pub deck_id: String,
    pub revision: i64,
}

fn tag_pairs(tags: &[TagInfo]) -> Vec<(String, String)> {
    tags.iter()
        .map(|tag| {
            (
                tag.tag_type.clone(),
                crate::tag_utils::tag_display_value(tag),
            )
        })
        .collect()
}

impl GameRow {
    /// Accept browses into this row.
    pub fn is_dir(&self) -> bool {
        rules::browses(self.entry_type, self.media_id.is_some(), &self.zap_script)
    }

    /// How many versions the row stands for, for the info line: zero
    /// unless it stands for more than one.
    pub(crate) fn versions(&self) -> i32 {
        let count = self.version_count.unwrap_or(0);
        if zaparoo_app::title_versions::has_versions(self.title_id, count) {
            i32::try_from(count).unwrap_or(i32::MAX)
        } else {
            0
        }
    }

    /// Where the row's Choose version page gets its list. `system` is the
    /// row's own with the screen's as the fallback.
    pub(crate) fn version_source(&self, system: &str) -> zaparoo_app::title_versions::Source {
        let addressable = self.media_id.is_some() || (!system.is_empty() && !self.path.is_empty());
        zaparoo_app::title_versions::source(self.title_id, self.version_count, addressable)
    }

    /// Whether the menu asks Core for the row's version count before it
    /// opens. `show_hidden` says the page it came from listed hidden
    /// entries, so Core's count included hidden versions.
    pub(crate) fn asks_version_count(&self, system: &str, show_hidden: bool) -> bool {
        let addressable = self.media_id.is_some() || (!system.is_empty() && !self.path.is_empty());
        zaparoo_app::title_versions::ask_count(
            self.title_id,
            self.version_count,
            addressable,
            self.versions_with_hidden || show_hidden,
        )
    }

    /// What the row's selection is persisted and restored by: its path, or
    /// on the Deck screen the item, since one game can be in a deck twice.
    pub fn selection_key(&self) -> String {
        if let Some(deck) = &self.deck_entry {
            return deck.deck_id.clone();
        }
        if let Some(group) = &self.group {
            return group.key.token();
        }
        self.deck_item
            .as_ref()
            .map_or_else(|| self.path.clone(), |item| format!("#{}", item.id))
    }

    /// The folder of a multi-disc game: the row's own path when it stands for
    /// the folder, or where its disc is.
    pub(crate) fn disc_folder(&self) -> Option<&str> {
        if !self.multi_disc {
            return None;
        }
        if self.entry_type == EntryType::Directory {
            return Some(&self.path);
        }
        zaparoo_app::multi_disc::folder_of(&self.path)
    }

    /// The run text (`run_text_for_entry`): a media-capable directory
    /// launches by its zapscript, everything else by path then script.
    pub fn launch_text(&self) -> Option<String> {
        let non_empty = |s: &str| (!s.trim().is_empty()).then(|| s.to_string());
        if self.entry_type == EntryType::Directory && self.media_capable {
            return non_empty(&self.zap_script).or_else(|| non_empty(&self.path));
        }
        non_empty(&self.path).or_else(|| non_empty(&self.zap_script))
    }

    /// The run text for a row of a live folder: Core's `zapScript`
    /// first, which it quotes when the file name needs it, so a name with
    /// `ZapScript` syntax in it still launches that file. Elsewhere, as
    /// `launch_text`.
    pub fn launch_text_from(&self, live: bool) -> Option<String> {
        if live && !self.zap_script.trim().is_empty() {
            return Some(self.zap_script.clone());
        }
        self.launch_text()
    }

    pub(crate) fn identity(&self, fallback_system: &str) -> String {
        if !self.media_capable {
            return String::new();
        }
        let system = self.system_or(fallback_system);
        if system.is_empty() || self.path.is_empty() {
            return String::new();
        }
        // A multi-disc folder's details are its launch disc's.
        match self
            .media_id
            .filter(|_| self.entry_type == EntryType::Directory)
        {
            Some(disc) => format!("{system}\n{}\n{disc}", self.path),
            None => format!("{system}\n{}", self.path),
        }
    }

    /// The `media.meta` request for the detail pane: a game by its id, a
    /// multi-disc folder by its path with the disc it launches.
    fn meta_params(&self, system: String) -> MediaMetaParams {
        match self.media_id {
            Some(disc) if self.entry_type == EntryType::Directory => {
                MediaMetaParams::for_folder_disc(disc, system, self.path.clone())
            }
            _ => MediaMetaParams::for_row(self.media_id, system, self.path.clone()),
        }
    }

    /// Core has artwork to ask for: a game's, a folder's own, or a deck
    /// card's. A system root has none.
    fn wants_cover(&self) -> bool {
        let card_art = self.deck_item.as_ref().is_some_and(|item| item.card_art);
        self.has_cover
            && (self.media_capable
                || self.entry_type == EntryType::Directory
                || card_art
                || self.deck_entry.is_some())
    }

    fn system_or<'a>(&'a self, fallback: &'a str) -> &'a str {
        if self.system_id.is_empty() {
            fallback
        } else {
            &self.system_id
        }
    }
}

/// Whether a browse of the list asks Core for hidden entries too.
pub(crate) fn include_hidden(shared: &Shared) -> bool {
    shared.show_hidden
}

fn cover_color(value: Option<&str>) -> Option<[u8; 3]> {
    value.and_then(zaparoo_app::covers::parse_cover_color)
}

fn has_user_tag(tags: &[TagInfo], name: &str) -> bool {
    tags.iter()
        .any(|tag| tag.tag_type == "user" && tag.tag == name)
}

/// A game's collections, from its `user` tags.
pub(crate) fn user_flags(tags: &[TagInfo]) -> Flags {
    Flags::from_tag_values(
        tags.iter()
            .filter(|tag| tag.tag_type == "user")
            .map(|tag| tag.tag.as_str()),
    )
}

impl From<&BrowseEntry> for GameRow {
    fn from(e: &BrowseEntry) -> Self {
        let entry_type = EntryType::parse(&e.entry_type);
        Self {
            media_id: e.media_id,
            name: e.name.clone(),
            path: e.path.clone(),
            entry_type,
            file_count: e.file_count,
            system_id: e.system_id.clone(),
            system_name: String::new(),
            zap_script: e.zap_script.clone(),
            relative_path: e.relative_path.clone(),
            tag_labels: if e.multi_disc {
                crate::tag_utils::multi_disc_tag_labels(&e.tags, &e.disambiguating_tags)
            } else {
                crate::tag_utils::disambiguating_tag_labels(&e.disambiguating_tags)
            },
            has_cover: e.has_cover,
            cover_color: cover_color(e.cover_color.as_deref()),
            flags: user_flags(&e.tags),
            is_hidden: has_user_tag(&e.tags, "hidden"),
            tags_known: true,
            media_capable: rules::is_media_capable(entry_type, e.media_id.is_some(), &e.zap_script),
            multi_disc: e.multi_disc,
            title_id: None,
            version_count: e.version_count,
            versions_with_hidden: false,
            root_distinguisher: String::new(),
            detail_rows: rules::detail_rows_from_tags(&tag_pairs(&e.tags)),
            display: String::new(),
            suffix: String::new(),
            deck_item: None,
            deck_entry: None,
            group: None,
            play_seconds: None,
            pick: None,
        }
    }
}

impl From<&MediaItem> for GameRow {
    fn from(item: &MediaItem) -> Self {
        // A set listed once is the row its folder is in Games: named by the
        // folder, launching the disc Core chose.
        let disc_folder = item
            .multi_disc
            .then(|| zaparoo_app::multi_disc::folder_of(&item.path))
            .flatten();
        Self {
            media_id: item.media_id,
            name: item.name.clone(),
            path: disc_folder.unwrap_or(&item.path).to_string(),
            entry_type: if disc_folder.is_some() {
                EntryType::Directory
            } else {
                EntryType::Media
            },
            file_count: 0,
            system_id: item.system.id.clone(),
            system_name: item.system.name.clone(),
            zap_script: item.zap_script.clone(),
            relative_path: item.relative_path.clone().unwrap_or_default(),
            tag_labels: if disc_folder.is_some() {
                crate::tag_utils::multi_disc_tag_labels(&item.tags, &item.disambiguating_tags)
            } else {
                crate::tag_utils::disambiguating_tag_labels(&item.disambiguating_tags)
            },
            has_cover: item.has_cover,
            cover_color: cover_color(item.cover_color.as_deref()),
            flags: user_flags(&item.tags),
            is_hidden: has_user_tag(&item.tags, "hidden"),
            tags_known: true,
            media_capable: true,
            multi_disc: disc_folder.is_some(),
            // Only a grouped result stands for its title. A flat result
            // carries the title too, but its versions are its media's.
            title_id: item.version_count.and(item.title_id),
            version_count: item.version_count,
            versions_with_hidden: false,
            root_distinguisher: String::new(),
            detail_rows: rules::detail_rows_from_tags(&tag_pairs(&item.tags)),
            display: String::new(),
            suffix: String::new(),
            deck_item: None,
            deck_entry: None,
            group: None,
            play_seconds: None,
            pick: None,
        }
    }
}

impl GameRow {
    /// A game known only by where it is (a Hub tile, the Resume tile),
    /// filled from what Core's `media.meta` says about it now.
    pub(crate) fn from_meta(system: &str, name: &str, meta: &MediaMeta) -> Self {
        Self {
            media_id: None,
            name: name.to_string(),
            path: meta.path.clone(),
            entry_type: EntryType::Media,
            file_count: 0,
            system_id: system.to_string(),
            system_name: String::new(),
            zap_script: meta.zap_script.clone(),
            relative_path: meta.relative_path.clone().unwrap_or_default(),
            tag_labels: Vec::new(),
            has_cover: true,
            cover_color: None,
            flags: user_flags(&meta.tags),
            is_hidden: has_user_tag(&meta.tags, "hidden"),
            tags_known: true,
            media_capable: true,
            multi_disc: meta.multi_disc,
            title_id: None,
            version_count: None,
            versions_with_hidden: false,
            root_distinguisher: String::new(),
            detail_rows: Vec::new(),
            display: name.to_string(),
            suffix: String::new(),
            deck_item: None,
            deck_entry: None,
            group: None,
            play_seconds: None,
            pick: None,
        }
    }

    /// A script that is not one game: only its text is known, which is
    /// all writing it to a token needs.
    pub(crate) fn from_script(name: &str, script: &str) -> Self {
        Self {
            zap_script: script.to_string(),
            media_capable: false,
            tags_known: false,
            ..Self::from_meta("", name, &MediaMeta::default())
        }
    }
}

impl GameRow {
    /// One deck on the Decks screen: its name, its cover when it has one.
    pub(crate) fn from_deck(deck: &zaparoo_core::collections::Deck) -> Self {
        let mut row = Self::from_script(&deck.name, "");
        row.has_cover = deck.has_image;
        row.display.clone_from(&deck.name);
        row.deck_entry = Some(DeckEntryRow {
            deck_id: deck.deck_id.clone(),
            owner: if deck.saved {
                deck.owned_by.clone()
            } else {
                String::new()
            },
            locked: !deck.editable(),
            item_count: deck.item_count,
            revision: deck.updated_at,
        });
        row
    }
}

impl GameRow {
    /// One group on a list's groups screen: a folder named for its value,
    /// with its game count.
    pub(crate) fn from_group(group: Group, name: &str) -> Self {
        let mut row = Self::from_script(name, "");
        row.entry_type = EntryType::Directory;
        row.file_count = group.count;
        row.has_cover = false;
        row.display = name.to_string();
        row.group = Some(group);
        row
    }
}

impl From<&MediaHistoryTopEntry> for GameRow {
    fn from(e: &MediaHistoryTopEntry) -> Self {
        Self {
            media_id: e.media_id,
            name: e.media_name.clone(),
            path: e.media_path.clone(),
            entry_type: EntryType::Media,
            file_count: 0,
            system_id: e.system_id.clone(),
            system_name: e.system_name.clone(),
            zap_script: e.zap_script.clone(),
            relative_path: e.relative_path.clone().unwrap_or_default(),
            tag_labels: Vec::new(),
            has_cover: true,
            cover_color: None,
            flags: user_flags(&e.tags),
            is_hidden: has_user_tag(&e.tags, "hidden"),
            // Core sends tags only for a game it resolved to indexed
            // media, which is also when it sends the media id.
            tags_known: e.media_id.is_some(),
            media_capable: true,
            multi_disc: e.multi_disc,
            root_distinguisher: String::new(),
            detail_rows: Vec::new(),
            display: String::new(),
            suffix: String::new(),
            deck_item: None,
            deck_entry: None,
            group: None,
            play_seconds: Some(e.total_play_time),
            pick: None,
            title_id: None,
            version_count: None,
            versions_with_hidden: false,
        }
    }
}

impl From<&MediaHistoryEntry> for GameRow {
    fn from(e: &MediaHistoryEntry) -> Self {
        Self {
            media_id: e.media_id,
            name: e.media_name.clone(),
            path: e.media_path.clone(),
            entry_type: EntryType::Media,
            file_count: 0,
            system_id: e.system_id.clone(),
            system_name: e.system_name.clone(),
            zap_script: e.zap_script.clone(),
            relative_path: e.relative_path.clone().unwrap_or_default(),
            tag_labels: Vec::new(),
            has_cover: e.has_cover,
            cover_color: cover_color(e.cover_color.as_deref()),
            flags: user_flags(&e.tags),
            is_hidden: has_user_tag(&e.tags, "hidden"),
            // Core sends tags only for history it resolved to indexed
            // media, which is also when it sends the media id.
            tags_known: e.media_id.is_some(),
            media_capable: true,
            multi_disc: e.multi_disc,
            title_id: None,
            version_count: None,
            versions_with_hidden: false,
            root_distinguisher: String::new(),
            detail_rows: Vec::new(),
            display: String::new(),
            suffix: String::new(),
            deck_item: None,
            deck_entry: None,
            group: None,
            play_seconds: None,
            pick: None,
        }
    }
}

impl From<&SuggestedMedia> for GameRow {
    fn from(item: &SuggestedMedia) -> Self {
        let mut row = Self::from(&item.media);
        row.pick = zaparoo_app::suggestions::pick(
            item.signal.as_deref(),
            item.seed.as_ref().map(|seed| seed.name.as_str()),
        );
        row
    }
}

const GAMES_LIST: &str = <GamesView as crate::browse_motion::ListView>::LIST;

/// A move that waits for its rows: the selection stays where it is, and
/// lands here once the rows it would show have loaded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Landing {
    pub index: usize,
    pub direction: PageDirection,
    /// A jump lands without a page turn.
    pub jump: bool,
    /// The top row of a list a finger scrolled here, which it lands with.
    pub top: Option<usize>,
}

/// The screen's model: rows, cursor, fetch state and the transient cues.
#[derive(Debug, Clone)]
#[allow(
    clippy::struct_excessive_bools,
    reason = "one flag per MediaListScreen property the shell binds"
)]
pub struct GamesModel {
    pub mode: GamesMode,
    /// The deck filter a Browse list was asked for with
    /// (`deck_filter::narrowing`): another one by now means the rows are
    /// out of date.
    pub narrowing: Option<(String, u64)>,
    pub rows: RowStore<GameRow>,
    /// The Show tags setting: off, a row's tags never reach its suffix.
    pub show_tags: bool,
    /// Left and Right step the detail pane's images instead of turning
    /// the page (the "Left and Right in lists" setting).
    pub list_images: bool,
    /// The image type the detail pane was last stepped to, shown for every
    /// row that has it; empty for each row's own cover. The persisted
    /// `detail_image_type`.
    pub detail_image_type: String,
    pub grid: Grid,
    pub next_cursor: Option<String>,
    /// The initial fill is in flight (the in-screen loading cue).
    pub loading: bool,
    pub loading_more: bool,
    /// The header cue for the follow-up fetch in flight (`sync_page_wait`).
    pub page_wait: Option<crate::cue::Wait>,
    /// A page just landed and the next fetch of the same walk follows in
    /// this turn: the header cue must not end and restart between them.
    pub fetch_follows: bool,
    /// The header cue for a reload in place that keeps its rows on screen.
    pub refill_wait: Option<crate::cue::Wait>,
    /// A page arrived with no cursor to continue from: the loaded rows are
    /// the whole list, and `known_total` reports them over Core's count.
    pub tail_reached: bool,
    /// A failed page already restarted this fill, and no page has loaded
    /// since: a second failure is shown instead of restarting again.
    pub page_restarted: bool,
    pub error: String,
    /// Core's browse totals (Games only; the flat lists have none).
    pub total_files: u32,
    pub total_dirs: u32,
    pub total_known: bool,
    pub system_id: String,
    pub system_name: String,
    /// Browse reads its folders straight from disk (`media.browse` `live`),
    /// with no system: a live folder tile's. Mirrors `GamesState::live`.
    pub live: bool,
    /// A list's scope: the system its systems screen drilled into, empty
    /// for the whole list.
    pub list_system: String,
    /// The same for a list grouped by a tag: the group its groups screen
    /// drilled into.
    pub list_group: Option<Group>,
    /// The browse path behind the rows: every follow-up fetch repeats it.
    pub browse_path: String,
    /// The TATE vertical filter narrows this fill: decided once when the
    /// fill starts, and every follow-up fetch, the filter line and the
    /// empty text read it.
    pub vertical: bool,
    /// A fill applies only while its ticket is current.
    pub ticket: u64,
    pub fill_task: crate::scoped_task::ScopedTask,
    pub focus_armed: bool,
    pub restore_done: bool,
    /// A saved selection deeper than the loaded rows: keep fetching
    /// until it lands, unless the user moves first.
    pub pending_restore_path: String,
    pub persist: SelectionPersist,
    pub persist_seq: u64,
    pub detail: FocusedDetail,
    pub detail_seq: u64,
    /// The fast scroll and its rail.
    pub rapid: crate::browse_motion::Rapid,
    /// Holds the detailed list's artwork demand until the selection rests.
    pub cover_settle: CoverSettle,
    pub activate_pulse: i32,
    pub release_pulse: i32,
    /// The page turn in flight (`page_motion`); input waits for it.
    pub page: crate::page_motion::PageMotion,
    pub folder_direction: i32,
    pub folder_sliding: bool,
    /// A jump walk is loading its target pages.
    pub jump_loading: bool,
    pub press_seq: u64,
    /// Bumped each time Options is asked for, so a version count Core
    /// answers late never opens a menu the user moved on from.
    pub menu_seq: u64,
    /// Bulk appends pause cover fetches until they land.
    pub covers_paused: bool,
    /// The fill in flight restores a saved folder; if that folder is
    /// gone, the system root replaces it.
    pub focus_recalled: bool,
    /// The deck on the Deck screen, as Core last answered.
    pub deck: Option<zaparoo_core::collections::Deck>,
    /// An item picked up by Move: the order to put back on Back.
    pub moving: Option<Vec<GameRow>>,
    /// The move waiting for rows of a positional list.
    pub landing: Option<Landing>,
    /// The last move headed up the list, so behind loads before ahead.
    pub heading_back: bool,
    /// A positional page failed: nothing more is asked for until the next
    /// move, which is the retry.
    pub page_blocked: bool,
    /// A reload of a positional list: where to land if the selected row is
    /// no longer listed.
    pub reload_position: Option<usize>,
    /// Core's list changed while this list was not on screen: its positions
    /// and cursors are out of date, so the next page reloads it instead.
    pub positional_stale: bool,
}

impl GamesModel {
    pub fn new() -> Self {
        Self {
            mode: GamesMode::Browse,
            narrowing: None,
            rows: RowStore::default(),
            show_tags: true,
            list_images: false,
            detail_image_type: String::new(),
            grid: Grid::new(4, 3),
            next_cursor: None,
            loading: false,
            loading_more: false,
            page_wait: None,
            fetch_follows: false,
            refill_wait: None,
            tail_reached: false,
            page_restarted: false,
            error: String::new(),
            total_files: 0,
            total_dirs: 0,
            total_known: true,
            system_id: String::new(),
            system_name: String::new(),
            live: false,
            list_system: String::new(),
            list_group: None,
            browse_path: String::new(),
            vertical: false,
            ticket: 0,
            fill_task: crate::scoped_task::ScopedTask::default(),
            focus_armed: false,
            restore_done: false,
            pending_restore_path: String::new(),
            persist: SelectionPersist::new(),
            persist_seq: 0,
            detail: FocusedDetail::new(),
            detail_seq: 0,
            rapid: crate::browse_motion::Rapid::default(),
            cover_settle: CoverSettle::default(),
            activate_pulse: 0,
            release_pulse: 0,
            page: crate::page_motion::PageMotion::default(),
            folder_direction: 0,
            folder_sliding: false,
            jump_loading: false,
            press_seq: 0,
            menu_seq: 0,
            covers_paused: false,
            focus_recalled: false,
            deck: None,
            moving: None,
            landing: None,
            heading_back: false,
            page_blocked: false,
            reload_position: None,
            positional_stale: false,
        }
    }

    pub fn current(&self) -> Option<&GameRow> {
        self.rows.get(self.grid.current_index())
    }

    pub fn current_mut(&mut self) -> Option<&mut GameRow> {
        self.rows.get_mut(self.grid.current_index())
    }

    pub fn has_more(&self) -> bool {
        self.next_cursor.is_some()
    }

    /// Root rows Core places before its counted directories. `totalDirs`
    /// excludes these virtual entries, including while only part of the
    /// directory prefix has loaded.
    fn root_count(&self) -> usize {
        if self.rows.is_positional() {
            return self.rows.pinned();
        }
        leading_roots(self.rows.iter())
    }

    fn non_media_total(&self) -> usize {
        self.total_dirs as usize + self.root_count()
    }

    fn known_total(&self) -> Option<usize> {
        self.total_known.then(|| {
            if self.tail_reached {
                self.rows.len()
            } else {
                self.total_files as usize + self.non_media_total()
            }
        })
    }

    fn state(&self) -> State {
        rules::screen_state(self.loading, false, !self.error.is_empty(), self.rows.len())
    }

    /// Naming/language changes and replacement fills reproject the full model.
    fn refresh_display(&mut self, show_original_filenames: bool, language: &str) {
        for start in self.rows.block_starts() {
            self.refresh_display_from(start, show_original_filenames, language);
        }
    }

    /// Ordinary appends touch new rows and only the old sibling run they join.
    /// Recompute that run from original tokens, not its already-trimmed suffix.
    fn refresh_display_from(
        &mut self,
        appended_from: usize,
        show_original: bool,
        language: &str,
    ) -> usize {
        self.refresh_display_range(appended_from..usize::MAX, show_original, language)
    }

    /// The same for rows stored anywhere in the list, with the sibling run
    /// they join on either side. Runs do not reach across unloaded rows; the
    /// page that fills the gap recomputes the joined run.
    fn refresh_display_range(
        &mut self,
        range: std::ops::Range<usize>,
        show_original: bool,
        language: &str,
    ) -> usize {
        let show_tags = self.show_tags;
        let Some((base, rows)) = self.rows.block_at_mut(range.start) else {
            return 0;
        };
        let from = range.start - base;
        let to = (range.end - base).min(rows.len());
        refresh_displays(rows, from..to, show_tags, show_original, language)
    }
}

/// Recompute the display name and dim suffix of `rows[range]`, with the
/// sibling run they join on either side. Returns how many rows changed.
pub(crate) fn refresh_displays(
    rows: &mut [GameRow],
    range: std::ops::Range<usize>,
    show_tags: bool,
    show_original: bool,
    language: &str,
) -> usize {
    let (from, to) = (range.start, range.end.min(rows.len()));
    for row in &mut rows[from..to] {
        row.display = rules::display_name(
            &row.name,
            &row.path,
            row.entry_type.is_folder(),
            show_original,
        );
    }
    let start = rules::sibling_group_start(rows, from, |row| &row.display);
    let mut end = to;
    while end < rows.len() && rows[end].display == rows[to - 1].display {
        end += 1;
    }
    let names: Vec<_> = rows[start..end]
        .iter()
        .map(|row| (row.display.clone(), row.tag_labels.clone()))
        .collect();
    let displays = crate::tag_utils::sibling_disambiguation_displays(&names);
    let count = |n: u32| zaparoo_app::format::count(i64::from(n), language);
    for (row, tags) in rows[start..end].iter_mut().zip(displays) {
        // Two same-named roots keep what tells them apart: that is not
        // a tag, and hiding it would leave two identical rows.
        let tags = if !row.root_distinguisher.is_empty() {
            row.root_distinguisher.clone()
        } else if show_tags {
            tags
        } else {
            String::default()
        };
        row.suffix = rules::row_suffix(
            row.entry_type,
            &tags,
            rules::effective_file_count(row.media_capable, row.file_count),
            &count,
        );
    }
    end - start
}

/// The virtual roots at the head of a list's rows.
fn leading_roots<'a>(rows: impl Iterator<Item = &'a GameRow>) -> usize {
    rows.take_while(|row| row.entry_type != EntryType::Media)
        .filter(|row| row.entry_type == EntryType::Root)
        .count()
}

/// What a row costs to hold, for the row budget.
fn row_weight(row: &GameRow) -> usize {
    size_of::<GameRow>()
        + row.name.len()
        + row.path.len()
        + row.system_id.len()
        + row.system_name.len()
        + row.zap_script.len()
        + row.relative_path.len()
        + row.display.len()
        + row.suffix.len()
        + row.tag_labels.iter().map(String::len).sum::<usize>()
        + row
            .detail_rows
            .iter()
            .map(|(key, value)| key.len() + value.len())
            .sum::<usize>()
}

impl Default for GamesModel {
    fn default() -> Self {
        Self::new()
    }
}

// ---------- Shared state helpers ----------

/// The list is drawn as Row, Cover flow or Wheel (`crate::showcase`).
/// Everywhere else such a layout is a text-only list: one game after
/// another, with nothing beside it.
fn showcase_layout(shared: &Shared) -> Option<Showcase> {
    Showcase::from_setting(&shared.persist.settings.games_browse_layout)
}

fn list_layout(shared: &Shared) -> bool {
    list_only_layout(shared) || shared.persist.settings.games_browse_layout == "list"
}

fn list_only_layout(shared: &Shared) -> bool {
    shared.persist.settings.games_browse_layout == "list-only" || showcase_layout(shared).is_some()
}

pub(crate) fn rotated(shared: &Shared) -> bool {
    settings_rotated(&shared.persist.settings)
}

fn settings_rotated(settings: &zaparoo_core::persist::SettingsState) -> bool {
    matches!(settings.orientation.as_str(), "cw" | "ccw")
}

/// Where the detailed list's detail pane sits on the screen as it is
/// turned now: each orientation keeps its own choice.
pub(crate) fn detail_pane_side(settings: &zaparoo_core::persist::SettingsState) -> rules::PaneSide {
    rules::PaneSide::resolve(
        settings_rotated(settings),
        &settings.detail_pane_side,
        &settings.detail_pane_side_portrait,
    )
}

/// The row count the list's profile is fitted to where its row height
/// follows the card.
fn list_target_rows(ctx: &Ctx, shared: &Shared) -> usize {
    rules::list_visible_rows(ctx.crt_enabled, rotated(shared), pane(shared))
}

/// The list's page size: the rows the painted card holds. One answer for
/// the row window, paging and the fetch size, from the same geometry the
/// card is laid out with.
fn list_rows_visible(ctx: &Ctx, app: &App, shared: &Shared) -> usize {
    if showcase_layout(shared).is_some() {
        return (crate::showcase::reach() * 2)
            .saturating_sub(1)
            .clamp(3, 10);
    }
    list_geometry(ctx, app, shared).visible_rows.max(1)
}

/// The fetch page size: the grid page, or a screenful of list rows.
fn page_size(ctx: &Ctx, app: &App, shared: &Shared) -> u32 {
    if showcase_layout(shared).is_some() {
        // More than a page of covers is on its way at any time.
        return u32::try_from(showcase_reach() * 2 + 1)
            .unwrap_or(24)
            .max(24);
    }
    if list_layout(shared) {
        return u32::try_from(list_rows_visible(ctx, app, shared)).unwrap_or(10);
    }
    let view = app.global::<GamesView>();
    (view.get_columns().max(1) * view.get_rows().max(1)) as u32
}

/// How many games either side of the selection a showcase view prepares.
fn showcase_reach() -> usize {
    crate::showcase::reach() + crate::showcase::SPARE
}

/// The list card's geometry from the games list profile (a TATE table on
/// a rotated scene), with the screen's target row count.
fn list_geometry(ctx: &Ctx, app: &App, shared: &Shared) -> rules::ListGeometry {
    let inputs = crate::router::output_scene(app).inputs();
    let derived = zaparoo_app::sizing::derive(&inputs);
    rules::scene_list_geometry(
        &inputs,
        rotated(shared),
        crate::page_bar::games_row_block(shared.games.mode, &derived),
        list_target_rows(ctx, shared),
        pane(shared),
    )
}

/// The detail pane for the list geometry. The text-only list has none and
/// fills the card, so its rows (and the context anchor built on `list_x`)
/// start at the card's edge whatever the setting says.
fn pane(shared: &Shared) -> Option<rules::PaneSide> {
    (!list_only_layout(shared)).then(|| detail_pane_side(&shared.persist.settings))
}

/// The games list profile's card for `inputs`, below a Menu chip band of
/// `row_block` (zero for a screen without chips), for the screens whose
/// lists have no detail pane: the file browser, the pickers and Credits.
pub(crate) fn list_geometry_for(
    inputs: &zaparoo_app::sizing::Inputs,
    crt: bool,
    rotated: bool,
    row_block: i32,
) -> rules::ListGeometry {
    rules::scene_list_geometry(
        inputs,
        rotated,
        row_block,
        rules::list_visible_rows(crt, rotated, None),
        None,
    )
}

/// The Core sort for the list on screen.
fn list_sort(shared: &Shared) -> Option<String> {
    crate::user_lists::core_sort(shared)
}

/// The list's system scope, as Core's argument list.
fn list_scope(shared: &Shared) -> Vec<String> {
    let system = shared.games.list_system.trim();
    if system.is_empty() {
        Vec::new()
    } else {
        vec![system.to_string()]
    }
}

/// Whether a fill of the list on screen would apply the TATE vertical
/// filter now.
fn vertical_now(shared: &Shared) -> bool {
    match shared.games.mode {
        GamesMode::Browse => {
            !shared.games.live
                && crate::tate::applies(shared, std::slice::from_ref(&shared.games.system_id))
        }
        GamesMode::Favorites => crate::tate::applies(shared, &list_scope(shared)),
        GamesMode::Search => crate::search::vertical(shared),
        _ => false,
    }
}

/// The catalog changed: a list whose fill decided the vertical filter
/// before its systems were known reloads under the decision it gets now.
pub fn recheck_vertical(ctx: &Ctx, app: &App) {
    let stale = {
        let shared = lock(&ctx.shared);
        shared.games.vertical != vertical_now(&shared)
    };
    if stale {
        refresh_visibility(ctx, app);
    }
}

/// What a browse request filters on, the same for every page of a fill
/// and for its letters.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct BrowseFilter {
    /// The filter's tags, the deck's the Hub is filtered by, then the
    /// vertical pair when the fill applies it.
    pub tags: Vec<String>,
    /// One flat list of the matches from the folder down. A tag filter and a
    /// deck ask for games, and Core would keep every folder, also those
    /// without one. Vertical games alone
    /// is a setting about the screen, which keeps the folders.
    pub recursive: bool,
}

pub(crate) fn browse_filter(shared: &Shared) -> BrowseFilter {
    let tags = crate::deck_filter::request_tags(shared, crate::browse_filter::active_tags(shared));
    BrowseFilter {
        recursive: !tags.is_empty() && !shared.games.live,
        tags: crate::tate::request_tags(tags, shared.games.vertical),
    }
}

/// A built-in list's page request tags: the list's, then the vertical
/// pair when the fill narrowed to vertical games.
fn list_tags(shared: &Shared) -> Vec<String> {
    let mut tags = vec![crate::user_lists::active(shared).tag().to_string()];
    if let Some(group) = &shared.games.list_group {
        tags.extend(group.tags.iter().cloned());
    }
    crate::tate::request_tags(tags, shared.games.vertical)
}

/// The tag types a list's games must have no value of: the grouped type
/// in its Unknown group.
fn list_untagged(shared: &Shared) -> Vec<String> {
    shared
        .games
        .list_group
        .as_ref()
        .map(Group::untagged)
        .unwrap_or_default()
}

/// A list's next page, short of its size and cursor: the list's systems,
/// its tag filter and the tag types its games lack, in its sort.
fn list_page_params(shared: &Shared) -> MediaSearchParams {
    MediaSearchParams {
        systems: list_scope(shared),
        tags: list_tags(shared),
        untagged: list_untagged(shared),
        sort: list_sort(shared),
        ..MediaSearchParams::default()
    }
}

/// The persisted selection for the active mode and folder level.
fn saved_path(shared: &Shared) -> String {
    match shared.games.mode {
        GamesMode::Browse => shared
            .persist
            .games
            .selected_at_level
            .last()
            .cloned()
            .unwrap_or_default(),
        GamesMode::Favorites => {
            crate::user_lists::games_focus(&shared.persist, crate::user_lists::active(shared)).0
        }
        GamesMode::Recents => shared.persist.recents.selected_path.clone(),
        GamesMode::Search => shared.persist.search.selected_path.clone(),
        GamesMode::Deck => shared.persist.deck.selected_item.clone(),
        GamesMode::Decks => shared.persist.decks.selected_deck.clone(),
        GamesMode::TopPlayed => shared.persist.top_played.selected_path.clone(),
        GamesMode::Recommended => shared.persist.recommended.selected_path.clone(),
        GamesMode::ListGroups => {
            crate::user_lists::groups_focus(&shared.persist, crate::user_lists::active(shared)).0
        }
        GamesMode::TopPlayedGroups => shared.persist.top_played.group.clone(),
    }
}

fn saved_list_top(shared: &Shared) -> Option<usize> {
    match shared.games.mode {
        GamesMode::Browse => shared
            .persist
            .games
            .list_top_at_level
            .get(shared.persist.games.path_stack.len().saturating_sub(1))
            .copied(),
        GamesMode::Favorites => {
            crate::user_lists::games_focus(&shared.persist, crate::user_lists::active(shared)).1
        }
        GamesMode::Recents => shared.persist.recents.list_top,
        GamesMode::Search => shared.persist.search.list_top,
        GamesMode::Deck => shared.persist.deck.list_top,
        GamesMode::Decks => shared.persist.decks.list_top,
        GamesMode::TopPlayed => shared.persist.top_played.list_top,
        GamesMode::Recommended => shared.persist.recommended.list_top,
        GamesMode::ListGroups => {
            crate::user_lists::groups_focus(&shared.persist, crate::user_lists::active(shared)).1
        }
        GamesMode::TopPlayedGroups => shared.persist.top_played.groups_list_top,
    }
}

/// The rows a selection on `index` puts on screen: its grid page, or its
/// list window.
fn view_range(ctx: &Ctx, app: &App, shared: &Shared, index: usize) -> std::ops::Range<usize> {
    let model = &shared.games;
    if showcase_layout(shared).is_some() {
        let reach = showcase_reach();
        let end = model.grid.total_items().max(model.rows.len());
        index.saturating_sub(reach)..(index + reach + 1).min(end)
    } else if list_layout(shared) {
        let visible = list_rows_visible(ctx, app, shared);
        let count = model.rows.len();
        let previous = saved_list_top(shared)
            .unwrap_or_else(|| rules::list_view_top(index, count, visible, None));
        let top = crate::browse_motion::window_top(index, count, visible, previous);
        top..top + visible
    } else {
        let size = model.grid.page_size();
        let start = index / size * size;
        start..start + size
    }
}

/// The selection's rows are not all loaded.
fn view_missing_rows(ctx: &Ctx, app: &App, shared: &Shared) -> bool {
    shared.games.rows.is_positional()
        && !shared.games.rows.is_loaded(view_range(
            ctx,
            app,
            shared,
            shared.games.grid.current_index(),
        ))
}

fn list_restore_needs_rows(ctx: &Ctx, app: &App, shared: &Shared) -> bool {
    if shared.games.rows.is_positional() {
        return view_missing_rows(ctx, app, shared);
    }
    if !list_layout(shared) || !shared.games.has_more() {
        return false;
    }
    let visible = list_rows_visible(ctx, app, shared).max(1);
    let selected = shared.games.grid.current_index();
    if showcase_layout(shared).is_some() {
        return shared.games.rows.len() < selected + showcase_reach();
    }
    let top = saved_list_top(shared)
        .unwrap_or_else(|| selected.saturating_sub(visible / 2))
        .min(selected)
        .max(selected.saturating_sub(visible - 1));
    shared.games.rows.len() < top.saturating_add(visible)
}

fn remember_list_top(shared: &mut Shared, top: usize) {
    match shared.games.mode {
        GamesMode::Browse => {
            let levels = shared.persist.games.path_stack.len();
            shared.persist.games.list_top_at_level.resize(levels, 0);
            if let Some(slot) = shared.persist.games.list_top_at_level.last_mut() {
                *slot = top;
            }
        }
        GamesMode::Favorites => {
            let list = crate::user_lists::active(shared);
            crate::user_lists::set_games_top(&mut shared.persist, list, Some(top));
        }
        GamesMode::Recents => shared.persist.recents.list_top = Some(top),
        GamesMode::Search => shared.persist.search.list_top = Some(top),
        GamesMode::Deck => shared.persist.deck.list_top = Some(top),
        GamesMode::Decks => shared.persist.decks.list_top = Some(top),
        GamesMode::TopPlayed => shared.persist.top_played.list_top = Some(top),
        GamesMode::Recommended => shared.persist.recommended.list_top = Some(top),
        GamesMode::ListGroups => {
            let list = crate::user_lists::active(shared);
            crate::user_lists::set_groups_top(&mut shared.persist, list, Some(top));
        }
        GamesMode::TopPlayedGroups => shared.persist.top_played.groups_list_top = Some(top),
    }
}

fn write_saved_path(shared: &mut Shared, path: String) {
    match shared.games.mode {
        GamesMode::Browse => {
            if let Some(top) = shared.persist.games.selected_at_level.last_mut() {
                *top = path;
            }
        }
        GamesMode::Favorites => {
            let list = crate::user_lists::active(shared);
            crate::user_lists::set_games_path(&mut shared.persist, list, path);
        }
        GamesMode::Recents => shared.persist.recents.selected_path = path,
        GamesMode::Search => shared.persist.search.selected_path = path,
        GamesMode::Deck => shared.persist.deck.selected_item = path,
        GamesMode::Decks => shared.persist.decks.selected_deck = path,
        GamesMode::TopPlayed => shared.persist.top_played.selected_path = path,
        GamesMode::Recommended => shared.persist.recommended.selected_path = path,
        GamesMode::ListGroups => {
            let list = crate::user_lists::active(shared);
            crate::user_lists::set_groups_key(&mut shared.persist, list, path);
        }
        GamesMode::TopPlayedGroups => shared.persist.top_played.group = path,
    }
}

/// The model's copy of what the detail pane's images follow.
fn sync_detail_image(shared: &mut Shared) {
    shared.games.list_images = shared.persist.settings.list_left_right == "image";
    shared
        .games
        .detail_image_type
        .clone_from(&shared.persist.detail_image_type);
}

fn refresh_display(shared: &mut Shared) {
    shared.games.show_tags = shared.persist.settings.show_tags;
    sync_detail_image(shared);
    let show_original = shared.persist.settings.show_original_filenames;
    let language = crate::effective_language(&shared.persist.settings.language);
    shared.games.refresh_display(show_original, &language);
}

fn detail_ctx() -> Option<(Arc<zaparoo_core::client::Client>, Handle)> {
    DETAIL_CTX.get().cloned()
}

/// Client and runtime handle for the detail pane's media.meta fetch.
static DETAIL_CTX: OnceLock<(Arc<zaparoo_core::client::Client>, Handle)> = OnceLock::new();

/// The detail pane's rows from Core (`rules::DetailCache`).
static DETAIL_CACHE: std::sync::Mutex<rules::DetailCache> =
    std::sync::Mutex::new(rules::DetailCache::new(rules::DETAIL_CACHE_BYTES));

/// Core's metadata may have changed: ask again as each row is shown.
pub fn clear_detail_cache() {
    detail_cache().clear();
}

fn detail_cache() -> std::sync::MutexGuard<'static, rules::DetailCache> {
    DETAIL_CACHE
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

pub fn seed_detail_ctx(client: Arc<zaparoo_core::client::Client>, handle: Handle) {
    let _ = DETAIL_CTX.set((client, handle));
}

// ---------- Entry points ----------

/// Systems Accept (and the Hub's system shortcut): a launch-only system
/// runs its script; every fresh browse starts at the system root. Only
/// cold-start restoration reuses the saved folder, game and viewport.
pub fn enter(ctx: &Ctx, app: &App, sys: &SystemInfo) {
    if !sys.zap_script.is_empty() {
        crate::router::launch(ctx, app, sys.zap_script.clone(), &sys.name);
        return;
    }
    crate::perf::open_pressed("system");
    crate::navigation::stage(ctx, app);
    {
        let mut shared = lock(&ctx.shared);
        let games = &mut shared.persist.games;
        games.system_id.clone_from(&sys.id);
        games.path_stack = vec![String::new()];
        games.selected_at_level = vec![String::new()];
        games.list_top_at_level.clear();
        begin_browse_mode(&mut shared, sys);
    }
    browse(ctx, app, "", true);
}

/// A recalled browse position whose folder is gone (Core answered it
/// empty): forget it and browse the system root instead. True when the
/// fallback took over the fill.
fn fall_back_from_recalled_focus(ctx: &Ctx, app: &App, flip: bool) -> bool {
    let (root, direction) = {
        let mut shared = lock(&ctx.shared);
        if !std::mem::take(&mut shared.games.focus_recalled) {
            return false;
        }
        let system_id = shared.games.system_id.clone();
        shared.persist.games.forget_system_focus(&system_id);
        (
            shared
                .persist
                .games
                .path_stack
                .last()
                .cloned()
                .unwrap_or_default(),
            shared.games.folder_direction,
        )
    };
    tracing::info!("remembered folder is gone; browsing the system root");
    browse_with_motion(ctx, app, &root, flip, direction);
    true
}

/// Cold-start re-entry: browse the persisted stack's top level so a kill
/// inside a folder resumes inside that folder.
pub fn enter_restored(ctx: &Ctx, app: &App, sys: &SystemInfo) {
    if !sys.zap_script.is_empty() {
        return;
    }
    let top = {
        let mut shared = lock(&ctx.shared);
        begin_browse_mode(&mut shared, sys);
        let top = shared
            .persist
            .games
            .path_stack
            .last()
            .cloned()
            .unwrap_or_default();
        shared.games.focus_recalled = !top.is_empty();
        top
    };
    browse(ctx, app, &top, true);
}

/// A Hub `system` shortcut lands on Games having skipped Systems; Back
/// then returns to the Hub.
pub fn enter_from_hub(ctx: &Ctx, app: &App, sys: &SystemInfo) {
    crate::navigation::stage(ctx, app);
    {
        let mut shared = lock(&ctx.shared);
        shared.persist.games.entered_from_hub = true;
        shared.persist.systems.system_id.clone_from(&sys.id);
    }
    enter(ctx, app, sys);
}

/// A Hub `folder` shortcut: establish the system, then browse the folder
/// as one pushed level so Back climbs to the system root.
pub fn enter_folder_from_hub(ctx: &Ctx, app: &App, system_id: &str, path: &str) {
    if system_id.is_empty() || path.is_empty() {
        return;
    }
    let system = lock(&ctx.shared)
        .systems
        .iter()
        .find(|s| s.id == system_id)
        .cloned();
    let Some(system) = system else {
        return;
    };
    crate::perf::open_pressed("folder");
    crate::navigation::stage(ctx, app);
    {
        let mut shared = lock(&ctx.shared);
        shared.persist.games.system_id.clone_from(&system.id);
        shared.persist.games.path_stack = vec![String::new(), path.to_string()];
        shared.persist.games.selected_at_level = vec![String::new(), String::new()];
        shared.persist.games.list_top_at_level.clear();
        shared.persist.games.entered_from_hub = true;
        shared.persist.systems.system_id.clone_from(&system.id);
        begin_browse_mode(&mut shared, &system);
    }
    browse(ctx, app, path, true);
}

/// The browse filter changed: reload the folder on screen from its top.
/// A filter lists the matches from that folder down, so the user stays
/// where they are and gets its folders back when it is cleared.
pub(crate) fn refilter(ctx: &Ctx, app: &App) {
    let path = {
        let mut shared = lock(&ctx.shared);
        if shared.games.mode != GamesMode::Browse {
            return;
        }
        write_saved_path(&mut shared, String::new());
        remember_list_top(&mut shared, 0);
        // The letters belong to the list that was filtered. Bumping the
        // ticket retires a fetch still in flight with the old filter.
        shared.letter_seq += 1;
        shared.letter_buckets.clear();
        shared.letter_scope = None;
        shared.games.browse_path.clone()
    };
    browse(ctx, app, &path, false);
}

fn begin_browse_mode(shared: &mut Shared, sys: &SystemInfo) {
    let name = crate::systems::display_name(shared, &sys.id);
    let model = &mut shared.games;
    model.mode = GamesMode::Browse;
    model.system_id.clone_from(&sys.id);
    model.system_name = name;
    model.focus_armed = false;
    model.restore_done = false;
    model.focus_recalled = false;
    set_live(shared, false);
}

/// Whether Browse reads from disk; kept in the model, the persisted state
/// and the chip row's surface together.
fn set_live(shared: &mut Shared, live: bool) {
    shared.games.live = live;
    shared.persist.games.live = live;
    crate::page_bar::set_live_browse(live);
}

/// Browse a live folder: no system, titled by the folder it starts from.
fn begin_live_mode(shared: &mut Shared, root: &str) {
    let model = &mut shared.games;
    model.mode = GamesMode::Browse;
    model.system_id.clear();
    model.system_name = zaparoo_app::hub::folder_name_for_path(root);
    model.focus_armed = false;
    model.restore_done = false;
    model.focus_recalled = false;
    set_live(shared, true);
}

/// A Hub live folder tile: browse `path` straight from disk. The folder is
/// the stack's base, so Back climbs to it and then returns to the Hub.
pub fn enter_live_folder_from_hub(ctx: &Ctx, app: &App, path: &str) {
    if path.is_empty() {
        return;
    }
    crate::perf::open_pressed("folder");
    crate::navigation::stage(ctx, app);
    {
        let mut shared = lock(&ctx.shared);
        let games = &mut shared.persist.games;
        games.system_id.clear();
        games.path_stack = vec![path.to_string()];
        games.selected_at_level = vec![String::new()];
        games.list_top_at_level.clear();
        games.entered_from_hub = true;
        begin_live_mode(&mut shared, path);
    }
    browse(ctx, app, path, true);
}

/// Cold-start re-entry into a live folder: the persisted stack's top
/// level, as `enter_restored` does for a system.
pub fn enter_live_restored(ctx: &Ctx, app: &App) {
    let top = {
        let mut shared = lock(&ctx.shared);
        let root = shared
            .persist
            .games
            .path_stack
            .first()
            .cloned()
            .unwrap_or_default();
        if root.is_empty() {
            return;
        }
        begin_live_mode(&mut shared, &root);
        shared
            .persist
            .games
            .path_stack
            .last()
            .cloned()
            .unwrap_or_default()
    };
    browse(ctx, app, &top, true);
}

/// A built-in list (a Hub action): the games with its flag, all of them,
/// or, on a restore of a grouped list, the system or group it was left in.
/// A list grouped by a tag with no group kept opens on its groups.
pub fn enter_list(ctx: &Ctx, app: &App, list: Flag, entry: EntryMode) {
    let restore = entry == EntryMode::Restore;
    let kept = {
        let shared = lock(&ctx.shared);
        let grouping = crate::user_lists::grouping(&shared, list);
        grouping.by_tag().then(|| {
            GroupKey::from_token(&crate::user_lists::groups_focus(&shared.persist, list).0)
                .filter(|key| restore && Some(key.kind()) == grouping.tag_type())
        })
    };
    if let Some(None) = kept {
        enter_list_groups(ctx, app, list, entry);
        return;
    }
    crate::navigation::stage(ctx, app);
    {
        let mut shared = lock(&ctx.shared);
        crate::user_lists::set_active(&mut shared, app, list);
        if entry == EntryMode::Fresh {
            crate::user_lists::reset_games(&mut shared.persist, list);
        }
        shared.games.list_system =
            if restore && crate::user_lists::grouping(&shared, list) == ListGrouping::System {
                crate::user_lists::systems_focus(&shared.persist, list).0
            } else {
                String::new()
            };
        // A restore knows the group by its key alone; the fill looks it
        // up when its filter needs Core's values.
        shared.games.list_group = kept.flatten().map(groups::stand_in);
    }
    enter_flat(ctx, app, GamesMode::Favorites, true);
}

/// A list grouped by a tag: its groups, on the one kept for it. Fresh (a
/// Hub action) starts on the first.
pub fn enter_list_groups(ctx: &Ctx, app: &App, list: Flag, entry: EntryMode) {
    crate::navigation::stage(ctx, app);
    {
        let mut shared = lock(&ctx.shared);
        crate::user_lists::set_active(&mut shared, app, list);
        if entry == EntryMode::Fresh {
            crate::user_lists::reset_groups(&mut shared.persist, list);
        }
        shared.games.list_system.clear();
        shared.games.list_group = None;
    }
    enter_flat(ctx, app, GamesMode::ListGroups, true);
}

/// One group's games in the list on screen, from the list's groups.
fn enter_list_group(ctx: &Ctx, app: &App, group: Group) {
    crate::navigation::stage(ctx, app);
    {
        let mut shared = lock(&ctx.shared);
        let list = crate::user_lists::active(&shared);
        crate::user_lists::set_groups_key(&mut shared.persist, list, group.key.token());
        crate::user_lists::reset_games(&mut shared.persist, list);
        shared.games.list_system.clear();
        shared.games.list_group = Some(group);
    }
    enter_flat(ctx, app, GamesMode::Favorites, true);
}

/// One system's games in the list on screen, from the list's systems.
pub fn enter_list_for_system(ctx: &Ctx, app: &App, system_id: &str) {
    crate::navigation::stage(ctx, app);
    {
        let mut shared = lock(&ctx.shared);
        let list = crate::user_lists::active(&shared);
        shared.games.list_system = system_id.to_string();
        shared.games.list_group = None;
        crate::user_lists::set_systems_path(&mut shared.persist, list, system_id.to_string());
        crate::user_lists::reset_games(&mut shared.persist, list);
    }
    enter_flat(ctx, app, GamesMode::Favorites, true);
}

/// The sort or the grouping changed: refill the list in place.
pub fn refresh_list(ctx: &Ctx, app: &App) {
    enter_flat(ctx, app, GamesMode::Favorites, false);
}

/// A game's collections changed in Core, from here or another client:
/// the rows that are that game take its flags, and so does the Options
/// strip when the open menu is about it. The message names one file, so a
/// multi-disc game, whose discs share their flags, asks Core for the set's.
/// A message about the folder itself only says whether it is hidden.
pub(crate) fn apply_tags_changed(
    ctx: &Ctx,
    app: &App,
    changed: &zaparoo_core::collections::MediaTagsChanged,
) {
    show_changed_flags(ctx, app, user_flags(&changed.tags), |row, system| {
        !row.multi_disc
            && row.path == changed.path
            && (changed.system.is_empty() || system == changed.system)
    });
    let Some(system) = changed_disc_set(&lock(&ctx.shared), changed) else {
        return;
    };
    let Some(folder) = zaparoo_app::multi_disc::folder_of(&changed.path).map(str::to_string) else {
        return;
    };
    // Discs change one after another: only the newest answer counts.
    let key = format!("{system}\u{0}{folder}\u{0}set");
    let ticket = lock(&ctx.shared).flag_requests.begin(&key);
    let client = ctx.store.client();
    let params = MediaMetaParams::for_media(system.clone(), changed.path.clone());
    let ctx2 = ctx.clone();
    let weak = app.as_weak();
    ctx.handle.spawn(async move {
        let result = client.media_meta(params).await;
        let _ = weak.upgrade_in_event_loop(move |app| {
            let newest = lock(&ctx2.shared).flag_requests.settle(&key, ticket);
            match result {
                Ok(result) if newest => {
                    apply_disc_set_flags(&ctx2, &app, &system, &folder, &result.media);
                }
                Ok(_) => {}
                Err(e) => tracing::warn!("disc set flags failed for {folder}: {}", e.message),
            }
        });
    });
}

/// The system of the multi-disc game on screen, or under a Hub menu, that
/// has the changed file as one of its discs.
fn changed_disc_set(
    shared: &Shared,
    changed: &zaparoo_core::collections::MediaTagsChanged,
) -> Option<String> {
    let folder = zaparoo_app::multi_disc::folder_of(&changed.path)?;
    let hub = match &shared.hub.menu_target {
        crate::hub::MenuTarget::Game { row, system } => Some((&**row, system.as_str())),
        _ => None,
    };
    shared
        .games
        .rows
        .iter()
        .map(|row| (row, row.system_or(&shared.games.system_id)))
        .chain(hub)
        .find(|(row, system)| {
            row.disc_folder() == Some(folder)
                && (changed.system.is_empty() || *system == changed.system)
        })
        .map(|(_, system)| system.to_string())
}

/// Show the flags Core gave for one disc of the set in `folder` on every row
/// of that game. A Core that answers for the one disc alone, without the
/// multi-disc mark, says nothing about the set.
pub(crate) fn apply_disc_set_flags(
    ctx: &Ctx,
    app: &App,
    system: &str,
    folder: &str,
    media: &MediaMeta,
) {
    if !media.multi_disc {
        return;
    }
    show_changed_flags(ctx, app, user_flags(&media.tags), |row, row_system| {
        row.disc_folder() == Some(folder) && row_system == system
    });
}

/// Give `flags` to the rows `same` picks by row and system, and to the
/// Options strip when the open menu is about one of them.
fn show_changed_flags(ctx: &Ctx, app: &App, flags: Flags, same: impl Fn(&GameRow, &str) -> bool) {
    let (repaint, menu_row) = {
        let mut shared = lock(&ctx.shared);
        let fallback = shared.games.system_id.clone();
        let mut repaint = false;
        for row in shared
            .games
            .rows
            .iter_mut()
            .filter(|row| same(row, row.system_or(&fallback)))
        {
            repaint |= row.flags != flags;
            row.flags = flags;
        }
        let menu_row = match shared.context_owner {
            crate::router::ContextOwner::Games => shared
                .games
                .rows
                .get(shared.context_target)
                .is_some_and(|row| same(row, row.system_or(&fallback))),
            crate::router::ContextOwner::Hub => {
                if let crate::hub::MenuTarget::Game { row, system } = &mut shared.hub.menu_target {
                    let hit = same(row, system);
                    if hit {
                        row.flags = flags;
                    }
                    hit
                } else {
                    false
                }
            }
            crate::router::ContextOwner::Systems => false,
        };
        (repaint, menu_row)
    };
    if menu_row {
        let seq = crate::router::context_seq(ctx);
        crate::router::show_strip_flags(ctx, app, seq, flags);
    }
    let shell = app.global::<crate::Shell>();
    let mode = lock(&ctx.shared).games.mode;
    if repaint && shell.get_active_screen() == mode.screen() && !shell.get_transitioning() {
        render(ctx, app);
    }
}

/// Visibility changes retire letter offsets and cursor chains. Settings can
/// change visibility while another screen is active; only refill a visible list.
pub fn refresh_visibility(ctx: &Ctx, app: &App) {
    let (mode, path) = {
        let mut shared = lock(&ctx.shared);
        shared.letter_seq += 1;
        shared.letter_scope = None;
        shared.letter_buckets.clear();
        (shared.games.mode, shared.games.browse_path.clone())
    };
    let shell = app.global::<crate::Shell>();
    if shell.get_active_screen() != mode.screen() || shell.get_transitioning() {
        let mut shared = lock(&ctx.shared);
        shared.games.positional_stale = shared.games.rows.is_positional();
        return;
    }
    let reload_position = {
        let shared = lock(&ctx.shared);
        shared
            .games
            .rows
            .is_positional()
            .then(|| shared.games.grid.current_index())
    };
    let hidden_selection = {
        let shared = lock(&ctx.shared);
        mode == GamesMode::Browse
            && !shared.show_hidden
            && !crate::browse_filter::shows_hidden(&shared)
            && shared.games.current().is_some_and(|row| row.is_hidden)
    };
    if hidden_selection {
        write_saved_path(&mut lock(&ctx.shared), String::new());
    } else {
        persist_now(ctx);
    }
    match mode {
        GamesMode::Browse => {
            browse(ctx, app, &path, false);
            // Set after `browse`, whose fresh fill forgets any older one.
            lock(&ctx.shared).games.reload_position = reload_position;
        }
        GamesMode::Favorites
        | GamesMode::Recents
        | GamesMode::Search
        | GamesMode::Deck
        | GamesMode::Decks
        | GamesMode::TopPlayed
        | GamesMode::Recommended
        | GamesMode::ListGroups
        | GamesMode::TopPlayedGroups => {
            enter_flat(ctx, app, mode, false);
        }
    }
}

/// Core's list changed under an open positional list: a rescan finished, or
/// its visibility rules did. The rows stay up with the header cue while the
/// first page reloads and the selection is looked up again.
pub fn reload_positional(ctx: &Ctx, app: &App) {
    {
        let shared = lock(&ctx.shared);
        if shared.games.mode != GamesMode::Browse || !shared.games.rows.is_positional() {
            return;
        }
    }
    ctx.store.invalidate(&Tag::any(MediaBrowseEndpoint::NAME));
    let busy = {
        let shared = lock(&ctx.shared);
        shared.games.loading
    };
    if busy {
        lock(&ctx.shared).games.positional_stale = true;
        return;
    }
    refresh_visibility(ctx, app);
}

/// Search results (the Search screen's submit): media matching the search
/// held in `persist.search`.
pub fn enter_search(ctx: &Ctx, app: &App, entry: EntryMode) {
    crate::navigation::stage(ctx, app);
    if entry == EntryMode::Fresh {
        let mut shared = lock(&ctx.shared);
        shared.persist.search.selected_path.clear();
        shared.persist.search.list_top = None;
    }
    enter_flat(ctx, app, GamesMode::Search, true);
}

/// The same, focused on a result the Search screen's preview named.
pub fn enter_search_at(ctx: &Ctx, app: &App, path: &str) {
    crate::navigation::stage(ctx, app);
    {
        let mut shared = lock(&ctx.shared);
        shared.persist.search.selected_path = path.to_string();
        shared.persist.search.list_top = None;
    }
    enter_flat(ctx, app, GamesMode::Search, true);
}

/// The Deck screen, on the deck `persist.deck` names. Fresh starts on its
/// first item; a restore or a return lands on the saved one.
pub fn enter_deck(ctx: &Ctx, app: &App, entry: EntryMode) {
    crate::navigation::stage(ctx, app);
    {
        let mut shared = lock(&ctx.shared);
        if entry == EntryMode::Fresh {
            shared.persist.deck.selected_item.clear();
            shared.persist.deck.list_top = None;
        }
        shared.games.moving = None;
        shared.games.list_system.clear();
        shared.games.list_group = None;
    }
    enter_flat(ctx, app, GamesMode::Deck, true);
}

/// Refill the Deck screen in place after the deck changed in Core.
pub fn refresh_deck(ctx: &Ctx, app: &App) {
    persist_now(ctx);
    enter_flat(ctx, app, GamesMode::Deck, false);
}

/// The Decks screen: the user's own decks and the ones the account saved.
/// Fresh starts on the first; a restore or a return lands on the saved one.
pub fn enter_decks(ctx: &Ctx, app: &App, entry: EntryMode) {
    crate::navigation::stage(ctx, app);
    {
        let mut shared = lock(&ctx.shared);
        if entry == EntryMode::Fresh {
            shared.persist.decks = zaparoo_core::persist::DecksState::default();
        }
        shared.games.list_system.clear();
        shared.games.list_group = None;
    }
    enter_flat(ctx, app, GamesMode::Decks, true);
}

/// Refill the Decks screen in place from the deck list.
pub fn refresh_decks(ctx: &Ctx, app: &App) {
    persist_now(ctx);
    enter_flat(ctx, app, GamesMode::Decks, false);
}

/// Top played (Hub action): Core's most played games, or their systems
/// when the list is grouped.
pub fn enter_top_played(ctx: &Ctx, app: &App, entry: EntryMode) {
    let (grouping, kept) = {
        let shared = lock(&ctx.shared);
        let top = &shared.persist.top_played;
        let grouping = zaparoo_app::top_played::grouping(&top.grouping);
        let kept = GroupKey::from_token(&top.group)
            .filter(|key| entry == EntryMode::Restore && Some(key.kind()) == grouping.tag_type());
        (grouping, kept)
    };
    if grouping == ListGrouping::System && entry == EntryMode::Fresh {
        crate::systems::enter_top_played(ctx, app, entry);
        return;
    }
    if grouping.by_tag() && kept.is_none() {
        enter_top_played_groups(ctx, app, entry);
        return;
    }
    crate::navigation::stage(ctx, app);
    {
        let mut shared = lock(&ctx.shared);
        if entry == EntryMode::Fresh {
            shared.persist.top_played.selected_path.clear();
            shared.persist.top_played.list_top = None;
        }
        shared.games.list_system = if grouping == ListGrouping::System {
            shared.persist.top_played.system_id.clone()
        } else {
            String::new()
        };
        shared.games.list_group = kept.map(groups::stand_in);
    }
    enter_flat(ctx, app, GamesMode::TopPlayed, true);
}

/// Top played grouped by a tag: its groups, on the one kept for it.
pub fn enter_top_played_groups(ctx: &Ctx, app: &App, entry: EntryMode) {
    crate::navigation::stage(ctx, app);
    {
        let mut shared = lock(&ctx.shared);
        if entry == EntryMode::Fresh {
            shared.persist.top_played.group.clear();
            shared.persist.top_played.groups_list_top = None;
        }
        shared.games.list_system.clear();
        shared.games.list_group = None;
    }
    enter_flat(ctx, app, GamesMode::TopPlayedGroups, true);
}

/// One group's most played games, from Top played's groups.
fn enter_top_played_group(ctx: &Ctx, app: &App, group: Group) {
    crate::navigation::stage(ctx, app);
    {
        let mut shared = lock(&ctx.shared);
        let top = &mut shared.persist.top_played;
        top.group = group.key.token();
        top.selected_path.clear();
        top.list_top = None;
        shared.games.list_system.clear();
        shared.games.list_group = Some(group);
    }
    enter_flat(ctx, app, GamesMode::TopPlayed, true);
}

/// One system's most played games, from Top played's systems.
pub fn enter_top_played_for_system(ctx: &Ctx, app: &App, system_id: &str) {
    crate::navigation::stage(ctx, app);
    {
        let mut shared = lock(&ctx.shared);
        shared.games.list_system = system_id.to_string();
        shared.games.list_group = None;
        shared.persist.top_played.system_id = system_id.to_string();
        shared.persist.top_played.selected_path.clear();
        shared.persist.top_played.list_top = None;
    }
    enter_flat(ctx, app, GamesMode::TopPlayed, true);
}

/// Refill a Top played screen on show after play history changed.
pub fn refresh_top_played(ctx: &Ctx, app: &App) {
    let visible = lock(&ctx.shared).games.mode == GamesMode::TopPlayed
        && app.global::<crate::Shell>().get_active_screen() == crate::Screen::TopPlayed;
    if visible {
        enter_flat(ctx, app, GamesMode::TopPlayed, false);
    }
}

/// Recommended (Hub action): what Core suggests the active profile plays
/// next.
pub fn enter_recommended(ctx: &Ctx, app: &App, entry: EntryMode) {
    crate::navigation::stage(ctx, app);
    if entry == EntryMode::Fresh {
        lock(&ctx.shared).persist.recommended = RecentsState::default();
    }
    enter_flat(ctx, app, GamesMode::Recommended, true);
}

/// Refill a visible Recommended screen after what it is built from
/// changed: play history, a collection, a deck or the active profile.
pub fn refresh_recommended(ctx: &Ctx, app: &App) {
    let visible = lock(&ctx.shared).games.mode == GamesMode::Recommended
        && app.global::<crate::Shell>().get_active_screen() == crate::Screen::Recommended;
    if visible {
        enter_flat(ctx, app, GamesMode::Recommended, false);
    }
}

/// Recently played (Hub action): Core's play history.
pub fn enter_recents(ctx: &Ctx, app: &App, entry: EntryMode) {
    crate::navigation::stage(ctx, app);
    if entry == EntryMode::Fresh {
        lock(&ctx.shared).persist.recents = RecentsState::default();
    }
    enter_flat(ctx, app, GamesMode::Recents, true);
}

/// Refill an already-visible Recently Played screen after Core records
/// a completed launch. Other game-style screens keep their current data.
pub fn refresh_recents(ctx: &Ctx, app: &App) {
    let visible = {
        let shared = lock(&ctx.shared);
        shared.games.mode == GamesMode::Recents
    };
    if visible {
        enter_flat(ctx, app, GamesMode::Recents, false);
    }
}

/// Refill a visible Games or collection list in place after a game was
/// launched, when it holds a multi-disc folder: Core points each folder at
/// the disc last played from it, so the row's launch target and art may have
/// changed. A list out of sight asks Core again when it next opens.
pub fn refresh_after_launch(ctx: &Ctx, app: &App) {
    ctx.store.invalidate(&Tag::DISC_SETS);
    let (mode, path) = {
        let shared = lock(&ctx.shared);
        let model = &shared.games;
        if !matches!(model.mode, GamesMode::Browse | GamesMode::Favorites)
            || !model.rows.iter().any(|row| row.multi_disc)
        {
            return;
        }
        (model.mode, model.browse_path.clone())
    };
    let shell = app.global::<crate::Shell>();
    if shell.get_active_screen() != mode.screen() || shell.get_transitioning() {
        return;
    }
    persist_now(ctx);
    if mode == GamesMode::Browse {
        browse(ctx, app, &path, false);
    } else {
        enter_flat(ctx, app, mode, false);
    }
}

fn enter_flat(ctx: &Ctx, app: &App, mode: GamesMode, flip: bool) {
    let (ticket, page_size, sort, scope, search, list, top_system, vertical, grouped) = {
        let mut shared = lock(&ctx.shared);
        let size = page_size(ctx, app, &shared);
        let sort = list_sort(&shared);
        let scope = list_scope(&shared);
        let top_system = shared.games.list_system.clone();
        let list = crate::user_lists::active(&shared);
        let search = crate::search::args(&shared);
        let grouped = Grouped::of(&shared, mode, list);
        let vertical = match mode {
            GamesMode::Favorites | GamesMode::ListGroups => crate::tate::applies(&shared, &scope),
            GamesMode::Search => crate::search::vertical(&shared),
            _ => false,
        };
        let model = &mut shared.games;
        model.mode = mode;
        model.vertical = vertical;
        model.system_id.clear();
        model.system_name.clear();
        model.browse_path.clear();
        model.total_known = false;
        model.total_files = 0;
        model.total_dirs = 0;
        model.focus_armed = false;
        model.restore_done = false;
        model.focus_recalled = false;
        (
            begin_fill(model),
            size,
            sort,
            scope,
            search,
            list,
            top_system,
            vertical,
            grouped,
        )
    };
    if flip {
        crate::router::begin_pending(app, mode.screen());
    } else {
        render(ctx, app);
    }
    let user_list = crate::user_lists::user_list(list);
    match mode {
        GamesMode::Favorites => fill_list_games(
            ctx,
            app,
            (ticket, flip),
            UserListArgs::new(user_list, page_size, sort, scope),
            vertical,
            grouped,
            list,
        ),
        GamesMode::ListGroups => {
            fill_list_groups(ctx, app, (ticket, flip), user_list, vertical, grouped);
        }
        GamesMode::TopPlayedGroups => fill_top_played_groups(ctx, app, (ticket, flip), grouped),
        GamesMode::TopPlayed if grouped.group.is_some() => {
            fill_top_played_group(ctx, app, (ticket, flip), grouped);
        }
        GamesMode::Search => {
            fill_from::<MediaSearchEndpoint>(ctx, app, search, (ticket, flip), search_page);
        }
        GamesMode::Recents => fill_from::<MediaHistoryEndpoint>(
            ctx,
            app,
            HistoryArgs::new(Vec::new(), page_size),
            (ticket, flip),
            |result| {
                (
                    result.entries.iter().map(GameRow::from).collect(),
                    next_cursor(result.pagination.as_ref()),
                )
            },
        ),
        GamesMode::Deck => fill_deck(ctx, app, (ticket, flip)),
        GamesMode::Decks => {
            fill_from::<DecksEndpoint>(
                ctx,
                app,
                DecksParams::default(),
                (ticket, flip),
                |result| (crate::decks::rows_of(&result.decks), None),
            );
        }
        GamesMode::TopPlayed => fill_from::<MediaHistoryTopEndpoint>(
            ctx,
            app,
            TopArgs::new(&top_system),
            (ticket, flip),
            |result| (result.entries.iter().map(GameRow::from).collect(), None),
        ),
        GamesMode::Recommended => {
            fill_from::<MediaRecommendedEndpoint>(ctx, app, (), (ticket, flip), |result| {
                (result.queue().iter().map(GameRow::from).collect(), None)
            });
        }
        GamesMode::Browse => {}
    }
}

/// Fill the Deck screen from the open deck: every item at once, in the
/// deck's order (a deck holds at most 120). The deck itself is kept for
/// the title, the menus and the cover keys.
fn fill_deck(ctx: &Ctx, app: &App, fill: (u64, bool)) {
    let (ticket, flip) = fill;
    let deck_id = lock(&ctx.shared).persist.deck.deck_id.clone();
    let resource = ctx.store.subscribe::<DeckEndpoint>(deck_id);
    let mut rx = resource.subscribe();
    let weak = app.as_weak();
    let ctx2 = ctx.clone();
    let task = ctx.handle.spawn(async move {
        loop {
            let snapshot = rx.borrow_and_update().clone();
            match snapshot {
                ResourceStatus::Ready(deck) => {
                    let _ = weak.upgrade_in_event_loop(move |app| {
                        {
                            let mut shared = lock(&ctx2.shared);
                            if shared.games.ticket != ticket {
                                return;
                            }
                            shared.games.deck = Some(deck.clone());
                        }
                        crate::decks::publish_open(&ctx2, &app);
                        apply_fill(
                            &ctx2,
                            &app,
                            ticket,
                            crate::decks::rows(&deck),
                            None,
                            None,
                            flip,
                        );
                    });
                    return;
                }
                ResourceStatus::Errored { message, .. } => {
                    let _ = weak.upgrade_in_event_loop(move |app| {
                        show_error(&ctx2, &app, ticket, &message, flip);
                    });
                    return;
                }
                ResourceStatus::Idle | ResourceStatus::Loading => {}
            }
            if rx.changed().await.is_err() {
                return;
            }
        }
    });
    lock(&ctx.shared).games.fill_task.replace(task);
}

/// One page of rows and the cursor for the next, if any.
type Page = (Vec<GameRow>, Option<String>);

fn search_page(result: &MediaSearchResult) -> Page {
    (
        result.results.iter().map(GameRow::from).collect(),
        next_cursor(result.pagination.as_ref()),
    )
}

/// Fill a list's games, or one group's: the group's tags (or the tag types
/// it lacks) narrow the list. A restored group is known by its key alone,
/// so Core names it (and a rolled-up value's subvalues) before the games
/// are asked for; a group that is gone lands on the groups screen instead.
fn fill_list_games(
    ctx: &Ctx,
    app: &App,
    fill: (u64, bool),
    base: UserListArgs,
    vertical: bool,
    grouped: Grouped,
    list: Flag,
) {
    let (ticket, flip) = fill;
    let games = move |group: Option<&Group>| {
        let args = base.clone().with_tags(crate::tate::request_tags(
            group.map(|group| group.tags.clone()).unwrap_or_default(),
            vertical,
        ));
        match group {
            Some(group) => args.with_untagged(group.untagged()),
            None => args,
        }
    };
    let group = match grouped.group {
        Some(group) if group.count == 0 => group,
        group => {
            fill_from::<MediaUserListEndpoint>(ctx, app, games(group.as_ref()), fill, search_page);
            return;
        }
    };
    let grouping = grouped.grouping;
    let lookup = ListGroupsArgs {
        list: games(None).list,
        tag_type: group.key.kind().to_string(),
        rollup: grouping.rolls_up(),
        tags: crate::tate::request_tags(Vec::new(), vertical),
    };
    let task = settled::<ListGroupsEndpoint>(ctx, app, lookup, move |ctx, app, found| {
        let found = match found {
            Ok(result) => groups_from(grouping, &result)
                .into_iter()
                .find(|candidate| candidate.key == group.key),
            Err(message) => {
                show_error(ctx, app, ticket, &message, flip);
                return;
            }
        };
        let group = {
            let mut shared = lock(&ctx.shared);
            if shared.games.ticket != ticket {
                return;
            }
            let Some(group) = found else {
                drop(shared);
                enter_list_groups(ctx, app, list, EntryMode::Restore);
                return;
            };
            shared.games.list_group = Some(group.clone());
            group
        };
        fill_from::<MediaUserListEndpoint>(
            ctx,
            app,
            games(Some(&group)),
            (ticket, flip),
            search_page,
        );
    });
    lock(&ctx.shared).games.fill_task.replace(task);
}

/// Fill a list's groups from Core's counts of its tags.
fn fill_list_groups(
    ctx: &Ctx,
    app: &App,
    fill: (u64, bool),
    list: zaparoo_core::collections::UserList,
    vertical: bool,
    grouped: Grouped,
) {
    let (ticket, flip) = fill;
    let grouping = grouped.grouping;
    let args = ListGroupsArgs {
        list,
        tag_type: grouping.tag_type().unwrap_or_default().to_string(),
        rollup: grouping.rolls_up(),
        tags: crate::tate::request_tags(Vec::new(), vertical),
    };
    let kept = grouped.kept;
    let task =
        settled::<ListGroupsEndpoint>(ctx, app, args, move |ctx, app, result| match result {
            Ok(result) => {
                let found = groups_from(grouping, &result);
                land_groups(ctx, app, fill, found, kept.as_ref());
            }
            Err(message) => show_error(ctx, app, ticket, &message, flip),
        });
    lock(&ctx.shared).games.fill_task.replace(task);
}

/// Each top entry's tags as (type, value, label).
fn top_tags(entry: &MediaHistoryTopEntry) -> impl Iterator<Item = (&str, &str, &str)> {
    entry
        .tags
        .iter()
        .map(|tag| (tag.tag_type.as_str(), tag.tag.as_str(), tag.label.as_str()))
}

/// Fill Top played's groups from its entries' tags: the list is bounded,
/// so the counts are exact without asking Core.
fn fill_top_played_groups(ctx: &Ctx, app: &App, fill: (u64, bool), grouped: Grouped) {
    let (ticket, flip) = fill;
    let grouping = grouped.grouping;
    let kept = grouped.kept;
    let task =
        settled::<MediaHistoryTopEndpoint>(ctx, app, TopArgs::new(""), move |ctx, app, result| {
            match result {
                Ok(result) => {
                    let found = groups::groups_of(grouping, result.entries.iter().map(top_tags));
                    land_groups(ctx, app, fill, found, kept.as_ref());
                }
                Err(message) => show_error(ctx, app, ticket, &message, flip),
            }
        });
    lock(&ctx.shared).games.fill_task.replace(task);
}

/// Fill one Top played group: the entries that fall in it. A restored
/// group is known by its key alone, so it takes its name from the entries;
/// a group that is gone lands on the groups screen instead.
fn fill_top_played_group(ctx: &Ctx, app: &App, fill: (u64, bool), grouped: Grouped) {
    let (ticket, flip) = fill;
    let grouping = grouped.grouping;
    let Some(key) = grouped.group.map(|group| group.key) else {
        return;
    };
    let task =
        settled::<MediaHistoryTopEndpoint>(ctx, app, TopArgs::new(""), move |ctx, app, result| {
            match result {
                Ok(result) => {
                    let found = groups::groups_of(grouping, result.entries.iter().map(top_tags))
                        .into_iter()
                        .find(|candidate| candidate.key == key);
                    {
                        let mut shared = lock(&ctx.shared);
                        if shared.games.ticket != ticket {
                            return;
                        }
                        let Some(group) = found else {
                            drop(shared);
                            enter_top_played_groups(ctx, app, EntryMode::Restore);
                            return;
                        };
                        shared.games.list_group = Some(group);
                    }
                    let rows = result
                        .entries
                        .iter()
                        .filter(|entry| {
                            groups::holds(
                                grouping,
                                &key,
                                top_tags(entry).map(|(kind, value, _)| (kind, value)),
                            )
                        })
                        .map(GameRow::from)
                        .collect();
                    apply_fill(ctx, app, ticket, rows, None, None, flip);
                }
                Err(message) => show_error(ctx, app, ticket, &message, flip),
            }
        });
    lock(&ctx.shared).games.fill_task.replace(task);
}

/// What a list's grouping means for one fill: how it is grouped, the
/// group a list of games is scoped to, and the group a groups screen lands
/// on.
struct Grouped {
    grouping: ListGrouping,
    group: Option<Group>,
    kept: Option<GroupKey>,
}

impl Grouped {
    fn of(shared: &Shared, mode: GamesMode, list: Flag) -> Self {
        let top = &shared.persist.top_played;
        let (grouping, kept) = match mode {
            GamesMode::Favorites | GamesMode::ListGroups => (
                crate::user_lists::grouping(shared, list),
                crate::user_lists::groups_focus(&shared.persist, list).0,
            ),
            GamesMode::TopPlayed | GamesMode::TopPlayedGroups => (
                zaparoo_app::top_played::grouping(&top.grouping),
                top.group.clone(),
            ),
            _ => (ListGrouping::None, String::new()),
        };
        Self {
            grouping,
            group: shared.games.list_group.clone(),
            kept: GroupKey::from_token(&kept),
        }
    }
}

/// A list's groups from Core's scoped tags.
fn groups_from(grouping: ListGrouping, result: &ListGroupsResult) -> Vec<Group> {
    let counted: Vec<groups::TagCount> = result
        .counted
        .iter()
        .map(|tag| groups::TagCount {
            value: tag.tag.clone(),
            label: tag.label.clone(),
            count: u32::try_from(tag.count).unwrap_or(0),
        })
        .collect();
    groups::build(
        grouping,
        &counted,
        &result.values,
        u32::try_from(result.unknown).unwrap_or(0),
    )
}

/// A group's name in the reader's language.
pub(crate) fn group_name(app: &App, group: &Group) -> String {
    crate::game_info_data::name_text(app, &groups::name(group))
}

/// Fill a groups screen: its groups in order, on the kept one, or the one
/// that now sorts in its place when it is gone.
fn land_groups(
    ctx: &Ctx,
    app: &App,
    fill: (u64, bool),
    mut found: Vec<Group>,
    kept: Option<&GroupKey>,
) {
    let (ticket, flip) = fill;
    groups::order(&mut found, |group| group_name(app, group));
    let landed = groups::landing(&found, kept, |group| group_name(app, group));
    let rows: Vec<GameRow> = found
        .into_iter()
        .map(|group| {
            let name = group_name(app, &group);
            GameRow::from_group(group, &name)
        })
        .collect();
    fill_rows(ctx, app, ticket, rows.into(), None, None, flip, landed);
}

/// Fill a flat list from an endpoint's first page: wait for the shared
/// resource to settle, then apply its rows or show its error. `fill` is
/// the fill's ticket and whether it flips to the screen when it lands.
fn fill_from<E: Endpoint>(
    ctx: &Ctx,
    app: &App,
    args: E::Args,
    fill: (u64, bool),
    rows: fn(&E::Output) -> Page,
) {
    let (ticket, flip) = fill;
    let task = settled::<E>(ctx, app, args, move |ctx, app, result| match result {
        Ok(result) => {
            let (rows, cursor) = rows(&result);
            apply_fill(ctx, app, ticket, rows, cursor, None, flip);
        }
        Err(message) => show_error(ctx, app, ticket, &message, flip),
    });
    lock(&ctx.shared).games.fill_task.replace(task);
}

/// Wait for an endpoint's shared resource to settle and hand its result,
/// or Core's error, to `done` on the event loop. The caller keeps the task
/// and checks its own ticket in `done`.
pub(crate) fn settled<E: Endpoint>(
    ctx: &Ctx,
    app: &App,
    args: E::Args,
    done: impl FnOnce(&Ctx, &App, Result<E::Output, String>) + Send + 'static,
) -> tokio::task::JoinHandle<()> {
    let resource = ctx.store.subscribe::<E>(args);
    let mut rx = resource.subscribe();
    let weak = app.as_weak();
    let ctx2 = ctx.clone();
    ctx.handle.spawn(async move {
        loop {
            let snapshot = rx.borrow_and_update().clone();
            let result = match snapshot {
                ResourceStatus::Ready(result) => Ok(result),
                ResourceStatus::Errored { message, .. } => Err(message),
                ResourceStatus::Idle | ResourceStatus::Loading => {
                    if rx.changed().await.is_err() {
                        return;
                    }
                    continue;
                }
            };
            let _ = weak.upgrade_in_event_loop(move |app| done(&ctx2, &app, result));
            return;
        }
    })
}

pub(crate) fn next_cursor(
    pagination: Option<&zaparoo_core::media_types::Pagination>,
) -> Option<String> {
    pagination
        .filter(|p| p.has_next_page)
        .and_then(|p| p.next_cursor.clone())
}

/// Arm a fresh fill: a new ticket, the loading cue, and the model
/// replacement rules (the snap to row 0 must not persist, pending
/// targets drop, the detail pane resets).
fn begin_fill(model: &mut GamesModel) -> u64 {
    model.fill_task.cancel();
    model.ticket += 1;
    model.page.sliding = false;
    model.folder_direction = 0;
    model.folder_sliding = false;
    model.loading = true;
    model.error.clear();
    model.persist.begin_replacement();
    model.grid.prepare_for_model_replacement();
    model.next_cursor = None;
    model.loading_more = false;
    model.tail_reached = false;
    model.page_restarted = false;
    model.fetch_follows = false;
    model.cover_settle.reset();
    model.jump_loading = false;
    model.pending_restore_path.clear();
    model.landing = None;
    model.page_blocked = false;
    model.reload_position = None;
    model.positional_stale = false;
    model.detail_seq += 1;
    let _ = model.detail.disable(true);
    model.ticket
}

/// Browse (`system_id`, `path`). `flip` selects the deferred route entry
/// (input gate plus screen push on Ready). Folder entry uses
/// `browse_with_motion` to retain the outgoing grid during the fill.
fn browse(ctx: &Ctx, app: &App, path: &str, flip: bool) {
    browse_with_motion(ctx, app, path, flip, 0);
}

fn browse_with_motion(ctx: &Ctx, app: &App, path: &str, flip: bool, direction: i32) {
    crate::folder_motion::capture(app, direction);
    let (ticket, args, live) = {
        let mut shared = lock(&ctx.shared);
        // One round trip fills the lookahead the grid keeps loaded (or two
        // list screens), instead of a page and then follow-up fetches.
        let size = rules::first_fill_limit(
            page_size(ctx, app, &shared),
            list_layout(&shared),
            shared.games.grid.load_ahead_pages,
        );
        let vertical = !shared.games.live
            && crate::tate::applies(&shared, std::slice::from_ref(&shared.games.system_id));
        shared.games.vertical = vertical;
        let filter = browse_filter(&shared);
        let include_hidden = include_hidden(&shared);
        let narrowing = crate::deck_filter::narrowing(&shared);
        let model = &mut shared.games;
        model.mode = GamesMode::Browse;
        model.narrowing = narrowing;
        model.browse_path = path.to_string();
        model.total_known = true;
        let ticket = begin_fill(model);
        model.folder_direction = direction;
        let args = if model.live {
            BrowseArgs::live(path.to_string(), size)
        } else {
            BrowseArgs::new(
                path.to_string(),
                vec![model.system_id.clone()],
                size,
                filter.tags,
            )
            .with_hidden(include_hidden)
            .with_recursive(filter.recursive)
        };
        (ticket, args, model.live)
    };
    crate::router::save_persist(&ctx.shared);
    if flip {
        crate::router::begin_pending(app, crate::Screen::Games);
    } else {
        render(ctx, app);
    }

    let resource = ctx.store.subscribe::<MediaBrowseEndpoint>(args);
    let mut rx = resource.subscribe();
    let weak = app.as_weak();
    let ctx2 = ctx.clone();
    let at_root = path.is_empty();
    let task = ctx.handle.spawn(async move {
        loop {
            let snapshot = rx.borrow_and_update().clone();
            match snapshot {
                ResourceStatus::Ready(result) => {
                    let _ = weak.upgrade_in_event_loop(move |app| {
                        on_browse_ready(&ctx2, &app, ticket, &result, at_root, flip, live);
                    });
                    return;
                }
                ResourceStatus::Errored { message, .. } => {
                    let _ = weak.upgrade_in_event_loop(move |app| {
                        show_error(&ctx2, &app, ticket, &message, flip);
                    });
                    return;
                }
                ResourceStatus::Idle | ResourceStatus::Loading => {}
            }
            if rx.changed().await.is_err() {
                return;
            }
        }
    });
    lock(&ctx.shared).games.fill_task.replace(task);
}

/// Whether the deck filter, or what is in its deck, changed since the
/// Browse list was asked for.
/// Files read from disk are not part of it.
fn deck_outdated(shared: &Shared) -> bool {
    let model = &shared.games;
    model.mode == GamesMode::Browse
        && !model.live
        && model.narrowing != crate::deck_filter::narrowing(shared)
}

/// Ask for the Browse list again when the deck filter changed under the
/// request that just came back. True when it did.
fn refill_for_deck(ctx: &Ctx, app: &App, flip: bool) -> bool {
    let (path, direction) = {
        let mut shared = lock(&ctx.shared);
        if !deck_outdated(&shared) {
            return false;
        }
        // The letters are of the list as it was, like a fetch on its way.
        shared.letter_seq += 1;
        shared.letter_buckets.clear();
        shared.letter_scope = None;
        (
            shared.games.browse_path.clone(),
            shared.games.folder_direction,
        )
    };
    browse_with_motion(ctx, app, &path, flip, direction);
    true
}

/// A browse page's rows. A live page carries no tags, so its rows' favorite
/// and hidden state is not known.
pub(crate) fn browse_rows(entries: &[BrowseEntry], live: bool) -> Vec<GameRow> {
    let roots: Vec<Option<&str>> = entries
        .iter()
        .map(|e| (e.entry_type == "root" && !e.path.is_empty()).then_some(e.path.as_str()))
        .collect();
    let keep = rules::dedup_roots_drop_ancestors(&roots);
    let kept: Vec<&BrowseEntry> = entries
        .iter()
        .zip(keep)
        .filter_map(|(e, keep)| keep.then_some(e))
        .collect();
    let kept_roots: Vec<Option<&str>> = kept
        .iter()
        .map(|e| (e.entry_type == "root" && !e.path.is_empty()).then_some(e.path.as_str()))
        .collect();
    let distinguishers = rules::root_distinguishers(&kept_roots);
    kept.iter()
        .zip(distinguishers)
        .map(|(e, distinguisher)| {
            let mut row = GameRow::from(*e);
            row.root_distinguisher = distinguisher;
            row.tags_known = !live;
            row
        })
        .collect()
}

pub(crate) fn on_browse_ready(
    ctx: &Ctx,
    app: &App,
    ticket: u64,
    result: &MediaBrowseResult,
    at_root: bool,
    flip: bool,
    live: bool,
) {
    if lock(&ctx.shared).games.ticket != ticket || refill_for_deck(ctx, app, flip) {
        return;
    }
    let rows = browse_rows(&result.entries, live);
    if rows.is_empty() && !at_root && fall_back_from_recalled_focus(ctx, app, flip) {
        return;
    }
    // Single-root auto-nav: a system whose scoped roots collapse to one
    // folder skips the pointless one-entry level. The root REPLACES the
    // stack's base so Back still exits the screen.
    let types: Vec<EntryType> = rows.iter().map(|r| r.entry_type).collect();
    if rules::single_root_auto_nav(at_root, &types) {
        let root_path = rows[0].path.clone();
        {
            let mut shared = lock(&ctx.shared);
            shared.persist.games.path_stack = vec![root_path.clone()];
            shared.persist.games.selected_at_level = vec![String::new()];
            shared.persist.games.list_top_at_level.clear();
        }
        let direction = lock(&ctx.shared).games.folder_direction;
        browse_with_motion(ctx, app, &root_path, flip, direction);
        return;
    }
    let total_dirs = result.total_dirs.unwrap_or(0);
    let totals = Some((result.total_files, total_dirs));
    let cursor = next_cursor(result.pagination.as_ref());
    let supports_position = result
        .pagination
        .as_ref()
        .is_some_and(|pagination| pagination.offset.is_some());
    let browsing = lock(&ctx.shared).games.mode == GamesMode::Browse;
    if browsing && supports_position && !live && cursor.is_some() {
        let pinned = leading_roots(rows.iter());
        let total = pinned + result.total_files as usize + total_dirs as usize;
        if total >= rows.len() {
            let first = FirstPage {
                rows,
                cursor,
                totals,
                total,
                pinned,
                flip,
            };
            restore_positional(ctx, app, ticket, first);
            fetch_letter_index_once(ctx, app);
            return;
        }
    }
    apply_fill(ctx, app, ticket, rows, cursor, totals, flip);
    // The fast-scroll rail and letter steps need the scope's letters
    // before the first long hold, not only once the picker opens. A live
    // folder has no letter index.
    if !live {
        fetch_letter_index_once(ctx, app);
    }
}

fn fetch_letter_index_once(ctx: &Ctx, app: &App) {
    let fetched = {
        let shared = lock(&ctx.shared);
        shared.letter_scope.as_ref().is_some_and(|(system, path)| {
            *system == shared.games.system_id && *path == shared.games.browse_path
        })
    };
    if !fetched {
        crate::router::fetch_letter_index(ctx, app);
    }
}

/// A large folder's first page, while the page holding its selection loads.
#[derive(Debug, Clone)]
pub(crate) struct FirstPage {
    pub rows: Vec<GameRow>,
    pub cursor: Option<String>,
    pub totals: Option<(u32, u32)>,
    pub total: usize,
    pub pinned: usize,
    pub flip: bool,
}

/// Fill a positional list. A selection on the first page lands at once;
/// anywhere else the screen keeps its loading state for one more request,
/// and both pages land together.
fn restore_positional(ctx: &Ctx, app: &App, ticket: u64, first: FirstPage) {
    let (saved, position, chunk, params) = {
        let mut shared = lock(&ctx.shared);
        if shared.games.ticket != ticket {
            return;
        }
        let saved = saved_path(&shared);
        let chunk = positional_chunk(ctx, app, &shared);
        let filter = browse_filter(&shared);
        let include_hidden = include_hidden(&shared);
        let position = shared.games.reload_position.take();
        let params = browse_page_params(&shared.games, filter, include_hidden, None);
        (saved, position, chunk, params)
    };
    let on_first = (!saved.is_empty())
        .then(|| {
            first
                .rows
                .iter()
                .position(|row| row.selection_key() == saved)
        })
        .flatten()
        .or(position.filter(|at| saved.is_empty() && *at < first.rows.len()));
    if on_first.is_some() || (saved.is_empty() && position.is_none()) {
        let store = RowStore::positional(first.rows, first.cursor, first.total, first.pinned);
        fill_rows(
            ctx,
            app,
            ticket,
            store,
            None,
            first.totals,
            first.flip,
            on_first,
        );
        return;
    }
    let client = ctx.store.client();
    let weak = app.as_weak();
    let ctx2 = ctx.clone();
    let (total, pinned) = (first.total, first.pinned);
    let task = ctx.handle.spawn(async move {
        let found = if saved.is_empty() {
            Ok(None)
        } else {
            client
                .media_browse(MediaBrowseParams {
                    anchor_path: Some(saved),
                    max_results: Some(chunk),
                    ..params.clone()
                })
                .await
                .map(|page| {
                    page.pagination
                        .as_ref()
                        .is_some_and(|pagination| pagination.anchor_index.is_some())
                        .then_some(page)
                })
        };
        let outcome = match (found, position) {
            (Ok(None), Some(at)) => {
                let (start, _) = reload_page(at, total, pinned, chunk as usize);
                client
                    .media_browse(MediaBrowseParams {
                        offset: Some((start - pinned) as u64),
                        max_results: Some(chunk),
                        ..params
                    })
                    .await
                    .map(Some)
            }
            (found, _) => found,
        };
        let _ = weak.upgrade_in_event_loop(move |app| {
            on_restore_page(&ctx2, &app, ticket, first, position, outcome);
        });
    });
    lock(&ctx.shared).games.fill_task.replace(task);
}

/// The page to reload around an old position, and that position inside the
/// list as it now stands.
fn reload_page(at: usize, total: usize, pinned: usize, chunk: usize) -> (usize, usize) {
    let at = at.min(total.saturating_sub(1));
    let chunk = chunk.max(1);
    ((at / chunk * chunk).max(pinned), at)
}

/// The restore's second request has answered: land both pages in one turn.
/// A selection Core no longer lists stays at the top, or on a reload at its
/// old position. A failed lookup fails a route, as a failed restore page
/// does; a reload of the open folder lands its first page at the top instead,
/// and the saved selection stays for the next visit.
pub(crate) fn on_restore_page(
    ctx: &Ctx,
    app: &App,
    ticket: u64,
    first: FirstPage,
    position: Option<usize>,
    outcome: Result<Option<MediaBrowseResult>, zaparoo_core::client::ClientError>,
) {
    let (page, position) = match outcome {
        Ok(page) => (page, position),
        Err(error) if app.global::<crate::Shell>().get_transitioning() => {
            show_error(ctx, app, ticket, &error.message, first.flip);
            return;
        }
        Err(error) => {
            tracing::warn!("restore lookup failed: {}", error.message);
            (None, None)
        }
    };
    let mut store = RowStore::positional(first.rows, first.cursor, first.total, first.pinned);
    let mut landed = None;
    if let Some(page) = page {
        let pagination = page.pagination.as_ref();
        let anchor = pagination.and_then(|pagination| pagination.anchor_index);
        let start = pagination
            .and_then(|pagination| pagination.offset)
            .map_or(first.pinned, |offset| first.pinned + offset as usize);
        let rows = browse_rows(&page.entries, false);
        let end = start + rows.len();
        let tail = next_cursor(pagination);
        if rows.is_empty() {
            let total = store.len().min(start);
            store.set_total(total);
        } else {
            store.insert(start, rows, tail.clone());
            if tail.is_none() {
                store.set_total(end);
            }
        }
        landed = anchor
            .map(|index| first.pinned + index as usize)
            .or(position);
    }
    let landed = landed.map(|index| index.min(store.len().saturating_sub(1)));
    fill_rows(
        ctx,
        app,
        ticket,
        store,
        None,
        first.totals,
        first.flip,
        landed,
    );
}

/// Ready-side fill: store the rows, seat the persisted selection, persist
/// the screen token, flip (or clear the cue), paint.
pub(crate) fn apply_fill(
    ctx: &Ctx,
    app: &App,
    ticket: u64,
    rows: Vec<GameRow>,
    cursor: Option<String>,
    totals: Option<(u32, u32)>,
    flip: bool,
) {
    fill_rows(ctx, app, ticket, rows.into(), cursor, totals, flip, None);
}

/// `landed` seats the selection on a position a positional fill found.
#[allow(
    clippy::too_many_arguments,
    reason = "one call applies the whole fill for dense and positional lists"
)]
fn fill_rows(
    ctx: &Ctx,
    app: &App,
    ticket: u64,
    rows: RowStore<GameRow>,
    cursor: Option<String>,
    totals: Option<(u32, u32)>,
    flip: bool,
    landed: Option<usize>,
) {
    let (token, restore_fetch, fill_list) = {
        let mut shared = lock(&ctx.shared);
        if shared.games.ticket != ticket {
            return;
        }
        let list = list_layout(&shared);
        let visible = list_rows_visible(ctx, app, &shared);
        let saved = saved_path(&shared);
        let model = &mut shared.games;
        model.focus_recalled = false;
        model.rows = rows;
        model.next_cursor = cursor;
        model.tail_reached = model.next_cursor.is_none();
        model.loading = false;
        model.loading_more = false;
        model.covers_paused = false;
        model.error.clear();
        if let Some((files, dirs)) = totals {
            model.total_files = files;
            model.total_dirs = dirs;
        }
        model.grid.set_loading_more(false);
        model.grid.pagination_total_known = model.total_known;
        model.grid.total_items_override = model.known_total();
        model.grid.set_item_count(model.rows.len());
        model.grid.set_has_more_pages(model.next_cursor.is_some());
        model.persist.end_replacement();
        // Restore: the saved path when loaded; otherwise row 0 while the
        // restore walk keeps fetching for a deeper saved row. A positional
        // fill has already looked it up.
        let positional = model.rows.is_positional();
        let found = landed.or_else(|| {
            (!positional && !saved.is_empty())
                .then(|| model.rows.iter().position(|r| r.selection_key() == saved))
                .flatten()
        });
        let restore_fetch = match found {
            Some(index) => {
                model.grid.set_current_index_immediate(index);
                model.pending_restore_path.clear();
                false
            }
            None if !saved.is_empty() && model.has_more() => {
                model.pending_restore_path = saved;
                model.grid.set_current_index_immediate(0);
                true
            }
            None => {
                model.pending_restore_path.clear();
                model.grid.set_current_index_immediate(0);
                false
            }
        };
        if !restore_fetch && !positional {
            // Nothing left to walk: the restart landed, so a later failed
            // page may restart again. A positional list says so with its
            // next page.
            model.page_restarted = false;
        }
        model.restore_done = true;
        let fill_list = list && rules::list_fill_page(model.rows.len(), visible, model.has_more());
        let token = model.mode.screen();
        drop(shared);
        let mut shared = lock(&ctx.shared);
        refresh_display(&mut shared);
        shared.persist.active_screen = token.token().to_string();
        (token, restore_fetch, fill_list)
    };
    if app.global::<crate::Shell>().get_transitioning()
        && (restore_fetch || list_restore_needs_rows(ctx, app, &lock(&ctx.shared)))
    {
        fetch_more(ctx, app, rules::RESTORE_FETCH_CHUNK, true);
        return;
    }
    crate::navigation::finish(app);
    crate::router::save_persist(&ctx.shared);
    if flip {
        crate::router::transition_to_screen(app, token, 1);
    }
    render(ctx, app);
    crate::folder_motion::start(ctx, app);
    schedule_detail(ctx, app, false);
    if restore_fetch {
        fetch_more(ctx, app, rules::RESTORE_FETCH_CHUNK, true);
    } else if fill_list {
        let size = {
            let shared = lock(&ctx.shared);
            page_size(ctx, app, &shared)
        };
        fetch_more(ctx, app, size, false);
    } else {
        drain_load_requests(ctx, app);
    }
}

/// Terminal in-screen error (`ScreenStateOverlay`'s Error state): flip to
/// the destination and paint "Failed to load" plus the message.
pub(crate) fn show_error(ctx: &Ctx, app: &App, ticket: u64, message: &str, flip: bool) {
    {
        let mut shared = lock(&ctx.shared);
        if shared.games.ticket != ticket {
            return;
        }
        // An error does not prove a recalled folder is gone: it may be the
        // link or Core being busy. Keep the remembered position for the
        // next visit; only an empty answer drops it.
        shared.games.focus_recalled = false;
    }
    if crate::navigation::fail(ctx, app, message) {
        return;
    }
    let token = {
        let mut shared = lock(&ctx.shared);
        let model = &mut shared.games;
        if model.ticket != ticket {
            return;
        }
        model.rows.clear();
        model.grid.set_item_count(0);
        model.loading = false;
        model.loading_more = false;
        model.error = message.to_string();
        model.folder_direction = 0;
        model.persist.end_replacement();
        model.mode.screen()
    };
    if flip {
        crate::router::transition_to_screen(app, token, 1);
    }
    render(ctx, app);
    if !flip {
        crate::router::clear_pending(app);
    }
}

/// Fetch the next chunk with the stored cursor, bypassing the endpoint
/// cache (each follow-up has a different cursor). `bulk` pauses cover
/// fetches until the chunk lands (jumps and restores).
/// The most rows one request for this list may ask for: Core validates
/// `media.browse`/`media.search` `maxResults` up to 1000 and `media.history`
/// `limit` up to 100, and rejects anything larger.
fn fetch_cap(mode: GamesMode) -> u32 {
    match mode {
        GamesMode::Recents | GamesMode::TopPlayed | GamesMode::TopPlayedGroups => {
            rules::HISTORY_FETCH_CAP
        }
        GamesMode::Browse
        | GamesMode::Favorites
        | GamesMode::Search
        | GamesMode::Deck
        | GamesMode::Decks
        | GamesMode::Recommended
        | GamesMode::ListGroups => rules::JUMP_FETCH_CEILING,
    }
}

/// A cursor page of the folder on screen. A live folder sends only its
/// path; Core rejects systems, tags and the root view there.
fn browse_page_params(
    model: &GamesModel,
    filter: BrowseFilter,
    include_hidden: bool,
    cursor: Option<&str>,
) -> MediaBrowseParams {
    let path = model.browse_path.clone();
    let cursor = cursor.map(str::to_string);
    if model.live {
        return MediaBrowseParams {
            path,
            cursor,
            live: true,
            ..MediaBrowseParams::default()
        };
    }
    MediaBrowseParams {
        root_view: merged_root_view(&path, std::slice::from_ref(&model.system_id)),
        path,
        systems: vec![model.system_id.clone()],
        include_hidden: Some(include_hidden),
        max_results: None,
        cursor,
        offset: None,
        anchor_path: None,
        tags: filter.tags,
        letter: None,
        sort: None,
        live: false,
        recursive: filter.recursive,
    }
}

/// A positional list's page size: `LIST_PAGE_FETCH` rows in whole grid pages
/// or list windows, or the fast scroll's chunk.
fn positional_chunk(ctx: &Ctx, app: &App, shared: &Shared) -> u32 {
    let size = position_align(ctx, app, shared) as u32;
    let wanted = if shared.games.rapid.active {
        rules::RAPID_FETCH_CHUNK
    } else {
        rules::LIST_PAGE_FETCH
    };
    wanted
        .div_ceil(size)
        .saturating_mul(size)
        .min(rules::JUMP_FETCH_CEILING)
}

/// Positional pages start on a multiple of this, so a turned page arrives
/// whole.
fn position_align(ctx: &Ctx, app: &App, shared: &Shared) -> usize {
    if list_layout(shared) {
        list_rows_visible(ctx, app, shared).max(1)
    } else {
        shared.games.grid.page_size().max(1)
    }
}

/// The next page a positional list needs: what a waiting move lands on, then
/// the screen, then the rows in the direction of travel, then those behind.
fn positional_plan(ctx: &Ctx, app: &App, shared: &Shared) -> Option<PagePlan> {
    let model = &shared.games;
    let chunk = positional_chunk(ctx, app, shared) as usize;
    let align = position_align(ctx, app, shared);
    let view = view_range(ctx, app, shared, model.grid.current_index());
    let (ahead, behind) = if list_layout(shared) {
        (2 * align, align)
    } else {
        (model.grid.load_ahead_pages * align, align)
    };
    let ahead = if model.rapid.active {
        rules::RAPID_FETCH_CHUNK as usize
    } else {
        ahead
    };
    let forward = view.end..view.end.saturating_add(ahead);
    let backward = view.start.saturating_sub(behind)..view.start;
    let (first, second) = if model.heading_back {
        (backward, forward)
    } else {
        (forward, backward)
    };
    let landing = model
        .landing
        .map_or(0..0, |landing| view_range(ctx, app, shared, landing.index));
    [landing, view, first, second]
        .into_iter()
        .find_map(|wanted| model.rows.plan_fetch(wanted, chunk, align))
        .map(|plan| PagePlan {
            limit: plan.limit.min(rules::JUMP_FETCH_CEILING as usize),
            ..plan
        })
}

/// Ask for a positional list's next page, if it needs one. One at a time;
/// each answer asks again.
fn fetch_positional(ctx: &Ctx, app: &App) {
    let stale = {
        let mut shared = lock(&ctx.shared);
        let shell = app.global::<crate::Shell>();
        let active =
            shell.get_active_screen() == shared.games.mode.screen() && !shell.get_transitioning();
        let stale = shared.games.positional_stale && active && !shared.games.loading;
        if stale {
            shared.games.positional_stale = false;
        }
        stale
    };
    if stale {
        reload_positional(ctx, app);
        return;
    }
    let (params, plan, ticket) = {
        let mut shared = lock(&ctx.shared);
        if shared.games.loading || shared.games.loading_more || shared.games.page_blocked {
            return;
        }
        let Some(plan) = positional_plan(ctx, app, &shared) else {
            return;
        };
        let filter = browse_filter(&shared);
        let include_hidden = include_hidden(&shared);
        let model = &mut shared.games;
        model.loading_more = true;
        model.grid.set_loading_more(true);
        let offset = plan
            .cursor
            .is_none()
            .then(|| plan.start.saturating_sub(model.rows.pinned()) as u64);
        let params = MediaBrowseParams {
            max_results: Some(u32::try_from(plan.limit).unwrap_or(rules::JUMP_FETCH_CEILING)),
            offset,
            ..browse_page_params(model, filter, include_hidden, plan.cursor.as_deref())
        };
        (params, plan, model.ticket)
    };
    render(ctx, app);
    let client = ctx.store.client();
    let weak = app.as_weak();
    let ctx2 = ctx.clone();
    ctx.handle.spawn(async move {
        let outcome = client.media_browse(params).await.map_err(PageError::from);
        let _ = weak.upgrade_in_event_loop(move |app| {
            on_positional_page(&ctx2, &app, ticket, plan.start, outcome);
        });
    });
}

/// A positional page answered: store it, then land a move that was waiting
/// for it. A cursor page does not say where it starts; it starts where it
/// was asked to. Core's answer corrects the list's size: an empty page or a
/// last page ends the list there, and a page with more after it means the
/// list runs on past it.
pub(crate) fn on_positional_page(
    ctx: &Ctx,
    app: &App,
    ticket: u64,
    asked_start: usize,
    outcome: Result<MediaBrowseResult, PageError>,
) {
    let (landed, changed_page) = {
        let mut shared = lock(&ctx.shared);
        if shared.games.ticket != ticket {
            return;
        }
        let show_original = shared.persist.settings.show_original_filenames;
        let language = crate::effective_language(&shared.persist.settings.language);
        shared.games.show_tags = shared.persist.settings.show_tags;
        sync_detail_image(&mut shared);
        let model = &mut shared.games;
        let from_page = model.grid.current_page();
        model.loading_more = false;
        model.grid.set_loading_more(false);
        let page = match outcome {
            Ok(page) => page,
            Err(error) => {
                model.landing = None;
                model.jump_loading = false;
                model.page_blocked = true;
                let restart = !model.page_restarted;
                drop(shared);
                page_failed(ctx, app, ticket, &error, restart);
                sync_waits(ctx, app);
                return;
            }
        };
        store_position_page(model, &page, asked_start, show_original, &language);
        // Seat the selection inside the list before the grid hears its size,
        // which would otherwise send it back to the top.
        let last = model.rows.len().saturating_sub(1);
        let current = model.grid.current_index();
        if current > last {
            model.grid.set_current_index_immediate(last);
        }
        if let Some(landing) = &mut model.landing {
            landing.index = landing.index.min(last);
        }
        model.grid.total_items_override = model.known_total();
        model.grid.set_item_count(model.rows.len());
        model.page_restarted = false;
        let landing = model.landing;
        let ready = landing.filter(|landing| {
            let view = view_range(ctx, app, &shared, landing.index);
            shared.games.rows.is_loaded(view)
        });
        let model = &mut shared.games;
        if let Some(landing) = ready {
            model.grid.commit_index(landing.index, landing.direction);
            model.landing = None;
            model.jump_loading = false;
        }
        model.fetch_follows = model.landing.is_some();
        // The rows around a waiting move are bounded by the move itself.
        if model.landing.is_none() {
            let view = view_range(ctx, app, &shared, shared.games.grid.current_index());
            shared
                .games
                .rows
                .evict(view, ROW_BUDGET_BYTES, EVICT_STEP, row_weight);
        }
        let changed_page = !list_layout(&shared) && shared.games.grid.current_page() != from_page;
        (ready, changed_page)
    };
    if app.global::<crate::Shell>().get_transitioning() {
        if list_restore_needs_rows(ctx, app, &lock(&ctx.shared)) {
            fetch_more(ctx, app, 0, true);
            return;
        }
        let token = lock(&ctx.shared).games.mode.screen();
        crate::navigation::finish(app);
        crate::router::save_persist(&ctx.shared);
        crate::router::transition_to_screen(app, token, 1);
        crate::folder_motion::start(ctx, app);
    }
    lock(&ctx.shared)
        .input
        .set_pan_top(landed.and_then(|landing| Some((GAMES_LIST, landing.top?))));
    match landed {
        Some(landing) if landing.jump => {
            persist_now(ctx);
            render(ctx, app);
        }
        Some(_) if changed_page => {
            persist_current(ctx);
            slide_to_current_page(ctx, app);
        }
        Some(_) => {
            persist_current(ctx);
            render(ctx, app);
        }
        None => render(ctx, app),
    }
    lock(&ctx.shared).input.set_pan_top(None);
    schedule_detail(ctx, app, false);
    drain_load_requests(ctx, app);
    // The next fetch has started, or there was none after all.
    lock(&ctx.shared).games.fetch_follows = false;
    sync_waits(ctx, app);
}

/// Keep one page's rows and what it says about the list's length.
fn store_position_page(
    model: &mut GamesModel,
    page: &MediaBrowseResult,
    asked_start: usize,
    show_original: bool,
    language: &str,
) {
    let pagination = page.pagination.as_ref();
    let pinned = model.rows.pinned();
    let start = pagination
        .and_then(|pagination| pagination.offset)
        .map_or(asked_start, |offset| pinned + offset as usize);
    let tail = next_cursor(pagination);
    let rows = browse_rows(&page.entries, false);
    let end = start + rows.len();
    if rows.is_empty() {
        let total = model.rows.len().min(start);
        model.rows.set_total(total);
        return;
    }
    let last_page = tail.is_none();
    model.rows.insert(start, rows, tail);
    if last_page {
        model.rows.set_total(end);
    } else if model.rows.len() <= end {
        model.rows.set_total(end + 1);
    }
    model.refresh_display_range(start..end, show_original, language);
}

/// Hold a positional move back until the rows it would show are loaded.
/// True when it has to wait: the fetch is on its way and the move lands when
/// it answers. A new move retries a failed page and replaces a waiting one.
fn wait_for_rows(
    ctx: &Ctx,
    app: &App,
    shared: &mut Shared,
    index: usize,
    direction: PageDirection,
    jump: bool,
) -> bool {
    let view = view_range(ctx, app, shared, index);
    let model = &mut shared.games;
    model.heading_back = direction == PageDirection::Previous;
    model.page_blocked = false;
    if model.rows.is_loaded(view) {
        model.landing = None;
        return false;
    }
    model.landing = Some(Landing {
        index,
        direction,
        jump,
        top: shared.input.pan_top(GAMES_LIST),
    });
    model.jump_loading = jump;
    true
}

fn fetch_more(ctx: &Ctx, app: &App, limit: u32, bulk: bool) {
    if lock(&ctx.shared).games.rows.is_positional() {
        fetch_positional(ctx, app);
        return;
    }
    let (mode, cursor, browse, ticket, list, search, live) = {
        let mut shared = lock(&ctx.shared);
        let search = crate::search::fill_args(&shared);
        let include_hidden = include_hidden(&shared);
        let filter = browse_filter(&shared);
        let list = list_page_params(&shared);
        let model = &mut shared.games;
        if model.loading_more || model.loading {
            return;
        }
        let Some(cursor) = model.next_cursor.clone() else {
            return;
        };
        model.loading_more = true;
        model.grid.set_loading_more(true);
        if bulk {
            model.covers_paused = true;
        }
        let browse = browse_page_params(model, filter, include_hidden, Some(&cursor));
        (
            model.mode,
            cursor,
            browse,
            model.ticket,
            list,
            search,
            model.live,
        )
    };
    render(ctx, app);
    let client = ctx.store.client();
    let weak = app.as_weak();
    let ctx2 = ctx.clone();
    let limit = limit.clamp(1, fetch_cap(mode));
    ctx.handle.spawn(async move {
        let outcome: Result<(Vec<GameRow>, Option<String>), PageError> = match mode {
            GamesMode::Browse => client
                .media_browse(MediaBrowseParams {
                    max_results: Some(limit),
                    ..browse
                })
                .await
                .map(|r| {
                    let cursor = next_cursor(r.pagination.as_ref());
                    (browse_rows(&r.entries, live), cursor)
                })
                .map_err(PageError::from),
            GamesMode::Favorites | GamesMode::Search => client
                .media_search(if mode == GamesMode::Search {
                    MediaSearchParams {
                        max_results: Some(limit),
                        ..search.params(Some(cursor))
                    }
                } else {
                    MediaSearchParams {
                        max_results: Some(limit),
                        cursor: Some(cursor),
                        ..list
                    }
                })
                .await
                .map(|r| {
                    let cursor = next_cursor(r.pagination.as_ref());
                    (r.results.iter().map(GameRow::from).collect(), cursor)
                })
                .map_err(PageError::from),
            GamesMode::Recents => client
                .media_history(MediaHistoryParams {
                    limit: Some(limit),
                    cursor: Some(cursor),
                    systems: Vec::new(),
                    distinct_media: Some(true),
                })
                .await
                .map(|r| {
                    let cursor = next_cursor(r.pagination.as_ref());
                    (r.entries.iter().map(GameRow::from).collect(), cursor)
                })
                .map_err(PageError::from),
            // A deck, the deck list, Top played, Recommended and a list's
            // groups fill whole: there is never a page to follow.
            GamesMode::Deck
            | GamesMode::Decks
            | GamesMode::TopPlayed
            | GamesMode::Recommended
            | GamesMode::ListGroups
            | GamesMode::TopPlayedGroups => Ok((Vec::new(), None)),
        };
        let _ = weak.upgrade_in_event_loop(move |app| {
            on_append(&ctx2, &app, ticket, outcome);
        });
    });
}

/// A follow-up page did not load. A link failure leaves the rows on screen
/// and the cursor good: the next move retries. An answer from Core is
/// different. Core accepts a cursor only while the list it came from is
/// unchanged, so the same request would fail again: reload from the first
/// page and walk back to the selection (`restart`), and show a reload that
/// fails too.
fn page_failed(ctx: &Ctx, app: &App, ticket: u64, error: &PageError, restart: bool) {
    tracing::warn!("page fetch failed: {}", error.message);
    if app.global::<crate::Shell>().get_transitioning() {
        show_error(ctx, app, ticket, &error.message, true);
    } else if error.transport {
        render(ctx, app);
    } else if restart {
        restart_after_failed_page(ctx, app);
    } else {
        show_error(ctx, app, ticket, &error.message, false);
    }
}

/// A follow-up page that did not load. `transport` says the link failed
/// before Core answered, which leaves the cursor good for another try; an
/// answer from Core means it will not serve that cursor again.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PageError {
    pub message: String,
    pub transport: bool,
}

// The motion tests, which only build under the MiSTer feature set, are
// the callers that make one by hand.
#[cfg(all(test, feature = "mister"))]
impl PageError {
    pub(crate) fn transport(message: &str) -> Self {
        Self {
            message: message.to_string(),
            transport: true,
        }
    }

    pub(crate) fn refused(message: &str) -> Self {
        Self {
            message: message.to_string(),
            transport: false,
        }
    }
}

impl From<zaparoo_core::client::ClientError> for PageError {
    fn from(error: zaparoo_core::client::ClientError) -> Self {
        Self {
            transport: error.is_transport(),
            message: error.message,
        }
    }
}

pub(crate) fn on_append(
    ctx: &Ctx,
    app: &App,
    ticket: u64,
    outcome: Result<(Vec<GameRow>, Option<String>), PageError>,
) {
    let (restore_again, landed_restore, changed_page) = {
        let mut shared = lock(&ctx.shared);
        if shared.games.ticket != ticket {
            return;
        }
        let saved = saved_path(&shared);
        let list = list_layout(&shared);
        let show_original = shared.persist.settings.show_original_filenames;
        let language = crate::effective_language(&shared.persist.settings.language);
        shared.games.show_tags = shared.persist.settings.show_tags;
        sync_detail_image(&mut shared);
        let model = &mut shared.games;
        let from_page = model.grid.current_page();
        model.loading_more = false;
        model.covers_paused = false;
        let (rows, cursor) = match outcome {
            Ok(page) => page,
            Err(error) => {
                model.grid.set_loading_more(false);
                model.jump_loading = false;
                let restart = !model.page_restarted;
                drop(shared);
                page_failed(ctx, app, ticket, &error, restart);
                return;
            }
        };
        let empty = rows.is_empty();
        let appended_from = model.rows.len();
        model.rows.extend(rows);
        model.next_cursor = if empty { None } else { cursor };
        model.tail_reached = model.next_cursor.is_none();
        model.page_restarted = false;
        model.grid.total_items_override = model.known_total();
        model.grid.set_item_count(model.rows.len());
        model.grid.set_has_more_pages(model.next_cursor.is_some());
        model.grid.set_loading_more(false);
        if !model.grid.has_pending_target() {
            model.jump_loading = false;
        }
        // Restore continuation: a user move diverges the saved path from
        // the pending one and ends the walk.
        let mut restore_again = false;
        let mut landed = false;
        if !model.pending_restore_path.is_empty() {
            if saved != model.pending_restore_path {
                model.pending_restore_path.clear();
            } else if let Some(index) =
                model
                    .rows
                    .iter()
                    .enumerate()
                    .skip(appended_from)
                    .find_map(|(index, row)| {
                        (row.selection_key() == model.pending_restore_path).then_some(index)
                    })
            {
                model.grid.set_current_index_immediate(index);
                model.pending_restore_path.clear();
                landed = true;
            } else if model.has_more() {
                restore_again = true;
            } else {
                model.pending_restore_path.clear();
            }
        }
        let changed_page = !list && model.grid.current_page() != from_page;
        model.refresh_display_from(appended_from, show_original, &language);
        model.fetch_follows =
            restore_again || (model.grid.has_pending_target() && model.has_more());
        (restore_again, landed, changed_page)
    };
    if app.global::<crate::Shell>().get_transitioning() {
        if restore_again || list_restore_needs_rows(ctx, app, &lock(&ctx.shared)) {
            fetch_more(ctx, app, rules::RESTORE_FETCH_CHUNK, true);
            return;
        }
        let token = lock(&ctx.shared).games.mode.screen();
        crate::navigation::finish(app);
        crate::router::save_persist(&ctx.shared);
        crate::router::transition_to_screen(app, token, 1);
        crate::folder_motion::start(ctx, app);
    }
    if landed_restore {
        persist_now(ctx);
    }
    if changed_page && !landed_restore {
        persist_current(ctx);
        slide_to_current_page(ctx, app);
    } else {
        render(ctx, app);
    }
    schedule_detail(ctx, app, false);
    if restore_again {
        fetch_more(ctx, app, rules::RESTORE_FETCH_CHUNK, true);
    } else {
        drain_load_requests(ctx, app);
    }
    // The walk's next fetch has started, or there was none after all.
    lock(&ctx.shared).games.fetch_follows = false;
    sync_waits(ctx, app);
}

/// Reload the list from its first page after a page could not be loaded,
/// keeping the selection: the fill restores the saved row, walking back to
/// it when it sits past the first page. The cached first page carries the
/// same dead cursor, so it is dropped first.
fn restart_after_failed_page(ctx: &Ctx, app: &App) {
    persist_now(ctx);
    for endpoint in [
        MediaBrowseEndpoint::NAME,
        MediaUserListEndpoint::NAME,
        MediaHistoryEndpoint::NAME,
        MediaSearchEndpoint::NAME,
    ] {
        ctx.store.invalidate(&Tag::any(endpoint));
    }
    let (mode, path) = {
        let shared = lock(&ctx.shared);
        (shared.games.mode, shared.games.browse_path.clone())
    };
    match mode {
        GamesMode::Browse => browse(ctx, app, &path, false),
        GamesMode::Favorites
        | GamesMode::Recents
        | GamesMode::Search
        | GamesMode::Deck
        | GamesMode::Decks
        | GamesMode::TopPlayed
        | GamesMode::Recommended
        | GamesMode::ListGroups
        | GamesMode::TopPlayedGroups => {
            enter_flat(ctx, app, mode, false);
        }
    }
    lock(&ctx.shared).games.page_restarted = true;
}

/// Restart source work retired by a canceled navigation's generation.
pub(crate) fn resume_after_cancel(ctx: &Ctx, app: &App) {
    if refill_for_deck(ctx, app, false) {
        return;
    }
    schedule_detail(ctx, app, true);
    drain_load_requests(ctx, app);
}

/// Run the fetches the grid asked for: a jump loads up to its target in
/// bulk, held rapid scrolling takes bigger chunks, everything else one page.
pub(crate) fn drain_load_requests(ctx: &Ctx, app: &App) {
    {
        let mut shared = lock(&ctx.shared);
        if shared.games.rows.is_positional() {
            // The whole list counts as loaded to the grid: its own requests
            // say nothing about which rows are here.
            shared.games.grid.take_load_requests();
            drop(shared);
            fetch_positional(ctx, app);
            return;
        }
    }
    let (limit, bulk) = {
        let mut shared = lock(&ctx.shared);
        let size = page_size(ctx, app, &shared) as usize;
        let list = list_layout(&shared);
        let model = &mut shared.games;
        if model.loading || model.loading_more {
            return;
        }
        let urgent = model
            .grid
            .take_load_requests()
            .iter()
            .any(|request| request.urgent);
        // Prime the current page plus a bounded lookahead, even before the
        // first keypress. Cover prefetch can then queue that page's artwork.
        let needed = (model.grid.current_page() + 1 + model.grid.load_ahead_pages)
            .saturating_mul(model.grid.page_size());
        if !urgent && (list || !model.has_more() || model.rows.len() >= needed) {
            return;
        }
        if let Some(target) = model.grid.pending_jump_index() {
            (
                rules::jump_fetch_limit(target, model.rows.len(), size),
                true,
            )
        } else if model.rapid.active {
            let limit = if urgent {
                rules::RAPID_FETCH_CHUNK
            } else {
                rules::RAPID_FETCH_CHUNK
                    .min(u32::try_from(needed.saturating_sub(model.rows.len())).unwrap_or(u32::MAX))
            };
            (limit, false)
        } else {
            (u32::try_from(size).unwrap_or(12), false)
        }
    };
    fetch_more(ctx, app, limit, bulk);
}

// ---------- Geometry and rendering ----------

/// The grid band, cell fit and footer slot for the scene, resolved
/// through the games browse layout profile.
pub struct Geometry {
    pub columns: i32,
    pub rows: i32,
    pub grid_y: i32,
    pub grid_height: i32,
    pub label_y: i32,
    pub label_height: i32,
    pub insets: Insets,
    pub fit: paged_grid::Fit,
}

/// Resolve the geometry for `inputs`. Games keeps its caption at the
/// screen bottom above the help bar (`activeLabelAtBottom`); the flat
/// lists hang it directly under the grid with the shell's default gutter.
pub fn geometry_for(inputs: &zaparoo_app::sizing::Inputs, mode: GamesMode) -> Geometry {
    let derived = zaparoo_app::sizing::derive(inputs);
    grid_geometry_for(
        inputs,
        mode,
        crate::page_bar::games_row_block(mode, &derived),
    )
}

/// The games grid under a Menu chip band of `row_block`; zero for a screen
/// without chips, such as the file browser.
pub(crate) fn grid_geometry_for(
    inputs: &zaparoo_app::sizing::Inputs,
    mode: GamesMode,
    row_block: i32,
) -> Geometry {
    let derived = zaparoo_app::sizing::derive(inputs);
    let profile = layouts::profile(ThemeId::current(inputs), View::GamesGrid, inputs);
    let (grid, footer) = match profile.body {
        Body::Grid { grid, footer } => (grid, footer),
        Body::List { .. } => unreachable!("the games grid view resolves to a grid body"),
    };
    let screen_h = inputs.screen_height as i32;
    let grid_y =
        derived.header_bottom + profile.status.top_margin + profile.status.strip_height + row_block;
    let t240 = derived.tier == zaparoo_app::sizing::Tier::T240;
    let (bottom, label_y, label_height) = match mode {
        GamesMode::Browse
        | GamesMode::Decks
        | GamesMode::ListGroups
        | GamesMode::TopPlayedGroups => {
            let label_height = footer.active_label_height;
            let bottom = if t240 {
                derived.help_bar_height + label_height
            } else {
                footer.grid_bottom_margin
            };
            let label_y = screen_h
                - if t240 {
                    derived.help_bar_height
                } else {
                    footer.active_label_bottom_margin
                }
                - label_height;
            (bottom, label_y, label_height)
        }
        GamesMode::Favorites
        | GamesMode::Recents
        | GamesMode::Search
        | GamesMode::Deck
        | GamesMode::TopPlayed
        | GamesMode::Recommended => {
            let label_height = inputs.pct_h(7.0);
            let bottom = if t240 {
                derived.help_bar_height + label_height
            } else {
                zaparoo_app::sizing::less_hidden_bar(inputs, &derived, inputs.pct_h(15.0))
            };
            let grid_height = (screen_h - grid_y - bottom).max(0);
            (bottom, grid_y + grid_height, label_height)
        }
    };
    let grid_height = (screen_h - grid_y - bottom).max(0);
    let insets = Insets {
        left: grid.left_inset,
        right: grid.right_inset,
        top: grid.top_inset,
        bottom: grid.bottom_inset,
        column_gap: grid.column_gap,
        row_gap: grid.row_gap,
    };
    let columns = derived.games_grid_columns;
    let rows = derived.games_grid_rows;
    Geometry {
        columns,
        rows,
        grid_y,
        grid_height,
        label_y,
        label_height,
        insets,
        fit: paged_grid::fit(
            columns,
            rows,
            inputs.screen_width as i32,
            grid_height,
            None,
            false,
            &insets,
        ),
    }
}

fn geometry(app: &App, mode: GamesMode) -> Geometry {
    geometry_for(&crate::router::output_scene(app).inputs(), mode)
}

/// How a cover is asked for and prepared: Core's size tier, and the
/// painted box the decoded image is resized to. The software renderer
/// samples a bitmap nearest-neighbor, so the decoded size must be the
/// painted one.
#[derive(Clone, Copy)]
struct CoverSize {
    tier: u32,
    fit: zaparoo_app::covers::Fit,
}

impl CoverSize {
    /// The detail pane's cover, fitted to the art box the view reported.
    /// Until it has, the image keeps its decoded size. The pane shows one
    /// image at a time, so a small screenshot or title screen is enlarged.
    fn detail(app: &App) -> Self {
        let view = app.global::<GamesView>();
        let fit = zaparoo_app::covers::Fit::new(
            view.get_detail_art_width(),
            view.get_detail_art_height(),
        )
        .crisp();
        Self {
            tier: crate::sizing::detail_cover_source_size(crate::router::output_scene(app)),
            fit,
        }
    }

    /// A showcase view's art: as decoded, for the view to cut to size.
    fn showcase(app: &App) -> Self {
        Self {
            tier: crate::sizing::detail_cover_source_size(crate::router::output_scene(app)),
            fit: zaparoo_app::covers::Fit::SOURCE,
        }
    }
}

/// The art a showcase view shows for a game, in the order it is asked for.
const SHOWCASE_LOGO: &str = "wheel";
const SHOWCASE_SHOT: &str = "screenshot";
/// How far from the selection the wheel's screenshots are fetched.
const SHOWCASE_SHOTS: usize = 3;

/// A game's key for one named kind of art, or None for a row that has none
/// of its own kinds: a folder, a deck, a group.
fn typed_key(
    row: &GameRow,
    fallback_system: &str,
    kind: &str,
    size: CoverSize,
) -> Option<MediaKey> {
    if !row.wants_cover() || shows_own_art(row) || !row.media_capable {
        return None;
    }
    Some(MediaKey {
        media_id: row.media_id,
        system: row.system_or(fallback_system).to_string(),
        path: row.path.clone(),
        folder: row.entry_type == EntryType::Directory,
        max_size: size.tier,
        fit: size.fit,
        image_type: Some(kind.to_string()),
        prefer: None,
    })
}

fn usable(key: &MediaKey) -> bool {
    !key.system.is_empty() && !key.path.is_empty()
}

/// The games a showcase view needs art for, the most wanted first.
fn showcase_order(shared: &Shared) -> Vec<usize> {
    let model = &shared.games;
    let total = model.grid.total_items().max(model.rows.len());
    // While the view moves the way it goes comes first.
    let at = model.grid.current_index();
    zaparoo_app::showcase::order(
        at,
        crate::showcase::direction(at),
        crate::showcase::reach(),
        crate::showcase::SPARE,
        total,
    )
}

fn wanted_showcase(ctx: &Ctx, app: &App, shared: &Shared) -> Vec<MediaKey> {
    let model = &shared.games;
    let size = CoverSize::showcase(app);
    let wheel = showcase_layout(shared) == Some(Showcase::Wheel);
    let at = model.grid.current_index();
    let mut keys = Vec::new();
    for i in showcase_order(shared) {
        let Some(row) = model.rows.get(i).filter(|row| row.wants_cover()) else {
            continue;
        };
        let near = i.abs_diff(at) <= SHOWCASE_SHOTS;
        if wheel {
            keys.extend(typed_key(row, &model.system_id, SHOWCASE_LOGO, size));
            if near {
                keys.extend(typed_key(row, &model.system_id, SHOWCASE_SHOT, size));
            }
        }
        if !wheel || near {
            keys.push(media_key(&ctx.media, row, &model.system_id, size));
        }
    }
    keys.retain(usable);
    keys
}

fn hash_of(value: &impl std::hash::Hash) -> u64 {
    use std::hash::Hasher;
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    value.hash(&mut hasher);
    hasher.finish()
}

/// What is drawn above the name of a row without art that is not a game.
fn showcase_icon(row: &GameRow) -> &'static str {
    use zaparoo_core::collections::DeckItemKind;
    if row.deck_entry.is_some() {
        return zaparoo_app::hub::DECK_GLYPH;
    }
    match row.deck_item.as_ref().map(|item| item.kind) {
        Some(DeckItemKind::Card) => StandIn::Card.glyph(),
        Some(DeckItemKind::Script) if row.system_id.is_empty() => StandIn::Script.glyph(),
        _ if row.is_dir() => FOLDER_GLYPH,
        _ => "",
    }
}

/// Hands the games around the selection to the view, with the art that is
/// in.
fn feed_showcase(ctx: &Ctx, app: &App, shared: &Shared) {
    use crate::showcase::{Entry, Feed, Source};
    let model = &shared.games;
    let size = CoverSize::showcase(app);
    let wheel = showcase_layout(shared) == Some(Showcase::Wheel);
    let at = model.grid.current_index();
    let find = |key: Option<MediaKey>| match key.filter(usable) {
        None => Source::Missing,
        Some(key) => match ctx.media.get_with_id(&key) {
            Some((id, image)) => Source::Image(id, image.buffer),
            None if ctx.media.is_negative(&key) => Source::Missing,
            None => Source::Waiting,
        },
    };
    let own = |row: &GameRow| {
        let key = media_key(&ctx.media, row, &model.system_id, size);
        let system = key.system.clone();
        match find(row.wants_cover().then_some(key)) {
            // The user's own picture for games without art.
            Source::Missing if !row.is_dir() && row.deck_entry.is_none() => {
                match without_art(shared, row, &system, size, || None::<Filled<()>>) {
                    Filled::Image(image) => image.to_rgba8().map_or(Source::Missing, |buffer| {
                        Source::Image(hash_of(&("custom", &system)), buffer)
                    }),
                    _ => Source::Missing,
                }
            }
            found => found,
        }
    };
    let entries = showcase_order(shared)
        .into_iter()
        .filter_map(|index| {
            let row = model.rows.get(index)?;
            let near = index.abs_diff(at) <= SHOWCASE_SHOTS;
            let typed = |kind: &str| find(typed_key(row, &model.system_id, kind, size));
            Some(Entry {
                index,
                id: hash_of(&(&row.path, row.media_id, &row.display)),
                info: info_line(Some(row)),
                icon: showcase_icon(row),
                cover: if !wheel || near {
                    own(row)
                } else {
                    Source::Waiting
                },
                shot: if wheel && near {
                    typed(SHOWCASE_SHOT)
                } else {
                    Source::Waiting
                },
                logo: if wheel {
                    typed(SHOWCASE_LOGO)
                } else {
                    Source::Waiting
                },
            })
        })
        .collect();
    let held = shared.input.list_follow(1).1 > 0 && !model.rapid.active;
    crate::showcase::feed(Feed {
        list: hash_of(&(
            format!("{:?}", model.mode),
            &model.browse_path,
            &model.system_id,
            &shared.persist.settings.games_browse_layout,
            model.list_group.as_ref().map(|group| format!("{group:?}")),
            model.deck.as_ref().map(|deck| deck.name.clone()),
        )),
        at,
        total: model.grid.total_items().max(model.rows.len()),
        step_ms: if held {
            u32::try_from(zaparoo_app::showcase::HOLD_STEP_MS).unwrap_or(0)
        } else {
            0
        },
        entries,
    });
}

/// The grid's cover size at the current output geometry: the decode tier
/// and the one art box every tile of `mode` paints in.
fn cover_tier(app: &App, mode: GamesMode) -> CoverSize {
    let scene = crate::router::output_scene(app);
    cover_size(
        &scene.inputs(),
        mode,
        crate::sizing::games_grid_cover_source_size(scene),
    )
}

fn cover_size(inputs: &zaparoo_app::sizing::Inputs, mode: GamesMode, tier: u32) -> CoverSize {
    let geometry = geometry_for(inputs, mode);
    // Every tile paints its art in the same box: a system label rides over
    // the art on its scrim instead of taking a band from it.
    let (width, height) = zaparoo_app::sizing::tile_art_box(
        inputs,
        geometry.fit.cell_width,
        geometry.fit.cell_height,
        zaparoo_app::sizing::TileArt {
            compact_padding: false,
            caption: true,
        },
    );
    CoverSize {
        tier,
        fit: zaparoo_app::covers::Fit::new(width, height),
    }
}

/// The flat lists name each tile's system over its art; Games and the
/// Decks and group screens do not.
fn labelled_mode(mode: GamesMode) -> bool {
    !matches!(
        mode,
        GamesMode::Browse | GamesMode::Decks | GamesMode::ListGroups | GamesMode::TopPlayedGroups
    )
}

/// The system name a flat list's tile shows over its art, empty for a row
/// with no system (a deck, a card or a script item).
fn top_label(row: &GameRow) -> &str {
    let name = row.system_name.trim();
    if name.is_empty() {
        row.system_id.as_str()
    } else {
        name
    }
}

/// The grid tile art box, for tests that seed covers by key.
#[cfg(all(test, feature = "mister"))]
pub(crate) fn grid_cover_fit(app: &App, mode: GamesMode) -> zaparoo_app::covers::Fit {
    cover_tier(app, mode).fit
}

/// A folder's art is asked for by path, with the disc it launches when it
/// has one: Core then answers with the folder's own artwork before that
/// disc's, and each disc caches under its own key.
fn media_key(
    media: &MediaCache,
    row: &GameRow,
    fallback_system: &str,
    tier: CoverSize,
) -> MediaKey {
    if let Some(deck) = &row.deck_entry {
        return MediaKey::deck_art(&deck.deck_id, None, deck.revision, tier.tier, tier.fit);
    }
    if let Some(item) = row.deck_item.as_ref().filter(|item| item.card_art) {
        return MediaKey::deck_art(
            &item.deck_id,
            Some(item.id),
            item.revision,
            tier.tier,
            tier.fit,
        );
    }
    let system = row.system_or(fallback_system).to_string();
    MediaKey {
        media_id: row.media_id,
        prefer: media.artwork_for(&system, &row.relative_path),
        system,
        path: row.path.clone(),
        max_size: tier.tier,
        fit: tier.fit,
        folder: row.entry_type == EntryType::Directory,
        image_type: None,
    }
}

/// List rows never resolve artwork: only their separate detail pane paints it.
pub(crate) fn text_cell(row: &GameRow) -> GridCell {
    GridCell {
        name: SharedString::from(row.display.as_str()),
        tags: SharedString::from(row.suffix.as_str()),
        favorite: row.flags.favorite,
        hidden: row.is_hidden,
        opens: row.is_dir(),
        ..Default::default()
    }
}

/// One tile: the caption with its dim suffix, the favorite heart, the
/// flat lists' system label, and the cover slot under its `MediaKey`.
fn cell_for(
    ctx: &Ctx,
    shared: &Shared,
    logos: crate::systems::LogoPrefs,
    row: &GameRow,
    tier: CoverSize,
) -> GridCell {
    let model = &shared.games;
    let mut cell = text_cell(row);
    if labelled_mode(model.mode) {
        cell.top_label = SharedString::from(top_label(row));
    }
    let key = media_key(&ctx.media, row, &model.system_id, tier);
    let cached = ctx.media.get(&key);
    let state = rules::cover_state(
        row.entry_type,
        row.media_capable,
        row.wants_cover() && !key.system.is_empty(),
        cached.is_some(),
        ctx.media.is_negative(&key),
    );
    if matches!(state, CoverState::Art | CoverState::Pending) {
        cell.fetched = true;
        if let Some(color) = placeholder_color(ctx, row, &key) {
            cell.placeholder = color;
            cell.has_placeholder = true;
        }
    }
    match state {
        CoverState::Folder => cell.glyph_key = SharedString::from(FOLDER_GLYPH),
        CoverState::Art => {
            if let Some(image) = cached {
                cell.cover = slint::Image::from_rgba8(image.buffer);
                cell.has_cover = true;
            }
        }
        CoverState::Absent if row.deck_entry.is_some() => {
            cell.glyph_key = SharedString::from(zaparoo_app::hub::DECK_GLYPH);
        }
        CoverState::Absent => {
            // The flat lists fall back to the system logo, which says
            // whose game it is; Games has one system to show.
            let shown = without_art(shared, row, &key.system, tier, || {
                let bounds = zaparoo_app::logo_cache::Bounds::new(tier.tier, tier.tier);
                let key = logos.key(ctx, &key.system, bounds)?;
                match ctx.logos.get(&key) {
                    Some(pair) => Some(Filled::Logo(pair)),
                    None if ctx.logos.is_negative(&key) => None,
                    None => Some(Filled::Pending),
                }
            });
            match shown {
                Filled::Image(image) => {
                    cell.cover = image;
                    cell.has_cover = true;
                }
                Filled::Logo(pair) => {
                    (cell.cover, cell.cover_focus) = pair.images();
                    cell.has_cover = true;
                    cell.has_cover_focus = true;
                }
                Filled::Icon(icon) => {
                    cell.glyph_key = icon.glyph().into();
                    cell.stand_in = true;
                }
                Filled::Pending => {}
            }
        }
        CoverState::Pending => {}
    }
    cell
}

/// What a row Core has no art for shows. A deck's card is always a card; its
/// script is a game when it names one.
fn without_art<L>(
    shared: &Shared,
    row: &GameRow,
    system: &str,
    size: CoverSize,
    logo: impl Fn() -> Option<Filled<L>>,
) -> Filled<L> {
    use zaparoo_core::collections::DeckItemKind;
    match row.deck_item.as_ref().map(|item| item.kind) {
        Some(DeckItemKind::Card) => return Filled::Icon(StandIn::Card),
        Some(DeckItemKind::Script) if row.system_id.is_empty() => {
            return Filled::Icon(StandIn::Script);
        }
        Some(DeckItemKind::Script) | None => {}
    }
    let edge =
        zaparoo_app::customization::artwork_size(size.fit.width as f32, size.fit.height as f32);
    let mixed = shared.games.mode != GamesMode::Browse && !system.is_empty();
    crate::stand_in::resolve(shared, system, edge, mixed, logo)
}

/// The art slot's stand-in colour while a row's cover loads.
fn placeholder_color(ctx: &Ctx, row: &GameRow, key: &MediaKey) -> Option<slint::Color> {
    row.cover_color
        .or_else(|| ctx.media.average_color(key))
        .or_else(|| ctx.media.average_color(&key.color_preview()))
        .map(|[r, g, b]| slint::Color::from_rgb_u8(r, g, b))
}

/// A row that will show art but has none cached yet.
/// Whether the grid page on screen still waits on any of its covers, for
/// `zaparoo_app::cover_landing`. A list's one detail cover never waits.
#[cfg(feature = "mister")]
pub fn page_covers_waiting(ctx: &Ctx, app: &App) -> bool {
    if !matches!(
        app.global::<crate::Shell>().get_active_screen(),
        crate::Screen::Games
            | crate::Screen::Favorites
            | crate::Screen::Recents
            | crate::Screen::SearchResults
            | crate::Screen::Deck
            | crate::Screen::Decks
            | crate::Screen::TopPlayed
            | crate::Screen::Recommended
            | crate::Screen::ListGroups
            | crate::Screen::TopPlayedGroups
    ) {
        return false;
    }
    let shared = lock(&ctx.shared);
    if list_layout(&shared) {
        return false;
    }
    let model = &shared.games;
    let tier = cover_tier(app, model.mode);
    let page_size = model.grid.page_size();
    let waiting = model
        .rows
        .iter_from(model.grid.current_page() * page_size)
        .take(page_size)
        .any(|row| cover_waiting(ctx, model, row, tier));
    waiting
}

fn cover_waiting(ctx: &Ctx, model: &GamesModel, row: &GameRow, tier: CoverSize) -> bool {
    let key = media_key(&ctx.media, row, &model.system_id, tier);
    let state = rules::cover_state(
        row.entry_type,
        row.media_capable,
        row.wants_cover() && !key.system.is_empty(),
        ctx.media.get(&key).is_some(),
        ctx.media.is_negative(&key),
    );
    matches!(state, CoverState::Pending)
}

fn page_cells(
    ctx: &Ctx,
    shared: &Shared,
    logos: crate::systems::LogoPrefs,
    page: usize,
    tier: CoverSize,
) -> Vec<GridCell> {
    let model = &shared.games;
    let page_size = model.grid.page_size();
    model
        .rows
        .iter_from(page * page_size)
        .take(page_size)
        .map(|row| cell_for(ctx, shared, logos, row, tier))
        .collect()
}

/// Replace this view's demand, including obsolete detail images. Other owners
/// (Hub and modals) keep their independently enqueued requests.
fn request_covers(ctx: &Ctx, model: &GamesModel, mut keys: Vec<MediaKey>, held: bool) {
    // The focused game's background art rides the same cancellable
    // demand, after the covers on screen, and waits as they do while a
    // list's selection is still settling.
    if !held {
        if let Some(key) = background_game_key(model) {
            keys.push(key);
        }
    }
    // Even a tiny thumbnail makes Core decode its original on a cold miss.
    // Fast navigation reuses prepared colors but starts no artwork work.
    ctx.media
        .request_wanted(if model.covers_paused || model.rapid.active {
            Vec::new()
        } else {
            keys
        });
}

/// The focused row's art for Game background when it is a game: exactly
/// the chosen type, at a size the blur needs. Folders, decks and deck
/// cards show their own art instead (`report_background`).
fn background_game_key(model: &GamesModel) -> Option<MediaKey> {
    let image_type = crate::background::game_type()?;
    let row = model.current().filter(|row| row.wants_cover())?;
    if shows_own_art(row) || !row.media_capable {
        return None;
    }
    Some(MediaKey {
        media_id: row.media_id,
        system: row.system_or(&model.system_id).to_string(),
        path: row.path.clone(),
        folder: row.entry_type == EntryType::Directory,
        max_size: crate::background::art_request_size(),
        fit: zaparoo_app::covers::Fit::SOURCE,
        image_type: Some(image_type.to_string()),
        prefer: None,
    })
}

/// A folder, a deck or a deck card: its own art is its background,
/// whatever the Game background type.
fn shows_own_art(row: &GameRow) -> bool {
    row.deck_entry.is_some()
        || row.deck_item.as_ref().is_some_and(|item| item.card_art)
        || (row.entry_type == EntryType::Directory && !row.media_capable)
}

/// The art the background takes from the focused row, if any.
fn background_key(ctx: &Ctx, model: &GamesModel, art_tier: CoverSize) -> Option<MediaKey> {
    crate::background::game_type()?;
    let row = model.current().filter(|row| row.wants_cover())?;
    if shows_own_art(row) {
        Some(media_key(&ctx.media, row, &model.system_id, art_tier))
    } else {
        background_game_key(model)
    }
}

/// Tell the background what the focused row puts behind the screen.
fn report_background(ctx: &Ctx, model: &GamesModel, art_tier: CoverSize) {
    use crate::background::Focus;
    if crate::background::game_type().is_none() {
        return;
    }
    if model.rapid.active {
        crate::background::focus(Focus::Moving);
        return;
    }
    let Some(key) = background_key(ctx, model, art_tier) else {
        crate::background::focus(Focus::None);
        return;
    };
    let id = {
        use std::hash::{Hash, Hasher};
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        key.hash(&mut hasher);
        hasher.finish()
    };
    if let Some(image) = ctx.media.get(&key) {
        crate::background::focus(Focus::Art(id, image.buffer));
    } else if ctx.media.is_negative(&key) {
        crate::background::focus(Focus::None);
    } else {
        crate::background::focus(Focus::Waiting(id));
    }
}

/// The cover keys around the visible window, in fetch priority order.
fn wanted_covers(
    ctx: &Ctx,
    model: &GamesModel,
    first_visible: usize,
    page_size: usize,
    tier: CoverSize,
) -> Vec<MediaKey> {
    let indices = rules::prefetch_rows(model.rows.len(), page_size, first_visible);
    let mut wanted = Vec::new();
    for window in indices.chunks(page_size.max(1)) {
        let rows: Vec<_> = window
            .iter()
            .filter_map(|index| model.rows.get(*index))
            .filter(|row| row.wants_cover())
            .map(|row| (row, media_key(&ctx.media, row, &model.system_id, tier)))
            .filter(|(_, key)| !key.system.is_empty() && !key.path.is_empty())
            .collect();
        // Prepare real colors before this window's full-size art; replacing
        // the wanted window drops work for pages that scrolled past.
        for (row, key) in &rows {
            if row.cover_color.is_none()
                && tier.tier > zaparoo_app::covers::COLOR_PREVIEW_MAX_SIZE
                && !ctx.media.is_cached(key)
                && !ctx.media.is_negative(key)
            {
                wanted.push(key.color_preview());
            }
        }
        wanted.extend(rows.into_iter().map(|(_, key)| key));
    }
    wanted
}

/// What the header says while follow-up rows load: how far a walk to a
/// distant row has got, when the list's size is known, and otherwise only
/// that more is coming.
fn page_wait_text(shared: &Shared) -> (crate::AppCue, String, String) {
    let model = &shared.games;
    let walking =
        model.grid.pending_jump_index().is_some() || !model.pending_restore_path.is_empty();
    match model.known_total() {
        Some(total) if walking => {
            let language = crate::effective_language(&shared.persist.settings.language);
            let count = |n: usize| {
                zaparoo_app::format::count(i64::try_from(n).unwrap_or(i64::MAX), &language)
            };
            (
                crate::AppCue::LoadingProgress,
                count(model.rows.len().min(total)),
                count(total),
            )
        }
        _ => (crate::AppCue::LoadingMore, String::new(), String::new()),
    }
}

/// Keep the header's loading cue in step with what the list is waiting
/// on. A reload in place holds it for the whole reload. Otherwise a
/// follow-up fetch does: the cue starts with the fetch, follows a walk's
/// progress from chunk to chunk (one wait, so its delay is not restarted
/// by each chunk), and ends when nothing more is in flight. The rows and
/// the selection stay as they are throughout.
fn sync_waits(ctx: &Ctx, app: &App) {
    // A reload in place: the old rows stay up, so the cue belongs in the
    // header, worded from the screen it reloads. A route has its own cue.
    let (refilling, refill_wait) = {
        let shared = lock(&ctx.shared);
        let model = &shared.games;
        (
            model.loading
                && !model.rows.is_empty()
                && model.folder_direction == 0
                && !app.global::<crate::Shell>().get_transitioning(),
            model.refill_wait,
        )
    };
    match (refilling, refill_wait) {
        (true, None) => {
            let wait = crate::cue::begin(ctx, app, crate::AppCue::LoadingList, "", "");
            lock(&ctx.shared).games.refill_wait = Some(wait);
        }
        (false, Some(wait)) => {
            lock(&ctx.shared).games.refill_wait = None;
            crate::cue::end(ctx, app, wait);
        }
        _ => {}
    }
    if refilling {
        return;
    }
    let (loading, wait, text) = {
        let shared = lock(&ctx.shared);
        (
            shared.games.loading_more || shared.games.fetch_follows,
            shared.games.page_wait,
            page_wait_text(&shared),
        )
    };
    let (cue, arg, arg2) = text;
    match (loading, wait) {
        (true, None) => {
            let wait = crate::cue::begin(ctx, app, cue, &arg, &arg2);
            lock(&ctx.shared).games.page_wait = Some(wait);
        }
        (true, Some(wait)) => crate::cue::retext(ctx, app, wait, cue, &arg, &arg2),
        (false, Some(wait)) => {
            lock(&ctx.shared).games.page_wait = None;
            crate::cue::end(ctx, app, wait);
        }
        (false, None) => {}
    }
}

/// Whether the detailed list must hold its artwork demand for this draw:
/// the selection moved and has not rested yet. Starts the timer that
/// redraws with the demand once it has. A fast scroll asks for nothing
/// either way and ends already rested (`set_rapid`).
fn hold_list_covers(ctx: &Ctx, app: &App) -> bool {
    let step = {
        let mut shared = lock(&ctx.shared);
        let model = &mut shared.games;
        if model.rapid.active || model.rows.is_empty() {
            return false;
        }
        let index = model.grid.current_index();
        model.cover_settle.observe(index)
    };
    match step {
        CoverSettleStep::Request => false,
        CoverSettleStep::Hold => true,
        CoverSettleStep::Arm(seq) => {
            let ctx = ctx.clone();
            let weak = app.as_weak();
            slint::Timer::single_shot(
                Duration::from_millis(rules::DETAIL_DEBOUNCE_MS),
                move || {
                    let rested = lock(&ctx.shared).games.cover_settle.fire(seq);
                    if rested {
                        if let Some(app) = weak.upgrade() {
                            render(&ctx, &app);
                        }
                    }
                },
            );
            true
        }
    }
}

fn wanted_detail_covers(ctx: &Ctx, model: &GamesModel, tier: CoverSize) -> Vec<MediaKey> {
    let current = model.grid.current_index();
    let mut keys = Vec::new();
    for index in rules::detail_prefetch_rows(model.rows.len(), current) {
        let Some(row) = model.rows.get(index).filter(|row| row.wants_cover()) else {
            continue;
        };
        // Which image the pane will show is not known yet: asking for the
        // cover would only hold up the one it turns out to be.
        if image_type_unknown(model, row) && (index != current || image_type_waiting(model, row)) {
            continue;
        }
        let key = detail_key(ctx, model, row, tier);
        let stepped = key.image_type.is_some();
        keys.push(key);
        // The row's cover stays wanted for the step back to it.
        if stepped && index == current {
            keys.push(media_key(&ctx.media, row, &model.system_id, tier));
        }
    }
    keys.retain(|key| !key.system.is_empty() && !key.path.is_empty());
    keys
}

/// Whether an image type is chosen and Core has not said yet if `row` has
/// it. A folder has only its own art.
fn image_type_unknown(model: &GamesModel, row: &GameRow) -> bool {
    model.list_images
        && !model.detail_image_type.is_empty()
        && !row.is_dir()
        && detail_cache()
            .image_types(&row.identity(&model.system_id))
            .is_none()
}

/// Whether the answer `image_type_unknown` lacks is still coming. The pane
/// stays blank meanwhile, rather than showing the cover and swapping it;
/// when Core cannot say, the cover shows.
fn image_type_waiting(model: &GamesModel, row: &GameRow) -> bool {
    if !image_type_unknown(model, row) {
        return false;
    }
    let identity = row.identity(&model.system_id);
    model.rapid.active || model.detail.is_due(&identity) || detail_cache().is_loading(&identity)
}

/// `row`'s image order and the pane's place in it. Empty unless Left and
/// Right step images and Core's metadata for the row has arrived.
fn detail_images(ctx: &Ctx, model: &GamesModel, row: &GameRow) -> (usize, Vec<String>) {
    if !model.list_images {
        return (0, Vec::new());
    }
    let identity = row.identity(&model.system_id);
    let preferred = ctx.media.effective_image_type(
        ctx.media
            .artwork_for(row.system_or(&model.system_id), &row.relative_path)
            .as_deref(),
    );
    let types = detail_cache()
        .image_types(&identity)
        .map(|types| rules::detail_image_order(types, &preferred))
        .unwrap_or_default();
    let index = rules::detail_image_index(&types, &model.detail_image_type);
    (index, types)
}

/// The key the detail pane shows for `row`: its cover, or the image type
/// the pane was stepped to. The first image is the cover itself, asked for
/// as browsing asks, so it is never fetched twice, unless a plain cover
/// request cannot return it (a game with only a map and fanart).
fn detail_key(ctx: &Ctx, model: &GamesModel, row: &GameRow, tier: CoverSize) -> MediaKey {
    let key = media_key(&ctx.media, row, &model.system_id, tier);
    let (index, types) = detail_images(ctx, model, row);
    let preferred = ctx.media.effective_image_type(key.prefer.as_deref());
    match types.get(index) {
        Some(kind) if index > 0 || !rules::plain_cover_serves(kind, &preferred) => MediaKey {
            image_type: Some(kind.clone()),
            prefer: None,
            ..key
        },
        _ => key,
    }
}

/// Left or Right in the list: a step through the pane's images when set
/// to, else a page as L and R turn. Text only has no pane.
fn list_left_right(ctx: &Ctx, app: &App, dir: i64, ready: bool, list_page: i64) {
    let images = {
        let shared = lock(&ctx.shared);
        shared.games.list_images && !list_only_layout(&shared)
    };
    if images {
        step_detail_image(ctx, app, dir);
    } else if ready {
        list_move(ctx, app, dir * list_page);
    }
}

/// Steps the detail pane's image. False when there is nowhere to go, so
/// the press does nothing.
fn step_detail_image(ctx: &Ctx, app: &App, delta: i64) -> bool {
    {
        let mut shared = lock(&ctx.shared);
        let Some(row) = shared.games.current() else {
            return false;
        };
        let (index, types) = detail_images(ctx, &shared.games, row);
        let next = (index as i64 + delta).clamp(0, types.len().saturating_sub(1) as i64) as usize;
        if types.len() < 2 || next == index {
            return false;
        }
        shared.persist.detail_image_type = rules::chosen_image_type(&types, next);
        sync_detail_image(&mut shared);
    }
    persist_current(ctx);
    render(ctx, app);
    true
}

#[cfg(test)]
thread_local! {
    /// Full renders on this thread, for tests that bound repaint counts.
    pub(crate) static RENDERS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Paint the current page (or the list window), the cursor, the caption,
/// the cues and the geometry.
#[allow(
    clippy::too_many_lines,
    reason = "one setter per GamesView property keeps the inventory reviewable"
)]
pub fn render(ctx: &Ctx, app: &App) {
    #[cfg(test)]
    RENDERS.with(|count| count.set(count.get() + 1));
    // Before the early returns: a fetch retired by a route must still
    // give the header line back.
    sync_waits(ctx, app);
    // Even an offscreen render updates saved viewport positions. Wait for the
    // complete destination so a partial restore cannot overwrite its target.
    if app.global::<crate::Shell>().get_transitioning() {
        return;
    }
    {
        let shared = lock(&ctx.shared);
        // Keep the complete source, including list details, while a folder
        // fills, and the rows already on screen while their list reloads
        // in place: the header carries the cue (`sync_waits`), and the
        // reload replaces them in one step. Only a list with nothing to
        // keep falls through to the centered loading cue.
        if shared.games.loading
            && (shared.games.folder_direction != 0 || !shared.games.rows.is_empty())
        {
            return;
        }
    }
    let mode = lock(&ctx.shared).games.mode;
    let geometry = geometry(app, mode);
    let tier = cover_tier(app, mode);
    let view = app.global::<GamesView>();
    let shared = lock(&ctx.shared);
    let list = list_layout(&shared);
    let visible = list_rows_visible(ctx, app, &shared);
    let path_stack_len = shared.persist.games.path_stack.len();
    let logos = crate::systems::LogoPrefs::of(&shared);
    let model = &shared.games;
    // The grid shape follows the scene; the fetch page size follows the
    // grid (or the list window).
    let shape_changed = model.grid.columns() != geometry.columns.max(1) as usize
        || model.grid.rows() != geometry.rows.max(1) as usize;
    drop(shared);
    if shape_changed {
        let mut shared = lock(&ctx.shared);
        let model = &mut shared.games;
        let current = model.grid.current_index();
        model.grid.set_shape(
            geometry.columns.max(1) as usize,
            geometry.rows.max(1) as usize,
        );
        if current < model.rows.len() {
            model.grid.set_current_index_immediate(current);
        }
    }
    let showcase = showcase_layout(&lock(&ctx.shared));
    let covers_held = list && showcase.is_none() && hold_list_covers(ctx, app);
    let shared = lock(&ctx.shared);
    let model = &shared.games;
    let page = model.grid.current_page();
    let start = page * model.grid.page_size();
    let count = model.rows.len();

    view.set_mode(mode);
    if mode == GamesMode::Search {
        crate::search::publish_results_title(&view, &shared);
    } else if mode == GamesMode::Deck {
        let name = model.deck.as_ref().map_or("", |deck| deck.name.as_str());
        view.set_title(SharedString::from(name));
    } else if matches!(
        mode,
        GamesMode::Favorites
            | GamesMode::TopPlayed
            | GamesMode::ListGroups
            | GamesMode::TopPlayedGroups
    ) {
        // The view composes the list's title; a group's games add its name.
        let group = model.list_group.as_ref();
        view.set_title(group.map_or_else(SharedString::new, |group| {
            SharedString::from(group_name(app, group))
        }));
    } else {
        view.set_title(SharedString::from(rules::screen_title(
            path_stack_len,
            &model.browse_path,
            &model.system_name,
        )));
    }
    view.set_options_available(options_available(app, &shared));
    view.set_page_menu(
        !(matches!(mode, GamesMode::Recents | GamesMode::Recommended)
            || mode == GamesMode::Browse && model.live),
    );
    view.set_loading(model.loading);
    view.set_error(SharedString::from(model.error.as_str()));
    view.set_count(i32::try_from(count).unwrap_or(0));
    view.set_total_items(i32::try_from(model.grid.total_items()).unwrap_or(0));
    view.set_total_known(model.total_known);
    view.set_total_files(i32::try_from(model.total_files).unwrap_or(0));
    let browse_filter = mode == GamesMode::Browse && !model.live;
    let filter_values = if browse_filter {
        zaparoo_app::browse_filter::normalize(&crate::browse_filter::active_tags(&shared)).len()
    } else {
        0
    };
    view.set_filter_text(SharedString::from(
        if browse_filter {
            crate::browse_filter::summary(&shared)
        } else {
            None
        }
        .unwrap_or_default(),
    ));
    view.set_filter_vertical(model.vertical);
    view.set_filter_values(i32::try_from(filter_values).unwrap_or(0));
    view.set_empty_reason(zaparoo_app::tate::empty(filter_values > 0, model.vertical).into());
    view.set_has_more(model.has_more());
    view.set_focus_ready(model.focus_armed || model.restore_done);
    view.set_rapid_active(model.rapid.active);
    publish_rail(app, &shared);
    crate::page_bar::publish_games(app, &shared, mode);

    if !model.folder_sliding {
        if view.get_folder_slide() {
            crate::folder_motion::clear(app);
        }
        if model.folder_direction == 0 {
            view.set_folder_from_cells(ModelRc::default());
        }
    }
    let strip_sliding = model.page.sliding && !view.get_cached_transition();
    if strip_sliding {
        crate::view_model::publish_cells(
            &view.get_next_cells(),
            page_cells(ctx, &shared, logos, page, tier),
            |rows| view.set_next_cells(rows),
        );
    } else if list {
        view.set_cells(ModelRc::new(VecModel::from(Vec::<GridCell>::new())));
    } else {
        let landed = crate::view_model::publish_cells(
            &view.get_cells(),
            page_cells(ctx, &shared, logos, page, tier),
            |rows| view.set_cells(rows),
        );
        let grid = crate::cover_fade::Grid {
            fit: &geometry.fit,
            insets: &geometry.insets,
            top: geometry.grid_y,
            columns: geometry.columns,
        };
        let selected = model.grid.current_index().checked_sub(start);
        let screens = [
            crate::Screen::Games,
            crate::Screen::Favorites,
            crate::Screen::Recents,
            crate::Screen::SearchResults,
            crate::Screen::Deck,
            crate::Screen::Decks,
            crate::Screen::TopPlayed,
        ];
        crate::cover_fade::request(app, &screens, &grid, &landed, selected);
    }
    if !strip_sliding {
        view.set_next_cells(ModelRc::new(VecModel::from(Vec::<GridCell>::new())));
    }
    view.set_selected_local(if strip_sliding {
        -1
    } else {
        i32::try_from(model.grid.current_index().saturating_sub(start)).unwrap_or(0)
    });
    view.set_current_index(i32::try_from(model.grid.current_index()).unwrap_or(0));
    view.set_columns(geometry.columns);
    view.set_rows(geometry.rows);
    view.set_cell_width(geometry.fit.cell_width as f32);
    view.set_cell_height(geometry.fit.cell_height as f32);
    view.set_block_offset_x(geometry.fit.block_offset_x as f32);
    view.set_block_offset_y(geometry.fit.block_offset_y as f32);
    view.set_grid_y(geometry.grid_y as f32);
    view.set_grid_height(geometry.grid_height as f32);
    view.set_label_y(geometry.label_y as f32);
    view.set_label_height(geometry.label_height as f32);
    view.set_page(i32::try_from(page).unwrap_or(0));
    view.set_total_pages(i32::try_from(model.grid.total_page_count()).unwrap_or(1));
    view.set_has_pages_above(model.grid.has_pages_above());
    view.set_has_pages_below(model.grid.has_pages_below());
    view.set_activate_pulse(model.activate_pulse);
    view.set_release_pulse(model.release_pulse);
    view.set_info(crate::state_types::info_data(&info_line(model.current())));
    view.set_label_system(SharedString::from(
        model
            .current()
            .filter(|_| labelled_mode(model.mode))
            .map_or("", top_label),
    ));
    view.set_focused_opens(model.current().is_some_and(GameRow::is_dir));

    // Detailed list: the window around the centered slot.
    let paging = rules::list_paging(
        model.grid.current_index(),
        count,
        model.known_total(),
        model.total_known,
        visible,
        model.has_more(),
    );
    view.set_list_visible(i32::try_from(visible).unwrap_or(10));
    view.set_list_page(i32::try_from(paging.current_page).unwrap_or(0));
    view.set_list_total_pages(i32::try_from(paging.total_pages).unwrap_or(1));
    view.set_has_items_above(paging.has_items_above);
    view.set_has_items_below(paging.has_items_below);
    if list && showcase.is_none() {
        let list_geometry = list_geometry(ctx, app, &shared);
        view.set_list_row_height(list_geometry.row_height as f32);
        let previous = saved_list_top(&shared).unwrap_or_else(|| {
            rules::list_view_top(model.grid.current_index(), count, visible, None)
        });
        let current = model.grid.current_index();
        crate::browse_motion::publish_list_window(
            &view,
            &shared.input,
            current,
            count,
            visible,
            previous,
            |top, take| {
                // A positional list shows the run of rows around the
                // selection; the window starts where that run does.
                let (base, rows) = if model.rows.is_positional() {
                    model.rows.block_at(current).unwrap_or((top, &[]))
                } else {
                    (0, model.rows.dense())
                };
                let first = top.max(base);
                let cells = rows
                    .iter()
                    .skip(first - base)
                    .take(take - (first - top))
                    .map(text_cell)
                    .collect();
                (first, cells)
            },
        );
    } else {
        view.set_list_rows(ModelRc::new(VecModel::from(Vec::<GridCell>::new())));
    }

    let first_visible = if list {
        view.get_list_scroll_top().max(0) as usize
    } else {
        start
    };
    let window = if list {
        visible
    } else {
        model.grid.page_size()
    };
    let (art_start, art_window, art_tier) = if showcase.is_some() {
        request_covers(ctx, model, wanted_showcase(ctx, app, &shared), false);
        feed_showcase(ctx, app, &shared);
        (model.grid.current_index(), 1, CoverSize::showcase(app))
    } else if list {
        let detail_tier = CoverSize::detail(app);
        let wanted = if covers_held {
            Vec::new()
        } else {
            wanted_detail_covers(ctx, model, detail_tier)
        };
        request_covers(ctx, model, wanted, covers_held);
        refresh_detail_cover(ctx, app, &shared);
        (model.grid.current_index(), 1, detail_tier)
    } else {
        request_covers(
            ctx,
            model,
            wanted_covers(ctx, model, first_visible, window, tier),
            false,
        );
        (first_visible, window, tier)
    };
    report_background(ctx, model, art_tier);
    if matches!(
        app.global::<crate::Shell>().get_active_screen(),
        crate::Screen::Games
            | crate::Screen::Favorites
            | crate::Screen::Recents
            | crate::Screen::SearchResults
            | crate::Screen::Deck
            | crate::Screen::Decks
            | crate::Screen::TopPlayed
            | crate::Screen::Recommended
            | crate::Screen::ListGroups
            | crate::Screen::TopPlayedGroups
    ) {
        let bounds = zaparoo_app::logo_cache::Bounds::new(art_tier.tier, art_tier.tier);
        let key = |row: &GameRow| {
            if model.mode == GamesMode::Browse
                || model.rapid.active
                || (row.has_cover
                    && !ctx.media.is_negative(&media_key(
                        &ctx.media,
                        row,
                        &model.system_id,
                        art_tier,
                    )))
            {
                return None;
            }
            let id = row.system_or(&model.system_id);
            logos.key(ctx, id, bounds)
        };
        let visible = model
            .rows
            .iter_from(art_start)
            .take(art_window)
            .filter_map(key);
        let neighbors = [
            art_start.saturating_add(art_window),
            art_start.saturating_sub(art_window),
        ]
        .into_iter()
        .flat_map(|first| model.rows.iter_from(first).take(art_window))
        .filter_map(key);
        ctx.logos.request_window(visible, neighbors);
    } else {
        crate::system_logos::defer_refresh(ctx, app);
    }
    if crate::perf::enabled() {
        let visible_rows = model.rows.iter_from(art_start).take(art_window);
        let (visible, pending) = visible_rows.fold((0, 0), |(visible, pending), row| {
            let waiting = cover_waiting(ctx, model, row, art_tier);
            (visible + 1, pending + usize::from(waiting))
        });
        crate::perf::games_rendered(count, model.loading, visible, pending);
    }
    // A replacement temporarily seats row zero while old rows may still be
    // painted. That transient viewport must not overwrite the restore target.
    let stable_viewport = !model.loading && model.pending_restore_path.is_empty();
    // A new shape or window can leave the selection's rows part loaded.
    let refetch = !model.loading_more
        && !model.loading
        && !model.page_blocked
        && view_missing_rows(ctx, app, &shared);
    drop(shared);
    if refetch {
        fetch_positional(ctx, app);
    }
    if list && showcase.is_none() && stable_viewport {
        remember_list_top(
            &mut lock(&ctx.shared),
            view.get_list_scroll_top().max(0) as usize,
        );
    }
}

/// The detail pane's identity fields for the focused row: title, path and
/// the cached cover (misses stream in through `covers_landed`).
fn detail_row(key: &str, value: &str) -> crate::DetailRow {
    crate::DetailRow {
        key: SharedString::from(key),
        value: SharedString::from(value),
    }
}

/// The metadata rows for a row: the flat lists lead with the system.
fn detail_rows_for(
    model: &GamesModel,
    row: &GameRow,
    rows: &[(&str, String)],
) -> Vec<crate::DetailRow> {
    let mut out = Vec::with_capacity(rows.len() + 1);
    if model.mode != GamesMode::Browse {
        let name = row.system_name.trim();
        let system = if name.is_empty() {
            row.system_id.as_str()
        } else {
            name
        };
        if !system.is_empty() {
            out.push(detail_row("system", system));
        }
    }
    out.extend(rows.iter().map(|(key, value)| detail_row(key, value)));
    out
}

/// The pane's slot for a row Core has no art for. The pane names the system
/// beside it, so no logo is in the running.
fn show_detail_without_art(app: &App, shared: &Shared, row: &GameRow, system: &str) {
    let view = app.global::<GamesView>();
    let icon = if row.deck_entry.is_some() {
        zaparoo_app::hub::DECK_GLYPH
    } else {
        match without_art(shared, row, system, CoverSize::detail(app), || {
            None::<Filled<()>>
        }) {
            Filled::Image(image) => {
                view.set_detail_cover(image);
                view.set_detail_has_cover(true);
                view.set_detail_cover_absent(false);
                return;
            }
            Filled::Logo(()) | Filled::Pending => {
                view.set_detail_has_cover(false);
                view.set_detail_cover_absent(false);
                return;
            }
            Filled::Icon(icon) => icon.glyph(),
        }
    };
    view.set_detail_stand_in(icon.into());
    view.set_detail_has_cover(false);
    view.set_detail_cover_absent(true);
}

fn refresh_detail_cover(ctx: &Ctx, app: &App, shared: &Shared) {
    let model = &shared.games;
    let view = app.global::<GamesView>();
    // Lists of decks or groups have no images to step.
    view.set_detail_image_stepping(
        model.list_images
            && !matches!(
                model.mode,
                GamesMode::Decks | GamesMode::ListGroups | GamesMode::TopPlayedGroups
            ),
    );
    let Some(row) = model.current() else {
        view.set_detail_title(SharedString::default());
        view.set_detail_path(SharedString::default());
        view.set_detail_image_count(0);
        view.set_detail_image_index(0);
        view.set_detail_has_cover(false);
        view.set_detail_cover_absent(false);
        view.set_detail_has_placeholder(false);
        return;
    };
    view.set_detail_title(SharedString::from(row.display.as_str()));
    let (index, types) = detail_images(ctx, model, row);
    let count = if types.len() > 1 { types.len() } else { 0 };
    view.set_detail_image_count(i32::try_from(count).unwrap_or(0));
    view.set_detail_image_index(i32::try_from(index).unwrap_or(0));
    let key = detail_key(ctx, model, row, CoverSize::detail(app));
    let placeholder =
        placeholder_color(ctx, row, &key).filter(|_| row.media_capable && row.has_cover);
    let folder = !row.media_capable;
    view.set_detail_placeholder(placeholder.unwrap_or_default());
    view.set_detail_has_placeholder(placeholder.is_some());
    view.set_detail_path(SharedString::from(row.path.as_str()));
    if !row.wants_cover() || key.system.is_empty() {
        if row.is_dir() {
            view.set_detail_has_cover(false);
            view.set_detail_cover_absent(false);
        } else {
            show_detail_without_art(app, shared, row, &key.system);
        }
        return;
    }
    if image_type_waiting(model, row) {
        view.set_detail_has_cover(false);
        view.set_detail_cover_absent(false);
    } else if let Some(image) = ctx.media.get(&key) {
        view.set_detail_cover(slint::Image::from_rgba8(image.buffer));
        view.set_detail_has_cover(true);
        view.set_detail_cover_absent(false);
    } else if !folder && ctx.media.is_negative(&key) {
        show_detail_without_art(app, shared, row, &key.system);
    } else {
        // A folder without art of its own keeps its plain pane.
        view.set_detail_has_cover(false);
        view.set_detail_cover_absent(false);
        // render owns the cancellable detail demand, including its lookahead.
        // Do not enqueue here: that would keep obsolete selections alive.
    }
}

/// Repaint once for a visible grid cover/color preview or the focused list
/// detail cover. Hidden list-row artwork and neighbor-only arrivals do no work.
pub fn covers_landed(ctx: &Ctx, app: &App, keys: &[MediaKey]) {
    if crate::navigation::retaining(
        app,
        &[
            crate::Screen::Games,
            crate::Screen::Favorites,
            crate::Screen::Recents,
            crate::Screen::SearchResults,
            crate::Screen::Deck,
            crate::Screen::Decks,
            crate::Screen::TopPlayed,
            crate::Screen::ListGroups,
            crate::Screen::TopPlayedGroups,
        ],
    ) {
        return;
    }
    let relevant = {
        let shared = lock(&ctx.shared);
        let model = &shared.games;
        if showcase_layout(&shared).is_some() {
            if wanted_showcase(ctx, app, &shared)
                .iter()
                .any(|key| keys.contains(key))
            {
                feed_showcase(ctx, app, &shared);
            }
            let size = CoverSize::showcase(app);
            if background_key(ctx, model, size).is_some_and(|key| keys.contains(&key)) {
                report_background(ctx, model, size);
            }
            return;
        }
        let list = list_layout(&shared);
        let (first, window, tier) = if list {
            (model.grid.current_index(), 1, CoverSize::detail(app))
        } else {
            (
                model.grid.current_page() * model.grid.page_size(),
                model.grid.page_size(),
                cover_tier(app, model.mode),
            )
        };
        let relevant = model.rows.iter_from(first).take(window).any(|row| {
            let key = media_key(&ctx.media, row, &model.system_id, tier);
            keys.contains(&key)
                || (list && keys.contains(&detail_key(ctx, model, row, tier)))
                || background_game_key(model).is_some_and(|bg| keys.contains(&bg))
                || (!list
                    && row.has_cover
                    && row.cover_color.is_none()
                    && keys.contains(&key.color_preview()))
        });
        relevant
    };
    if relevant {
        render(ctx, app);
    }
}

/// Covers are coming in, and which rows have one was said when the list was
/// read. Ask for every game's: one without is remembered as such again.
pub(crate) fn expect_covers(ctx: &Ctx) {
    let mut shared = lock(&ctx.shared);
    for row in shared.games.rows.iter_mut() {
        row.has_cover |= row.media_capable;
    }
}

/// Settings changed the naming or the count language: recompute the
/// display strings and repaint.
pub fn reproject(ctx: &Ctx, app: &App) {
    {
        let mut shared = lock(&ctx.shared);
        refresh_display(&mut shared);
    }
    render(ctx, app);
}

/// The browse layout setting flipped: the cursor carries over; the list
/// keeps a screenful loaded.
pub fn on_layout_changed(ctx: &Ctx, app: &App) {
    let fill = {
        let shared = lock(&ctx.shared);
        let visible = list_rows_visible(ctx, app, &shared);
        list_layout(&shared)
            && rules::list_fill_page(shared.games.rows.len(), visible, shared.games.has_more())
    };
    render(ctx, app);
    schedule_detail(ctx, app, true);
    if fill {
        let size = {
            let shared = lock(&ctx.shared);
            page_size(ctx, app, &shared)
        };
        fetch_more(ctx, app, size, false);
    }
}

// ---------- Selection persistence ----------

fn schedule_persist(ctx: &Ctx, path: &str) {
    let seq = {
        let mut shared = lock(&ctx.shared);
        let model = &mut shared.games;
        if !model.persist.schedule(path) {
            return;
        }
        model.persist_seq += 1;
        model.persist_seq
    };
    let ctx = ctx.clone();
    slint::Timer::single_shot(
        Duration::from_millis(rules::PERSIST_DEBOUNCE_MS),
        move || {
            if lock(&ctx.shared).games.persist_seq == seq {
                flush_persist(&ctx);
            }
        },
    );
}

/// Commit a scheduled selection write now (Accept, Back, hold release).
pub fn flush_persist(ctx: &Ctx) {
    let path = {
        let mut shared = lock(&ctx.shared);
        shared.games.persist_seq += 1;
        shared.games.persist.flush()
    };
    if let Some(path) = path {
        {
            let mut shared = lock(&ctx.shared);
            write_saved_path(&mut shared, path);
        }
        crate::router::save_persist(&ctx.shared);
    }
}

/// Persist the current row synchronously (restore landings, launches).
fn persist_now(ctx: &Ctx) {
    let path = {
        let mut shared = lock(&ctx.shared);
        shared.games.persist_seq += 1;
        shared.games.persist.discard();
        shared.games.current().map(GameRow::selection_key)
    };
    if let Some(path) = path {
        {
            let mut shared = lock(&ctx.shared);
            write_saved_path(&mut shared, path);
        }
        crate::router::save_persist(&ctx.shared);
    }
}

fn persist_current(ctx: &Ctx) {
    let path = lock(&ctx.shared)
        .games
        .current()
        .map(GameRow::selection_key);
    if let Some(path) = path {
        schedule_persist(ctx, &path);
    }
}

// ---------- Focused detail (list layout) ----------

/// The selection, count or layout changed: peek the row's identity now,
/// load its metadata after the debounce.
pub(crate) fn schedule_detail(ctx: &Ctx, app: &App, force: bool) {
    if crate::navigation::retaining(
        app,
        &[
            crate::Screen::Games,
            crate::Screen::Favorites,
            crate::Screen::Recents,
            crate::Screen::SearchResults,
            crate::Screen::Deck,
            crate::Screen::Decks,
            crate::Screen::TopPlayed,
            crate::Screen::ListGroups,
            crate::Screen::TopPlayedGroups,
        ],
    ) {
        return;
    }
    let (steps, seq) = {
        let mut shared = lock(&ctx.shared);
        let enabled = list_layout(&shared)
            && !list_only_layout(&shared)
            && !shared.games.loading
            && shared.games.error.is_empty()
            && !app.global::<crate::Shell>().get_transitioning();
        let model = &mut shared.games;
        let index = model.grid.current_index();
        let identity = model
            .current()
            .map(|row| row.identity(&model.system_id))
            .unwrap_or_default();
        let rapid = model.rapid.active;
        let steps = if enabled {
            model.detail.schedule(true, rapid, &identity, index, force)
        } else {
            model.detail.disable(true)
        };
        model.detail_seq += 1;
        (steps, model.detail_seq)
    };
    let view = app.global::<GamesView>();
    for step in steps {
        match step {
            DetailStep::Clear => {
                view.set_detail_rows(ModelRc::new(VecModel::from(Vec::<crate::DetailRow>::new())));
                view.set_detail_loading(false);
            }
            // The row's own metadata shows at once, so the table never
            // holds the previous row's values through the load window; what
            // Core already sent for it, when it has, so it does not blank.
            DetailStep::Peek(index) => {
                let shared = lock(&ctx.shared);
                let model = &shared.games;
                let rows = model
                    .rows
                    .get(index)
                    .map(|row| {
                        let fetched = detail_cache().get(&row.identity(&model.system_id));
                        detail_rows_for(
                            model,
                            row,
                            fetched
                                .as_ref()
                                .map_or(row.detail_rows.as_slice(), |detail| {
                                    detail.rows.as_slice()
                                }),
                        )
                    })
                    .unwrap_or_default();
                view.set_detail_rows(ModelRc::new(VecModel::from(rows)));
                refresh_detail_cover(ctx, app, &shared);
            }
            DetailStep::Arm => {
                view.set_detail_loading(true);
                let ctx = ctx.clone();
                let weak = app.as_weak();
                slint::Timer::single_shot(
                    Duration::from_millis(rules::DETAIL_DEBOUNCE_MS),
                    move || {
                        if let Some(app) = weak.upgrade() {
                            fire_detail(&ctx, &app, seq);
                        }
                    },
                );
            }
            DetailStep::Disarm => view.set_detail_loading(false),
        }
    }
}

/// The pane's rows from a game's full record. The same facts the details
/// screen shows (`game_info_data::rows`: the title's tags, or the media
/// record's own when Core sent none, then title and ROM properties, which
/// is where scraped metadata lives), cut down to the pane's fixed rows. A
/// game whose year, developer or publisher is a property and not a tag
/// would otherwise show nothing under its cover.
fn detail_from_meta(meta: &MediaMeta, path: &str) -> rules::Detail {
    rules::Detail {
        rows: rules::detail_rows_from_tags(&crate::game_info_data::rows(meta, path)),
        image_types: crate::game_info_data::image_types(meta),
    }
}

fn fire_detail(ctx: &Ctx, app: &App, seq: u64) {
    let (row, system, identity, neighbors) = {
        let mut shared = lock(&ctx.shared);
        if shared.games.detail_seq != seq {
            return;
        }
        let enabled = list_layout(&shared);
        let model = &mut shared.games;
        let identity_now = model
            .current()
            .map(|row| row.identity(&model.system_id))
            .unwrap_or_default();
        let Some(index) = model.detail.fire(enabled, &identity_now) else {
            app.global::<GamesView>().set_detail_loading(false);
            return;
        };
        let Some(row) = model.rows.get(index).cloned() else {
            app.global::<GamesView>().set_detail_loading(false);
            return;
        };
        let system = row.system_or(&model.system_id).to_string();
        let identity = row.identity(&model.system_id);
        (row, system, identity, detail_neighbors(model, index))
    };
    prefetch_details(ctx, app, neighbors);
    if row.is_dir() {
        app.global::<GamesView>().set_detail_loading(false);
        return;
    }
    // Already shown by the peek.
    if detail_cache().contains(&identity) {
        app.global::<GamesView>().set_detail_loading(false);
        return;
    }
    let Some((client, handle)) = detail_ctx() else {
        return;
    };
    let params = row.meta_params(system);
    let generation = begin_load(&identity);
    let weak = app.as_weak();
    let ctx = ctx.clone();
    handle.spawn(async move {
        // The title-level tags describe the game; the media record's own
        // tags stand in when Core sent none.
        let detail = client
            .media_meta(params)
            .await
            .ok()
            .map(|result| detail_from_meta(&result.media, &row.path));
        let pairs = detail.as_ref().map(|detail| detail.rows.clone());
        finish_load(generation, &identity, detail);
        let _ = weak.upgrade_in_event_loop(move |app| {
            let rows = {
                let shared = lock(&ctx.shared);
                if shared.games.detail_seq != seq {
                    drop(shared);
                    detail_landed(&ctx, &app, &identity);
                    return;
                }
                pairs
                    .as_ref()
                    .map(|pairs| detail_rows_for(&shared.games, &row, pairs))
            };
            let view = app.global::<GamesView>();
            if let Some(rows) = rows {
                view.set_detail_rows(ModelRc::new(VecModel::from(rows)));
            }
            view.set_detail_loading(false);
            // The image count arrived with the metadata, and with it maybe
            // a typed image in the cover's place (a game with only a map):
            // a render asks for it, as stepping an image does, since the
            // detail demand is the render's to own. A failed answer ends the
            // wait for one, and the cover shows.
            let list_images = { lock(&ctx.shared).games.list_images };
            if list_images {
                render(&ctx, &app);
            }
        });
    });
}

/// Marks a metadata fetch for `identity` in flight; the generation goes to
/// `finish_load`.
pub(crate) fn begin_load(identity: &str) -> u64 {
    let mut cache = detail_cache();
    cache.begin_load(identity);
    cache.generation()
}

/// Keeps what a fetch brought, if anything, and ends its wait.
pub(crate) fn finish_load(generation: u64, identity: &str, detail: Option<rules::Detail>) {
    let mut cache = detail_cache();
    if let Some(detail) = detail {
        cache.insert(generation, identity.to_string(), detail);
    }
    cache.end_load(identity);
}

/// Metadata the pane was not waiting on by ticket has landed, or failed:
/// a neighbor's, or a row's the selection left meanwhile. Shows it if the
/// selection is on that row now, from the cache: an answer older than its
/// last clear was not kept, and must not show.
pub(crate) fn detail_landed(ctx: &Ctx, app: &App, identity: &str) {
    let redraw = {
        let shared = lock(&ctx.shared);
        if !list_layout(&shared) {
            return;
        }
        let model = &shared.games;
        let current = model
            .current()
            .filter(|current| current.identity(&model.system_id) == identity);
        let detail = current.and_then(|_| detail_cache().get(identity));
        if let (Some(current), Some(detail)) = (current, detail) {
            let rows = detail_rows_for(model, current, &detail.rows);
            app.global::<GamesView>()
                .set_detail_rows(ModelRc::new(VecModel::from(rows)));
        }
        // Which image to show, or to fetch ahead for a neighbor, is known
        // now: the render asks for it.
        model.list_images && (current.is_some() || !model.detail_image_type.is_empty())
    };
    if redraw {
        render(ctx, app);
    }
}

/// The rows beside `index` whose covers the pane already warms
/// (`rules::detail_prefetch_rows`), with Core's metadata not yet cached:
/// each row with its system and identity.
fn detail_neighbors(model: &GamesModel, index: usize) -> Vec<(GameRow, String, String)> {
    let cache = detail_cache();
    rules::detail_prefetch_rows(model.rows.len(), index)
        .into_iter()
        .filter(|&neighbor| neighbor != index)
        .filter_map(|neighbor| model.rows.get(neighbor))
        .filter(|row| !row.is_dir())
        .filter_map(|row| {
            let identity = row.identity(&model.system_id);
            (!identity.is_empty() && !cache.contains(&identity)).then(|| {
                let system = row.system_or(&model.system_id).to_string();
                (row.clone(), system, identity)
            })
        })
        .collect()
}

/// Fetches the neighbors' metadata one at a time into the cache, so a
/// step onto one shows it at once. One that the selection has reached by
/// the time it lands is shown then.
fn prefetch_details(ctx: &Ctx, app: &App, rows: Vec<(GameRow, String, String)>) {
    if rows.is_empty() {
        return;
    }
    let Some((client, handle)) = detail_ctx() else {
        return;
    };
    let weak = app.as_weak();
    let ctx = ctx.clone();
    handle.spawn(async move {
        for (row, system, identity) in rows {
            let params = row.meta_params(system);
            let generation = begin_load(&identity);
            let detail = client
                .media_meta(params)
                .await
                .ok()
                .map(|result| detail_from_meta(&result.media, &row.path));
            finish_load(generation, &identity, detail);
            let ctx = ctx.clone();
            let _ = weak.upgrade_in_event_loop(move |app| {
                detail_landed(&ctx, &app, &identity);
            });
        }
    });
}

// ---------- Input ----------

/// The games grids on the shared page turn.
pub(crate) struct GamesScreen;

impl crate::page_motion::PagedScreen for GamesScreen {
    type View<'a> = GamesView<'a>;
    fn view(app: &App) -> GamesView<'_> {
        app.global::<GamesView>()
    }
    fn motion(shared: &mut Shared) -> &mut crate::page_motion::PageMotion {
        &mut shared.games.page
    }
    fn render(ctx: &Ctx, app: &App) {
        render(ctx, app);
    }
    fn on_screen(app: &App) -> bool {
        matches!(
            app.global::<crate::Shell>().get_active_screen(),
            crate::Screen::Games
                | crate::Screen::Favorites
                | crate::Screen::Recents
                | crate::Screen::SearchResults
                | crate::Screen::Deck
                | crate::Screen::Decks
                | crate::Screen::TopPlayed
                | crate::Screen::Recommended
                | crate::Screen::ListGroups
                | crate::Screen::TopPlayedGroups
        )
    }
    fn list_layout(app: &App) -> bool {
        app.global::<crate::Shell>().get_browse_list_layout()
    }
    /// A new fill replaces the rows a turn was showing.
    fn epoch(shared: &Shared) -> u64 {
        shared.games.ticket
    }
}

/// Turn to the grid's current page in its committed direction, including
/// wrapped and deferred turns.
fn slide_to_current_page(ctx: &Ctx, app: &App) {
    let (direction, local) = {
        let shared = lock(&ctx.shared);
        let grid = &shared.games.grid;
        (
            grid.page_direction().offset(),
            grid.current_index() - grid.current_page() * grid.page_size(),
        )
    };
    crate::page_motion::turn::<GamesScreen>(ctx, app, direction, local, true);
}

pub(crate) fn interrupt_page(ctx: &Ctx, app: &App) {
    crate::page_motion::interrupt::<GamesScreen>(ctx, app);
}

/// Rows ahead of the letter buckets' first item: the virtual roots, plus
/// every directory when the buckets index files.
fn letter_leading(shared: &Shared) -> usize {
    if shared.letter_directories {
        shared.games.root_count()
    } else {
        shared.games.non_media_total()
    }
}

/// Go to has something to jump through: a ready browse list. The L1+R1
/// chord holds a shoulder press back only where this is true.
pub(crate) fn go_to_available(shared: &Shared) -> bool {
    shared.games.mode == GamesMode::Browse
        && !shared.games.live
        && shared.games.state() == State::Ready
}

/// The letter bucket the selection is in, where the folder on screen has
/// its letters: where Go to opens.
pub(crate) fn current_letter_bucket(shared: &Shared) -> Option<usize> {
    let groups = scope_letters(shared)?;
    let offsets: Vec<u32> = groups.iter().map(|group| group.offset).collect();
    rules::letter_at(
        &offsets,
        letter_leading(shared),
        shared.games.grid.current_index(),
    )
}

/// The scope's letter buckets, when the list is browsed by title and the
/// fetched index belongs to the folder on screen.
fn scope_letters(shared: &Shared) -> Option<&[zaparoo_core::media_types::BrowseIndexGroup]> {
    let model = &shared.games;
    if model.mode != GamesMode::Browse || shared.letter_buckets.is_empty() {
        return None;
    }
    let (system, path) = shared.letter_scope.as_ref()?;
    (*system == model.system_id && *path == model.browse_path)
        .then_some(shared.letter_buckets.as_slice())
}

/// The fast-scroll rail: the scope's letters with the current one, or,
/// before the letter index has loaded, only the position marker. A list
/// with no fixed total gets no rail (`rules::rail_offered`).
fn publish_rail(app: &App, shared: &Shared) {
    let view = app.global::<GamesView>();
    let model = &shared.games;
    let index = model.grid.current_index();
    let (labels, at) = scope_letters(shared).map_or((Vec::new(), None), |groups| {
        let offsets: Vec<u32> = groups.iter().map(|group| group.offset).collect();
        (
            groups
                .iter()
                .map(|group| SharedString::from(group.label.as_str()))
                .collect::<Vec<_>>(),
            rules::letter_at(&offsets, letter_leading(shared), index),
        )
    });
    // The letters change per folder, not per move: keep the model (and
    // the rail's text items) across moves.
    let current = view.get_rail_letters();
    let same = slint::Model::row_count(&current) == labels.len()
        && labels
            .iter()
            .enumerate()
            .all(|(i, label)| slint::Model::row_data(&current, i).as_ref() == Some(label));
    view.set_rail_index(at.map_or(-1, |i| i32::try_from(i).unwrap_or(-1)));
    view.set_rail_letter(at.and_then(|i| labels.get(i).cloned()).unwrap_or_default());
    if !same {
        view.set_rail_letters(ModelRc::new(VecModel::from(labels)));
    }
    let total = model.grid.total_items().max(model.rows.len());
    view.set_rail_fraction(rules::rail_fraction(index, total));
    view.set_rail_visible(model.rapid.rail_visible && rules::rail_offered(model.known_total()));
}

/// A held page flip stops at the list's ends: a tapped one wraps around,
/// but a held one wrapping sends the user away from the end they were
/// heading for. That holds from the first repeat, before the hold counts
/// as a fast scroll.
fn at_rapid_edge(ctx: &Ctx, dir: i64) -> bool {
    let shared = lock(&ctx.shared);
    let grid = &shared.games.grid;
    if dir < 0 {
        grid.current_page() == 0
    } else {
        grid.pagination_total_known && grid.current_page() + 1 >= grid.total_page_count()
    }
}

/// A long hold's letter step: jump to the next or previous letter. True
/// when the hold is handled here, including while an earlier step's jump
/// is still loading; false where there are no letters or no further
/// letter, so the hold keeps paging.
fn letter_step(ctx: &Ctx, app: &App, forward: bool) -> bool {
    let target = {
        let shared = lock(&ctx.shared);
        let Some(groups) = scope_letters(&shared) else {
            return false;
        };
        let model = &shared.games;
        if model.jump_loading {
            return true;
        }
        let offsets: Vec<u32> = groups.iter().map(|group| group.offset).collect();
        let Some(bucket) = rules::letter_step(
            &offsets,
            letter_leading(&shared),
            model.grid.current_index(),
            forward,
        ) else {
            return false;
        };
        offsets[bucket]
    };
    jump_to_item(ctx, app, target);
    true
}

/// Held rapid navigation: covers pause and the detail pane stops loading
/// while it runs; the rail comes up with it and stays `RAIL_LINGER_MS`
/// after it ends.
pub fn set_rapid(ctx: &Ctx, app: &App, active: bool) {
    let (changed, linger) = {
        let mut shared = lock(&ctx.shared);
        let model = &mut shared.games;
        let (changed, linger) = model.rapid.set(active);
        if changed && !active {
            // The quiet period that ended the scroll was the rest.
            let index = model.grid.current_index();
            model.cover_settle.settle_now(index);
        }
        (changed, linger)
    };
    if let Some(seq) = linger {
        crate::browse_motion::linger_rail(
            ctx,
            app,
            seq,
            |shared| &mut shared.games.rapid,
            |app| app.global::<GamesView>().set_rail_visible(false),
        );
    }
    if !changed {
        return;
    }
    crate::perf::scroll(active);
    render(ctx, app);
    schedule_detail(ctx, app, false);
}

/// The screen's input gate.
fn gate_hide(ctx: &Ctx, app: &App) -> bool {
    let shell = app.global::<crate::Shell>();
    if shell.get_transitioning() {
        return true;
    }
    let shared = lock(&ctx.shared);
    shared.games.loading || !shared.games.error.is_empty()
}

fn grid_move(ctx: &Ctx, app: &App, d_col: i32, d_row: i32, page_delta: i32) {
    let (moved, from_page, to_page) = {
        let mut shared = lock(&ctx.shared);
        let model = &mut shared.games;
        if model.page.sliding {
            return;
        }
        model.focus_armed = true;
        if model.rows.is_positional() {
            let mut probe = model.grid.clone();
            let moved = if page_delta != 0 {
                probe.page_by(page_delta)
            } else {
                probe.move_selection(d_col, d_row)
            };
            if moved
                && wait_for_rows(
                    ctx,
                    app,
                    &mut shared,
                    probe.current_index(),
                    probe.page_direction(),
                    false,
                )
            {
                drop(shared);
                drain_load_requests(ctx, app);
                sync_waits(ctx, app);
                return;
            }
        }
        let model = &mut shared.games;
        let from_page = model.grid.current_page();
        let moved = if page_delta != 0 {
            model.grid.page_by(page_delta)
        } else {
            model.grid.move_selection(d_col, d_row)
        };
        (moved, from_page, model.grid.current_page())
    };
    if moved {
        persist_current(ctx);
        if to_page != from_page {
            slide_to_current_page(ctx, app);
            drain_load_requests(ctx, app);
            return;
        }
    }
    render(ctx, app);
    drain_load_requests(ctx, app);
}

fn list_move(ctx: &Ctx, app: &App, delta: i64) {
    // A held page move stops at the list's ends, as a held grid page turn
    // does; a fresh press wraps.
    let held = (rules::is_page_move(delta) || showcase_layout(&lock(&ctx.shared)).is_some())
        && crate::input::dispatching_repeat(ctx);
    let (outcome, size, tail, tail_target) = {
        let mut shared = lock(&ctx.shared);
        let size = page_size(ctx, app, &shared);
        let visible = list_rows_visible(ctx, app, &shared);
        let model = &mut shared.games;
        model.focus_armed = true;
        let count = model.rows.len();
        let has_more = rules::list_has_more(count, model.known_total(), model.has_more());
        let mut outcome =
            rules::linear_move(model.grid.current_index(), count, delta, has_more, held);
        let tail_target = model.known_total().map(|total| total.saturating_sub(1));
        if outcome == LinearMove::WrapToTail && tail_target.is_none() {
            // No total to aim at: the last loaded row is the best tail known.
            outcome = LinearMove::To {
                index: count.saturating_sub(1),
                fetch: has_more,
            };
        }
        let mut tail = false;
        if let (LinearMove::To { index, .. }, true) = (outcome, model.rows.is_positional()) {
            let direction = PageDirection::from_delta(if delta < 0 { -1 } else { 1 });
            if wait_for_rows(ctx, app, &mut shared, index, direction, false) {
                drop(shared);
                drain_load_requests(ctx, app);
                sync_waits(ctx, app);
                return;
            }
        }
        let model = &mut shared.games;
        if let LinearMove::To { index, .. } = outcome {
            model.grid.set_current_index_immediate(index);
            let lookahead = rules::list_lookahead(delta, visible);
            tail = rules::list_tail_prefetch(index, count, lookahead, has_more, model.loading_more);
        }
        (outcome, size, tail, tail_target)
    };
    let limit = rules::list_fetch_limit(delta, size);
    match outcome {
        LinearMove::To { fetch, .. } => {
            persist_current(ctx);
            render(ctx, app);
            schedule_detail(ctx, app, false);
            if fetch || tail {
                fetch_more(ctx, app, limit, false);
            } else if lock(&ctx.shared).games.rows.is_positional() {
                drain_load_requests(ctx, app);
            }
        }
        LinearMove::FetchMore => fetch_more(ctx, app, limit, false),
        LinearMove::Stay { fetch } => {
            if fetch {
                fetch_more(ctx, app, limit, false);
            }
        }
        LinearMove::WrapToTail => {
            if let Some(target) = tail_target {
                jump_to_index(ctx, app, target);
            }
        }
    }
}

/// What a direction does on a showcase view: Some(true) steps along it,
/// Some(false) turns a page across it. None on every other screen.
pub(crate) fn showcase_step(app: &App, action: &str) -> Option<bool> {
    let view = crate::showcase::view(app)?;
    if !crate::state_types::is_game_list(app.global::<crate::Shell>().get_active_screen()) {
        return None;
    }
    match action {
        actions::LEFT | actions::RIGHT => Some(!view.vertical()),
        actions::UP | actions::DOWN => Some(view.vertical()),
        _ => None,
    }
}

/// The action handler shared by Games, Favorites and Recently played.
/// Menu on a list below 240p's chip row: the page menu its mode has.
fn open_page_menu(ctx: &Ctx, app: &App, mode: GamesMode) {
    match mode {
        // A live folder has nothing to jump through, filter or search.
        GamesMode::Browse if lock(&ctx.shared).games.live => {}
        GamesMode::Browse => crate::router::open_view_menu(ctx, app),
        GamesMode::Favorites => crate::router::open_favorites_page_menu(ctx, app),
        GamesMode::ListGroups => crate::router::open_favorite_systems_page_menu(ctx, app),
        GamesMode::Search => crate::router::open_search_results_page_menu(ctx, app),
        GamesMode::Deck => crate::decks::open_page_menu(ctx, app),
        GamesMode::Decks => crate::decks::open_list_menu(ctx, app),
        GamesMode::TopPlayed | GamesMode::TopPlayedGroups => {
            crate::router::open_top_played_page_menu(ctx, app);
        }
        GamesMode::Recents | GamesMode::Recommended => {}
    }
}

#[allow(
    clippy::too_many_lines,
    reason = "one arm per action, and the paged and moving layouts share them"
)]
pub fn handle_action(ctx: &Ctx, app: &App, action: &str) {
    interrupt_page(ctx, app);
    if crate::decks::moving(ctx) {
        return crate::decks::move_action(ctx, app, action);
    }
    let is_move = matches!(
        action,
        actions::LEFT | actions::RIGHT | actions::UP | actions::DOWN | actions::CONTEXT_MENU
    );
    if is_move && gate_hide(ctx, app) {
        tracing::debug!(action, "move dropped: the list is loading or failed");
        return;
    }
    let (list, state, mode) = {
        let mut shared = lock(&ctx.shared);
        shared.games.focus_armed = true;
        // Any input abandons an Options menu still waiting on Core, as on
        // the Hub; Options itself takes a fresh ticket.
        shared.games.menu_seq += 1;
        (
            list_layout(&shared),
            shared.games.state(),
            shared.games.mode,
        )
    };
    let list_page = i64::try_from(lock(&ctx.shared).grid_or_list_page(ctx, app)).unwrap_or(10);
    if let Some(along) = showcase_step(app, action) {
        // One game along the row or wheel, a page of them across it.
        if state == State::Ready {
            let dir = if matches!(action, actions::LEFT | actions::UP) {
                -1
            } else {
                1
            };
            if !(crate::input::letter_step(ctx) && letter_step(ctx, app, dir > 0)) {
                list_move(ctx, app, if along { dir } else { dir * list_page });
            }
        }
        return;
    }
    match action {
        actions::LEFT | actions::RIGHT => {
            let dir: i64 = if action == actions::LEFT { -1 } else { 1 };
            if list {
                list_left_right(ctx, app, dir, state == State::Ready, list_page);
            } else {
                grid_move(ctx, app, dir as i32, 0, 0);
            }
        }
        actions::UP | actions::DOWN => {
            let dir: i64 = if action == actions::UP { -1 } else { 1 };
            let ready = state == State::Ready;
            // A long hold speeds up: a letter per step, else a page.
            if ready && crate::input::letter_step(ctx) && letter_step(ctx, app, dir > 0) {
                return;
            }
            let step = if ready && crate::input::rapid_page(ctx) {
                if list {
                    list_page
                } else {
                    if !at_rapid_edge(ctx, dir) {
                        grid_move(ctx, app, 0, 0, dir as i32);
                    }
                    return;
                }
            } else {
                1
            };
            if list {
                list_move(ctx, app, dir * step);
            } else {
                grid_move(ctx, app, 0, dir as i32, 0);
            }
        }
        actions::PAGE_PREV | actions::PAGE_NEXT => {
            if state != State::Ready {
                return;
            }
            let dir: i64 = if action == actions::PAGE_PREV { -1 } else { 1 };
            if crate::input::letter_step(ctx) && letter_step(ctx, app, dir > 0) {
                return;
            }
            if list {
                list_move(ctx, app, dir * list_page);
            } else if !(crate::input::dispatching_repeat(ctx) && at_rapid_edge(ctx, dir)) {
                grid_move(ctx, app, 0, 0, dir as i32);
            }
        }
        actions::PAGE_MENU => {
            // Favorites scope can produce an empty folder: keep the Menu
            // reachable so the user can clear the filter.
            if !rules::page_menu_allowed(state, true) {
                return;
            }
            // Above 240p the page actions are a chip row on the page.
            if crate::page_bar::enter(ctx, app) {
                return;
            }
            open_page_menu(ctx, app, mode);
        }
        actions::ACCEPT => match state {
            State::Loading => {}
            State::Error | State::Empty => retry(ctx, app),
            State::Ready => accept_current(ctx, app),
        },
        actions::CONTEXT_MENU => {
            if state == State::Ready {
                flush_persist(ctx);
                open_context_menu(ctx, app);
            }
        }
        actions::CANCEL => cancel(ctx, app),
        _ => {}
    }
}

impl Shared {
    /// The list's own page size in list layout, the grid's otherwise.
    fn grid_or_list_page(&self, ctx: &Ctx, app: &App) -> usize {
        if showcase_layout(self).is_some() {
            return list_rows_visible(ctx, app, self);
        }
        page_size(ctx, app, self) as usize
    }
}

/// Accept on Error or Empty: re-run the current scope's fill.
fn retry(ctx: &Ctx, app: &App) {
    let (mode, top) = {
        let shared = lock(&ctx.shared);
        (
            shared.games.mode,
            shared
                .persist
                .games
                .path_stack
                .last()
                .cloned()
                .unwrap_or_default(),
        )
    };
    match mode {
        GamesMode::Browse => browse(ctx, app, &top, false),
        GamesMode::Favorites
        | GamesMode::Recents
        | GamesMode::Search
        | GamesMode::Deck
        | GamesMode::Decks
        | GamesMode::TopPlayed
        | GamesMode::Recommended
        | GamesMode::ListGroups
        | GamesMode::TopPlayedGroups => {
            enter_flat(ctx, app, mode, false);
        }
    }
}

pub(crate) fn press_duration(app: &App) -> u64 {
    if app.global::<crate::Motion>().get_enabled() {
        34
    } else {
        0
    }
}

/// Dispatch the selected row after the router's grid push. List feedback
/// retires locally without a navigation delay.
fn accept_current(ctx: &Ctx, app: &App) {
    let list_feedback = app.global::<crate::Shell>().get_browse_list_layout();
    let (row, seq, live) = {
        let mut shared = lock(&ctx.shared);
        let model = &mut shared.games;
        let Some(row) = model.current().cloned() else {
            return;
        };
        model.press_seq += 1;
        if list_feedback {
            model.activate_pulse += 1;
        }
        let live = model.live && model.mode == GamesMode::Browse;
        (row, model.press_seq, live)
    };
    persist_now(ctx);
    render(ctx, app);
    let ctx2 = ctx.clone();
    let weak = app.as_weak();
    if let Some(group) = row.group {
        if lock(&ctx.shared).games.mode == GamesMode::TopPlayedGroups {
            enter_top_played_group(ctx, app, group);
        } else {
            enter_list_group(ctx, app, group);
        }
        return;
    }
    if row.is_dir() {
        navigate_into_folder(ctx, app, &row.path);
        return;
    }
    if let Some(deck) = &row.deck_entry {
        crate::decks::open_deck(ctx, app, &deck.deck_id, false);
        return;
    }
    if let Some(item) = &row.deck_item {
        // Inside a deck, an item plays the deck from there.
        crate::decks::play_from(ctx, app, item.position, &row.display);
    } else if ctx.is_mister && zaparoo_app::zapscript::is_update_all(&row.path) {
        // A live row's text is Core's zapScript, which the router's
        // attribution would not recognize.
        crate::router::launch(ctx, app, row.path.clone(), &row.display);
    } else if let Some(text) = row.launch_text_from(live) {
        crate::router::launch(ctx, app, text, &row.display);
    }
    if !list_feedback {
        return;
    }
    slint::Timer::single_shot(Duration::from_millis(press_duration(app)), move || {
        let Some(app) = weak.upgrade() else {
            return;
        };
        {
            let mut shared = lock(&ctx2.shared);
            if shared.games.press_seq != seq {
                return;
            }
            shared.games.release_pulse += 1;
        }
        render(&ctx2, &app);
    });
}

/// Stage the folder stack for the request. Disk retains the coherent source
/// until the destination rows and restored selection are ready.
fn navigate_into_folder(ctx: &Ctx, app: &App, path: &str) {
    if path.is_empty() {
        return;
    }
    crate::perf::open_pressed("folder");
    crate::navigation::stage(ctx, app);
    {
        let mut shared = lock(&ctx.shared);
        let levels = shared.persist.games.path_stack.len();
        shared.persist.games.list_top_at_level.resize(levels, 0);
        shared.persist.games.list_top_at_level.push(0);
        shared.persist.games.path_stack.push(path.to_string());
        shared.persist.games.selected_at_level.push(String::new());
        // Cut the accept flash before the rows swap.
        shared.games.release_pulse += 1;
    }
    browse_with_motion(ctx, app, path, false, 1);
}

/// Pop one level and re-browse the parent. False at the root.
fn navigate_out_of_folder(ctx: &Ctx, app: &App) -> bool {
    if !rules::at_folder_level(lock(&ctx.shared).persist.games.path_stack.len()) {
        return false;
    }
    crate::navigation::stage(ctx, app);
    let target = {
        let mut shared = lock(&ctx.shared);
        if !rules::at_folder_level(shared.persist.games.path_stack.len()) {
            return false;
        }
        shared.persist.games.path_stack.pop();
        shared.persist.games.selected_at_level.pop();
        let levels = shared.persist.games.path_stack.len();
        shared.persist.games.list_top_at_level.truncate(levels);
        shared
            .persist
            .games
            .path_stack
            .last()
            .cloned()
            .unwrap_or_default()
    };
    browse_with_motion(ctx, app, &target, false, -1);
    true
}

/// Back: disarm a pending press, commit the selection, then climb a
/// folder or leave the screen (Systems, or the Hub for a shortcut entry
/// and the `MiSTer` Arcade bypass).
fn cancel(ctx: &Ctx, app: &App) {
    {
        let mut shared = lock(&ctx.shared);
        shared.games.press_seq += 1;
        shared.games.release_pulse += 1;
    }
    flush_persist(ctx);
    let mode = lock(&ctx.shared).games.mode;
    if mode == GamesMode::Browse && navigate_out_of_folder(ctx, app) {
        return;
    }
    // A typed search steps back to the Search screen; one a Hub tile opened
    // has no Search screen behind it and leaves for the Hub below.
    // A tag search Game Info opened goes back to it.
    if mode == GamesMode::Search && crate::game_info::return_from_drill(ctx, app) {
        return;
    }
    if mode == GamesMode::Search && !lock(&ctx.shared).persist.search.from_hub {
        crate::search::return_from_results(ctx, app);
        return;
    }
    let target = {
        let mut shared = lock(&ctx.shared);
        let arcade_bypass = ctx.is_mister
            && shared.systems_model.category == ARCADE_SYSTEM_ID
            && shared.systems_model.rows.len() == 1
            && shared.games.system_id == ARCADE_SYSTEM_ID;
        // A scoped list climbs back to the systems or groups that hold
        // its games, the screen it was entered from.
        let by_system = !shared.games.list_system.is_empty();
        let in_group = shared.games.list_group.is_some();
        let grouped_favorites = by_system
            && crate::user_lists::grouping(&shared, crate::user_lists::active(&shared))
                == ListGrouping::System;
        let grouped_top = by_system
            && zaparoo_app::top_played::grouping(&shared.persist.top_played.grouping)
                == ListGrouping::System;
        let target = match mode {
            GamesMode::Browse if arcade_bypass => crate::Screen::Hub,
            GamesMode::Browse if shared.persist.games.entered_from_hub => {
                shared.persist.games.entered_from_hub = false;
                crate::Screen::Hub
            }
            GamesMode::Browse => crate::Screen::Systems,
            GamesMode::Favorites if grouped_favorites => crate::Screen::FavoriteSystems,
            GamesMode::Favorites if in_group => crate::Screen::ListGroups,
            GamesMode::TopPlayed if in_group => crate::Screen::TopPlayedGroups,
            GamesMode::Search => {
                shared.persist.search.from_hub = false;
                crate::Screen::Hub
            }
            GamesMode::Deck if shared.persist.deck.entered_from_hub => {
                shared.persist.deck.entered_from_hub = false;
                crate::Screen::Hub
            }
            GamesMode::Deck => crate::Screen::Decks,
            GamesMode::TopPlayed if grouped_top => crate::Screen::TopPlayedSystems,
            GamesMode::Favorites
            | GamesMode::Recents
            | GamesMode::Decks
            | GamesMode::TopPlayed
            | GamesMode::Recommended
            | GamesMode::ListGroups
            | GamesMode::TopPlayedGroups => crate::Screen::Hub,
        };
        shared.persist.active_screen = target.token().to_string();
        target
    };
    crate::router::save_persist(&ctx.shared);
    if target == crate::Screen::FavoriteSystems {
        crate::systems::return_to_list(ctx, app);
        return;
    }
    if target == crate::Screen::Decks {
        crate::decks::return_to_decks(ctx, app);
        return;
    }
    if target == crate::Screen::TopPlayedSystems {
        crate::systems::return_to_top_played(ctx, app);
        return;
    }
    if target == crate::Screen::ListGroups {
        let list = crate::user_lists::active(&lock(&ctx.shared));
        enter_list_groups(ctx, app, list, EntryMode::Restore);
        return;
    }
    if target == crate::Screen::TopPlayedGroups {
        enter_top_played_groups(ctx, app, EntryMode::Restore);
        return;
    }
    if target == crate::Screen::Hub {
        crate::router::return_to_hub(ctx, app);
    } else {
        // Publish Systems and render it in the same turn, as the Hub is.
        // Only a render of the active Systems screen asks for its logos,
        // and a grid filled unseen under a restored Games screen was built
        // before any were prepared: nothing else would repaint it.
        crate::router::transition_to_screen(app, target, -1);
        crate::systems::render(ctx, app);
    }
}

/// Jump-to-letter landing (`GamesScreen.jumpToItem`): the bucket's first
/// item sits after the rows the buckets do not count; unloaded targets
/// walk in.
pub fn jump_to_item(ctx: &Ctx, app: &App, item_offset: u32) {
    let target = {
        let shared = lock(&ctx.shared);
        rules::jump_target(letter_leading(&shared), item_offset as usize)
    };
    jump_to_index(ctx, app, target);
}

/// Land on an absolute row of the whole list, walking in the rows before
/// it when it is not loaded yet.
fn jump_to_index(ctx: &Ctx, app: &App, target: usize) {
    let landed = {
        let mut shared = lock(&ctx.shared);
        let model = &mut shared.games;
        model.focus_armed = true;
        if model.rows.is_positional() {
            let target = target.min(model.rows.len().saturating_sub(1));
            let mut probe = model.grid.clone();
            probe.jump_to_index(target);
            let index = probe.current_index();
            let direction = probe.page_direction();
            if wait_for_rows(ctx, app, &mut shared, index, direction, true) {
                drop(shared);
                drain_load_requests(ctx, app);
                sync_waits(ctx, app);
                return;
            }
        }
        let model = &mut shared.games;
        let target = if model.rows.is_positional() {
            target.min(model.rows.len().saturating_sub(1))
        } else {
            target
        };
        let landed = model.grid.jump_to_index(target);
        model.jump_loading = !landed;
        landed
    };
    if landed {
        persist_now(ctx);
    }
    render(ctx, app);
    schedule_detail(ctx, app, false);
    drain_load_requests(ctx, app);
}

// ---------- Options menu ----------

fn cell_anchor(ctx: &Ctx, app: &App) -> crate::router::ContextAnchor {
    let shared = lock(&ctx.shared);
    let model = &shared.games;
    let list = list_layout(&shared);
    if showcase_layout(&shared).is_some() {
        let [x, y, w, h] = crate::showcase::anchor().unwrap_or_default();
        return crate::router::ContextAnchor {
            x,
            y,
            w,
            h,
            radius: 0.0,
            zoomed: false,
        };
    }
    if list {
        let g = list_geometry(ctx, app, &shared);
        let layout = app.global::<crate::Layout>();
        let top = app.global::<GamesView>().get_list_scroll_top().max(0) as usize;
        let local = model.grid.current_index().saturating_sub(top) as f32;
        let row_h = g.row_height as f32;
        crate::router::ContextAnchor {
            x: (g.card_x + g.list_x) as f32 + layout.get_card_padding_left(),
            y: (g.card_y + g.list_y) as f32
                + layout.get_card_padding_top()
                + local * (row_h + layout.get_row_spacing()),
            w: g.list_width as f32
                - layout.get_card_padding_left()
                - layout.get_card_padding_right(),
            h: row_h,
            // A row's silhouette is its selection fill, not a card.
            radius: layout.get_row_radius(),
            zoomed: false,
        }
    } else {
        let geometry = geometry(app, model.mode);
        let rect = paged_grid::cell_rect(
            &geometry.fit,
            &geometry.insets,
            i32::try_from(model.grid.current_row()).unwrap_or(0),
            i32::try_from(model.grid.current_column()).unwrap_or(0),
        );
        crate::router::ContextAnchor {
            x: rect.x as f32,
            y: (geometry.grid_y + rect.y) as f32,
            w: rect.width as f32,
            h: rect.height as f32,
            radius: app.global::<crate::Layout>().get_card_radius(),
            zoomed: true,
        }
    }
}

/// What `row` can do, for its Options menu. `system` is the row's system
/// with the screen's own as the fallback; `mode` decides only how a folder
/// pins. Shared with the Hub, whose game tiles show the same menu.
pub(crate) fn game_input(
    app: &App,
    shared: &Shared,
    mode: GamesMode,
    row: &GameRow,
    system: &str,
    tile: Option<menu::Tile>,
) -> menu::GameInput {
    let pin = hub_pin(mode, row);
    let addressable = row.media_id.is_some() || (!system.is_empty() && !row.path.is_empty());
    let live = mode == GamesMode::Browse && shared.games.live;
    menu::GameInput {
        flags: (row.tags_known && addressable).then_some(row.flags),
        can_add_to_deck: row.tags_known && !system.is_empty() && !row.path.is_empty(),
        multi_disc: row.disc_folder().is_some(),
        versions: matches!(
            row.version_source(system),
            zaparoo_app::title_versions::Source::Title(_)
                | zaparoo_app::title_versions::Source::Media
        ),
        similar: addressable,
        has_payload: !row.zap_script.trim().is_empty() || !row.path.is_empty(),
        has_nfc: shared.has_nfc,
        has_launchers: shared.launchers.iter().any(|l| l.system_id == system),
        pinnable: pin.is_some(),
        on_hub: pin.is_some_and(|pin| {
            crate::hub::has_target(
                shared,
                pin.kind,
                "",
                &pin.path,
                &pin.relative,
                &pin.script,
                system,
            )
        }),
        hideable: row.tags_known && addressable,
        is_hidden: row.is_hidden,
        has_system: !system.is_empty(),
        media_busy: crate::router::media_busy(app),
        tile,
        details_unknown: live && row.media_id.is_none(),
    }
}

/// The focused row's whole Options menu, empty when it gets none.
fn row_menu(app: &App, shared: &Shared, row: &GameRow) -> menu::Menu {
    if let Some(deck) = &row.deck_entry {
        return crate::decks::menu(shared, &deck.deck_id, false);
    }
    let model = &shared.games;
    let system = row.system_or(&model.system_id);
    let own = item_menu(app, shared, row, system);
    // An item of a deck the user can change adds its place in the deck.
    match &row.deck_item {
        Some(item)
            if model
                .deck
                .as_ref()
                .is_some_and(zaparoo_core::collections::Deck::editable) =>
        {
            own.with_deck_item(menu::DeckItem {
                can_be_cover: item.game,
            })
        }
        _ => own,
    }
}

/// The row's own menu, wherever it is.
fn item_menu(app: &App, shared: &Shared, row: &GameRow, system: &str) -> menu::Menu {
    let model = &shared.games;
    match rules::menu_target(row.entry_type, row.media_capable, &row.path) {
        rules::MenuTarget::None => menu::Menu::default(),
        rules::MenuTarget::Folder(_) if model.live && model.mode == GamesMode::Browse => {
            menu::live_folder(crate::hub::has_live_folder(shared, &row.path))
        }
        rules::MenuTarget::Folder(kind) => {
            let on_hub = hub_pin(model.mode, row).is_some_and(|pin| {
                crate::hub::has_target(
                    shared,
                    pin.kind,
                    "",
                    &pin.path,
                    &pin.relative,
                    &pin.script,
                    system,
                )
            });
            let artwork = !system.is_empty() && !row.relative_path.is_empty();
            menu::folder(kind, on_hub, row.is_hidden, artwork)
        }
        rules::MenuTarget::Game => {
            menu::game(&game_input(app, shared, model.mode, row, system, None))
        }
    }
}

/// The focused item's info line: everything about it its tile does not
/// carry. See `zaparoo_app::info_line`.
pub(crate) fn info_line(row: Option<&GameRow>) -> zaparoo_app::info_line::InfoLine {
    let Some(row) = row else {
        return zaparoo_app::info_line::InfoLine::default();
    };
    let deck = row.deck_entry.as_ref();
    zaparoo_app::info_line::InfoLine {
        name: row.display.clone(),
        flags: row.flags,
        // A search result standing for several versions of one title: how
        // many, from Core's title grouping; zero for one.
        versions: u32::try_from(row.versions()).unwrap_or(0),
        play_time: row
            .play_seconds
            .map(zaparoo_app::top_played::PlayTime::from_seconds),
        owner: deck.map(|d| d.owner.clone()).unwrap_or_default(),
        locked: deck.is_some_and(|d| d.locked),
        hidden: row.is_hidden,
        item_count: deck.map(|d| d.item_count),
        game_count: row.group.as_ref().map(|group| group.count),
        pick: row.pick.clone(),
        tags: if deck.is_some() || row.pick.is_some() || row.group.is_some() {
            String::new()
        } else {
            row.suffix.clone()
        },
    }
}

/// Whether Options opens a menu on the focused row, for the help bar.
fn options_available(app: &App, shared: &Shared) -> bool {
    shared
        .games
        .current()
        .is_some_and(|row| !row_menu(app, shared, row).is_empty())
}

/// Drop an Options menu still waiting on Core for its version count: the
/// answer finds a newer ticket and opens nothing.
pub(crate) fn abandon_pending_menu(ctx: &Ctx) {
    lock(&ctx.shared).games.menu_seq += 1;
}

/// Options on the focused row, for every list of games.
/// An Options menu waiting on Core for the focused game's version count,
/// which Core did not send with the row.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct VersionsRequest {
    seq: u64,
    mode: GamesMode,
    key: String,
}

fn open_context_menu(ctx: &Ctx, app: &App) {
    let ask = {
        let mut shared = lock(&ctx.shared);
        let show_hidden = include_hidden(&shared);
        let model = &mut shared.games;
        model.menu_seq += 1;
        let Some(row) = model.current() else {
            return;
        };
        let system = row.system_or(&model.system_id);
        let is_game = row.deck_entry.is_none()
            && rules::menu_target(row.entry_type, row.media_capable, &row.path)
                == rules::MenuTarget::Game;
        (is_game && row.asks_version_count(system, show_hidden)).then(|| {
            let media = crate::title_versions::media_params(row.media_id, system, &row.path);
            let request = VersionsRequest {
                seq: model.menu_seq,
                mode: model.mode,
                key: row.selection_key(),
            };
            (request, media)
        })
    };
    let Some((request, media)) = ask else {
        present_context_menu(ctx, app);
        return;
    };
    // Core counts versions ahead, so the answer is quick; the header says
    // so if it is not.
    let client = ctx.store.client();
    let ctx2 = ctx.clone();
    let weak = app.as_weak();
    let wait = crate::cue::begin(ctx, app, crate::AppCue::LoadingList, "", "");
    ctx.handle.spawn(async move {
        let total = crate::title_versions::count(&client, media).await;
        let _ = weak.upgrade_in_event_loop(move |app| {
            crate::cue::end(&ctx2, &app, wait);
            versions_answered(&ctx2, &app, &request, total);
        });
    });
}

/// The request Options is waiting on, for a test to answer or outrun.
#[cfg(all(test, feature = "mister"))]
pub(crate) fn pending_versions_request(ctx: &Ctx) -> Option<VersionsRequest> {
    let shared = lock(&ctx.shared);
    let model = &shared.games;
    model.current().map(|row| VersionsRequest {
        seq: model.menu_seq,
        mode: model.mode,
        key: row.selection_key(),
    })
}

/// Core said how many versions the focused game has: keep the count on
/// the row and open its menu, unless the user has moved on. A count Core
/// could not give opens the menu without the row and is asked again next
/// time.
pub(crate) fn versions_answered(
    ctx: &Ctx,
    app: &App,
    request: &VersionsRequest,
    total: Option<u32>,
) {
    {
        let mut shared = lock(&ctx.shared);
        let shell = app.global::<crate::Shell>();
        let model = &mut shared.games;
        if model.menu_seq != request.seq
            || model.mode != request.mode
            || shell.get_active_screen() != request.mode.screen()
            || shell.get_transitioning()
            || app.global::<crate::Overlays>().get_context_open()
        {
            return;
        }
        let Some(row) = model.current_mut() else {
            return;
        };
        if row.selection_key() != request.key {
            return;
        }
        if total.is_some() {
            row.version_count = total;
            row.versions_with_hidden = true;
        }
    }
    crate::sounds::opening(ctx, app, || present_context_menu(ctx, app));
}

/// Open the focused row's Options menu with what the row knows now.
fn present_context_menu(ctx: &Ctx, app: &App) {
    let menu = {
        let shared = lock(&ctx.shared);
        let Some(row) = shared.games.current() else {
            return;
        };
        row_menu(app, &shared, row)
    };
    if menu.is_empty() {
        return;
    }
    let anchor = cell_anchor(ctx, app);
    crate::router::set_context_anchor(app, &anchor);
    let index = lock(&ctx.shared).games.grid.current_index();
    crate::router::present_games_context_menu(ctx, app, index, menu);
    crate::router::refresh_readers(ctx, app);
}

/// Where the menu sits when Back brings it back: the focused cell now.
pub(crate) fn context_anchor(ctx: &Ctx, app: &App) -> crate::router::ContextAnchor {
    cell_anchor(ctx, app)
}

/// A menu entry was accepted (the menu is already closed).
pub fn context_accept(ctx: &Ctx, app: &App, id: &str) {
    let (row, mode, system, live) = {
        let shared = lock(&ctx.shared);
        let model = &shared.games;
        let Some(row) = model.current().cloned() else {
            return;
        };
        let system = row.system_or(&model.system_id).to_string();
        let live = model.live && model.mode == GamesMode::Browse;
        (row, model.mode, system, live)
    };
    if let Some(deck) = &row.deck_entry {
        crate::decks::context_accept(ctx, app, id, &deck.deck_id, crate::Screen::Decks);
        return;
    }
    match id {
        "add_to_hub" if live && row.is_dir() => crate::hub::toggle_live_folder(ctx, app, &row.path),
        "toggle_hidden" => toggle_hidden(ctx, app, &row, &system),
        "add_to_hub" => add_to_hub(ctx, app, mode, &row, &system),
        "artwork" if !row.relative_path.is_empty() => {
            crate::artwork::open_picker(ctx, app, &system, &row.relative_path);
        }
        "deck_use_cover" | "deck_move" | "deck_remove" => {
            crate::decks::item_action(ctx, app, id, &row, &system);
        }
        _ => game_action(ctx, app, id, &row, &system),
    }
}

/// The game actions that open their own surface and leave no list to
/// update, whichever screen the game was reached from.
pub(crate) fn game_action(ctx: &Ctx, app: &App, id: &str, row: &GameRow, system: &str) {
    match id {
        "more_info" => crate::router::open_game_info(ctx, app, row),
        "write_card" => crate::router::begin_card_write(ctx, app, row),
        "qr_code" => crate::router::open_qr_code(ctx, app, row),
        "scrape_game" if !system.is_empty() => {
            crate::router::open_covers(
                ctx,
                app,
                zaparoo_app::media_setup::Scope::Game(zaparoo_app::media_setup::GameTarget {
                    media_id: row.media_id,
                    system: system.to_string(),
                    path: row.path.clone(),
                    name: row.display.clone(),
                }),
            );
        }
        "change_launcher" if !system.is_empty() => {
            crate::launchers::open_game_picker(ctx, app, system, &row.path, row.media_id);
        }
        _ => {}
    }
}

/// "Choose disc" and "Choose version" turn the
/// menu to a page of its own: it stays open while Core answers. False when
/// `id` is an ordinary entry.
pub fn begin_context_page(ctx: &Ctx, app: &App, id: &str) -> bool {
    if !crate::context_page::asks_core(id) {
        return false;
    }
    let (system, row) = {
        let shared = lock(&ctx.shared);
        let model = &shared.games;
        let Some(row) = model.current() else {
            return true;
        };
        (row.system_or(&model.system_id).to_string(), row.clone())
    };
    begin_game_page(ctx, app, id, &row, &system)
}

/// Ask Core for the page `id` opens on `row`. False when `id` opens none.
pub(crate) fn begin_game_page(ctx: &Ctx, app: &App, id: &str, row: &GameRow, system: &str) -> bool {
    use crate::context_page::Page;
    if id == Page::AddToDeck.menu_id() {
        crate::add_to_deck::begin(ctx, app, system, &row.path, &row.display);
    } else if id == Page::Discs.menu_id() {
        let include_hidden = include_hidden(&lock(&ctx.shared));
        let folder = row.disc_folder().unwrap_or(&row.path);
        crate::discs::begin(ctx, app, system, folder, &row.display, include_hidden);
    } else if id == Page::Versions.menu_id() {
        use zaparoo_app::title_versions::Source;
        match row.version_source(system) {
            Source::Title(title_id) => {
                // The search that counted the versions filters the list of them.
                let search = crate::search::fill_args(&lock(&ctx.shared));
                crate::title_versions::begin(ctx, app, title_id, &row.display, &search);
            }
            Source::Media => {
                let media = crate::title_versions::media_params(row.media_id, system, &row.path);
                crate::title_versions::begin_media(ctx, app, media, &row.display);
            }
            Source::None | Source::Unknown => {}
        }
    } else if id == Page::Similar.menu_id() {
        crate::similar::begin(ctx, app, row.media_id, system, &row.path);
    } else {
        return false;
    }
    true
}

/// What Add to Hub stores for a row: every identifier Core reported for
/// it, so the tile outlives the media moving to another drive.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct HubPin {
    pub kind: &'static str,
    pub path: String,
    pub relative: String,
    pub script: String,
    pub name: String,
}

/// Folders and filesystem roots pin as `folder` items; games pin as
/// `zapscript` items carrying Core's title command (its path when Core sent
/// none). A media-capable directory already launches by its script, so it
/// pins without a relative path.
pub(crate) fn hub_pin(mode: GamesMode, row: &GameRow) -> Option<HubPin> {
    let folder = mode == GamesMode::Browse
        && !row.media_capable
        && (row.entry_type == EntryType::Directory
            || rules::is_filesystem_root(row.entry_type, &row.path));
    if folder {
        return (!row.path.is_empty()).then(|| HubPin {
            kind: "folder",
            path: row.path.clone(),
            relative: row.relative_path.clone(),
            script: String::new(),
            name: String::new(),
        });
    }
    let run_text = row.launch_text()?;
    let container = row.entry_type == EntryType::Directory && row.media_capable;
    Some(HubPin {
        kind: "zapscript",
        path: row.path.clone(),
        relative: if container {
            String::new()
        } else {
            row.relative_path.clone()
        },
        script: if row.zap_script.trim().is_empty() {
            run_text
        } else {
            row.zap_script.clone()
        },
        name: row.display.clone(),
    })
}

/// "Add to Hub" on a row not pinned yet, "Remove from Hub" on one that is.
pub(crate) fn add_to_hub(ctx: &Ctx, app: &App, mode: GamesMode, row: &GameRow, system: &str) {
    let Some(pin) = hub_pin(mode, row) else {
        tracing::warn!("add to hub skipped: nothing to pin for {}", row.name);
        crate::router::report_action_error(ctx, app, "add_to_hub", &row.display);
        return;
    };
    crate::hub::toggle_target(
        ctx,
        app,
        pin.kind,
        "",
        &pin.path,
        &pin.relative,
        &pin.script,
        &pin.name,
        "",
        system,
    );
}

/// A strip button on the Options menu of the list's own row.
pub(crate) fn strip_toggle(ctx: &Ctx, app: &App, flag: Flag) {
    let (row, system, index) = {
        let shared = lock(&ctx.shared);
        let index = shared.context_target;
        let Some(row) = shared.games.rows.get(index).cloned() else {
            return;
        };
        let system = row.system_or(&shared.games.system_id).to_string();
        (row, system, index)
    };
    let path = row.path.clone();
    change_flag(ctx, app, &row, &system, flag, move |ctx, app, flags| {
        let flags_changed = {
            let mut shared = lock(&ctx.shared);
            let Some(row) = shared.games.rows.get_mut(index).filter(|r| r.path == path) else {
                return;
            };
            let changed = row.flags != flags;
            row.flags = flags;
            changed
        };
        // The heart is on the tile and the row; every flag is on the info line.
        if flags_changed {
            render(ctx, app);
        }
    });
}

/// Toggle one of `row`'s collections. The strip and `apply` show the
/// result at once, as Core will leave it, and take the old flags back if
/// Core refuses.
pub(crate) fn change_flag(
    ctx: &Ctx,
    app: &App,
    row: &GameRow,
    system: &str,
    flag: Flag,
    apply: impl Fn(&Ctx, &App, Flags) + Send + 'static,
) {
    use zaparoo_core::endpoints::media_tags_update::MediaTagsUpdateMutation;

    let before = row.flags;
    let after = before.toggled(flag);
    let Some(params) = tag_update_params(
        row,
        system,
        crate::user_lists::user_list(flag).tag(),
        after.has(flag),
    ) else {
        tracing::warn!(
            "collection update skipped: missing media identity for {}",
            row.name
        );
        crate::router::report_action_error(ctx, app, "collection", &row.display);
        return;
    };
    let seq = crate::router::context_seq(ctx);
    crate::router::show_strip_flags(ctx, app, seq, after);
    apply(ctx, app, after);
    // The game may be toggled again before Core answers: only the answer
    // to its newest change decides what it shows.
    let key = format!("{}\u{0}{}", row.system_or(system), row.path);
    let ticket = lock(&ctx.shared).flag_requests.begin(&key);
    let store = ctx.store.clone();
    let ctx2 = ctx.clone();
    let weak = app.as_weak();
    let name = row.display.clone();
    let wait = crate::cue::begin(ctx, app, crate::AppCue::Saving, "", "");
    ctx.handle.spawn(async move {
        let result = store.run_mutation::<MediaTagsUpdateMutation>(params).await;
        let _ = weak.upgrade_in_event_loop(move |app| {
            crate::cue::end(&ctx2, &app, wait);
            let newest = lock(&ctx2.shared).flag_requests.settle(&key, ticket);
            match result {
                // Core's answer is the game's flags as it left them.
                Ok(result) if newest => {
                    let flags = user_flags(&result.tags);
                    if flag == Flag::Favorite && flags.has(flag) {
                        ctx2.sounds.play(zaparoo_app::sounds::Sound::Success);
                    }
                    if flags != after {
                        crate::router::show_strip_flags(&ctx2, &app, seq, flags);
                        apply(&ctx2, &app, flags);
                    }
                }
                Ok(_) => {}
                Err(e) => {
                    tracing::warn!("collection update failed for {name}: {}", e.message);
                    if newest {
                        crate::router::show_strip_flags(&ctx2, &app, seq, before);
                        apply(&ctx2, &app, before);
                    }
                    report_tag_error(&ctx2, &app, &e, "collection", &name);
                }
            }
        });
    });
}

/// Build Core's exclusive media reference and change only the requested tag.
fn tag_update_params(
    row: &GameRow,
    fallback_system: &str,
    tag: &str,
    adding: bool,
) -> Option<MediaTagsUpdateParams> {
    let mut params = MediaTagsUpdateParams::default();
    if let Some(media_id) = row.media_id {
        params.media_id = Some(media_id);
    } else {
        let system = row.system_or(fallback_system);
        if system.is_empty() || row.path.is_empty() {
            return None;
        }
        params.system = system.to_string();
        params.path.clone_from(&row.path);
    }
    if adding {
        params.add.push(tag.to_string());
    } else {
        params.remove.push(tag.to_string());
    }
    Some(params)
}

/// The changes that hide or unhide `row`, in order. A multi-disc game is
/// hidden by its folder: hiding one disc would leave the rest behind as a
/// plain folder. Unhiding it frees the row's disc too, which Core keeps
/// apart from the folder, so a game with a disc hidden on its own comes back
/// whole.
fn visibility_params(row: &GameRow, fallback_system: &str) -> Option<Vec<MediaTagsUpdateParams>> {
    let hiding = !row.is_hidden;
    let own = tag_update_params(row, fallback_system, HIDDEN_TAG, hiding);
    let Some(folder) = row.disc_folder() else {
        return own.map(|params| vec![params]);
    };
    let system = row.system_or(fallback_system);
    if system.is_empty() || folder.is_empty() {
        return None;
    }
    let tags = vec![HIDDEN_TAG.to_string()];
    let (add, remove) = if hiding {
        (tags, Vec::new())
    } else {
        (Vec::new(), tags)
    };
    let whole = MediaTagsUpdateParams {
        system: system.to_string(),
        path: folder.to_string(),
        add,
        remove,
        ..MediaTagsUpdateParams::default()
    };
    // A row standing for the folder names its disc by id only.
    let disc = own.filter(|own| !hiding && own.path != whole.path);
    Some(disc.into_iter().chain([whole]).collect())
}

/// Send `changes` in order, stopping at the first Core refuses, and answer
/// with the last one's result.
async fn update_visibility(
    store: Arc<Store>,
    changes: Vec<MediaTagsUpdateParams>,
) -> Result<MediaTagsUpdateResult, zaparoo_core::client::ClientError> {
    use zaparoo_core::endpoints::media_tags_update::MediaTagsUpdateMutation;
    let mut result = MediaTagsUpdateResult::default();
    for params in changes {
        result = store
            .run_mutation::<MediaTagsUpdateMutation>(params)
            .await?;
    }
    Ok(result)
}

/// Hide or unhide a game from a screen that lists no rows to update
/// afterwards (a Hub tile). `done` hears whether Core took it.
pub(crate) fn toggle_hidden_detached(
    ctx: &Ctx,
    app: &App,
    row: &GameRow,
    system: &str,
    done: impl FnOnce(&Ctx, &App, bool) + Send + 'static,
) {
    let kind = "media_visibility";
    let Some(changes) = visibility_params(row, system) else {
        tracing::warn!(
            "{kind} update skipped: missing media identity for {}",
            row.name
        );
        crate::router::report_action_error(ctx, app, kind, &row.name);
        return;
    };
    let store = ctx.store.clone();
    let ctx2 = ctx.clone();
    let weak = app.as_weak();
    let name = row.name.clone();
    let wait = crate::cue::begin(ctx, app, crate::AppCue::Saving, "", "");
    ctx.handle.spawn(async move {
        let result = update_visibility(store, changes).await;
        let _ = weak.upgrade_in_event_loop(move |app| {
            crate::cue::end(&ctx2, &app, wait);
            if let Err(e) = &result {
                tracing::warn!("{kind} update failed for {name}: {}", e.message);
                report_tag_error(&ctx2, &app, e, kind, &name);
            }
            done(&ctx2, &app, result.is_ok());
        });
    });
}

/// A failed collection or visibility write. Core refuses these while a job
/// owns the media database, which is not a fault and has its own wording;
/// anything else is the action's own failure.
fn report_tag_error(
    ctx: &Ctx,
    app: &App,
    error: &zaparoo_core::client::ClientError,
    kind: &str,
    name: &str,
) {
    if error.is_busy() {
        crate::router::report_action_error(ctx, app, "media_busy", "");
    } else {
        crate::router::report_action_error(ctx, app, kind, name);
    }
}

/// Hide/unhide is installation-wide in Core. Commit only after success, then
/// restart the list: preference edits invalidate Core's existing cursors.
fn toggle_hidden(ctx: &Ctx, app: &App, row: &GameRow, system: &str) {
    let Some(changes) = visibility_params(row, system) else {
        tracing::warn!(
            "visibility update skipped: missing media identity for {}",
            row.name
        );
        crate::router::report_action_error(ctx, app, "media_visibility", &row.name);
        return;
    };
    let ticket = lock(&ctx.shared).games.ticket;
    let store = ctx.store.clone();
    let ctx2 = ctx.clone();
    let weak = app.as_weak();
    let row = row.clone();
    let system = system.to_string();
    let wait = crate::cue::begin(ctx, app, crate::AppCue::Saving, "", "");
    ctx.handle.spawn(async move {
        let result = update_visibility(store, changes).await;
        let _ = weak.upgrade_in_event_loop(move |app| {
            crate::cue::end(&ctx2, &app, wait);
            on_hidden_updated(&ctx2, &app, ticket, &row, &system, result);
        });
    });
}

pub(crate) fn on_hidden_updated(
    ctx: &Ctx,
    app: &App,
    ticket: u64,
    target: &GameRow,
    system: &str,
    result: Result<MediaTagsUpdateResult, zaparoo_core::client::ClientError>,
) {
    let mut shared = lock(&ctx.shared);
    let shell = app.global::<crate::Shell>();
    if shared.games.ticket != ticket
        || shell.get_active_screen() != shared.games.mode.screen()
        || shell.get_transitioning()
    {
        return;
    }
    match result {
        Ok(result) => {
            let fallback = shared.games.system_id.clone();
            for row in shared.games.rows.iter_mut() {
                let folder = target.disc_folder();
                let same =
                    row.path == target.path || (folder.is_some() && row.disc_folder() == folder);
                if same && row.system_or(&fallback) == system {
                    row.is_hidden = has_user_tag(&result.tags, "hidden");
                    // A folder's answer says only whether it is hidden.
                    if !row.multi_disc {
                        row.flags = user_flags(&result.tags);
                    }
                }
            }
            if shared.games.mode == GamesMode::Browse
                && !shared.show_hidden
                && !crate::browse_filter::shows_hidden(&shared)
                && shared.games.current().is_some_and(|row| row.is_hidden)
            {
                // Among the rows at hand: a positional list's next row may
                // not be loaded, and the reload lands on its old position.
                let current = shared.games.grid.current_index();
                let next = shared
                    .games
                    .rows
                    .block_at(current)
                    .and_then(|(base, rows)| {
                        let hidden: Vec<bool> = rows.iter().map(|row| row.is_hidden).collect();
                        rules::selection_after_hide(current - base, &hidden).map(|at| base + at)
                    });
                if let Some(index) = next {
                    shared.games.grid.set_current_index_immediate(index);
                }
            }
            drop(shared);
            refresh_visibility(ctx, app);
        }
        Err(e) => {
            drop(shared);
            tracing::warn!(
                "visibility update failed for {}: {}",
                target.name,
                e.message
            );
            report_tag_error(ctx, app, &e, "media_visibility", &target.name);
        }
    }
}

// ---------- Pointer ----------

fn pointer_select(ctx: &Ctx, app: &App, local: i32) -> bool {
    if crate::press_feedback::pending(app) {
        return false;
    }
    interrupt_page(ctx, app);
    {
        let mut shared = lock(&ctx.shared);
        let list = list_layout(&shared);
        let model = &mut shared.games;
        if model.page.sliding || model.loading {
            return false;
        }
        let Ok(local) = usize::try_from(local) else {
            return false;
        };
        let base = if list {
            app.global::<GamesView>().get_list_view_top().max(0) as usize
        } else {
            model.grid.current_page() * model.grid.page_size()
        };
        let index = base + local;
        if index >= model.rows.len() {
            return false;
        }
        if model.moving.is_some() {
            // The item picked up stays selected until it is put down.
            return index == model.grid.current_index();
        }
        model.focus_armed = true;
        model.grid.set_current_index_immediate(index);
    }
    persist_current(ctx);
    render(ctx, app);
    schedule_detail(ctx, app, false);
    true
}

/// The pointer over a showcase view.
fn bind_showcase(ctx: &Arc<Ctx>, app: &App) {
    /// Selects the game at a point. True when it already was.
    fn select(ctx: &Ctx, app: &App, x: f32, y: f32) -> Option<bool> {
        let index = crate::showcase::hit(x, y)?;
        {
            let mut shared = lock(&ctx.shared);
            let model = &mut shared.games;
            if model.loading || !model.rows.is_loaded(index..index + 1) {
                return None;
            }
            model.focus_armed = true;
            if model.grid.current_index() == index {
                return Some(true);
            }
            if model.moving.is_some() {
                // The item picked up stays selected until it is put down.
                return None;
            }
            model.grid.set_current_index_immediate(index);
        }
        persist_current(ctx);
        render(ctx, app);
        Some(false)
    }
    let input = app.global::<crate::Showcase>();
    let (ctx2, weak) = (ctx.clone(), app.as_weak());
    input.on_clicked(move |x, y| {
        if let Some(app) = weak.upgrade() {
            if select(&ctx2, &app, x, y) == Some(true) {
                crate::router::handle_action(&ctx2, &app, actions::ACCEPT);
            }
        }
    });
    let (ctx2, weak) = (ctx.clone(), app.as_weak());
    input.on_right_clicked(move |x, y| {
        if let Some(app) = weak.upgrade() {
            if select(&ctx2, &app, x, y).is_some() {
                crate::sounds::opening(&ctx2, &app, || {
                    handle_action(&ctx2, &app, actions::CONTEXT_MENU);
                });
            }
        }
    });
    let (ctx2, weak) = (ctx.clone(), app.as_weak());
    input.on_wheel(move |delta| {
        if let Some(app) = weak.upgrade() {
            if !gate_hide(&ctx2, &app) && !crate::decks::moving(&ctx2) {
                list_move(&ctx2, &app, i64::from(delta));
            }
        }
    });
}

/// Wire the pointer and page-cue callbacks.
pub fn bind_input(ctx: &Arc<Ctx>, app: &App) {
    bind_showcase(ctx, app);
    let input = app.global::<GamesInput>();
    {
        let ctx = ctx.clone();
        let weak = app.as_weak();
        input.on_detail_art_box(move |width, height| {
            let Some(app) = weak.upgrade() else { return };
            let view = app.global::<GamesView>();
            if view.get_detail_art_width() == width && view.get_detail_art_height() == height {
                return;
            }
            view.set_detail_art_width(width);
            view.set_detail_art_height(height);
            // The detail cover is keyed by its box: ask again at this one.
            // A turn later, because the view reports its box while it is
            // being laid out, which can be inside a driver's own call.
            let ctx = ctx.clone();
            let weak = weak.clone();
            slint::Timer::single_shot(Duration::ZERO, move || {
                if let Some(app) = weak.upgrade() {
                    render(&ctx, &app);
                }
            });
        });
    }
    {
        let ctx = ctx.clone();
        let weak = app.as_weak();
        input.on_cell_hovered(move |local| {
            if let Some(app) = weak.upgrade() {
                pointer_select(&ctx, &app, local);
            }
        });
    }
    {
        let ctx = ctx.clone();
        let weak = app.as_weak();
        input.on_cell_clicked(move |local| {
            if let Some(app) = weak.upgrade() {
                if pointer_select(&ctx, &app, local) {
                    crate::router::handle_action(&ctx, &app, actions::ACCEPT);
                }
            }
        });
    }
    {
        let ctx = ctx.clone();
        let weak = app.as_weak();
        input.on_cell_right_clicked(move |local| {
            if let Some(app) = weak.upgrade() {
                if pointer_select(&ctx, &app, local) {
                    crate::sounds::opening(&ctx, &app, || {
                        handle_action(&ctx, &app, actions::CONTEXT_MENU);
                    });
                }
            }
        });
    }
    let page = |ctx: Arc<Ctx>, weak: slint::Weak<App>| {
        move |delta: i32| {
            if let Some(app) = weak.upgrade() {
                let action = if delta > 0 {
                    actions::PAGE_NEXT
                } else {
                    actions::PAGE_PREV
                };
                handle_action(&ctx, &app, action);
            }
        }
    };
    {
        let ctx = ctx.clone();
        let weak = app.as_weak();
        input.on_panned(move |top, shown| {
            let Some(app) = weak.upgrade() else {
                return;
            };
            if !(crate::router::pointer_list_allowed(&ctx, &app)
                && !gate_hide(&ctx, &app)
                && !crate::decks::moving(&ctx))
            {
                return;
            }
            crate::browse_motion::pan(&ctx, &app.global::<GamesView>(), top, shown, |index| {
                let current = lock(&ctx.shared).games.grid.current_index();
                let delta = index as i64 - current as i64;
                if delta == 0 {
                    {
                        // Back on the selected row: a move that still waits
                        // for its rows is not wanted any more.
                        let model = &mut lock(&ctx.shared).games;
                        model.landing = None;
                        model.jump_loading = false;
                    }
                    persist_current(&ctx);
                    render(&ctx, &app);
                    sync_waits(&ctx, &app);
                } else {
                    list_move(&ctx, &app, delta);
                }
            });
        });
    }
    input.on_wheel(paging(ctx, app, page(ctx.clone(), app.as_weak())));
    input.on_page_requested(paging(ctx, app, page(ctx.clone(), app.as_weak())));
}

#[cfg(test)]
mod tests {
    /// The software renderer samples bitmaps nearest-neighbor, so a cover
    /// decoded for any box but the one its tile paints is resampled and
    /// pixelates. A system label rides over the art, so a labelled game, a
    /// card with no system and a deck all paint in the same box.
    #[test]
    fn every_cover_is_decoded_for_the_box_its_tile_paints() {
        use zaparoo_app::sizing::{tile_art_box, Inputs, TileArt};
        let inputs = Inputs::default();
        for mode in [
            GamesMode::Deck,
            GamesMode::Decks,
            GamesMode::Browse,
            GamesMode::Favorites,
            GamesMode::Recents,
            GamesMode::TopPlayed,
        ] {
            let geometry = geometry_for(&inputs, mode);
            let (width, height) = tile_art_box(
                &inputs,
                geometry.fit.cell_width,
                geometry.fit.cell_height,
                TileArt {
                    compact_padding: false,
                    caption: true,
                },
            );
            assert_eq!(
                cover_size(&inputs, mode, 256).fit,
                zaparoo_app::covers::Fit::new(width, height),
                "{mode:?}"
            );
        }
    }

    #[test]
    fn the_detail_pane_shows_scraped_properties_when_no_tag_carries_them() {
        use zaparoo_core::media_types::{MediaMeta, MediaMetaProperty, TagInfo};
        let property = |text: &str| MediaMetaProperty {
            text: text.into(),
            ..Default::default()
        };
        // The tags Core sent say nothing the pane lists.
        let mut meta = MediaMeta {
            tags: vec![TagInfo {
                tag_type: "region".into(),
                tag: "ntsc".into(),
                ..Default::default()
            }],
            ..Default::default()
        };
        assert!(
            rules::detail_rows_from_tags(&tag_pairs(&meta.tags)).is_empty(),
            "tags alone leave the pane empty"
        );
        // The scraped record does, as properties.
        meta.title
            .properties
            .insert("property:developer".into(), property("Atari"));
        meta.properties
            .insert("property:year".into(), property("1987"));
        meta.properties
            .insert("property:description".into(), property("A long text."));
        let rows = detail_from_meta(&meta, "/games/Desert Falcon.a78").rows;
        assert_eq!(
            rows,
            vec![
                ("year", "1987".to_string()),
                ("developer", "Atari".to_string())
            ]
        );
        // A tag still wins over a property of the same kind.
        meta.tags.push(TagInfo {
            tag_type: "year".into(),
            tag: "1988".into(),
            ..Default::default()
        });
        let rows = detail_from_meta(&meta, "/games/Desert Falcon.a78").rows;
        assert_eq!(rows[0], ("year", "1988".to_string()));
    }

    use super::*;

    fn entry(entry_type: &str, name: &str, path: &str) -> BrowseEntry {
        BrowseEntry {
            media_id: None,
            name: name.into(),
            path: path.into(),
            entry_type: entry_type.into(),
            file_count: 0,
            system_id: "NES".into(),
            system_ids: Vec::new(),
            zap_script: String::new(),
            relative_path: String::new(),
            group: String::new(),
            description: String::new(),
            tags: Vec::new(),
            disambiguating_tags: Vec::new(),
            has_cover: true,
            cover_color: None,
            multi_disc: false,
            version_count: None,
        }
    }

    #[test]
    fn browse_rows_drop_ancestor_roots_and_distinguish_siblings() {
        let entries = vec![
            entry("root", "NES", "/media/fat/games/NES"),
            entry("root", "NES", "/media/usb0/games/NES"),
            entry("root", "games", "/media/fat/games"),
        ];
        let rows = browse_rows(&entries, false);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].root_distinguisher, "fat");
        assert_eq!(rows[1].root_distinguisher, "usb0");
    }

    #[test]
    fn hidden_tags_are_read_from_browse_favorites_and_history_rows() {
        let tags = vec![TagInfo {
            tag: "hidden".into(),
            tag_type: "user".into(),
            ..Default::default()
        }];
        let browse = BrowseEntry {
            tags: tags.clone(),
            ..entry("media", "Game", "/g/Game.nes")
        };
        let favorite = MediaItem {
            tags: tags.clone(),
            ..MediaItem::default()
        };
        let history = MediaHistoryEntry {
            tags,
            ..MediaHistoryEntry::default()
        };
        for row in [
            GameRow::from(&browse),
            GameRow::from(&favorite),
            GameRow::from(&history),
        ] {
            assert!(row.is_hidden);
        }
        let mut visible = entry("media", "Game", "/g/Game.nes");
        visible.tags = vec![TagInfo {
            tag: "hidden".into(),
            tag_type: "genre".into(),
            ..Default::default()
        }];
        let row = GameRow::from(&visible);
        assert!(!row.is_hidden);
    }

    #[test]
    fn only_history_core_resolved_knows_its_tags() {
        let resolved = MediaHistoryEntry {
            media_id: Some(7),
            ..MediaHistoryEntry::default()
        };
        assert!(GameRow::from(&resolved).tags_known);
        // No media id is no tags: the row is not a favorite or a visible
        // game, its state is simply not known.
        assert!(!GameRow::from(&MediaHistoryEntry::default()).tags_known);
        assert!(GameRow::from(&MediaItem::default()).tags_known);
        assert!(GameRow::from(&entry("media", "Game", "/g/Game.nes")).tags_known);
    }

    #[test]
    #[allow(clippy::expect_used, reason = "known media identities must serialize")]
    fn hide_requests_change_only_the_hidden_tag_and_use_exclusive_identity() {
        let row = GameRow::from(&BrowseEntry {
            media_id: Some(42),
            ..entry("media", "Game", "/g/Game.nes")
        });
        let hiding = tag_update_params(&row, "SNES", HIDDEN_TAG, true).expect("media id");
        let request = serde_json::to_value(&hiding).expect("serialize");
        assert_eq!(
            request,
            serde_json::json!({"mediaId": 42, "add": ["user:hidden"]})
        );
        let mut path_row = row;
        path_row.media_id = None;
        path_row.system_id.clear();
        let unhiding =
            tag_update_params(&path_row, "NES", HIDDEN_TAG, false).expect("path identity");
        assert_eq!(
            serde_json::to_value(&unhiding).expect("serialize"),
            serde_json::json!({
                "system": "NES", "path": "/g/Game.nes", "remove": ["user:hidden"]
            })
        );
        assert!(tag_update_params(&path_row, "", HIDDEN_TAG, true).is_none());
        path_row.path.clear();
        assert!(tag_update_params(&path_row, "NES", HIDDEN_TAG, true).is_none());
    }

    const DISC_1: &str = "/g/PSX/Quest/Quest (Disc 1).chd";
    const DISC_2: &str = "/g/PSX/Quest/Quest (Disc 2).chd";

    #[test]
    #[allow(clippy::expect_used, reason = "the fixtures are valid results")]
    fn a_set_listed_once_is_the_row_its_folder_is_in_games() {
        let item: MediaItem = serde_json::from_value(serde_json::json!({
            "mediaId": 7,
            "name": "Quest",
            "path": DISC_2,
            "system": {"id": "PSX", "name": "PlayStation"},
            "zapScript": "@PSX/Quest (disc:2)",
            "tags": [{"type": "disc", "tag": "2"}, {"type": "user", "tag": "favorite"}],
            "multiDisc": true,
        }))
        .expect("a result");
        let row = GameRow::from(&item);
        assert_eq!(row.path, "/g/PSX/Quest");
        assert_eq!(row.entry_type, EntryType::Directory);
        assert!(row.media_capable && row.multi_disc && row.flags.favorite);
        assert_eq!(row.disc_folder(), Some("/g/PSX/Quest"));
        assert_eq!(row.launch_text().as_deref(), Some("@PSX/Quest (disc:2)"));

        // The same folder as Games lists it.
        let entry: BrowseEntry = serde_json::from_value(serde_json::json!({
            "mediaId": 7,
            "name": "Quest",
            "path": "/g/PSX/Quest",
            "type": "directory",
            "systemId": "PSX",
            "zapScript": "@PSX/Quest (disc:2)",
            "tags": [{"type": "disc", "tag": "2"}, {"type": "user", "tag": "favorite"}],
            "multiDisc": true,
        }))
        .expect("an entry");
        let browsed = GameRow::from(&entry);
        assert_eq!(browsed.path, row.path);
        assert_eq!(browsed.tag_labels, row.tag_labels);
        assert_eq!(browsed.selection_key(), row.selection_key());
        assert_eq!(browsed.launch_text(), row.launch_text());

        // One disc of a plain search stays that disc.
        let row = GameRow::from(&MediaItem {
            multi_disc: false,
            ..item
        });
        assert_eq!(row.path, DISC_2);
        assert_eq!(row.entry_type, EntryType::Media);
        assert_eq!(row.disc_folder(), None);
    }

    #[test]
    #[allow(clippy::expect_used, reason = "the fixtures are valid results")]
    fn a_played_disc_keeps_its_own_path_and_knows_its_folder() {
        let played: MediaHistoryEntry = serde_json::from_value(serde_json::json!({
            "systemId": "PSX", "systemName": "PlayStation", "mediaName": "Quest",
            "mediaPath": DISC_2, "launcherId": "PSX", "startedAt": "", "playTime": 1,
            "multiDisc": true,
        }))
        .expect("history");
        let top: MediaHistoryTopEntry = serde_json::from_value(serde_json::json!({
            "systemId": "PSX", "systemName": "PlayStation", "mediaName": "Quest",
            "mediaPath": DISC_2, "totalPlayTime": 1, "sessionCount": 1,
            "lastPlayedAt": "", "multiDisc": true,
        }))
        .expect("top");
        let meta = MediaMeta {
            path: DISC_2.into(),
            multi_disc: true,
            ..Default::default()
        };
        for row in [
            GameRow::from(&played),
            GameRow::from(&top),
            GameRow::from_meta("PSX", "Quest", &meta),
        ] {
            assert_eq!(row.path, DISC_2);
            assert_eq!(row.entry_type, EntryType::Media);
            assert_eq!(row.disc_folder(), Some("/g/PSX/Quest"));
        }
    }

    #[test]
    #[allow(clippy::expect_used, reason = "known media identities must serialize")]
    fn a_multi_disc_game_hides_by_its_folder() {
        let requests = |row: &GameRow| {
            serde_json::to_value(visibility_params(row, "PSX").expect("identity"))
                .expect("serialize")
        };
        let folder = |verb: &str| {
            serde_json::json!({
                "system": "PSX", "path": "/g/PSX/Quest", verb: ["user:hidden"]
            })
        };
        let browse = GameRow::from(&BrowseEntry {
            media_id: Some(7),
            path: "/g/PSX/Quest".into(),
            entry_type: "directory".into(),
            system_id: "PSX".into(),
            multi_disc: true,
            ..Default::default()
        });
        let played = GameRow {
            path: DISC_1.into(),
            entry_type: EntryType::Media,
            ..browse.clone()
        };
        for mut row in [browse, played.clone()] {
            assert_eq!(requests(&row), serde_json::json!([folder("add")]));
            // Bringing it back frees the disc an older version hid alone.
            row.is_hidden = true;
            assert_eq!(
                requests(&row),
                serde_json::json!([
                    {"mediaId": 7, "remove": ["user:hidden"]},
                    folder("remove"),
                ])
            );
        }
        // Any other game still sends its own identity alone.
        let single = GameRow {
            multi_disc: false,
            ..played
        };
        assert_eq!(
            requests(&single),
            serde_json::json!([{"mediaId": 7, "add": ["user:hidden"]}])
        );
    }

    #[test]
    fn fetches_never_exceed_the_cap_core_validates() {
        // media.history rejects a limit above 100; browse and search allow 1000.
        assert_eq!(fetch_cap(GamesMode::Recents), 100);
        assert_eq!(fetch_cap(GamesMode::Browse), 1000);
        assert_eq!(fetch_cap(GamesMode::Favorites), 1000);
        assert!(rules::RESTORE_FETCH_CHUNK.clamp(1, fetch_cap(GamesMode::Recents)) <= 100);
    }

    #[test]
    fn virtual_roots_count_toward_totals_and_letter_jump_prefix() {
        let mut model = GamesModel::new();
        model.total_files = 2;
        model.total_dirs = 2;
        model.rows = [
            entry("root", "Virtual", "mock://"),
            entry("directory", "Favorites", "/g/Favorites"),
            entry("directory", "Extras", "/g/Extras"),
            entry("media", "Alpha", "/g/Alpha"),
            entry("media", "Bravo", "/g/Bravo"),
        ]
        .iter()
        .map(GameRow::from)
        .collect();

        assert_eq!(model.known_total(), Some(5));
        assert_eq!(rules::jump_target(model.non_media_total(), 1), 4);
        assert_eq!(
            model.rows[rules::jump_target(model.non_media_total(), 1)].name,
            "Bravo"
        );
    }

    #[test]
    fn partial_directory_prefix_still_uses_core_directory_total() {
        let mut model = GamesModel::new();
        model.total_files = 2;
        model.total_dirs = 2;
        model.rows = [
            entry("root", "Virtual", "mock://"),
            entry("directory", "Favorites", "/g/Favorites"),
        ]
        .iter()
        .map(GameRow::from)
        .collect();

        assert_eq!(model.known_total(), Some(5));
        assert_eq!(rules::jump_target(model.non_media_total(), 1), 4);
    }

    #[test]
    fn display_refresh_folds_counts_and_original_filenames() {
        let mut model = GamesModel::new();
        let mut folder = GameRow::from(&entry("directory", "RPGs", "/g/RPGs"));
        folder.file_count = 5;
        let game = GameRow::from(&entry("media", "Sonic CD", "/g/Sonic CD (USA).chd"));
        model.rows = vec![folder, game].into();
        model.refresh_display(false, "en");
        assert_eq!(model.rows[0].display, "RPGs");
        assert_eq!(model.rows[0].suffix, "5");
        assert_eq!(model.rows[1].display, "Sonic CD");
        assert_eq!(model.rows[1].suffix, "");
        model.refresh_display(true, "en");
        assert_eq!(model.rows[1].display, "Sonic CD (USA)");
    }

    #[test]
    fn appended_projection_matches_full_rebuild_across_every_batch_boundary() {
        let mut rows: Vec<_> = ["Alpha", "Beta", "Beta", "Beta", "Éclair", "Éclair", "Omega"]
            .iter()
            .enumerate()
            .map(|(n, name)| GameRow::from(&entry("media", name, &format!("/g/{name} {n}.rom"))))
            .collect();
        rows[0].entry_type = EntryType::Directory;
        rows[0].file_count = 12_345;
        rows[1].tag_labels = vec!["atari-joystick".into()];
        rows[2].tag_labels = vec!["atari-lightgun".into()];
        rows[3].tag_labels = vec!["sega-pad".into()];
        rows[4].root_distinguisher = "SD".into();
        for original in [false, true] {
            for language in ["en", "de"] {
                for batch in 1..=rows.len() {
                    let mut incremental = GamesModel::new();
                    for page in rows.chunks(batch) {
                        let first = incremental.rows.len();
                        incremental.rows.extend(page.to_vec());
                        incremental.refresh_display_from(first, original, language);
                        let mut rebuilt = incremental.clone();
                        rebuilt.refresh_display(original, language);
                        for (actual, expected) in incremental.rows.iter().zip(rebuilt.rows.iter()) {
                            assert_eq!(
                                (&actual.display, &actual.suffix),
                                (&expected.display, &expected.suffix)
                            );
                        }
                    }
                    assert_eq!(
                        incremental.refresh_display_from(rows.len(), original, language),
                        0
                    );
                }
            }
        }
    }

    fn tag(tag_type: &str, value: &str) -> TagInfo {
        TagInfo {
            tag: value.into(),
            tag_type: tag_type.into(),
            ..Default::default()
        }
    }

    #[test]
    fn show_tags_off_drops_tags_but_keeps_folder_counts() {
        let mut model = GamesModel::new();
        let mut folder = GameRow::from(&entry("directory", "RPGs", "/g/RPGs"));
        folder.file_count = 5;
        let game = GameRow::from(&BrowseEntry {
            disambiguating_tags: vec![tag("region", "us")],
            ..entry("media", "Sonic CD", "/g/Sonic CD (USA).chd")
        });
        model.rows = vec![folder, game].into();
        model.refresh_display(false, "en");
        assert_eq!(model.rows[1].suffix, "US");
        model.show_tags = false;
        model.refresh_display(false, "en");
        assert_eq!(model.rows[0].suffix, "5");
        assert_eq!(model.rows[1].suffix, "");
    }

    #[test]
    fn a_multi_disc_folder_asks_for_art_by_path_and_launch_disc() {
        let mut model = GamesModel::new();
        model.rows = vec![GameRow::from(&BrowseEntry {
            media_id: Some(4),
            zap_script: "@PSX/Chrono Cross (disc:1) (region:us)".into(),
            // Core keeps the launch disc in `tags` and out of the tags
            // that tell siblings apart.
            tags: vec![tag("disc", "1"), tag("region", "us")],
            disambiguating_tags: vec![tag("region", "us")],
            multi_disc: true,
            ..entry("directory", "Chrono Cross", "/g/PSX/Chrono Cross")
        })]
        .into();
        model.refresh_display(false, "en");
        let row = &model.rows[0];
        assert!(row.multi_disc && !row.is_dir());
        assert_eq!(row.suffix, "D1 US");

        let tier = CoverSize {
            tier: 256,
            fit: zaparoo_app::covers::Fit::default(),
        };
        let key = media_key(&MediaCache::new(), row, "PSX", tier);
        assert_eq!(
            (key.media_id, key.path.as_str(), key.folder),
            (Some(4), "/g/PSX/Chrono Cross", true)
        );
        let meta = row.meta_params("PSX".into());
        assert_eq!(
            (meta.media_id, meta.path.as_str()),
            (Some(4), "/g/PSX/Chrono Cross")
        );

        // After disc 2 is played, Core names it: the art and the details
        // are asked for again rather than served from disc 1's.
        let mut disc_two = row.clone();
        disc_two.media_id = Some(5);
        assert_ne!(media_key(&MediaCache::new(), &disc_two, "PSX", tier), key);
        assert_ne!(disc_two.identity("PSX"), row.identity("PSX"));

        // A game keeps its id alone.
        let game = GameRow::from(&BrowseEntry {
            media_id: Some(7),
            ..entry("media", "Game", "/g/Game.nes")
        });
        let key = media_key(&MediaCache::new(), &game, "NES", tier);
        assert_eq!((key.media_id, key.folder), (Some(7), false));
        let meta = game.meta_params("NES".into());
        assert_eq!((meta.media_id, meta.path.as_str()), (Some(7), ""));
    }

    #[test]
    #[allow(clippy::expect_used, reason = "a folder row always has a path")]
    fn a_plain_folder_hides_by_its_path_and_shows_art_of_its_own() {
        // Core names no single system on a plain folder.
        let folder = GameRow::from(&BrowseEntry {
            system_id: String::new(),
            tags: vec![tag("user", "hidden")],
            ..entry("directory", "_alternatives", "/g/Arcade/_alternatives")
        });
        assert!(folder.is_dir() && folder.is_hidden);
        let unhiding =
            tag_update_params(&folder, "Arcade", HIDDEN_TAG, false).expect("folder identity");
        assert_eq!(
            serde_json::to_value(&unhiding).expect("serialize"),
            serde_json::json!({
                "system": "Arcade",
                "path": "/g/Arcade/_alternatives",
                "remove": ["user:hidden"],
            })
        );

        assert!(folder.wants_cover());
        let bare = GameRow::from(&BrowseEntry {
            has_cover: false,
            ..entry("directory", "Extras", "/g/NES/Extras")
        });
        assert!(!bare.wants_cover());
        // A system root has no artwork to ask for.
        assert!(!GameRow::from(&entry("root", "NES", "/g/NES")).wants_cover());
    }

    #[test]
    fn unique_title_append_does_not_reproject_the_loaded_prefix() {
        let mut model = GamesModel::new();
        model.rows = (0..1000)
            .map(|n| GameRow::from(&entry("media", &format!("Game {n}"), &format!("/g/{n}"))))
            .collect();
        model.refresh_display(false, "en");
        let first_name_allocation = model.rows[0].display.as_ptr();
        model.rows.extend(
            (1000..2000)
                .map(|n| GameRow::from(&entry("media", &format!("Game {n}"), &format!("/g/{n}")))),
        );
        assert_eq!(model.refresh_display_from(1000, false, "en"), 1000);
        assert_eq!(model.rows[0].display.as_ptr(), first_name_allocation);
        assert_eq!(model.rows[1999].display, "Game 1999");
        model.refresh_display(true, "en");
        assert_eq!(
            model.rows[0].display, "0",
            "naming changes still rebuild every title"
        );
    }

    #[test]
    fn a_live_file_launches_by_cores_script_before_its_path() {
        let mut e = entry("media", "Atari7800", "/media/fat/_RA_Cores/Atari7800.mgl");
        e.zap_script = "**launch:/media/fat/_RA_Cores/Atari7800.mgl".into();
        let row = GameRow::from(&e);
        assert_eq!(
            row.launch_text_from(true).as_deref(),
            Some(e.zap_script.as_str())
        );
        assert_eq!(
            row.launch_text_from(false).as_deref(),
            Some(e.path.as_str())
        );
    }

    #[test]
    fn launch_text_prefers_the_script_for_media_capable_folders() {
        let mut e = entry("directory", "Game", "/g/Game");
        e.media_id = Some(4);
        e.zap_script = "**launch:/g/Game/disc.cue".into();
        let row = GameRow::from(&e);
        assert!(!row.is_dir());
        assert_eq!(
            row.launch_text().as_deref(),
            Some("**launch:/g/Game/disc.cue")
        );
        let plain = GameRow::from(&entry("media", "Game", "/g/Game.nes"));
        assert_eq!(plain.launch_text().as_deref(), Some("/g/Game.nes"));
        assert!(GameRow::from(&entry("directory", "Folder", "/g/Folder")).is_dir());
    }

    #[test]
    fn rows_keep_the_portable_identifiers_core_sends() {
        let mut browsed = entry("media", "Game", "/g/NES/Game.nes");
        browsed.relative_path = "NES/Game.nes".into();
        browsed.zap_script = "@NES/Game".into();
        let row = GameRow::from(&browsed);
        assert_eq!(row.relative_path, "NES/Game.nes");
        assert_eq!(row.zap_script, "@NES/Game");

        let searched = GameRow::from(&MediaItem {
            path: "/g/NES/Game.nes".into(),
            relative_path: Some("NES/Game.nes".into()),
            zap_script: "@NES/Game".into(),
            ..MediaItem::default()
        });
        assert_eq!(searched.relative_path, "NES/Game.nes");

        let played = GameRow::from(&MediaHistoryEntry {
            media_path: "/g/NES/Game.nes".into(),
            relative_path: Some("NES/Game.nes".into()),
            zap_script: "@NES/Game".into(),
            ..MediaHistoryEntry::default()
        });
        assert_eq!(played.relative_path, "NES/Game.nes");
        assert_eq!(played.zap_script, "@NES/Game");

        // An older Core, or media outside every launcher folder.
        let bare = GameRow::from(&MediaHistoryEntry {
            media_path: "/g/NES/Game.nes".into(),
            ..MediaHistoryEntry::default()
        });
        assert!(bare.relative_path.is_empty());
        assert!(bare.zap_script.is_empty());
    }

    #[test]
    fn only_a_grouped_result_lists_its_title() {
        use zaparoo_app::title_versions::Source;

        let grouped = GameRow::from(&MediaItem {
            path: "/g/NES/Game.nes".into(),
            title_id: Some(9),
            version_count: Some(3),
            ..MediaItem::default()
        });
        assert_eq!(grouped.version_source("NES"), Source::Title(9));

        let mut flat = GameRow::from(&MediaItem {
            path: "/g/NES/Game.nes".into(),
            title_id: Some(9),
            ..MediaItem::default()
        });
        assert_eq!(flat.version_source("NES"), Source::Unknown);
        flat.version_count = Some(3);
        assert_eq!(
            flat.version_source("NES"),
            Source::Media,
            "a count Core gave when asked lists the media's versions"
        );
    }

    #[test]
    fn a_pinned_game_stores_every_identifier_core_reported() {
        let mut e = entry("media", "Game", "/g/NES/Game.nes");
        e.relative_path = "NES/Game.nes".into();
        e.zap_script = "@NES/Game".into();
        let mut row = GameRow::from(&e);
        row.display = "Game".into();
        for mode in [
            GamesMode::Browse,
            GamesMode::Favorites,
            GamesMode::Recents,
            GamesMode::Search,
        ] {
            assert_eq!(
                hub_pin(mode, &row),
                Some(HubPin {
                    kind: "zapscript",
                    path: "/g/NES/Game.nes".into(),
                    relative: "NES/Game.nes".into(),
                    script: "@NES/Game".into(),
                    name: "Game".into(),
                })
            );
        }
    }

    #[test]
    fn a_pinned_game_core_sent_no_script_for_falls_back_to_its_path() {
        let mut row = GameRow::from(&entry("media", "Game", "/g/NES/Game.nes"));
        row.display = "Game".into();
        assert_eq!(
            hub_pin(GamesMode::Recents, &row),
            Some(HubPin {
                kind: "zapscript",
                path: "/g/NES/Game.nes".into(),
                relative: String::new(),
                script: "/g/NES/Game.nes".into(),
                name: "Game".into(),
            })
        );
    }

    #[test]
    fn a_pinned_game_folder_keeps_its_script_as_the_launch_form() {
        let mut e = entry("directory", "Game", "/g/PSX/Game");
        e.media_id = Some(4);
        e.zap_script = "@PSX/Game".into();
        e.relative_path = "PSX/Game/Game (Disc 1).cue".into();
        let mut row = GameRow::from(&e);
        row.display = "Game".into();
        assert_eq!(
            hub_pin(GamesMode::Browse, &row),
            Some(HubPin {
                kind: "zapscript",
                path: "/g/PSX/Game".into(),
                // The relative path names one disc, not the game.
                relative: String::new(),
                script: "@PSX/Game".into(),
                name: "Game".into(),
            })
        );
    }

    #[test]
    fn a_pinned_folder_stores_its_relative_path() {
        let mut e = entry("directory", "USA", "/g/SNES/USA");
        e.relative_path = "SNES/USA".into();
        assert_eq!(
            hub_pin(GamesMode::Browse, &GameRow::from(&e)),
            Some(HubPin {
                kind: "folder",
                path: "/g/SNES/USA".into(),
                relative: "SNES/USA".into(),
                script: String::new(),
                name: String::new(),
            })
        );
    }

    #[test]
    fn detail_rows_prepend_the_system_for_flat_lists() {
        let mut model = GamesModel::new();
        model.mode = GamesMode::Favorites;
        let mut e = entry("media", "Sonic", "/g/Sonic.md");
        e.tags = vec![TagInfo {
            tag_type: "year".into(),
            tag: "1991".into(),
            ..Default::default()
        }];
        let mut row = GameRow::from(&e);
        row.system_name = "Genesis".into();
        let rows = detail_rows_for(&model, &row, &row.detail_rows);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].key.as_str(), "system");
        assert_eq!(rows[0].value.as_str(), "Genesis");
        assert_eq!(rows[1].key.as_str(), "year");
        model.mode = GamesMode::Browse;
        assert_eq!(detail_rows_for(&model, &row, &row.detail_rows).len(), 1);
    }
}
