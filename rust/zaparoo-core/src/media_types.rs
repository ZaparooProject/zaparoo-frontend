// Zaparoo Frontend
// Copyright (c) 2026 Wizzo Pty Ltd and the Zaparoo Project contributors.
// SPDX-License-Identifier: LicenseRef-PolyForm-Noncommercial-1.0.0

use serde::{Deserialize, Deserializer, Serialize};
use std::collections::{BTreeMap, HashMap};

/// Serde helper: deserializes `null` as the type's `Default` instead of
/// failing. Used on `Vec<T>` fields where Core may emit `null` for an empty
/// collection (Go nil slices marshal as `null`, not `[]`).
fn deserialize_null_default<'de, D, T>(d: D) -> Result<T, D::Error>
where
    D: Deserializer<'de>,
    T: Default + Deserialize<'de>,
{
    let opt = Option::deserialize(d)?;
    Ok(opt.unwrap_or_default())
}

/// Serde default for `has_cover`: true when the field is absent so that
/// clients receiving responses from older Core builds (which don't emit
/// `hasCover`) still request covers rather than silently skipping them.
fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SystemInfo {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub category: String,
    #[serde(default)]
    pub release_date: Option<String>,
    #[serde(default)]
    pub manufacturer: Option<String>,
    /// Exact matching media count when Core could calculate it. Tagged
    /// `systems` requests return only positive-count systems.
    #[serde(default)]
    pub media_count: Option<u32>,
    /// How many of them have a cover, on a request that asked.
    #[serde(default)]
    pub cover_count: Option<u32>,
    /// `zaparoo://...` launch URI for launch-only "virtual" systems
    /// (Core's launchables). Empty for normal indexed systems. When
    /// present, the system must be launched by running this script
    /// directly rather than used as a key for `media.browse`/search/tags.
    #[serde(default)]
    pub zap_script: String,
}

/// Parameters for `media.search`. Mirrors Core's `SearchParams`
/// surface — text query, system filter, tag filter, alphabetical
/// letter, and cursor for pagination. Every field is optional;
/// `skip_serializing_if` keeps absent fields off the wire so Core sees
/// the same shape it would for a hand-rolled minimal request.
//
// Core also accepts a `fuzzySystem` boolean for LLM clients that may
// misspell system ids; the frontend composes ids from canonical Core
// data so a mismatch would be a bug, and we deliberately do not
// surface that flag here.
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaSearchParams {
    /// Free-text search across media names. Empty = match anything (the
    /// other filters narrow the result set).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub query: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub systems: Vec<String>,
    /// Page size. `None` lets Core pick its default (currently 100).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_results: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cursor: Option<String>,
    /// Limit results to media tagged with all of the given tags.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    /// Filter to entries whose name starts with the given letter.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub letter: Option<String>,
    /// Explicit server-side result order. Supported values mirror Core:
    /// `name-asc`, `name-desc`, `filename-asc`, and `filename-desc`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sort: Option<String>,
    /// Limit results to media at or below this folder or virtual route.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path_prefix: Option<String>,
    /// Include media tagged `user:hidden` or under a hidden folder. Repeat
    /// on every cursor page.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub include_hidden: Option<bool>,
    /// `title` returns one result per title and system, carrying the
    /// version Core would launch and how many versions match. Pages and
    /// cursors then count titles. Core builds that predate it ignore it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub group_by: Option<String>,
    /// List the versions of one title (a result's `titleId`), filtered by
    /// `tags`, `pathPrefix` and visibility like the grouped search that
    /// counted them. Core ignores `query`, `systems` and `letter` here.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title_id: Option<i64>,
    /// Limit results to media carrying no tag of each of these types, at
    /// media or title level (a list's Unknown group). Combines with `tags`.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub untagged: Vec<String>,
}

/// Image types Core's `media.image` endpoint can actually serve.
///
/// A media row's `availableImageTypes` (and its `property:image-*` keys) can
/// name types Core stores but will not hand back as bytes. Any carousel built
/// from that list has to be filtered to this set, or left/right lands on a
/// slot whose fetch always misses and the viewer sits on a loading cue that
/// never resolves.
pub const CORE_SERVEABLE_IMAGE_TYPES: &[&str] = &[
    "image",
    "boxart",
    "screenshot",
    "wheel",
    "titleshot",
    "map",
    "marquee",
    "fanart",
];

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct TagInfo {
    pub tag: String,
    #[serde(rename = "type", default)]
    pub tag_type: String,
    #[serde(default)]
    pub label: String,
    /// Games carrying this tag. Core sends it on `media.tags` but the
    /// upstream docs do not list it, so it is optional (0 when absent).
    #[serde(default)]
    pub count: i64,
}

/// Parameters for `media.tags`: the tags available for filtering, scoped to
/// the given systems (all systems when empty). With `tags` or `untagged`
/// set, the tags of the media those filters match, each counted once per
/// game.
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaTagsParams {
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub systems: Vec<String>,
    /// The media to list the tags of, as a `media.search` tag filter.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    /// The media carrying no tag of each of these types.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub untagged: Vec<String>,
    /// Only tags of these types, and for a scoped call, how many matched
    /// media carry none of each (`MediaTagsResult::untagged`).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub types: Vec<String>,
    /// Count each value under its first segment (`action:platformer`
    /// under `action`). Scoped calls only.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub rollup: bool,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct MediaTagsResult {
    #[serde(default)]
    pub tags: Vec<TagInfo>,
    /// On a scoped call naming `types`: per type, how many matched media
    /// carry no tag of it.
    #[serde(default)]
    pub untagged: HashMap<String, i64>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaItem {
    /// Opaque media database row ID. Treat as ephemeral — valid only
    /// for the current Core session and only meaningful when used as a
    /// shorthand for `(system, path)` on follow-up
    /// `media.image`/`media.meta` requests in the same session.
    #[serde(default)]
    pub media_id: Option<i64>,
    pub name: String,
    pub path: String,
    #[serde(default)]
    pub zap_script: String,
    #[serde(default)]
    pub system: System,
    #[serde(default)]
    pub tags: Vec<TagInfo>,
    /// Subset of `tags` whose values differ across same-named siblings of this
    /// title (region, disc, rev, builddate, lang, ...), already ordered by
    /// Core's display priority. Omitted when the title has nothing to
    /// disambiguate. Rendered as variant badges in the browse UI.
    #[serde(default)]
    pub disambiguating_tags: Vec<TagInfo>,
    /// Path relative to the system's root (`SearchResultMedia.relativePath`).
    /// `None` when Core was unable to derive one (e.g. media outside any
    /// indexed root).
    #[serde(default)]
    pub relative_path: Option<String>,
    /// False only when Core has confirmed no media- or title-level image
    /// property. Missing on older Core builds, where the frontend must still
    /// probe `media.image`.
    #[serde(default = "default_true")]
    pub has_cover: bool,
    /// Core's average colour of the cover thumbnail, as `#rrggbb`, for a
    /// placeholder until the art itself loads. Omitted when Core has not
    /// sized that cover yet, and by Core builds that predate it.
    #[serde(default)]
    pub cover_color: Option<String>,
    /// The title the row belongs to, for a `titleId` search listing its
    /// versions. Opaque, and changes when media is re-indexed.
    #[serde(default)]
    pub title_id: Option<i64>,
    /// Grouped searches only: how many versions of the title match the
    /// search, across the whole search rather than the page.
    #[serde(default)]
    pub version_count: Option<u32>,
    /// The result stands for a folder of one game's discs, which a search
    /// requiring a user tag lists once. Its launch fields and `path` are one
    /// disc's, directly inside that folder.
    #[serde(default)]
    pub multi_disc: bool,
}

impl Default for MediaItem {
    fn default() -> Self {
        Self {
            media_id: None,
            name: String::new(),
            path: String::new(),
            zap_script: String::new(),
            system: System::default(),
            tags: Vec::new(),
            disambiguating_tags: Vec::new(),
            relative_path: None,
            has_cover: true,
            cover_color: None,
            title_id: None,
            version_count: None,
            multi_disc: false,
        }
    }
}

/// System sub-object returned by `media.search`/`media.lookup`. Mirrors
/// Core's full `models.System` shape — DB-stored fields plus the
/// metadata enrichment (`releaseDate`, `manufacturer`) Core derives from
/// its static asset bundle. Distinct from `SystemInfo` (the bare list
/// row) so future refactors that reshape one don't accidentally drag the
/// other along.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct System {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub category: String,
    #[serde(default)]
    pub release_date: Option<String>,
    #[serde(default)]
    pub manufacturer: Option<String>,
    /// `zaparoo://...` launch URI for launch-only systems; mirrors
    /// Core's `System.zapScript`. Empty for normal indexed systems.
    #[serde(default)]
    pub zap_script: String,
}

/// Trimmed `system` sub-object returned inside `media.meta`'s title
/// block. Core deliberately omits the static-asset enrichment here
/// (`MediaMetaSystemResponse` is DB-only), so we keep the type distinct
/// from `System` to make that contract visible.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaMetaSystemRef {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub name: String,
}

/// Cursor-based pagination envelope shared by `media.search` and
/// `media.browse`. Fields are all defaulted so an absent envelope (e.g.
/// browse-root response with no file results) deserializes to "no more
/// pages."
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Pagination {
    #[serde(default)]
    pub has_next_page: bool,
    #[serde(default)]
    pub page_size: u32,
    #[serde(default)]
    pub next_cursor: Option<String>,
    /// `media.browse`: where this page starts in the listing, not counting
    /// root virtual entries. Core that can serve a page by position reports
    /// it on every page that was not reached through a cursor or a letter.
    #[serde(default)]
    pub offset: Option<u64>,
    /// `media.browse` with `anchor_path`: where that path sits in the
    /// listing. Absent when it is not listed, and the page is then the first.
    #[serde(default)]
    pub anchor_index: Option<u64>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaSearchResult {
    pub results: Vec<MediaItem>,
    /// Pagination envelope. Absent when there are no results to page
    /// through, matching `MediaBrowseResult`/`MediaHistoryResult`.
    #[serde(default)]
    pub pagination: Option<Pagination>,
    /// Deprecated current-page result count. This is not a dataset total and
    /// must never bound cursor pagination.
    #[serde(default)]
    pub total: i64,
}

/// `media.versions`: the versions of one media item's game, named by
/// `mediaId` or by `system` and `path`.
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaVersionsParams {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub media_id: Option<i64>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub system: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub path: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_results: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub include_hidden: Option<bool>,
}

/// One version of a game: a search result, the reason Core links it, and
/// whether it is the media the request asked about.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaVersion {
    #[serde(flatten)]
    pub media: MediaItem,
    /// `title` when it shares the requested media's title, `link` when it
    /// is filed under a linked title.
    #[serde(default)]
    pub reason: String,
    #[serde(default)]
    pub current: bool,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct MediaVersionsResult {
    /// The asked-about media included, marked `current`.
    #[serde(default)]
    pub versions: Vec<MediaVersion>,
    /// Versions across every page: the same number `versionCount` reports.
    #[serde(default)]
    pub total: u32,
}

/// `media.similar`: games like one media item, named by `mediaId` or by
/// `system` and `path`.
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaSimilarParams {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub media_id: Option<i64>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub system: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub path: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_results: Option<u32>,
}

/// One thing a suggested game shares with the game it was suggested for:
/// a code such as `series` or `genre`, and the shared tags.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct SuggestedReason {
    #[serde(default)]
    pub code: String,
    #[serde(default)]
    pub tags: Vec<TagInfo>,
}

/// A game Core suggests: a search result, up to three reasons strongest
/// first, and in a recommended queue the interest that put it there.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SuggestedMedia {
    #[serde(flatten)]
    pub media: MediaItem,
    #[serde(default)]
    pub reasons: Vec<SuggestedReason>,
    /// `played`, `favorite`, `liked`, `deck` or `playLater`.
    #[serde(default)]
    pub signal: Option<String>,
    /// The game the item is most like.
    #[serde(default)]
    pub seed: Option<MediaItem>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct MediaSimilarResult {
    #[serde(default)]
    pub results: Vec<SuggestedMedia>,
}

/// `media.recommended`: what the active profile may want to play next.
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaRecommendedParams {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_results: Option<u32>,
    /// `sections` (Core's default) or `queue`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub layout: Option<String>,
}

/// One section of recommendations. Kinds are `seed`, `playLater`,
/// `series` and `queue`; more may be added.
#[derive(Debug, Clone, Deserialize)]
pub struct RecommendedSection {
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub items: Vec<SuggestedMedia>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct MediaRecommendedResult {
    #[serde(default)]
    pub sections: Vec<RecommendedSection>,
}

impl MediaRecommendedResult {
    /// The items of the `queue` section, empty when Core sent none.
    pub fn queue(&self) -> &[SuggestedMedia] {
        self.sections
            .iter()
            .find(|s| s.kind == "queue")
            .map_or(&[], |s| s.items.as_slice())
    }
}

impl MediaSearchResult {
    pub fn has_next_page(&self) -> bool {
        self.pagination.as_ref().is_some_and(|p| p.has_next_page)
    }

    pub fn next_cursor(&self) -> Option<String> {
        self.pagination.as_ref().and_then(|p| p.next_cursor.clone())
    }
}

// Core's `media.browse` also accepts a `fuzzySystem` boolean that lets
// LLM clients route a misspelt system id through fuzzy matching. The
// frontend composes its system ids from canonical Core data (the
// `systems` RPC), so a mismatch here would be a frontend bug — we
// deliberately do not surface that flag, to keep bugs visible rather
// than papered over.
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaBrowseParams {
    #[serde(skip_serializing_if = "String::is_empty")]
    pub path: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub systems: Vec<String>,
    /// Include media tagged `user:hidden`. Repeat on every cursor page.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub include_hidden: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_results: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cursor: Option<String>,
    /// Start at this position in the listing, not counting root virtual
    /// entries. Core rejects it with `cursor`, `letter`, `live` or
    /// `anchor_path`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub offset: Option<u64>,
    /// Return the page holding this path, starting at the largest multiple
    /// of `max_results` not after it. Core rejects it with `cursor`, `letter`,
    /// `live` or `offset`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub anchor_path: Option<String>,
    /// Filter direct media files by tags while keeping directories navigable.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    /// Filter to entries whose name starts with the given letter.
    /// Validated by Core against a single-letter pattern.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub letter: Option<String>,
    /// Sort order for results. Accepted values: `name-asc`, `name-desc`,
    /// `filename-asc`, `filename-desc`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sort: Option<String>,
    /// `contents` asks Core to replace a single system's filesystem routes
    /// with one merged view of their immediate contents. Only honoured when
    /// `path` is empty and exactly one system is set; omitted otherwise so
    /// path browses are unchanged on the wire. Build with
    /// [`merged_root_view`].
    #[serde(skip_serializing_if = "Option::is_none")]
    pub root_view: Option<String>,
    /// List `path` straight from disk instead of from the media index, for
    /// folders the index never walks (`MiSTer` menu folders of `.mgl` and
    /// `.rbf` files). Core rejects it with `systems`, `tags` or `rootView`,
    /// and a cursor from a live page is only valid for another live page.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub live: bool,
    /// List every match at or below `path` as one flat list, one row per
    /// game and no folders. Every page of a listing and its letter index
    /// must agree. A Core without it ignores it and lists one folder.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub recursive: bool,
}

/// Core's merged system-root view. Eligible only when browsing the top of
/// exactly one system; Core rejects anything else with "rootView contents
/// requires exactly one system". Every request in one page chain (the
/// initial browse, each cursor page, and the letter index) must agree,
/// because Core stamps the cursor with the view and rejects a mismatch.
pub fn merged_root_view(path: &str, systems: &[String]) -> Option<String> {
    (path.is_empty() && systems.len() == 1).then(|| "contents".to_string())
}

// `Default` is implemented manually below so that `has_cover` defaults to
// `true` (request covers unless Core explicitly says otherwise) rather than
// the Rust zero-value `false`. The serde `default = "default_true"` handles
// the wire-protocol case (field absent); this impl handles Rust callers that
// use `..BrowseEntry::default()` in tests and struct-update syntax.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BrowseEntry {
    /// Opaque media database row ID. Present on `media` entries and
    /// singleton media-container `directory` entries on zip-as-directory
    /// platforms. Treat as ephemeral — valid only for the current Core session.
    #[serde(default)]
    pub media_id: Option<i64>,
    pub name: String,
    pub path: String,
    #[serde(rename = "type", default)]
    pub entry_type: String,
    #[serde(default)]
    pub file_count: u32,
    #[serde(default)]
    pub system_id: String,
    #[serde(default)]
    pub system_ids: Vec<String>,
    #[serde(default)]
    pub zap_script: String,
    #[serde(default)]
    pub relative_path: String,
    #[serde(default)]
    pub group: String,
    #[serde(default)]
    pub description: String,
    /// Tags attached to media-capable entries, singleton media-container
    /// directories included. A normal folder carries only `user:hidden`,
    /// and only when hidden entries were asked for.
    #[serde(default)]
    pub tags: Vec<TagInfo>,
    /// Subset of `tags` whose values differ across same-named siblings of this
    /// title, ordered by Core's display priority. Omitted when there is
    /// nothing to disambiguate. Rendered as variant badges in the browse UI.
    #[serde(default)]
    pub disambiguating_tags: Vec<TagInfo>,
    /// When `false`, Core has confirmed this media has no cover image in
    /// its properties tables. Defaults to `true` when the field is absent
    /// (older Core builds don't send it) so cover requests are still made.
    /// On a folder it reports artwork of the folder's own or, for a
    /// media-container directory, of its launch target.
    #[serde(default = "default_true")]
    pub has_cover: bool,
    /// Core's average colour of the cover thumbnail, as `#rrggbb`, for a
    /// placeholder until the art itself loads. Omitted when Core has not
    /// sized that cover yet, and by Core builds that predate it.
    #[serde(default)]
    pub cover_color: Option<String>,
    /// A `directory` entry standing for several disc images of one game. Its
    /// launch fields point at one disc, whose `disc` tag stays in `tags`; the
    /// others are listed by browsing the entry's `path`.
    #[serde(default)]
    pub multi_disc: bool,
    /// On `media` entries: how many versions of the game the library holds,
    /// the entry included. Omitted by older Core, for a system Core has not
    /// recounted since, and when Core could not work it out in time.
    #[serde(default)]
    pub version_count: Option<u32>,
}

impl Default for BrowseEntry {
    fn default() -> Self {
        Self {
            media_id: None,
            name: String::new(),
            path: String::new(),
            entry_type: String::new(),
            file_count: 0,
            system_id: String::new(),
            system_ids: Vec::new(),
            zap_script: String::new(),
            relative_path: String::new(),
            group: String::new(),
            description: String::new(),
            tags: Vec::new(),
            disambiguating_tags: Vec::new(),
            // Default to true so callers that don't set this field (tests,
            // struct-update syntax) still request covers from Core.
            has_cover: true,
            cover_color: None,
            multi_disc: false,
            version_count: None,
        }
    }
}

impl BrowseEntry {
    /// Upstream entry types are `root`, `directory`, and `media`. Both
    /// roots and directories are navigable containers; media entries are
    /// leaves.
    pub fn is_folder(&self) -> bool {
        self.entry_type == "directory" || self.entry_type == "root"
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaBrowseResult {
    #[serde(default)]
    pub path: String,
    /// Core's launcher-relative path of the browsed folder itself. Present
    /// only for a single-system browse of a folder under that system's
    /// launcher folders, and absent from Core builds that predate it.
    #[serde(default)]
    pub relative_path: Option<String>,
    pub entries: Vec<BrowseEntry>,
    #[serde(default)]
    pub total_files: u32,
    pub total_dirs: Option<u32>,
    #[serde(default)]
    pub pagination: Option<Pagination>,
}

impl MediaBrowseResult {
    pub fn has_next_page(&self) -> bool {
        self.pagination.as_ref().is_some_and(|p| p.has_next_page)
    }

    pub fn next_cursor(&self) -> Option<String> {
        self.pagination.as_ref().and_then(|p| p.next_cursor.clone())
    }
}

// Parameters for `media.browse.index`. The scope fields mirror
// `MediaBrowseParams` so the returned index describes the exact list
// `media.browse` would page through for the same scope. As with browse, the
// `fuzzySystem` flag is deliberately not surfaced: the frontend composes
// canonical system ids, so a mismatch is a bug rather than something to fuzz
// over.
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaBrowseIndexParams {
    #[serde(skip_serializing_if = "String::is_empty")]
    pub path: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub systems: Vec<String>,
    /// Must match the visibility mode of the corresponding browse pages.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub include_hidden: Option<bool>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sort: Option<String>,
    /// Same merged-root-view semantics as [`MediaBrowseParams::root_view`].
    /// Must match the `root_view` of the `media.browse` page this index is
    /// for, or Core's cursors will not line up. Build with
    /// [`merged_root_view`].
    #[serde(skip_serializing_if = "Option::is_none")]
    pub root_view: Option<String>,
    /// Same as [`MediaBrowseParams::recursive`], and must match it.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub recursive: bool,
}

/// One first-character section of a browse list. `key`/`label` are opaque so a
/// future locale-aware scheme (pinyin/kana/hangul) needs no client change.
/// `cursor` is an ordinary `media.browse` cursor positioned just before the
/// bucket's first row; an empty string means the bucket begins the list (browse
/// with no cursor).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BrowseIndexGroup {
    pub key: String,
    pub label: String,
    #[serde(default)]
    pub count: u32,
    #[serde(default)]
    pub cursor: String,
    /// 0-based position of the bucket's first item, in browse order: among
    /// the scope's files (excluding leading directories, which the client
    /// adds), or among its directories when the index describes those
    /// (`MediaBrowseIndexResult::indexes_directories`). Authoritative
    /// position from Core, used to jump to the bucket.
    #[serde(default)]
    pub offset: u32,
}

/// Response for `media.browse.index`. `scheme` is the collation used to derive
/// the buckets (`latin`, or `none` when no rail applies, in which case `groups`
/// is empty).
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaBrowseIndexResult {
    #[serde(default)]
    pub scheme: String,
    #[serde(default)]
    pub total_files: u32,
    /// What the buckets count: `media` (files), or `directory` for a
    /// folder that holds only directories, such as a system whose games
    /// each live in their own folder. Absent from a Core that predates it,
    /// which only ever indexed files.
    #[serde(default)]
    pub entry_type: String,
    #[serde(default)]
    pub groups: Vec<BrowseIndexGroup>,
}

impl MediaBrowseIndexResult {
    /// Whether the buckets' offsets are positions among the scope's
    /// directory entries rather than its files. Any other value, a future
    /// one included, reads as files: the only shape older clients know.
    pub fn indexes_directories(&self) -> bool {
        self.entry_type == "directory"
    }
}

/// Parameters for `media.history`. Cursor-driven pagination shares the
/// same shape as `media.browse`/`media.search`; fields are optional and
/// `skip_serializing_if` keeps the on-the-wire object minimal.
//
// Core also accepts a `fuzzySystem` boolean for LLM clients that may
// misspell system ids; the frontend composes ids from canonical Core
// data so a mismatch would be a bug, and we deliberately do not
// surface that flag here.
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaHistoryParams {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub limit: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cursor: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub systems: Vec<String>,
    /// Ask Core to return only the newest session for each
    /// `(systemId, mediaPath)` identity.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub distinct_media: Option<bool>,
}

/// One entry in `media.history`. Field shapes mirror Core's docs; we
/// don't need `started_at`/`ended_at`/`play_time` for the launch UI yet
/// but keep them deserialised so future "most-played" / "last-played"
/// captions don't need a re-roundtrip.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaHistoryEntry {
    /// Opaque media database row ID. Omitted when the history path
    /// cannot be resolved in the current media database. Treat as
    /// ephemeral — valid only for the current Core session.
    #[serde(default)]
    pub media_id: Option<i64>,
    #[serde(default)]
    pub system_id: String,
    #[serde(default)]
    pub system_name: String,
    #[serde(default)]
    pub media_name: String,
    #[serde(default)]
    pub media_path: String,
    /// Core's launcher-relative path for this media. `None` when Core could
    /// not derive one.
    #[serde(default)]
    pub relative_path: Option<String>,
    /// Core's title command for this media. Empty when the media is no
    /// longer indexed, and from Core builds that predate the field.
    #[serde(default)]
    pub zap_script: String,
    /// Current tags when Core can resolve this history entry to indexed media.
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub tags: Vec<TagInfo>,
    #[serde(default)]
    pub launcher_id: String,
    #[serde(default)]
    pub started_at: String,
    /// `None` while a session is still in progress; Core only emits a
    /// value once the session has ended.
    #[serde(default)]
    pub ended_at: Option<String>,
    #[serde(default)]
    pub play_time: u64,
    /// False only when Core has confirmed no media- or title-level image
    /// property. Missing on older Core builds, where the frontend must still
    /// probe `media.image`.
    #[serde(default = "default_true")]
    pub has_cover: bool,
    /// Core's average colour of the cover thumbnail, as `#rrggbb`, for a
    /// placeholder until the art itself loads. Omitted when Core has not
    /// sized that cover yet, and by Core builds that predate it.
    #[serde(default)]
    pub cover_color: Option<String>,
    /// The played file is one disc of a multi-disc folder, its direct
    /// parent, and `tags` carry the user tags of the whole set. False from
    /// Core builds that predate it.
    #[serde(default)]
    pub multi_disc: bool,
}

impl Default for MediaHistoryEntry {
    fn default() -> Self {
        Self {
            media_id: None,
            system_id: String::new(),
            system_name: String::new(),
            media_name: String::new(),
            media_path: String::new(),
            relative_path: None,
            zap_script: String::new(),
            tags: Vec::new(),
            launcher_id: String::new(),
            started_at: String::new(),
            ended_at: None,
            play_time: 0,
            has_cover: true,
            cover_color: None,
            multi_disc: false,
        }
    }
}

/// Parameters for `media.history.top`: the most played games, by total
/// play time. Core caps `limit` at 100.
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaHistoryTopParams {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub limit: Option<u32>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub systems: Vec<String>,
}

/// One game in `media.history.top`, ranked by total play time.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaHistoryTopEntry {
    /// Omitted when the history path cannot be resolved in the current
    /// media database.
    #[serde(default)]
    pub media_id: Option<i64>,
    #[serde(default)]
    pub system_id: String,
    #[serde(default)]
    pub system_name: String,
    #[serde(default)]
    pub media_name: String,
    #[serde(default)]
    pub media_path: String,
    #[serde(default)]
    pub relative_path: Option<String>,
    #[serde(default)]
    pub zap_script: String,
    /// Seconds across every session.
    #[serde(default)]
    pub total_play_time: u64,
    #[serde(default)]
    pub session_count: u32,
    #[serde(default)]
    pub last_played_at: String,
    /// Omitted when the media is not resolved; empty when it has no tags.
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub tags: Vec<TagInfo>,
    /// As `MediaHistoryEntry::multi_disc`.
    #[serde(default)]
    pub multi_disc: bool,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct MediaHistoryTopResult {
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub entries: Vec<MediaHistoryTopEntry>,
}

/// Parameters for `media.artwork.random`: random indexed media that have
/// at least one of `image_types`. Core takes 1 to 12 types, a `limit` of 1
/// to 50 (10 when absent) and up to 500 `exclude_ids`, and rejects unknown
/// keys.
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaArtworkRandomParams {
    pub image_types: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub limit: Option<u32>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub exclude_ids: Vec<i64>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub systems: Vec<String>,
}

/// One item of `media.artwork.random`. `media_id` only lasts until the next
/// index run; `system.id` and `path` name the media across runs.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaArtworkRandomItem {
    pub media_id: i64,
    #[serde(default)]
    pub system: System,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub path: String,
    /// The requested types this item has, in request order.
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub image_types: Vec<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct MediaArtworkRandomResult {
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub items: Vec<MediaArtworkRandomItem>,
}

/// Response envelope for `media.history`. Pagination is "only present
/// when entries are returned" per Core's docs, so wrap it in `Option`
/// the same way `MediaBrowseResult` does.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaHistoryResult {
    #[serde(default)]
    pub entries: Vec<MediaHistoryEntry>,
    #[serde(default)]
    pub pagination: Option<Pagination>,
}

impl MediaHistoryResult {
    pub fn has_next_page(&self) -> bool {
        self.pagination.as_ref().is_some_and(|p| p.has_next_page)
    }

    pub fn next_cursor(&self) -> Option<String> {
        self.pagination.as_ref().and_then(|p| p.next_cursor.clone())
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaHistoryLatestEntry {
    #[serde(default)]
    pub system_id: String,
    #[serde(default)]
    pub system_name: String,
    #[serde(default)]
    pub media_name: String,
    #[serde(default)]
    pub media_path: String,
    /// Core's launcher-relative path for this media. `None` when Core could
    /// not derive one, and from Core builds that predate the field.
    #[serde(default)]
    pub relative_path: Option<String>,
    #[serde(default)]
    pub launcher_id: String,
    #[serde(default)]
    pub started_at: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaHistoryLatestResult {
    #[serde(default)]
    pub entry: Option<MediaHistoryLatestEntry>,
}

pub const MEDIA_IMAGE_DELIVERY_LOCAL_PATH: &str = "localPath";

/// Parameters for single-image `media.image`. Core identifies the
/// media row by `media_id` when available, otherwise by `(system,
/// path)` where `path` is the canonical indexed media path returned by
/// `media.search`/`media.browse`. `image_types` is an optional
/// preference list documented in methods.md.
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaImageParams {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub media_id: Option<i64>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub system: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub path: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub image_types: Vec<String>,
    /// Maximum dimension (width or height) in pixels. Core resizes the
    /// image to fit within a `max_size × max_size` bounding box before
    /// returning it. Omit (or send 0) to receive the full-resolution blob.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_size: Option<u32>,
    /// Requested delivery mode. Omitted for the established inline response;
    /// `localPath` asks Core for an opaque cached-thumbnail path.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub delivery: Option<String>,
}

impl MediaImageParams {
    pub fn for_media(system: impl Into<String>, path: impl Into<String>) -> Self {
        Self {
            media_id: None,
            system: system.into(),
            path: path.into(),
            image_types: Vec::new(),
            max_size: None,
            delivery: None,
        }
    }

    pub fn for_media_id(media_id: i64) -> Self {
        Self {
            media_id: Some(media_id),
            system: String::new(),
            path: String::new(),
            image_types: Vec::new(),
            max_size: None,
            delivery: None,
        }
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaImageResult {
    /// Actual delivery mode. Empty means a legacy Core inline response.
    #[serde(default)]
    pub delivery: String,
    #[serde(default)]
    pub content_type: String,
    /// File extension without a leading dot, derived by Core from the
    /// MIME type or source path. `None` when Core could not derive one
    /// — distinct from `Some("")`. Prefer this over sniffing
    /// `content_type` or the binary payload.
    #[serde(default)]
    pub extension: Option<String>,
    /// Base64-encoded image bytes, present for inline delivery.
    #[serde(default)]
    pub data: String,
    /// Opaque Core-host thumbnail path, present for local-path delivery.
    #[serde(default)]
    pub local_path: Option<String>,
    #[serde(default)]
    pub type_tag: String,
}

/// The one `media.asset` type Core serves today: a game's PDF manual.
pub const MEDIA_ASSET_MANUAL: &str = "manual";

/// The largest chunk Core returns from one `media.asset` call.
pub const MEDIA_ASSET_MAX_CHUNK: u64 = 131_072;

/// Parameters for `media.asset`: one bounded chunk of an allowlisted
/// file-backed property. Identified by `media_id` when available, otherwise
/// `(system, path)`. A nonzero `offset` needs the `etag` of the response
/// before it.
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaAssetParams {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub media_id: Option<i64>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub system: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub path: String,
    pub asset_type: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub offset: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub length: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub etag: Option<String>,
}

/// One `media.asset` chunk. `data` is base64; `next_offset` is absent once
/// `complete` is true.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaAssetResult {
    #[serde(default)]
    pub asset_type: String,
    #[serde(default)]
    pub type_tag: String,
    #[serde(default)]
    pub content_type: String,
    #[serde(default)]
    pub extension: String,
    pub size: u64,
    pub etag: String,
    pub offset: u64,
    pub length: u64,
    #[serde(default)]
    pub data: String,
    #[serde(default)]
    pub next_offset: Option<u64>,
    pub complete: bool,
}

/// Parameters for `media.lookup`: resolve a game name within one system to
/// its indexed media row, through the title matcher `@System/Name` launches
/// use.
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaLookupParams {
    pub system: String,
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fuzzy_system: Option<bool>,
}

/// Response for `media.lookup`. The match has the `media.search` row shape
/// (plus a `confidence` score this client does not read) and is `None` when
/// Core found no title or was not confident enough in one.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct MediaLookupResult {
    #[serde(default, rename = "match")]
    pub matched: Option<MediaItem>,
}

/// Parameters for `media.meta`. Identifies the media row by `media_id`
/// when available, otherwise by `(system, path)`. The result includes
/// ROM-level and title-level metadata — tags, properties (text or
/// binary with `extension` + `contentType`), and the shared title block.
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaMetaParams {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub media_id: Option<i64>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub system: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub path: String,
    /// Ask for [`MediaMeta::launcher`]. Core works it out for the request,
    /// so only a view that shows it asks.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub include_launcher: bool,
}

impl MediaMetaParams {
    pub fn for_media(system: impl Into<String>, path: impl Into<String>) -> Self {
        Self {
            media_id: None,
            system: system.into(),
            path: path.into(),
            include_launcher: false,
        }
    }

    pub fn for_media_id(media_id: i64) -> Self {
        Self {
            media_id: Some(media_id),
            system: String::new(),
            path: String::new(),
            include_launcher: false,
        }
    }

    /// A multi-disc folder with the disc it launches (`media.browse`'s
    /// `mediaId` for the entry): Core lists the folder's own art types with
    /// that disc's metadata.
    pub fn for_folder_disc(
        media_id: i64,
        system: impl Into<String>,
        path: impl Into<String>,
    ) -> Self {
        Self {
            media_id: Some(media_id),
            system: system.into(),
            path: path.into(),
            include_launcher: false,
        }
    }

    /// For a browse game row, which may or may not carry Core's id. The
    /// id is sent alone when the row has one; only a folder names both.
    pub fn for_row(
        media_id: Option<i64>,
        system: impl Into<String>,
        path: impl Into<String>,
    ) -> Self {
        media_id.map_or_else(|| Self::for_media(system, path), Self::for_media_id)
    }

    /// The same request, also asking for the launcher.
    #[must_use]
    pub fn with_launcher(mut self) -> Self {
        self.include_launcher = true;
        self
    }
}

/// Parameters for `media.meta.update`. Identifies the media row by
/// `media_id` or by `(system, path)`, never both.
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaMetaUpdateParams {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub media_id: Option<i64>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub system: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub path: String,
    pub media: MediaMetaUpdatePatch,
}

impl MediaMetaUpdateParams {
    /// Sets the game's launcher, or clears it with `None`.
    pub fn for_media(
        system: impl Into<String>,
        path: impl Into<String>,
        launcher_override: Option<String>,
    ) -> Self {
        Self {
            media_id: None,
            system: system.into(),
            path: path.into(),
            media: MediaMetaUpdatePatch {
                launcher_override: Some(launcher_override),
                ..MediaMetaUpdatePatch::default()
            },
        }
    }

    /// `media` applied to the row `media_id` names, or `(system, path)`
    /// when it has none.
    pub fn for_row(
        media_id: Option<i64>,
        system: impl Into<String>,
        path: impl Into<String>,
        media: MediaMetaUpdatePatch,
    ) -> Self {
        let (system, path) = if media_id.is_some() {
            (String::new(), String::new())
        } else {
            (system.into(), path.into())
        };
        Self {
            media_id,
            system,
            path,
            media,
        }
    }
}

/// What a `media.meta.update` changes. An absent field is left as it is;
/// `Some(None)` is sent as `null` and resets it; so does a `None` in a map.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaMetaUpdatePatch {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub launcher_override: Option<Option<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<Option<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<Option<String>>,
    /// Tag type to the full set of values the title carries for it.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub tags: BTreeMap<String, Option<Vec<String>>>,
    /// Image kind (`boxart`) to where its picture comes from.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub images: BTreeMap<String, Option<MediaImageSource>>,
}

/// An image for `media.meta.update`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum MediaImageSource {
    /// One picked with `files.browse`: its root's id and its path under
    /// that root.
    Browse { root: String, path: String },
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaMetaResult {
    pub media: MediaMeta,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaMeta {
    #[serde(default)]
    pub path: String,
    /// Core's launcher-relative path for this media. `None` when Core could
    /// not derive one, and from Core builds that predate the field.
    #[serde(default)]
    pub relative_path: Option<String>,
    /// Core's title command for this media. Empty for a missing row, and
    /// from Core builds that predate the field.
    #[serde(default)]
    pub zap_script: String,
    #[serde(default)]
    pub parent_dir: String,
    #[serde(default)]
    pub is_missing: bool,
    /// The file is one disc of a multi-disc folder, its `parent_dir`, and
    /// `tags` carry the user tags of the whole set. False from Core builds
    /// that predate it.
    #[serde(default)]
    pub multi_disc: bool,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub tags: Vec<TagInfo>,
    /// ROM-level scraped properties keyed by canonical type tag (e.g.
    /// `property:description`, `property:image-boxart`).
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub properties: HashMap<String, MediaMetaProperty>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub available_image_types: Vec<String>,
    /// Launcher ID stored for this media row, mirrored from
    /// `property:launcher-override`. `None` when no override is stored;
    /// Core omits the field entirely in that case.
    #[serde(default)]
    pub launcher_override: Option<String>,
    /// The images the user set by hand, as `images.<kind>`.
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub user_edited: Vec<String>,
    /// The launcher a launch of this media would use now. `None` unless the
    /// request asked for it, when no launcher takes the media, and from Core
    /// builds that predate the field.
    #[serde(default)]
    pub launcher: Option<MediaMetaLauncher>,
    /// The launcher it would use without `launcher_override`: what clearing
    /// the override goes back to. `None` under the same conditions.
    #[serde(default)]
    pub default_launcher: Option<MediaMetaLauncher>,
    #[serde(default)]
    pub title: MediaMetaTitle,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
pub struct MediaMetaLauncher {
    #[serde(default)]
    pub id: String,
    /// What to show the launcher by; empty from Core builds without it.
    #[serde(default)]
    pub name: String,
    /// `None` when Core does not know what the launcher runs.
    #[serde(default)]
    pub runs: Option<LauncherRuns>,
}

impl MediaMetaLauncher {
    /// What to show the launcher by.
    pub fn display_name(&self) -> &str {
        shown_name(&self.name, &self.id)
    }
}

impl LauncherRuns {
    /// The core's filename, or the name of what runs when it is not one.
    pub fn label(&self) -> &str {
        shown_name(&self.file, &self.name)
    }
}

/// A launcher's name, or its ID from a Core that sends none.
fn shown_name<'a>(name: &'a str, otherwise: &'a str) -> &'a str {
    if name.trim().is_empty() {
        otherwise
    } else {
        name
    }
}

/// The core or emulator a launcher runs, for showing only.
#[derive(Debug, Clone, Default, Deserialize, PartialEq, Eq)]
pub struct LauncherRuns {
    #[serde(default)]
    pub name: String,
    /// The core's filename. Empty when what runs is not a core file.
    #[serde(default)]
    pub file: String,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaMetaTitle {
    #[serde(default)]
    pub slug: String,
    /// Optional secondary slug (alternate title form). `None` when the
    /// title has no secondary form on record.
    #[serde(default)]
    pub secondary_slug: Option<String>,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub slug_length: u32,
    #[serde(default)]
    pub slug_word_count: u32,
    #[serde(default)]
    pub system: MediaMetaSystemRef,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub tags: Vec<TagInfo>,
    /// Title-level scraped properties shared by all rows under the same
    /// title slug.
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub properties: HashMap<String, MediaMetaProperty>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub available_image_types: Vec<String>,
    /// The fields the user set by hand: `name`, `description` and
    /// `tags.<type>`.
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub user_edited: Vec<String>,
}

/// One scraped property attached to a media row or title. Binary
/// payloads are not included in `media.meta`; use `media.image` for
/// image bytes. `blob_size` is present when Core has binary metadata.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaMetaProperty {
    #[serde(default)]
    pub text: String,
    #[serde(default)]
    pub content_type: String,
    /// File extension without a leading dot, when Core can derive one
    /// from the MIME type or source path. `None` for text-only
    /// properties or when Core could not derive an extension.
    #[serde(default)]
    pub extension: Option<String>,
    #[serde(default)]
    pub blob_size: i64,
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaTagsUpdateParams {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub media_id: Option<i64>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub system: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub path: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub add: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub remove: Vec<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct MediaTagsUpdateResult {
    #[serde(default)]
    pub tags: Vec<TagInfo>,
}

/// Parameters for `media.generate` — triggers a (re)build of Core's media
/// database. `systems` optionally narrows the scope; `None` indexes every
/// configured system. `fuzzySystem` is intentionally omitted: it exists
/// in Core for LLM clients that may misspell ids, and the frontend
/// composes ids from canonical Core data so a mismatch would be a bug
/// to fix rather than paper over.
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaIndexParams {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub systems: Option<Vec<String>>,
    /// Wait for the media job that is running instead of being refused. A
    /// running metadata update steps aside. An older Core refuses as before.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub queue: bool,
}

/// One indexed item for `media.scrape` to run over instead of whole
/// systems. Core takes exactly one form, and prefers the media ID where
/// the client has it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum MediaScrapeScope {
    /// An indexed media ID, as `media.browse` and `media.search` list it.
    MediaId(i64),
    /// One indexed file or virtual URI, matched exactly within a system.
    File { system: String, path: String },
}

/// Parameters for `media.scrape` — runs the named scraper across the
/// indexed media database. `scraper_id` is required server-side
/// (validated as `min=1`); the frontend resolves it from the `scrapers`
/// RPC. `systems` optionally narrows the run, or `scope` narrows it to one
/// item: Core refuses the two together, an empty `systems` included, so a
/// scoped request leaves `systems` empty. `force` re-scrapes media already
/// attached to a title slug.
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaScrapeParams {
    pub scraper_id: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub systems: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scope: Option<MediaScrapeScope>,
    #[serde(default)]
    pub force: bool,
    /// Wait for the media job that is running instead of being refused.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub queue: bool,
}

/// Snapshot of Core's media database build state. Mirrors the upstream
/// `IndexingStatusResponse` shape verbatim — every numeric field is
/// optional because Core only populates them while a build is actually
/// in progress (or reports `total_media`/`total_files` after the build
/// settles).
///
/// Used for both the `media.indexing` notification body and the
/// `database` block of the `media` query response, so we keep it in
/// one place.
#[allow(
    clippy::struct_excessive_bools,
    reason = "wire-faithful mirror of Core's IndexingStatusResponse"
)]
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IndexingStatusResponse {
    #[serde(default)]
    pub total_steps: Option<i32>,
    #[serde(default)]
    pub current_step: Option<i32>,
    #[serde(default)]
    pub current_step_display: Option<String>,
    #[serde(default)]
    pub total_files: Option<i32>,
    #[serde(default)]
    pub total_media: Option<i32>,
    #[serde(default)]
    pub exists: bool,
    #[serde(default)]
    pub indexing: bool,
    #[serde(default)]
    pub optimizing: bool,
    #[serde(default)]
    pub paused: bool,
    /// Another index waits to run after this one.
    #[serde(default)]
    pub queued: bool,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScrapeSystemProgressResponse {
    #[serde(default)]
    pub system_id: String,
    #[serde(default)]
    pub system_name: String,
    #[serde(default)]
    pub processed: i32,
    #[serde(default)]
    pub total: i32,
    #[serde(default)]
    pub matched: i32,
    #[serde(default)]
    pub skipped: i32,
}

/// Snapshot of Core's scraper progress. Mirrors `ScrapingStatusResponse`
/// from upstream. `total_steps` / `current_step` carry whole-run system
/// progress; flat counters remain the per-current-system compatibility
/// surface.
#[allow(
    clippy::struct_excessive_bools,
    reason = "wire-faithful mirror of Core's ScrapingStatusResponse"
)]
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScrapingStatusResponse {
    #[serde(default)]
    pub current_step: Option<i32>,
    #[serde(default)]
    pub current_step_display: Option<String>,
    #[serde(default)]
    pub total_steps: Option<i32>,
    #[serde(default)]
    pub current_system: Option<ScrapeSystemProgressResponse>,
    #[serde(default)]
    pub scraper_id: String,
    #[serde(default)]
    pub system_id: String,
    #[serde(default)]
    pub state: String,
    #[serde(default)]
    pub error: String,
    #[serde(default)]
    pub processed: i32,
    #[serde(default)]
    pub total: i32,
    #[serde(default)]
    pub matched: i32,
    #[serde(default)]
    pub skipped: i32,
    #[serde(default)]
    pub total_scraped: Option<i32>,
    #[serde(default)]
    pub force: Option<bool>,
    #[serde(default)]
    pub scraping: bool,
    #[serde(default)]
    pub done: bool,
    #[serde(default)]
    pub paused: bool,
    /// The scrape waits for its turn: it has not started, or it stepped
    /// aside for an index. `scraping` is true too.
    #[serde(default)]
    pub queued: bool,
    /// `unavailable` when the source could not be reached or had nothing to
    /// give, as opposed to having nothing for these games.
    #[serde(default)]
    pub error_category: String,
}

/// Currently-active media as reported by `media`. Also accepts the
/// smaller `media.started` notification payload: absent query-only
/// fields use their defaults so one wire type can drive both paths.
#[derive(Debug, Clone, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ActiveMediaInfo {
    #[serde(default)]
    pub started: String,
    #[serde(default)]
    pub launcher_id: String,
    #[serde(default)]
    pub system_id: String,
    #[serde(default)]
    pub system_name: String,
    #[serde(default)]
    pub media_path: String,
    #[serde(default)]
    pub media_name: String,
    /// Empty is Core's compatibility spelling for the primary slot.
    #[serde(default)]
    pub slot: String,
    #[serde(default)]
    pub playback_state: String,
    #[serde(default)]
    pub launcher_controls: Vec<String>,
    #[serde(default)]
    pub media_id: Option<i64>,
    #[serde(default)]
    pub relative_path: Option<String>,
    #[serde(default)]
    pub zap_script: String,
    /// How far into the track playback is, for launchers that can tell
    /// (native audio). `None` when Core does not report it.
    #[serde(default)]
    pub position_ms: Option<i64>,
    #[serde(default)]
    pub duration_ms: Option<i64>,
    /// A native audio track's own tags, when the file carries them.
    #[serde(default)]
    pub track: Option<TrackInfo>,
}

/// The background media slot: music that plays alongside a game.
pub const SLOT_BACKGROUND: &str = "background";

/// Whether `slot` names the background slot. Core also accepts `bg`.
pub fn is_background_slot(slot: &str) -> bool {
    slot.eq_ignore_ascii_case(SLOT_BACKGROUND) || slot.eq_ignore_ascii_case("bg")
}

/// Whether `slot` names the primary slot, where games run. Empty is
/// Core's compatibility spelling for it.
pub fn is_primary_slot(slot: &str) -> bool {
    slot.is_empty() || slot.eq_ignore_ascii_case(SLOT_PRIMARY)
}

/// The primary media slot, where games run and an album or audio CD
/// plays in place of one.
pub const SLOT_PRIMARY: &str = "primary";

/// Core's in-process audio player: music files, audio CD tracks and cue
/// sheets. It plays without taking the screen.
pub const NATIVE_AUDIO_LAUNCHER: &str = "native-audio";

/// The system Core files native audio under.
const AUDIO_SYSTEM: &str = "Audio";

/// Whether `media` is native audio: music that plays while the frontend
/// stays on screen. A `media.started` push carries no launcher, so one
/// on the Audio system without a launcher counts as well.
pub fn is_native_audio(media: &ActiveMediaInfo) -> bool {
    if media.launcher_id.is_empty() {
        return media.system_id.eq_ignore_ascii_case(AUDIO_SYSTEM);
    }
    media.launcher_id == NATIVE_AUDIO_LAUNCHER
}

/// How many bands a `media.levels` reading has: log-spaced from 40 Hz to
/// 16 kHz, lowest first.
pub const LEVEL_BANDS: usize = 16;

/// One slot's latest `media.levels` reading. Plain data, copied out of
/// the client's channel without allocating.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct SlotLevels {
    /// Bumped with each reading, so a reader can tell a new one from the
    /// last it saw. Zero is none since the connection opened.
    pub seq: u64,
    pub peak: f32,
    pub bands: [f32; LEVEL_BANDS],
}

/// The latest levels of both slots.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct MediaLevels {
    pub primary: SlotLevels,
    pub background: SlotLevels,
}

impl MediaLevels {
    /// The slot named `slot`; anything not background is primary.
    pub fn slot(&self, slot: &str) -> &SlotLevels {
        if is_background_slot(slot) {
            &self.background
        } else {
            &self.primary
        }
    }

    /// Fold one `media.levels` push in. Values are clamped to 0..1 and
    /// missing bands read as zero. Returns false, changing nothing, when
    /// the push names no known slot or carries no bands.
    pub fn apply(&mut self, params: &serde_json::Value) -> bool {
        let Some(slot) = params.get("slot").and_then(serde_json::Value::as_str) else {
            return false;
        };
        let target = if is_background_slot(slot) {
            &mut self.background
        } else if is_primary_slot(slot) {
            &mut self.primary
        } else {
            return false;
        };
        let Some(bands) = params.get("bands").and_then(serde_json::Value::as_array) else {
            return false;
        };
        for (i, band) in target.bands.iter_mut().enumerate() {
            *band = unit_level(bands.get(i));
        }
        target.peak = unit_level(params.get("peak"));
        target.seq = target.seq.wrapping_add(1).max(1);
        true
    }
}

/// A level off the wire, kept within 0..1; anything else is silence.
fn unit_level(value: Option<&serde_json::Value>) -> f32 {
    #[allow(
        clippy::cast_possible_truncation,
        reason = "a level is 0..1, and f32 holds it finely enough to draw"
    )]
    let value = value.and_then(serde_json::Value::as_f64).unwrap_or(0.0) as f32;
    if value.is_finite() {
        value.clamp(0.0, 1.0)
    } else {
        0.0
    }
}

/// `media.levels.subscribe`: turn the `media.levels` push on or off for
/// this connection.
#[derive(Debug, Clone, Copy, Default, Serialize)]
pub struct MediaLevelsSubscribeParams {
    pub enabled: bool,
}

/// A native audio track's tags, as Core read them from the file. Every
/// field is optional: most files carry only some of them.
#[derive(Debug, Clone, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct TrackInfo {
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub artist: String,
    #[serde(default)]
    pub album: String,
    #[serde(default)]
    pub album_artist: String,
    #[serde(default)]
    pub genre: String,
    #[serde(default)]
    pub year: Option<i32>,
    #[serde(default)]
    pub track_number: Option<i32>,
    #[serde(default)]
    pub track_total: Option<i32>,
    #[serde(default)]
    pub disc_number: Option<i32>,
    #[serde(default)]
    pub disc_total: Option<i32>,
    /// Core has cover art for the track (`media.active.image`).
    #[serde(default)]
    pub has_art: bool,
}

/// One item of an open playlist.
#[derive(Debug, Clone, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PlaylistItem {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub zap_script: String,
}

/// An open playlist, as `media` and `playlists.changed` report it.
#[derive(Debug, Clone, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PlaylistState {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub slot: String,
    /// `none`, `all` or `one`.
    #[serde(default)]
    pub repeat: String,
    #[serde(default)]
    pub items: Vec<PlaylistItem>,
    /// The current item, counted from 0.
    #[serde(default)]
    pub index: usize,
    #[serde(default)]
    pub total: usize,
    #[serde(default)]
    pub playing: bool,
    /// `None` from a Core that predates shuffling an open playlist.
    #[serde(default)]
    pub shuffle: Option<bool>,
}

/// The `playlists.changed` notification: every open playlist.
#[derive(Debug, Clone, Default, Deserialize, PartialEq, Eq)]
pub struct PlaylistsChanged {
    #[serde(default)]
    pub playlists: Vec<PlaylistState>,
}

/// `media.active`: one slot's active media.
#[derive(Debug, Clone, Default, Serialize)]
pub struct MediaActiveParams {
    pub slot: String,
}

/// `media.control`: a launcher control on one slot's media.
#[derive(Debug, Clone, Default, Serialize)]
pub struct MediaControlParams {
    pub action: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub slot: String,
    /// Core types control arguments as strings (`seconds: "10"`).
    #[serde(skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub args: BTreeMap<String, String>,
}

/// `playlists.update`: change an open playlist's order or repeat mode
/// without restarting the track.
#[derive(Debug, Clone, Default, Serialize)]
pub struct PlaylistsUpdateParams {
    pub slot: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shuffle: Option<bool>,
    /// `none`, `all` or `one`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub repeat: Option<String>,
}

/// `media.active.image`: the cover art of a slot's playing track.
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaActiveImageParams {
    pub slot: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_size: Option<u32>,
}

/// Response envelope for the `media` query. Carries both the database
/// build state (used for the first-run gate / status pill) and active
/// media (used for desktop launch lifecycle suspension).
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaResult {
    #[serde(default)]
    pub database: IndexingStatusResponse,
    #[serde(default)]
    pub active: Vec<ActiveMediaInfo>,
    #[serde(default)]
    pub playlists: Vec<PlaylistState>,
}

/// One scraper Core knows how to run. `id` is the value to pass to
/// `media.scrape.scraperId`; `name` is a human label; `supported_systems`
/// is the system-id allow-list — empty means "supports every indexed
/// system."
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScraperInfo {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub supported_systems: Vec<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct ScrapersResult {
    #[serde(default)]
    pub scrapers: Vec<ScraperInfo>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SystemDefault {
    pub system: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub launcher: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub before_exit: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SettingsResult {
    #[serde(default)]
    pub system_defaults: Vec<SystemDefault>,
    /// Play history upload consent. Core returns it only to local and admin
    /// clients, so its presence is also the capability to change it.
    #[serde(default)]
    pub playtime_sync_enabled: Option<bool>,
    /// The Zaparoo Online service Core links accounts against. Local and
    /// admin clients only.
    #[serde(default)]
    pub online_base_url: Option<String>,
    /// Whether a linked account may send this device remote commands. Local
    /// and admin clients only, like every other Online consent setting here.
    #[serde(default)]
    pub remote_control_enabled: Option<bool>,
    /// Whether this device's game list, favorites, likes and decks sync with
    /// a linked account.
    #[serde(default)]
    pub library_sync_enabled: Option<bool>,
    /// Whether this device uploads scheduled backups to a linked account.
    /// Scheduling itself still needs Zaparoo Warp; see `BackupStatusResponse`.
    #[serde(default)]
    pub backup_remote_enabled: Option<bool>,
    /// "daily", "weekly", or "manual".
    #[serde(default)]
    pub backup_remote_schedule: Option<String>,
    /// Auto Backup; unset in Core's config means on. `None` when Core
    /// predates it (v2.23.0).
    #[serde(default)]
    pub backup_remote_auto_backup: Option<bool>,
    /// The global launcher preference: launcher ids and groups, tried in
    /// order for every system. `None` when Core predates it (v2.21.0).
    #[serde(default)]
    pub launcher_preference: Option<Vec<String>>,
    /// Native audio's volume, 0 to 200. `None` when Core predates it.
    #[serde(default)]
    pub audio_music_volume: Option<i32>,
    /// Resume the last music when Core starts.
    #[serde(default)]
    pub audio_music_autoplay: Option<bool>,
    /// Pause background music while a game runs.
    #[serde(default)]
    pub audio_music_pause_on_launch: Option<bool>,
    /// Core's own debug log level, not the frontend's.
    #[serde(default)]
    pub debug_logging: Option<bool>,
    /// Whether Core sends crash reports.
    #[serde(default)]
    pub error_reporting: Option<bool>,
    /// Whether Core refuses unencrypted remote connections.
    #[serde(default)]
    pub encryption: Option<bool>,
    #[serde(default)]
    pub readers_auto_detect: Option<bool>,
    /// "tap" or "hold".
    #[serde(default)]
    pub readers_scan_mode: Option<String>,
    /// Seconds a removed token in hold mode waits before exiting the game.
    #[serde(default)]
    pub readers_scan_exit_delay: Option<f32>,
    #[serde(default)]
    pub readers_scan_ignore_systems: Option<Vec<String>>,
    #[serde(default)]
    pub readers_scan_ignore_on_connect: Option<bool>,
    #[serde(default)]
    pub readers_connect: Option<Vec<crate::readers_types::ReaderConnection>>,
    /// Per-driver overrides; a driver missing here runs on its defaults.
    #[serde(default)]
    pub readers_drivers: Option<Vec<crate::readers_types::DriverConfig>>,
    #[serde(default)]
    pub audio_scan_feedback: Option<bool>,
    #[serde(default)]
    pub launch_guard_enabled: Option<bool>,
    /// Seconds a staged token waits for confirmation; -1 waits forever.
    #[serde(default)]
    pub launch_guard_timeout: Option<f32>,
    /// Seconds before a second tap can confirm.
    #[serde(default)]
    pub launch_guard_delay: Option<f32>,
    #[serde(default)]
    pub launch_guard_require_confirm: Option<bool>,
    #[serde(default)]
    pub profiles_require_for_launch: Option<bool>,
    /// Which regions' versions a title launches and scrapes, in order.
    #[serde(default)]
    pub media_default_regions: Option<Vec<String>>,
    /// Which languages' versions a title launches and scrapes, in order.
    #[serde(default)]
    pub media_default_langs: Option<Vec<String>>,
}

/// `settings.auth.status`: whether Core holds a credential for a URL. No
/// token material ever comes back.
#[derive(Debug, Clone, Default, Deserialize, PartialEq, Eq)]
pub struct AuthStatusResult {
    #[serde(default)]
    pub linked: bool,
    /// Set when the request named `ScreenScraper`.
    #[serde(default)]
    pub screenscraper: Option<ScreenScraperStatus>,
}

/// What `settings.auth.status` says about `ScreenScraper` beside `linked`.
#[derive(Debug, Clone, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ScreenScraperStatus {
    /// This build of Core may use `ScreenScraper` at all.
    #[serde(default)]
    pub dev_credentials: bool,
}

/// `online.status`: whether this device is linked to an Online account and
/// the account features Online last reported for it. `features_checked_at`
/// is `None` until Core has had one successful answer from Online; an error
/// on a later check leaves the last answer in place.
#[derive(Debug, Clone, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct OnlineStatusResult {
    /// Required: an answer without it is an error, which changes nothing,
    /// where reading it as unlinked would revert a custom header logo.
    pub linked: bool,
    #[serde(default)]
    pub features: Vec<String>,
    #[serde(default)]
    pub features_checked_at: Option<String>,
}

/// A `settings.auth.link*` status. The code and URLs come only with the
/// link call's own answer and a local status poll; notifications omit them.
#[derive(Debug, Clone, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AuthLinkStatus {
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub user_code: String,
    #[serde(default)]
    pub verification_url: String,
    #[serde(default)]
    pub verification_url_complete: String,
    #[serde(default)]
    pub expires_at: String,
    #[serde(default)]
    pub error: String,
}

/// One category's current backup accounting: how much it holds, and
/// whether it is included at all (a device with nothing to back up for a
/// category still reports it, `enabled: false`).
#[derive(Debug, Clone, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct BackupCategoryStatus {
    #[serde(default)]
    pub files: i64,
    #[serde(default)]
    pub bytes: i64,
    #[serde(default)]
    pub enabled: bool,
}

/// One file or folder a backup pass could not collect, and why.
#[derive(Debug, Clone, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct BackupWarning {
    #[serde(default)]
    pub category: String,
    #[serde(default)]
    pub path: String,
    #[serde(default)]
    pub reason: String,
}

/// One of `BackupStatusResponse`'s two sides (local, remote): the same
/// shape either way, though a field only ever means something on one side
/// (`deviceName`/`linkedAt`/`availability` are remote-only; Core sends its
/// zero value on the other side rather than omitting the field).
#[derive(Debug, Clone, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct BackupStatusEntry {
    #[serde(default)]
    pub last_run_at: Option<String>,
    #[serde(default)]
    pub last_success_at: Option<String>,
    #[serde(default)]
    pub last_snapshot_created_at: Option<String>,
    #[serde(default)]
    pub availability_checked_at: Option<String>,
    #[serde(default)]
    pub device_name: Option<String>,
    #[serde(default)]
    pub linked_at: Option<String>,
    #[serde(default)]
    pub categories: HashMap<String, BackupCategoryStatus>,
    /// "daily", "weekly", or "manual"; meaningless on the local side.
    #[serde(default)]
    pub schedule: String,
    #[serde(default)]
    pub last_error: String,
    /// "available", "unavailable", or "" while Core is still checking
    /// (Zaparoo Warp); meaningless on the local side.
    #[serde(default)]
    pub availability: String,
    #[serde(default)]
    pub last_status: String,
    #[serde(default)]
    pub warnings: Vec<BackupWarning>,
    #[serde(default)]
    pub last_backup_size: i64,
    #[serde(default)]
    pub skipped_files: i64,
    #[serde(default)]
    pub linked: bool,
    #[serde(default)]
    pub enabled: bool,
    /// The most recent successful run found the account already held an
    /// identical snapshot: `lastSuccessAt` still advanced, nothing new was
    /// stored.
    #[serde(default)]
    pub last_run_no_changes: bool,
    /// Auto Backup: back up shortly after each game stops. Remote side
    /// only; `None` from a Core that predates it (v2.23.0).
    #[serde(default)]
    pub auto_backup: Option<bool>,
    /// The Online service's view of this device's backups. Remote side
    /// only; absent when unlinked or when the service did not say.
    #[serde(default)]
    pub protection: Option<BackupProtection>,
    /// The last scheduled backup that failed or was skipped, until a
    /// later one succeeds. Remote side only.
    #[serde(default)]
    pub last_attempt: Option<BackupAttempt>,
}

/// The Online service's protection state for this device.
#[derive(Debug, Clone, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct BackupProtection {
    /// "never", "removed", "failed", "stale", or "protected"; any other
    /// value is unknown.
    #[serde(default)]
    pub state: String,
    #[serde(default)]
    pub recovery_points: i64,
    #[serde(default)]
    pub last_success_at: Option<String>,
    #[serde(default)]
    pub last_verified_at: Option<String>,
}

/// A scheduled backup that ended without a snapshot.
#[derive(Debug, Clone, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct BackupAttempt {
    #[serde(default)]
    pub at: String,
    /// "failed" or "skipped".
    #[serde(default)]
    pub status: String,
    /// A short lowercase code such as `quota_exceeded` or `offline`.
    #[serde(default)]
    pub reason: String,
}

/// One local backup ZIP from `settings.backup.list`: metadata only.
#[derive(Debug, Clone, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct LocalBackupListItem {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub path: Option<String>,
    #[serde(default)]
    pub created_at: String,
    #[serde(default)]
    pub size: i64,
}

/// A local backup ZIP with its manifest, from `settings.backup.inspect`.
#[derive(Debug, Clone, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct LocalBackup {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub path: Option<String>,
    #[serde(default)]
    pub created_at: String,
    #[serde(default)]
    pub size: i64,
    /// "success", or "partial" when files were skipped.
    #[serde(default)]
    pub status: String,
    /// "valid" or "unchecked".
    #[serde(default)]
    pub integrity: String,
    #[serde(default)]
    pub categories: HashMap<String, BackupCategoryStatus>,
    #[serde(default)]
    pub warnings: Vec<BackupWarning>,
    #[serde(default)]
    pub error: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct BackupStatusResponse {
    #[serde(default)]
    pub active_since: Option<String>,
    #[serde(default)]
    pub active_operation: String,
    #[serde(default)]
    pub local: BackupStatusEntry,
    #[serde(default)]
    pub remote: BackupStatusEntry,
}

/// Identifies the account device that created a cloud snapshot. `current`
/// is relative to the device asking, so exactly one entry in a listing
/// (if any) ever has it set.
#[derive(Debug, Clone, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct BackupRemoteSourceDevice {
    #[serde(default)]
    pub platform: Option<String>,
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub linked: bool,
    #[serde(default)]
    pub current: bool,
}

/// One cloud snapshot's metadata, as the account's own catalog answers it
/// (listing) or as the snapshot a run just created/a restore just read
/// (`backup`/`restoredFrom` below).
#[derive(Debug, Clone, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct BackupRemoteInfo {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub created_at: String,
    #[serde(default)]
    pub core_version: Option<String>,
    #[serde(default)]
    pub platform: Option<String>,
    #[serde(default)]
    pub verified_at: Option<String>,
    #[serde(default)]
    pub restored_at: Option<String>,
    #[serde(default)]
    pub source_device: Option<BackupRemoteSourceDevice>,
    #[serde(default)]
    pub categories: HashMap<String, BackupCategorySummary>,
    #[serde(default)]
    pub size_bytes: i64,
    /// This snapshot was committed with a newer schema than this Core
    /// supports: it still lists, but refuses to restore.
    #[serde(default)]
    pub incompatible: bool,
}

/// A cloud snapshot's per-category footprint: just the accounting, since a
/// listed snapshot has nothing to enable or disable.
#[derive(Debug, Clone, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct BackupCategorySummary {
    #[serde(default)]
    pub files: i64,
    #[serde(default)]
    pub bytes: i64,
}

#[derive(Debug, Clone, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct BackupRemoteListResult {
    #[serde(default)]
    pub items: Vec<BackupRemoteInfo>,
    #[serde(default)]
    pub storage_used_bytes: i64,
    #[serde(default)]
    pub storage_quota_bytes: i64,
}

#[derive(Debug, Clone, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct BackupRemoteRunResult {
    #[serde(default)]
    pub backup: BackupRemoteInfo,
    #[serde(default)]
    pub warnings: Vec<BackupWarning>,
    #[serde(default)]
    pub uploaded_files: i64,
    #[serde(default)]
    pub deduped_files: i64,
    #[serde(default)]
    pub skipped_files: i64,
    #[serde(default)]
    pub uploaded_bytes: i64,
}

#[derive(Debug, Clone, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct BackupRemoteRestoreResult {
    #[serde(default)]
    pub restored_from: BackupRemoteInfo,
}

/// One remote operation Core already executed or attempted for the
/// account, newest-first play-by-play for the Remote activity page.
#[derive(Debug, Clone, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RemoteActivityEntry {
    #[serde(default)]
    pub created_at: String,
    #[serde(default)]
    pub operation_type: String,
    #[serde(default)]
    pub origin_kind: String,
    #[serde(default)]
    pub origin_key_name: String,
    #[serde(default)]
    pub state: String,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub error_code: String,
}

/// The remote operations poller's last observation: why this device is or
/// is not currently reachable for a linked account's commands. `state` is
/// one of unknown, disabled, unlinked, connecting, waiting,
/// unavailable, `credential_rejected`, or error.
#[derive(Debug, Clone, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RemoteStatusInfo {
    #[serde(default)]
    pub state: String,
    #[serde(default)]
    pub last_contact_at: String,
    #[serde(default)]
    pub last_error_code: String,
}

#[derive(Debug, Clone, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RemoteActivityResult {
    #[serde(default)]
    pub status: RemoteStatusInfo,
    #[serde(default)]
    pub entries: Vec<RemoteActivityEntry>,
}

#[derive(Debug, Clone, Default, Deserialize, PartialEq, Eq)]
pub struct LogDownloadResult {
    #[serde(default)]
    pub filename: String,
    #[serde(default)]
    pub size: u64,
    #[serde(default)]
    pub content: String,
}

#[derive(Debug, Clone, Default, Deserialize, PartialEq, Eq)]
pub struct HealthResult {
    #[serde(default)]
    pub status: String,
}

#[derive(Debug, Clone, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct TokenInfo {
    #[serde(default, rename = "type")]
    pub token_type: String,
    #[serde(default)]
    pub uid: String,
    #[serde(default)]
    pub text: String,
    #[serde(default)]
    pub data: String,
    #[serde(default)]
    pub scan_time: String,
    #[serde(default)]
    pub reader_id: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize, PartialEq, Eq)]
pub struct TokensResult {
    #[serde(default)]
    pub active: Vec<TokenInfo>,
    #[serde(default)]
    pub last: Option<TokenInfo>,
}

#[derive(Debug, Clone, Default, Deserialize, PartialEq, Eq)]
pub struct LaunchEntry {
    #[serde(default, rename = "type")]
    pub token_type: String,
    #[serde(default)]
    pub uid: String,
    #[serde(default)]
    pub text: String,
    #[serde(default)]
    pub data: String,
    #[serde(default)]
    pub success: bool,
    #[serde(default)]
    pub time: String,
}

#[derive(Debug, Clone, Default, Deserialize, PartialEq, Eq)]
pub struct TokensHistoryResult {
    #[serde(default)]
    pub entries: Vec<LaunchEntry>,
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateSettingsParams {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub system_defaults: Option<Vec<SystemDefault>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub playtime_sync_enabled: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub remote_control_enabled: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub library_sync_enabled: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub backup_remote_enabled: Option<bool>,
    /// "daily", "weekly", or "manual"; Core rejects any other value.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub backup_remote_schedule: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub backup_remote_auto_backup: Option<bool>,
    /// Replaces the whole global launcher preference; an empty list clears
    /// it. Core refuses an entry that names no launcher or group unless the
    /// stored list already holds it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub launcher_preference: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub audio_music_volume: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub audio_music_autoplay: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub audio_music_pause_on_launch: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub debug_logging: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error_reporting: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub encryption: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub readers_auto_detect: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub readers_scan_mode: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub readers_scan_exit_delay: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub readers_scan_ignore_systems: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub readers_scan_ignore_on_connect: Option<bool>,
    /// Replaces the whole manual connection list.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub readers_connect: Option<Vec<crate::readers_types::ReaderConnection>>,
    /// Replaces the whole driver list.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub readers_drivers: Option<Vec<crate::readers_types::DriverConfig>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub audio_scan_feedback: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub launch_guard_enabled: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub launch_guard_timeout: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub launch_guard_delay: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub launch_guard_require_confirm: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub profiles_require_for_launch: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub media_default_regions: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub media_default_langs: Option<Vec<String>>,
}

#[derive(Debug, Clone, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct LauncherInfo {
    #[serde(default)]
    pub id: String,
    /// What to show the launcher by; empty from Core builds without it.
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub system_id: String,
    #[serde(default)]
    pub system_name: String,
    #[serde(default)]
    pub groups: Vec<String>,
    /// Whether this launcher's runtime dependencies are currently satisfied.
    /// Required on the wire; defaults to `false` (fail closed) if an older
    /// fixture or Core build omits it.
    #[serde(default)]
    pub available: bool,
    /// Why `available` is `false`. Plain English from Core, not a stable,
    /// localizable contract (same status as an error's `message`): show it
    /// only as a last resort, never as the primary reason wording.
    #[serde(default)]
    pub availability_reason: Option<String>,
    /// Whether the platform looked for this launcher and found it installed.
    /// `None` means the platform never checks (unknown, not "missing").
    #[serde(default)]
    pub detected: Option<bool>,
    /// Why `available` is `false`, as one of Core's launch failure reasons.
    #[serde(default)]
    pub availability_code: Option<String>,
    /// Whether the global launcher preference picks this launcher for its
    /// system when the system has no default of its own.
    #[serde(default)]
    pub preferred: bool,
    /// `None` when Core does not know what it runs, when that depends on the
    /// game, and while the launcher is unavailable.
    #[serde(default)]
    pub runs: Option<LauncherRuns>,
    /// The official page to get the launcher's app from, for an app the
    /// user installs themselves.
    #[serde(default)]
    pub download_url: Option<String>,
}

impl LauncherInfo {
    /// What to show the launcher by.
    pub fn display_name(&self) -> &str {
        shown_name(&self.name, &self.id)
    }

    /// Whether Core says the launcher, or the core it loads, is not
    /// installed, rather than unavailable for some other reason.
    pub fn not_installed(&self) -> bool {
        self.detected == Some(false)
            || matches!(
                self.availability_code.as_deref(),
                Some(
                    "launcher_not_installed"
                        | "launcher_component_missing"
                        | "launcher_plugin_missing"
                )
            )
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LaunchersResult {
    #[serde(default)]
    pub launchers: Vec<LauncherInfo>,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct RunParams {
    pub text: String,
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReadersWriteParams {
    pub text: String,
    /// The reader to write with; Core picks one when absent.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reader_id: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SystemsParams {
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub all: Option<bool>,
    /// Count each system's media with a cover too. Core reads the whole
    /// library for it.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub covers: bool,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct SystemsResult {
    pub systems: Vec<SystemInfo>,
}

#[derive(Debug, Clone, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ReaderInfo {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub reader_id: String,
    #[serde(default)]
    pub driver: String,
    #[serde(default)]
    pub info: String,
    #[serde(default)]
    pub connected: bool,
    #[serde(default)]
    pub capabilities: Vec<String>,
    /// The port or address the reader is on.
    #[serde(default)]
    pub path: String,
    /// "auto" for a detected reader, "connect" for a manual connection.
    #[serde(default)]
    pub source: String,
    /// Why a configured connection is not connected.
    #[serde(default)]
    pub error: Option<String>,
    /// "tap" or "hold".
    #[serde(default)]
    pub scan_mode: String,
    /// The token resting on the reader. Absent when it is empty, when it
    /// cannot tell, and from a Core that does not say.
    #[serde(default)]
    pub token: Option<RestingToken>,
}

/// A token that is on a reader now.
#[derive(Debug, Clone, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RestingToken {
    #[serde(default)]
    pub uid: String,
}

impl ReaderInfo {
    pub fn is_nfc_reader(&self) -> bool {
        if !self.connected {
            return false;
        }
        let driver = self.driver.to_lowercase();
        let info = self.info.to_lowercase();
        let has_nfc_capability = self
            .capabilities
            .iter()
            .any(|capability| capability.eq_ignore_ascii_case("nfc"));
        has_nfc_capability
            || driver.contains("pn532")
            || driver.contains("acr122")
            || driver.contains("rc522")
            || info.contains("pn532")
            || info.contains("acr122")
            || info.contains("rc522")
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct ReadersResult {
    #[serde(default)]
    pub readers: Vec<ReaderInfo>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct VersionResult {
    #[serde(default)]
    pub version: String,
    #[serde(default)]
    pub platform: String,
    /// The name Core announces itself by on the network.
    #[serde(default, rename = "networkName")]
    pub network_name: String,
}

/// `clients.pair.start`: the PIN to read out and Core's own deadline for
/// it, in whole seconds since the Unix epoch.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PairStartResult {
    #[serde(default)]
    pub pin: String,
    #[serde(default)]
    pub expires_at: i64,
}

#[cfg(test)]
mod tests {
    #![allow(
        clippy::expect_used,
        clippy::unwrap_used,
        clippy::panic,
        reason = "tests should fail-fast on unexpected errors"
    )]

    #[test]
    fn a_levels_push_lands_on_its_slot_clamped() {
        let mut levels = super::MediaLevels::default();
        let mut bands = vec![0.5; 15];
        bands[0] = 1.5;
        bands[1] = -0.2;
        assert!(levels.apply(&serde_json::json!({
            "slot": "primary", "peak": 0.75, "bands": bands
        })));
        assert_eq!(levels.primary.seq, 1);
        assert!((levels.primary.peak - 0.75).abs() < f32::EPSILON);
        assert!((levels.primary.bands[0] - 1.0).abs() < f32::EPSILON);
        assert!(levels.primary.bands[1].abs() < f32::EPSILON);
        assert!((levels.primary.bands[2] - 0.5).abs() < f32::EPSILON);
        assert!(
            levels.primary.bands[15].abs() < f32::EPSILON,
            "a missing band is silence"
        );
        assert_eq!(levels.background, super::SlotLevels::default());
        assert!(levels.apply(&serde_json::json!({
            "slot": "background", "peak": 0.1, "bands": [0.2]
        })));
        assert_eq!(levels.background.seq, 1);
        assert_eq!(levels.slot("bg").seq, 1);
        assert_eq!(levels.slot("").seq, 1);
        assert!(!levels.apply(&serde_json::json!({ "slot": "other", "bands": [] })));
        assert!(!levels.apply(&serde_json::json!({ "slot": "primary" })));
        assert_eq!(levels.primary.seq, 1, "a bad push changes nothing");
    }

    #[test]
    fn native_audio_is_told_by_launcher_or_the_audio_system() {
        let media = |launcher: &str, system: &str| super::ActiveMediaInfo {
            launcher_id: launcher.to_string(),
            system_id: system.to_string(),
            ..super::ActiveMediaInfo::default()
        };
        assert!(super::is_native_audio(&media("native-audio", "Audio")));
        assert!(super::is_native_audio(&media("", "Audio")));
        assert!(!super::is_native_audio(&media("PSXCDPlayer", "Audio")));
        assert!(!super::is_native_audio(&media("", "PSX")));
        assert!(!super::is_native_audio(&media("Steam", "PC")));
    }

    #[test]
    fn similar_games_carry_their_reasons() {
        let result: super::MediaSimilarResult = serde_json::from_value(serde_json::json!({
            "results": [{
                "mediaId": 4,
                "name": "Contra III",
                "path": "SNES/Contra III.sfc",
                "zapScript": "",
                "system": { "id": "SNES", "name": "SNES", "category": "Console" },
                "reasons": [
                    { "code": "series", "tags": [{ "type": "series", "tag": "contra" }] },
                    { "code": "decade" }
                ]
            }]
        }))
        .unwrap();
        let game = &result.results[0];
        assert_eq!(game.media.name, "Contra III");
        assert_eq!(game.media.media_id, Some(4));
        assert_eq!(game.reasons[0].code, "series");
        assert_eq!(game.reasons[0].tags.len(), 1);
        assert!(game.reasons[1].tags.is_empty());
        assert!(game.signal.is_none() && game.seed.is_none());

        let params = serde_json::to_value(super::MediaSimilarParams {
            media_id: Some(4),
            max_results: Some(20),
            ..Default::default()
        })
        .unwrap();
        assert_eq!(
            params,
            serde_json::json!({ "mediaId": 4, "maxResults": 20 })
        );
    }

    #[test]
    fn recommended_queue_is_the_queue_section() {
        let result: super::MediaRecommendedResult = serde_json::from_value(serde_json::json!({
            "sections": [
                { "kind": "seed", "items": [{ "name": "Other", "path": "a" }] },
                { "kind": "queue", "items": [{
                    "name": "Gradius",
                    "path": "NES/Gradius.nes",
                    "reasons": [],
                    "signal": "played",
                    "seed": { "name": "Contra", "path": "NES/Contra.nes" }
                }] }
            ]
        }))
        .unwrap();
        let queue = result.queue();
        assert_eq!(queue.len(), 1);
        assert_eq!(queue[0].signal.as_deref(), Some("played"));
        assert_eq!(
            queue[0].seed.as_ref().map(|s| s.name.as_str()),
            Some("Contra")
        );
        assert!(super::MediaRecommendedResult::default().queue().is_empty());

        let params = serde_json::to_value(super::MediaRecommendedParams {
            max_results: Some(30),
            layout: Some("queue".into()),
        })
        .unwrap();
        assert_eq!(
            params,
            serde_json::json!({ "maxResults": 30, "layout": "queue" })
        );
    }

    #[test]
    fn online_status_requires_linked() {
        assert!(serde_json::from_value::<super::OnlineStatusResult>(
            serde_json::json!({ "features": [], "featuresCheckedAt": null })
        )
        .is_err());
        let status: super::OnlineStatusResult =
            serde_json::from_value(serde_json::json!({ "linked": false })).unwrap();
        assert!(!status.linked);
    }

    use super::{
        merged_root_view, BrowseEntry, HealthResult, IndexingStatusResponse, LauncherInfo,
        LaunchersResult, LogDownloadResult, MediaBrowseIndexParams, MediaBrowseIndexResult,
        MediaBrowseParams, MediaBrowseResult, MediaHistoryEntry, MediaHistoryLatestResult,
        MediaHistoryParams, MediaHistoryResult, MediaImageParams, MediaImageResult,
        MediaImageSource, MediaIndexParams, MediaItem, MediaLookupParams, MediaLookupResult,
        MediaMetaParams, MediaMetaResult, MediaMetaUpdateParams, MediaMetaUpdatePatch, MediaResult,
        MediaScrapeParams, MediaScrapeScope, MediaSearchParams, MediaSearchResult,
        MediaVersionsParams, MediaVersionsResult, ReaderInfo, ReadersResult, ScrapersResult,
        ScrapingStatusResponse, SettingsResult, SystemDefault, SystemsParams, SystemsResult,
        TagInfo, TokensHistoryResult, TokensResult, UpdateSettingsParams, VersionResult,
        MEDIA_IMAGE_DELIVERY_LOCAL_PATH,
    };

    #[test]
    fn launcher_preference_is_absent_on_an_older_core_and_round_trips() {
        let old: SettingsResult = serde_json::from_str(r#"{"systemDefaults":[]}"#).unwrap();
        assert_eq!(old.launcher_preference, None);
        let empty: SettingsResult = serde_json::from_str(r#"{"launcherPreference":[]}"#).unwrap();
        assert_eq!(empty.launcher_preference, Some(Vec::new()));
        let set: SettingsResult =
            serde_json::from_str(r#"{"launcherPreference":["RetroAchievements","RANES"]}"#)
                .unwrap();
        assert_eq!(
            set.launcher_preference,
            Some(vec!["RetroAchievements".to_string(), "RANES".to_string()])
        );

        let clear = UpdateSettingsParams {
            launcher_preference: Some(Vec::new()),
            ..UpdateSettingsParams::default()
        };
        assert_eq!(
            serde_json::to_string(&clear).unwrap(),
            r#"{"launcherPreference":[]}"#
        );
        assert_eq!(
            serde_json::to_string(&UpdateSettingsParams::default()).unwrap(),
            "{}"
        );
    }

    #[test]
    fn is_folder_accepts_directory_and_root() {
        let directory = BrowseEntry {
            entry_type: "directory".into(),
            ..BrowseEntry::default()
        };
        let root = BrowseEntry {
            entry_type: "root".into(),
            ..BrowseEntry::default()
        };
        let media = BrowseEntry {
            entry_type: "media".into(),
            ..BrowseEntry::default()
        };
        assert!(directory.is_folder());
        assert!(root.is_folder());
        assert!(!media.is_folder());
    }

    #[test]
    fn is_folder_unknown_type_is_false() {
        for entry_type in ["", "folder", "file", "symlink", "archive", "DIRECTORY"] {
            let entry = BrowseEntry {
                entry_type: entry_type.into(),
                ..BrowseEntry::default()
            };
            assert!(
                !entry.is_folder(),
                "entry_type={entry_type:?} should not be classified as folder"
            );
        }
    }

    #[test]
    fn systems_result_deserialises_camelcase_payload() {
        let json =
            r#"{"systems":[{"id":"NES","name":"Nintendo","category":"Consoles","mediaCount":42}]}"#;
        let result: SystemsResult = serde_json::from_str(json).expect("parse");
        assert_eq!(result.systems.len(), 1);
        assert_eq!(result.systems[0].id, "NES");
        assert_eq!(result.systems[0].category, "Consoles");
        assert_eq!(result.systems[0].media_count, Some(42));
    }

    #[test]
    fn systems_params_omit_defaults_and_serialize_scope() {
        assert_eq!(
            serde_json::to_value(SystemsParams::default()).expect("serialize"),
            serde_json::json!({}),
        );
        assert_eq!(
            serde_json::to_value(SystemsParams {
                tags: vec!["user:favorite".into()],
                all: Some(true),
                covers: false,
            })
            .expect("serialize"),
            serde_json::json!({"tags": ["user:favorite"], "all": true}),
        );
    }

    #[test]
    fn system_info_category_and_count_default_when_missing() {
        let json = r#"{"systems":[{"id":"x","name":"X"}]}"#;
        let result: SystemsResult = serde_json::from_str(json).expect("parse");
        assert_eq!(result.systems[0].category, "");
        assert_eq!(result.systems[0].media_count, None);
    }

    #[test]
    fn system_info_parses_zap_script_for_launchables() {
        let json = r#"{"systems":[
            {"id":"NES","name":"Nintendo","category":"Console"},
            {"id":"abc","name":"Chess","category":"Other","zapScript":"zaparoo://abc/Chess"}
        ]}"#;
        let result: SystemsResult = serde_json::from_str(json).expect("parse");
        // Normal system: no zapScript on the wire -> empty.
        assert_eq!(result.systems[0].zap_script, "");
        // Launchable virtual system carries its launch URI.
        assert_eq!(result.systems[1].zap_script, "zaparoo://abc/Chess");
    }

    #[test]
    fn media_search_result_parses_nested_pagination() {
        let json = r#"{
            "results": [
                {
                    "name":"Game","path":"/p","zapScript":"s",
                    "system":{"id":"NES","name":"Nintendo","category":"Console","manufacturer":"Nintendo"},
                    "tags":[],
                    "relativePath":"smb.nes"
                }
            ],
            "total": -1,
            "pagination": {
                "hasNextPage": true,
                "pageSize": 100,
                "nextCursor": "abc"
            }
        }"#;
        let result: MediaSearchResult = serde_json::from_str(json).expect("parse");
        assert_eq!(result.results.len(), 1);
        assert!(result.has_next_page());
        assert_eq!(result.next_cursor().as_deref(), Some("abc"));
        let pagination = result.pagination.as_ref().expect("pagination");
        assert_eq!(pagination.page_size, 100);
        assert_eq!(pagination.next_cursor.as_deref(), Some("abc"));
        // Core sends -1 when total is unknown/unbounded; the field is
        // signed so the sentinel survives round-trip.
        assert_eq!(result.total, -1);
        let item = &result.results[0];
        assert_eq!(item.system.id, "NES");
        assert_eq!(item.system.name, "Nintendo");
        assert_eq!(item.system.category, "Console");
        assert_eq!(item.system.manufacturer.as_deref(), Some("Nintendo"));
        assert!(item.system.release_date.is_none());
        assert_eq!(item.relative_path.as_deref(), Some("smb.nes"));
        assert_eq!(item.zap_script, "s");
    }

    #[test]
    fn media_search_result_defaults_pagination_when_missing() {
        let json = r#"{"results":[]}"#;
        let result: MediaSearchResult = serde_json::from_str(json).expect("parse");
        assert!(!result.has_next_page());
        assert!(result.next_cursor().is_none());
        assert!(result.pagination.is_none());
        assert_eq!(result.total, 0);
    }

    #[test]
    fn media_search_item_defaults_tags_when_missing() {
        let json =
            r#"{"results":[{"name":"G","path":"/p","zapScript":"s","system":{"id":"NES"}}]}"#;
        let result: MediaSearchResult = serde_json::from_str(json).expect("parse");
        assert!(result.results[0].tags.is_empty());
        assert!(result.results[0].disambiguating_tags.is_empty());
        assert!(result.results[0].relative_path.is_none());
    }

    #[test]
    fn media_search_item_parses_disambiguating_tags() {
        let json = r#"{"results":[{
            "name":"Sonic","path":"/p","zapScript":"s","system":{"id":"Genesis"},
            "tags":[{"tag":"us","type":"region"},{"tag":"1","type":"disc"}],
            "disambiguatingTags":[{"tag":"us","type":"region"},{"tag":"1","type":"disc"}]
        }]}"#;
        let result: MediaSearchResult = serde_json::from_str(json).expect("parse");
        let item = &result.results[0];
        assert_eq!(item.disambiguating_tags.len(), 2);
        assert_eq!(item.disambiguating_tags[0].tag, "us");
        assert_eq!(item.disambiguating_tags[0].tag_type, "region");
        assert_eq!(item.disambiguating_tags[1].tag_type, "disc");
    }

    #[test]
    fn browse_entry_parses_disambiguating_tags() {
        let json = r#"{
            "name":"Sonic","path":"/p","type":"media",
            "disambiguatingTags":[{"tag":"eu","type":"region"}]
        }"#;
        let entry: BrowseEntry = serde_json::from_str(json).expect("parse");
        assert_eq!(entry.disambiguating_tags.len(), 1);
        assert_eq!(entry.disambiguating_tags[0].tag, "eu");
        assert_eq!(entry.disambiguating_tags[0].tag_type, "region");
    }

    #[test]
    fn media_search_params_omits_unset_fields() {
        let params = MediaSearchParams::default();
        let json = serde_json::to_value(&params).expect("serialise");
        let object = json.as_object().expect("object");
        assert!(object.is_empty(), "expected empty object, got {object:?}");
    }

    #[test]
    fn media_search_params_serialises_full_surface() {
        let params = MediaSearchParams {
            query: Some("mario".into()),
            systems: vec!["SNES".into()],
            max_results: Some(50),
            cursor: Some("opaque".into()),
            tags: vec!["region:usa".into()],
            letter: Some("M".into()),
            sort: Some("name-asc".into()),
            path_prefix: Some("/roms/SNES/RPG".into()),
            include_hidden: Some(true),
            group_by: Some("title".into()),
            title_id: Some(42),
            untagged: vec!["genre".into()],
        };
        let json = serde_json::to_value(&params).expect("serialise");
        let object = json.as_object().expect("object");
        assert_eq!(object.get("query").and_then(|v| v.as_str()), Some("mario"));
        assert_eq!(
            object
                .get("untagged")
                .and_then(|v| v.as_array())
                .map(Vec::len),
            Some(1)
        );
        assert_eq!(
            object
                .get("includeHidden")
                .and_then(serde_json::Value::as_bool),
            Some(true)
        );
        assert_eq!(
            object.get("maxResults").and_then(serde_json::Value::as_u64),
            Some(50)
        );
        assert_eq!(
            object.get("cursor").and_then(|v| v.as_str()),
            Some("opaque")
        );
        assert_eq!(object.get("letter").and_then(|v| v.as_str()), Some("M"));
        assert_eq!(
            object.get("sort").and_then(|v| v.as_str()),
            Some("name-asc")
        );
        assert_eq!(
            object.get("tags").and_then(|v| v.as_array()).map(Vec::len),
            Some(1)
        );
        assert_eq!(
            object.get("pathPrefix").and_then(|v| v.as_str()),
            Some("/roms/SNES/RPG")
        );
        assert_eq!(
            object.get("groupBy").and_then(|v| v.as_str()),
            Some("title")
        );
        assert_eq!(
            object.get("titleId").and_then(serde_json::Value::as_i64),
            Some(42)
        );
        assert!(!object.contains_key("fuzzySystem"));
    }

    #[test]
    fn a_grouped_search_result_carries_its_title_and_version_count() {
        let item: MediaItem = serde_json::from_value(serde_json::json!({
            "name": "Super Mario World",
            "path": "/roms/SNES/Super Mario World (USA).sfc",
            "titleId": 7,
            "versionCount": 3,
        }))
        .expect("grouped row");
        assert_eq!(item.title_id, Some(7));
        assert_eq!(item.version_count, Some(3));
        let flat: MediaItem =
            serde_json::from_value(serde_json::json!({ "name": "A", "path": "/a" }))
                .expect("flat row");
        assert_eq!((flat.title_id, flat.version_count), (None, None));
    }

    #[test]
    fn a_browse_entry_carries_its_version_count() {
        let entry: BrowseEntry = serde_json::from_value(serde_json::json!({
            "name": "Contra",
            "path": "/g/NES/Contra (USA).nes",
            "type": "media",
            "versionCount": 2,
        }))
        .expect("entry");
        assert_eq!(entry.version_count, Some(2));
        let older: BrowseEntry =
            serde_json::from_value(serde_json::json!({ "name": "A", "path": "/a" }))
                .expect("older entry");
        assert_eq!(older.version_count, None);
    }

    #[test]
    fn media_versions_names_the_media_and_reads_the_list() {
        let params = MediaVersionsParams {
            media_id: Some(456),
            max_results: Some(1),
            ..MediaVersionsParams::default()
        };
        assert_eq!(
            serde_json::to_value(params).expect("params"),
            serde_json::json!({ "mediaId": 456, "maxResults": 1 })
        );
        let result: MediaVersionsResult = serde_json::from_value(serde_json::json!({
            "versions": [
                {
                    "reason": "title",
                    "current": true,
                    "mediaId": 456,
                    "name": "Contra",
                    "path": "/g/NES/Contra (USA).nes",
                    "zapScript": "@NES/Contra (region:us)",
                    "system": { "id": "NES", "name": "NES", "category": "Console" },
                    "tags": [{ "tag": "us", "type": "region" }],
                    "disambiguatingTags": [{ "tag": "us", "type": "region" }],
                },
                {
                    "reason": "link",
                    "sources": ["gamedatabase-id"],
                    "mediaId": 457,
                    "name": "Probotector",
                    "path": "/g/NES/Probotector (Europe).nes",
                    "zapScript": "@NES/Probotector",
                    "tags": [],
                },
            ],
            "total": 2,
            "pagination": { "hasNextPage": false, "pageSize": 100 },
        }))
        .expect("result");
        assert_eq!(result.total, 2);
        assert!(result.versions[0].current);
        assert_eq!(result.versions[1].reason, "link");
        assert_eq!(result.versions[1].media.name, "Probotector");
        assert!(!result.versions[1].current);
    }

    #[test]
    fn readers_result_deserialises_current_shape() {
        let json = r#"{
            "readers": [
                {
                    "id": "/dev/ttyUSB0",
                    "readerId": "pn532-ujqixjv6",
                    "driver": "pn532",
                    "info": "PN532 (1-2.3.1)",
                    "capabilities": ["read", "write"],
                    "connected": true
                }
            ]
        }"#;
        let result: ReadersResult = serde_json::from_str(json).expect("parse");
        assert_eq!(result.readers.len(), 1);
        assert_eq!(result.readers[0].id, "/dev/ttyUSB0");
        assert_eq!(result.readers[0].reader_id, "pn532-ujqixjv6");
        assert!(result.readers[0].is_nfc_reader());
    }

    #[test]
    fn nfc_reader_detection_requires_connection() {
        let connected = ReaderInfo {
            driver: "acr122usb".into(),
            connected: true,
            ..ReaderInfo::default()
        };
        let disconnected = ReaderInfo {
            driver: "pn532".into(),
            connected: false,
            ..ReaderInfo::default()
        };
        assert!(connected.is_nfc_reader());
        assert!(!disconnected.is_nfc_reader());
    }

    #[test]
    fn media_browse_result_parses_envelope_and_pagination() {
        let json = r#"{
            "path": "/games",
            "entries": [
                {"name":"NES","path":"/games/NES","type":"directory","fileCount":42},
                {"name":"SMB","path":"/games/NES/smb.nes","type":"media","systemId":"NES","zapScript":"@NES/smb","relativePath":"NES/smb.nes","description":"A platformer."}
            ],
            "totalFiles": 150,
            "totalDirs": 7,
            "pagination": {"hasNextPage": true, "pageSize": 100, "nextCursor": "x"}
        }"#;
        let result: MediaBrowseResult = serde_json::from_str(json).expect("parse");
        assert_eq!(result.path, "/games");
        assert_eq!(result.entries.len(), 2);
        assert!(result.entries[0].is_folder());
        assert!(!result.entries[1].is_folder());
        assert_eq!(result.entries[1].system_id, "NES");
        assert_eq!(result.entries[1].relative_path, "NES/smb.nes");
        assert_eq!(result.entries[1].description, "A platformer.");
        assert_eq!(result.total_files, 150);
        assert_eq!(result.total_dirs, Some(7));
        let pagination = result.pagination.expect("pagination present");
        assert!(pagination.has_next_page);
        assert_eq!(pagination.next_cursor.as_deref(), Some("x"));
    }

    #[test]
    fn media_browse_result_total_dirs_preserves_absence() {
        // Legacy Core (pre-dir-pagination) omits totalDirs; it must preserve
        // absence rather than failing to deserialize or collapsing to zero.
        let json = r#"{"path":"/games","entries":[],"totalFiles":0}"#;
        let result: MediaBrowseResult = serde_json::from_str(json).expect("parse");
        assert_eq!(result.total_dirs, None);
    }

    #[test]
    fn media_browse_index_result_parses_scheme_and_groups() {
        let json = r##"{
            "scheme": "latin",
            "totalFiles": 150,
            "groups": [
                {"key":"#","label":"#","count":3,"cursor":"","offset":0},
                {"key":"A","label":"A","count":12,"cursor":"opaqueA","offset":10}
            ]
        }"##;
        let result: MediaBrowseIndexResult = serde_json::from_str(json).expect("parse");
        assert_eq!(result.scheme, "latin");
        assert_eq!(result.total_files, 150);
        assert_eq!(result.groups.len(), 2);
        // The list-leading bucket has an empty cursor (browse from the top).
        assert_eq!(result.groups[0].key, "#");
        assert_eq!(result.groups[0].cursor, "");
        assert_eq!(result.groups[0].offset, 0);
        assert_eq!(result.groups[1].key, "A");
        assert_eq!(result.groups[1].count, 12);
        assert_eq!(result.groups[1].cursor, "opaqueA");
        assert_eq!(result.groups[1].offset, 10);
    }

    #[test]
    fn media_browse_index_params_systems_only_omits_path_and_sort() {
        let params = MediaBrowseIndexParams {
            systems: vec!["SNES".into()],
            ..MediaBrowseIndexParams::default()
        };
        let json = serde_json::to_value(&params).expect("serialise");
        let object = json.as_object().expect("object");
        assert!(!object.contains_key("path"));
        assert!(!object.contains_key("sort"));
        assert!(!object.contains_key("tags"));
        assert_eq!(
            object
                .get("systems")
                .and_then(|v| v.as_array())
                .map(Vec::len),
            Some(1)
        );
    }

    #[test]
    fn media_browse_index_params_serialises_tag_scope() {
        let params = MediaBrowseIndexParams {
            path: "/roms/SNES".into(),
            systems: vec!["SNES".into()],
            tags: vec!["user:favorite".into()],
            sort: None,
            root_view: None,
            include_hidden: Some(false),
            recursive: false,
        };
        let json = serde_json::to_value(&params).expect("serialise");
        let object = json.as_object().expect("object");
        assert_eq!(
            object
                .get("tags")
                .and_then(|value| value.as_array())
                .map(Vec::len),
            Some(1)
        );
        assert_eq!(
            object
                .get("tags")
                .and_then(|value| value.get(0))
                .and_then(|value| value.as_str()),
            Some("user:favorite")
        );
    }

    #[test]
    fn recursive_is_sent_only_when_asked_for() {
        for recursive in [false, true] {
            let browse = MediaBrowseParams {
                recursive,
                ..MediaBrowseParams::default()
            };
            let index = MediaBrowseIndexParams {
                recursive,
                ..MediaBrowseIndexParams::default()
            };
            for json in [
                serde_json::to_value(&browse).expect("serialise"),
                serde_json::to_value(&index).expect("serialise"),
            ] {
                let sent = json.get("recursive").and_then(serde_json::Value::as_bool);
                assert_eq!(sent, recursive.then_some(true));
            }
        }
    }

    #[test]
    fn media_browse_params_systems_only_omits_path_and_cursor() {
        let params = MediaBrowseParams {
            systems: vec!["SNES".into()],
            max_results: Some(100),
            ..MediaBrowseParams::default()
        };
        let json = serde_json::to_value(&params).expect("serialise");
        let object = json.as_object().expect("object");
        assert!(!object.contains_key("path"));
        assert!(!object.contains_key("cursor"));
        assert_eq!(
            object
                .get("systems")
                .and_then(|v| v.as_array())
                .map(Vec::len),
            Some(1)
        );
        assert_eq!(
            object.get("maxResults").and_then(serde_json::Value::as_u64),
            Some(100)
        );
    }

    #[test]
    fn media_browse_params_path_systems_cursor_round_trip() {
        let params = MediaBrowseParams {
            path: "/roms/SNES".into(),
            systems: vec!["SNES".into()],
            max_results: Some(100),
            cursor: Some("opaque".into()),
            offset: None,
            anchor_path: None,
            tags: vec!["user:favorite".into()],
            letter: Some("M".into()),
            sort: Some("name-asc".into()),
            root_view: None,
            include_hidden: Some(true),
            live: false,
            recursive: false,
        };
        let json = serde_json::to_value(&params).expect("serialise");
        let object = json.as_object().expect("object");
        assert_eq!(
            object.get("path").and_then(|v| v.as_str()),
            Some("/roms/SNES")
        );
        assert_eq!(
            object.get("cursor").and_then(|v| v.as_str()),
            Some("opaque")
        );
        assert_eq!(object.get("letter").and_then(|v| v.as_str()), Some("M"));
        assert_eq!(
            object.get("tags").and_then(|v| v.as_array()).map(Vec::len),
            Some(1)
        );
        assert_eq!(
            object.get("sort").and_then(|v| v.as_str()),
            Some("name-asc")
        );
        assert_eq!(
            object
                .get("systems")
                .and_then(|v| v.as_array())
                .map(Vec::len),
            Some(1)
        );
        assert!(!object.contains_key("fuzzySystem"));
        assert_eq!(
            object
                .get("includeHidden")
                .and_then(serde_json::Value::as_bool),
            Some(true)
        );
    }

    #[test]
    fn browse_and_letter_index_share_the_optional_visibility_flag() {
        for include_hidden in [None, Some(false), Some(true)] {
            let browse = serde_json::to_value(MediaBrowseParams {
                include_hidden,
                ..MediaBrowseParams::default()
            })
            .expect("serialize browse");
            let index = serde_json::to_value(MediaBrowseIndexParams {
                include_hidden,
                ..MediaBrowseIndexParams::default()
            })
            .expect("serialize index");
            assert_eq!(
                browse
                    .get("includeHidden")
                    .and_then(serde_json::Value::as_bool),
                include_hidden
            );
            assert_eq!(index.get("includeHidden"), browse.get("includeHidden"));
            assert!(!browse
                .as_object()
                .expect("object")
                .contains_key("include_hidden"));
        }
    }

    #[test]
    fn history_deserializes_current_hidden_tags_and_older_responses() {
        let tagged: MediaHistoryEntry = serde_json::from_value(serde_json::json!({
            "mediaId": 42,
            "tags": [{"type": "user", "tag": "hidden"}]
        }))
        .expect("tagged history");
        assert_eq!(tagged.tags.len(), 1);
        assert_eq!(tagged.tags[0].tag, "hidden");
        for response in [serde_json::json!({}), serde_json::json!({"tags": null})] {
            let older: MediaHistoryEntry = serde_json::from_value(response).expect("older history");
            assert!(older.tags.is_empty());
        }
    }

    #[test]
    fn media_browse_params_omits_root_view_for_path_browse() {
        let params = MediaBrowseParams {
            path: "/roms/SNES".into(),
            ..MediaBrowseParams::default()
        };
        let json = serde_json::to_value(&params).expect("serialise");
        assert!(!json.as_object().expect("object").contains_key("rootView"));
    }

    #[test]
    fn media_browse_params_sends_live_only_when_set() {
        let indexed = serde_json::to_value(MediaBrowseParams {
            path: "/media/fat/_RA_Cores".into(),
            ..MediaBrowseParams::default()
        })
        .expect("serialise");
        assert!(!indexed.as_object().expect("object").contains_key("live"));
        let live = serde_json::to_value(MediaBrowseParams {
            path: "/media/fat/_RA_Cores".into(),
            live: true,
            ..MediaBrowseParams::default()
        })
        .expect("serialise");
        assert_eq!(
            live.get("live").and_then(serde_json::Value::as_bool),
            Some(true)
        );
        assert!(!live.as_object().expect("object").contains_key("systems"));
    }

    #[test]
    fn media_browse_params_serialises_contents_root_view() {
        let params = MediaBrowseParams {
            systems: vec!["SNES".into()],
            root_view: Some("contents".into()),
            ..MediaBrowseParams::default()
        };
        let json = serde_json::to_value(&params).expect("serialise");
        assert_eq!(
            json.as_object()
                .expect("object")
                .get("rootView")
                .and_then(|v| v.as_str()),
            Some("contents")
        );
    }

    #[test]
    fn media_browse_index_params_serialises_contents_root_view() {
        let params = MediaBrowseIndexParams {
            systems: vec!["SNES".into()],
            root_view: Some("contents".into()),
            ..MediaBrowseIndexParams::default()
        };
        let json = serde_json::to_value(&params).expect("serialise");
        assert_eq!(
            json.as_object()
                .expect("object")
                .get("rootView")
                .and_then(|v| v.as_str()),
            Some("contents")
        );
    }

    #[test]
    fn merged_root_view_requires_empty_path_and_single_system() {
        assert_eq!(
            merged_root_view("", &["SNES".to_string()]),
            Some("contents".to_string())
        );
        assert_eq!(merged_root_view("", &[]), None);
        assert_eq!(
            merged_root_view("", &["SNES".to_string(), "NES".to_string()]),
            None
        );
        assert_eq!(merged_root_view("/roms/SNES", &["SNES".to_string()]), None);
    }

    #[test]
    fn browse_entry_parses_system_id_and_system_ids() {
        let json = r#"{
            "name":"SNES","path":"/roms/SNES","type":"root","fileCount":12,
            "systemId":"SNES","systemIds":["SNES"]
        }"#;
        let entry: BrowseEntry = serde_json::from_str(json).expect("parse");
        assert_eq!(entry.system_id, "SNES");
        assert_eq!(entry.system_ids, vec!["SNES".to_string()]);
    }

    #[test]
    fn browse_entry_parses_system_ids_only_for_multi_system_route() {
        let json = r#"{
            "name":"shared","path":"/roms/shared","type":"root","fileCount":42,
            "systemIds":["SNES","NES"]
        }"#;
        let entry: BrowseEntry = serde_json::from_str(json).expect("parse");
        assert_eq!(entry.system_id, "");
        assert_eq!(
            entry.system_ids,
            vec!["SNES".to_string(), "NES".to_string()]
        );
    }

    #[test]
    fn media_browse_result_omits_pagination_when_no_files() {
        let json = r#"{"entries":[{"name":"/","path":"","type":"root","fileCount":0}]}"#;
        let result: MediaBrowseResult = serde_json::from_str(json).expect("parse");
        assert!(result.pagination.is_none());
        assert_eq!(result.path, "");
        assert_eq!(result.total_files, 0);
        assert!(result.entries[0].is_folder());
    }

    #[test]
    fn media_history_result_parses_documented_payload() {
        let json = r#"{
            "entries": [
                {
                    "systemId": "SNES",
                    "systemName": "Super Nintendo Entertainment System",
                    "mediaName": "Super Mario World",
                    "mediaPath": "/roms/snes/Super Mario World (USA).sfc",
                    "launcherId": "SNES",
                    "startedAt": "2025-01-22T14:30:00Z",
                    "endedAt": "2025-01-22T15:15:30Z",
                    "playTime": 2730
                }
            ],
            "pagination": {"hasNextPage": false, "pageSize": 10}
        }"#;
        let result: MediaHistoryResult = serde_json::from_str(json).expect("parse");
        assert_eq!(result.entries.len(), 1);
        let entry = &result.entries[0];
        assert_eq!(entry.system_id, "SNES");
        assert_eq!(entry.media_name, "Super Mario World");
        assert_eq!(entry.media_path, "/roms/snes/Super Mario World (USA).sfc");
        assert_eq!(entry.launcher_id, "SNES");
        assert_eq!(entry.play_time, 2730);
        assert!(!result.has_next_page());
        assert!(result.next_cursor().is_none());
    }

    #[test]
    fn media_history_result_handles_empty_envelope() {
        let result: MediaHistoryResult = serde_json::from_str("{}").expect("parse");
        assert!(result.entries.is_empty());
        assert!(result.pagination.is_none());
    }

    #[test]
    fn media_history_latest_result_parses_documented_payload() {
        let json = r#"{
            "entry": {
                "systemId": "SNES",
                "systemName": "Super Nintendo Entertainment System",
                "mediaName": "Super Mario World",
                "mediaPath": "/roms/snes/Super Mario World (USA).sfc",
                "launcherId": "SNES",
                "startedAt": "2025-01-22T14:30:00Z"
            }
        }"#;
        let result: MediaHistoryLatestResult = serde_json::from_str(json).expect("parse");
        let entry = result.entry.expect("entry");
        assert_eq!(entry.system_id, "SNES");
        assert_eq!(entry.media_name, "Super Mario World");
        assert_eq!(entry.media_path, "/roms/snes/Super Mario World (USA).sfc");
        assert_eq!(entry.launcher_id, "SNES");
        assert_eq!(entry.started_at, "2025-01-22T14:30:00Z");
    }

    #[test]
    fn media_history_latest_result_handles_no_entry() {
        let result: MediaHistoryLatestResult =
            serde_json::from_str(r#"{"entry":null}"#).expect("parse");
        assert!(result.entry.is_none());
        let result: MediaHistoryLatestResult = serde_json::from_str("{}").expect("parse");
        assert!(result.entry.is_none());
    }

    #[test]
    fn portable_identifiers_parse_where_core_sends_them_and_default_where_it_does_not() {
        let history: MediaHistoryResult = serde_json::from_str(
            r#"{"entries": [
                {"systemId": "SNES", "mediaPath": "/roms/snes/smw.sfc",
                 "relativePath": "SNES/smw.sfc", "zapScript": "@SNES/Super Mario World"},
                {"systemId": "SNES", "mediaPath": "/roms/snes/gone.sfc"}
            ]}"#,
        )
        .expect("history");
        assert_eq!(
            history.entries[0].relative_path.as_deref(),
            Some("SNES/smw.sfc")
        );
        assert_eq!(history.entries[0].zap_script, "@SNES/Super Mario World");
        assert!(history.entries[1].relative_path.is_none());
        assert!(history.entries[1].zap_script.is_empty());

        let latest: MediaHistoryLatestResult = serde_json::from_str(
            r#"{"entry": {"mediaPath": "/roms/snes/smw.sfc", "relativePath": "SNES/smw.sfc"}}"#,
        )
        .expect("latest");
        assert_eq!(
            latest.entry.expect("entry").relative_path.as_deref(),
            Some("SNES/smw.sfc")
        );

        let meta: MediaMetaResult = serde_json::from_str(
            r#"{"media": {"path": "/roms/snes/smw.sfc", "relativePath": "SNES/smw.sfc",
                "zapScript": "@SNES/Super Mario World"}}"#,
        )
        .expect("meta");
        assert_eq!(meta.media.relative_path.as_deref(), Some("SNES/smw.sfc"));
        assert_eq!(meta.media.zap_script, "@SNES/Super Mario World");
        let older: MediaMetaResult =
            serde_json::from_str(r#"{"media": {"path": "/roms/snes/smw.sfc"}}"#).expect("older");
        assert!(older.media.relative_path.is_none());
        assert!(older.media.zap_script.is_empty());
    }

    #[test]
    fn media_lookup_parses_a_match_and_a_null_match() {
        let params = serde_json::to_value(MediaLookupParams {
            system: "SNES".into(),
            name: "Super Mario World".into(),
            fuzzy_system: None,
        })
        .expect("params");
        assert_eq!(
            params,
            serde_json::json!({"system": "SNES", "name": "Super Mario World"})
        );

        let found: MediaLookupResult = serde_json::from_str(
            r#"{"match": {
                "mediaId": 42,
                "system": {"id": "SNES", "name": "Super Nintendo Entertainment System"},
                "name": "Super Mario World",
                "path": "/roms/snes/Super Mario World (USA).sfc",
                "relativePath": "SNES/Super Mario World (USA).sfc",
                "zapScript": "@SNES/Super Mario World",
                "tags": [],
                "confidence": 0.95
            }}"#,
        )
        .expect("match");
        let matched = found.matched.expect("matched");
        assert_eq!(matched.path, "/roms/snes/Super Mario World (USA).sfc");
        assert_eq!(
            matched.relative_path.as_deref(),
            Some("SNES/Super Mario World (USA).sfc")
        );
        assert_eq!(matched.zap_script, "@SNES/Super Mario World");

        let none: MediaLookupResult = serde_json::from_str(r#"{"match": null}"#).expect("null");
        assert!(none.matched.is_none());
    }

    #[test]
    fn tag_info_parses_label() {
        let tag: TagInfo =
            serde_json::from_str(r#"{"type":"developer","tag":"nintendo","label":"Nintendo"}"#)
                .expect("parse");
        assert_eq!(tag.tag_type, "developer");
        assert_eq!(tag.tag, "nintendo");
        assert_eq!(tag.label, "Nintendo");
    }

    #[test]
    fn media_history_params_omits_unset_fields() {
        let params = MediaHistoryParams::default();
        let json = serde_json::to_value(&params).expect("serialise");
        let object = json.as_object().expect("object");
        assert!(object.is_empty());
    }

    #[test]
    fn media_history_params_serialises_cursor_and_systems() {
        let params = MediaHistoryParams {
            limit: Some(50),
            cursor: Some("opaque".into()),
            systems: vec!["SNES".into()],
            distinct_media: Some(true),
        };
        let json = serde_json::to_value(&params).expect("serialise");
        let object = json.as_object().expect("object");
        assert_eq!(
            object.get("limit").and_then(serde_json::Value::as_u64),
            Some(50)
        );
        assert_eq!(
            object.get("cursor").and_then(|v| v.as_str()),
            Some("opaque")
        );
        assert_eq!(
            object
                .get("systems")
                .and_then(|v| v.as_array())
                .map(Vec::len),
            Some(1)
        );
        assert_eq!(
            object
                .get("distinctMedia")
                .and_then(serde_json::Value::as_bool),
            Some(true)
        );
        assert!(!object.contains_key("fuzzySystem"));
    }

    #[test]
    fn media_image_params_for_media_serialises_pair_only() {
        let params = MediaImageParams::for_media("SNES", "/roms/snes/Super Mario World.sfc");
        let json = serde_json::to_value(&params).expect("serialise");
        let object = json.as_object().expect("object");
        assert_eq!(object.get("system").and_then(|v| v.as_str()), Some("SNES"));
        assert_eq!(
            object.get("path").and_then(|v| v.as_str()),
            Some("/roms/snes/Super Mario World.sfc"),
        );
        assert!(!object.contains_key("imageTypes"));
        assert!(!object.contains_key("mediaId"));
        assert!(!object.contains_key("delivery"));
    }

    #[test]
    fn media_image_params_emits_image_types_and_delivery_when_set() {
        let params = MediaImageParams {
            image_types: vec!["boxart".into(), "image".into()],
            delivery: Some(MEDIA_IMAGE_DELIVERY_LOCAL_PATH.into()),
            ..MediaImageParams::for_media("SNES", "/p")
        };
        let json = serde_json::to_value(&params).expect("serialise");
        let object = json.as_object().expect("object");
        let arr = object
            .get("imageTypes")
            .and_then(|v| v.as_array())
            .expect("imageTypes array");
        assert_eq!(arr.len(), 2);
        assert_eq!(arr[0].as_str(), Some("boxart"));
        assert_eq!(
            object.get("delivery").and_then(|v| v.as_str()),
            Some(MEDIA_IMAGE_DELIVERY_LOCAL_PATH)
        );
    }

    #[test]
    fn media_image_params_for_media_id_serialises_id_only() {
        let params = MediaImageParams {
            image_types: vec!["boxart".into(), "image".into()],
            ..MediaImageParams::for_media_id(42)
        };
        let json = serde_json::to_value(&params).expect("serialise");
        let object = json.as_object().expect("object");
        assert_eq!(
            object.get("mediaId").and_then(serde_json::Value::as_i64),
            Some(42),
        );
        assert!(!object.contains_key("system"));
        assert!(!object.contains_key("path"));
        assert_eq!(
            object
                .get("imageTypes")
                .and_then(|v| v.as_array())
                .map(Vec::len),
            Some(2),
        );
    }

    #[test]
    fn media_image_result_parses_extension_and_payload() {
        let json = r#"{
            "contentType":"image/png",
            "extension":"png",
            "data":"iVBORw0KGgo=",
            "typeTag":"property:image-boxart"
        }"#;
        let result: MediaImageResult = serde_json::from_str(json).expect("parse");
        assert_eq!(result.delivery, "");
        assert_eq!(result.content_type, "image/png");
        assert_eq!(result.extension.as_deref(), Some("png"));
        assert_eq!(result.data, "iVBORw0KGgo=");
        assert!(result.local_path.is_none());
        assert_eq!(result.type_tag, "property:image-boxart");
    }

    #[test]
    fn media_image_result_extension_defaults_when_absent() {
        let json = r#"{"contentType":"image/png","data":"x","typeTag":"property:image"}"#;
        let result: MediaImageResult = serde_json::from_str(json).expect("parse");
        assert!(result.extension.is_none());
    }

    #[test]
    fn media_meta_params_serialises_pair() {
        let params = MediaMetaParams::for_media("SNES", "/roms/snes/x.sfc");
        let json = serde_json::to_value(&params).expect("serialise");
        let object = json.as_object().expect("object");
        assert_eq!(object.get("system").and_then(|v| v.as_str()), Some("SNES"));
        assert_eq!(
            object.get("path").and_then(|v| v.as_str()),
            Some("/roms/snes/x.sfc")
        );
        assert!(!object.contains_key("mediaId"));
    }

    #[test]
    fn media_meta_params_for_a_row_never_mix_the_id_with_the_pair() {
        let with_id = serde_json::to_value(MediaMetaParams::for_row(Some(7), "SNES", "/x.sfc"))
            .expect("serialise");
        assert_eq!(with_id, serde_json::json!({ "mediaId": 7 }));
        let without = serde_json::to_value(MediaMetaParams::for_row(None, "SNES", "/x.sfc"))
            .expect("serialise");
        assert_eq!(
            without,
            serde_json::json!({ "system": "SNES", "path": "/x.sfc" })
        );
    }

    #[test]
    fn media_meta_params_for_media_id_serialises_id_only() {
        let params = MediaMetaParams::for_media_id(42);
        let json = serde_json::to_value(&params).expect("serialise");
        let object = json.as_object().expect("object");
        assert_eq!(
            object.get("mediaId").and_then(serde_json::Value::as_i64),
            Some(42),
        );
        assert!(!object.contains_key("system"));
        assert!(!object.contains_key("path"));
    }

    #[test]
    fn media_meta_result_parses_documented_payload() {
        // Mirrors the documented example from the Core API reference
        // (https://zaparoo.org/docs/core/api/, `media.meta`). Properties
        // cover both binary (boxart) and text (description) variants so the
        // extension/content_type plumbing exercises both paths.
        let json = r#"{
            "media": {
                "path": "/roms/snes/Super Mario World.sfc",
                "parentDir": "/roms/snes",
                "isMissing": false,
                "tags": [{"type":"region","tag":"usa"}],
                "properties": {
                    "property:image-boxart": {
                        "text": "/scrape/smw.png",
                        "contentType": "image/png",
                        "extension": "png",
                        "blobSize": 1234
                    }
                },
                "title": {
                    "slug": "super mario world",
                    "name": "Super Mario World",
                    "slugLength": 17,
                    "slugWordCount": 3,
                    "system": {"id":"SNES"},
                    "tags": [{"type":"developer","tag":"Nintendo"}],
                    "properties": {
                        "property:description": {
                            "text": "A platformer.",
                            "contentType": ""
                        }
                    }
                }
            }
        }"#;
        let result: MediaMetaResult = serde_json::from_str(json).expect("parse");
        assert_eq!(result.media.path, "/roms/snes/Super Mario World.sfc");
        assert_eq!(result.media.parent_dir, "/roms/snes");
        assert!(!result.media.is_missing);
        assert_eq!(result.media.tags.len(), 1);
        let boxart = result
            .media
            .properties
            .get("property:image-boxart")
            .expect("boxart property");
        assert_eq!(boxart.content_type, "image/png");
        assert_eq!(boxart.extension.as_deref(), Some("png"));
        assert_eq!(boxart.blob_size, 1234);
        assert_eq!(result.media.title.slug, "super mario world");
        assert_eq!(result.media.title.slug_length, 17);
        assert_eq!(result.media.title.system.id, "SNES");
        let description = result
            .media
            .title
            .properties
            .get("property:description")
            .expect("description property");
        assert_eq!(description.text, "A platformer.");
        assert_eq!(description.blob_size, 0);
        assert!(description.extension.is_none());
    }

    #[test]
    fn media_meta_result_handles_empty_properties() {
        let json = r#"{
            "media": {
                "path": "/p", "parentDir": "/", "isMissing": false,
                "tags": [], "properties": {},
                "title": {
                    "slug": "x", "name": "X", "slugLength": 1,
                    "slugWordCount": 1, "system": {"id":"NES"},
                    "tags": [], "properties": {}
                }
            }
        }"#;
        let result: MediaMetaResult = serde_json::from_str(json).expect("parse");
        assert!(result.media.properties.is_empty());
        assert!(result.media.title.properties.is_empty());
    }

    #[test]
    fn media_meta_launcher_override_parses_when_present() {
        let json = r#"{
            "media": {
                "path": "/p", "parentDir": "/", "isMissing": false,
                "tags": [], "properties": {}, "launcherOverride": "RetroArch",
                "title": {
                    "slug": "x", "name": "X", "slugLength": 1,
                    "slugWordCount": 1, "system": {"id":"NES"},
                    "tags": [], "properties": {}
                }
            }
        }"#;
        let result: MediaMetaResult = serde_json::from_str(json).expect("parse");
        assert_eq!(result.media.launcher_override.as_deref(), Some("RetroArch"));
    }

    #[test]
    fn media_meta_asks_for_the_launcher_only_when_told_to() {
        let params = MediaMetaParams::for_media_id(3);
        assert_eq!(
            serde_json::to_value(&params).expect("json"),
            serde_json::json!({"mediaId": 3})
        );
        assert_eq!(
            serde_json::to_value(params.with_launcher()).expect("json"),
            serde_json::json!({"mediaId": 3, "includeLauncher": true})
        );
    }

    #[test]
    fn media_meta_launcher_parses_with_and_without_what_it_runs() {
        let parse = |launcher: &str| {
            let json = format!(r#"{{"media": {{"path": "/p"{launcher}}}}}"#);
            serde_json::from_str::<MediaMetaResult>(&json)
                .expect("parse")
                .media
                .launcher
        };
        let launcher = parse(
            r#", "launcher": {"id": "SNES", "runs": {"name": "SNES", "file": "SNES_1.rbf"}}"#,
        )
        .expect("launcher");
        assert_eq!(launcher.id, "SNES");
        let runs = launcher.runs.expect("runs");
        assert_eq!(
            (runs.name.as_str(), runs.file.as_str()),
            ("SNES", "SNES_1.rbf")
        );
        assert!(parse(r#", "launcher": {"id": "SNES"}"#)
            .expect("launcher")
            .runs
            .is_none());
        assert!(parse("").is_none());
    }

    #[test]
    fn media_meta_launcher_override_defaults_to_none_when_absent() {
        let json = r#"{
            "media": {
                "path": "/p", "parentDir": "/", "isMissing": false,
                "tags": [], "properties": {},
                "title": {
                    "slug": "x", "name": "X", "slugLength": 1,
                    "slugWordCount": 1, "system": {"id":"NES"},
                    "tags": [], "properties": {}
                }
            }
        }"#;
        let result: MediaMetaResult = serde_json::from_str(json).expect("parse");
        assert!(result.media.launcher_override.is_none());
    }

    #[test]
    fn media_meta_update_params_sets_launcher_override() {
        let params =
            MediaMetaUpdateParams::for_media("SNES", "/roms/snes/x.sfc", Some("RetroArch".into()));
        let json = serde_json::to_value(&params).expect("serialise");
        assert_eq!(
            json,
            serde_json::json!({
                "system": "SNES",
                "path": "/roms/snes/x.sfc",
                "media": {"launcherOverride": "RetroArch"}
            })
        );
    }

    #[test]
    fn media_meta_update_params_clear_serialises_explicit_null() {
        let params = MediaMetaUpdateParams::for_media("SNES", "/roms/snes/x.sfc", None);
        let json = serde_json::to_value(&params).expect("serialise");
        // Core reads an absent `launcherOverride` as "leave it", so clearing
        // one has to send an explicit `null`.
        assert_eq!(
            json,
            serde_json::json!({
                "system": "SNES",
                "path": "/roms/snes/x.sfc",
                "media": {"launcherOverride": null}
            })
        );
    }

    #[test]
    fn a_details_edit_sends_only_its_field() {
        let patch = MediaMetaUpdatePatch {
            name: Some(Some("My Game".into())),
            ..MediaMetaUpdatePatch::default()
        };
        let json = serde_json::to_value(MediaMetaUpdateParams::for_row(
            Some(42),
            "SNES",
            "/x.sfc",
            patch,
        ))
        .expect("serialise");
        // Above all no `launcherOverride`: a `null` there would clear the
        // launcher the user chose for the game.
        assert_eq!(
            json,
            serde_json::json!({"mediaId": 42, "media": {"name": "My Game"}})
        );
    }

    #[test]
    fn a_details_edit_sends_sets_and_resets() {
        let patch = MediaMetaUpdatePatch {
            description: Some(None),
            tags: [
                ("genre".to_string(), Some(vec!["rpg".to_string()])),
                ("players".to_string(), Some(Vec::new())),
                ("year".to_string(), None),
            ]
            .into(),
            images: [
                (
                    "boxart".to_string(),
                    Some(MediaImageSource::Browse {
                        root: "sd".into(),
                        path: "covers/x.png".into(),
                    }),
                ),
                ("wheel".to_string(), None),
            ]
            .into(),
            ..MediaMetaUpdatePatch::default()
        };
        let json = serde_json::to_value(MediaMetaUpdateParams::for_row(
            None, "SNES", "/x.sfc", patch,
        ))
        .expect("serialise");
        assert_eq!(
            json,
            serde_json::json!({
                "system": "SNES",
                "path": "/x.sfc",
                "media": {
                    "description": null,
                    "tags": {"genre": ["rpg"], "players": [], "year": null},
                    "images": {
                        "boxart": {"kind": "browse", "root": "sd", "path": "covers/x.png"},
                        "wheel": null
                    }
                }
            })
        );
    }

    #[test]
    fn media_meta_lists_what_the_user_edited() {
        let result: MediaMetaResult = serde_json::from_value(serde_json::json!({
            "media": {
                "path": "/x.sfc", "parentDir": "/", "isMissing": false,
                "userEdited": ["images.boxart"],
                "title": {"name": "X", "userEdited": ["name", "tags.year"]}
            }
        }))
        .expect("parses");
        assert_eq!(result.media.user_edited, ["images.boxart"]);
        assert_eq!(result.media.title.user_edited, ["name", "tags.year"]);
    }

    #[test]
    fn settings_result_parses_system_defaults() {
        let json = r#"{
            "systemDefaults": [
                {"system":"SNES","launcher":"snes9x","beforeExit":"echo bye"},
                {"system":"Genesis"}
            ]
        }"#;
        let result: SettingsResult = serde_json::from_str(json).expect("parse");
        assert_eq!(result.system_defaults.len(), 2);
        assert_eq!(result.system_defaults[0].system, "SNES");
        assert_eq!(result.system_defaults[0].launcher, "snes9x");
        assert_eq!(result.system_defaults[0].before_exit, "echo bye");
        assert_eq!(result.system_defaults[1].launcher, "");
    }

    #[test]
    fn log_download_result_parses_documented_example() {
        let json = r#"{
            "filename": "zaparoo.log",
            "size": 1024,
            "content": "MjAyNC0wOS0yNFQxNzowMDowMC4wMDBaIElORk8="
        }"#;

        let result: LogDownloadResult = serde_json::from_str(json).expect("parse");

        assert_eq!(result.filename, "zaparoo.log");
        assert_eq!(result.size, 1024);
        assert_eq!(result.content, "MjAyNC0wOS0yNFQxNzowMDowMC4wMDBaIElORk8=");
    }

    #[test]
    fn health_result_parses_documented_example() {
        let result: HealthResult = serde_json::from_str(r#"{"status":"ok"}"#).expect("parse");
        assert_eq!(result.status, "ok");
    }

    #[test]
    fn tokens_result_parses_documented_example() {
        let json = r#"{
            "active": [],
            "last": {
                "type": "",
                "uid": "",
                "text": "**launch.system:snes",
                "data": "",
                "scanTime": "2024-09-24T17:49:42.938167429+08:00"
            }
        }"#;

        let result: TokensResult = serde_json::from_str(json).expect("parse");

        assert!(result.active.is_empty());
        let last = result.last.expect("last token");
        assert_eq!(last.text, "**launch.system:snes");
        assert_eq!(last.scan_time, "2024-09-24T17:49:42.938167429+08:00");
    }

    #[test]
    fn tokens_history_result_parses_documented_example() {
        let json = r#"{
            "entries": [
                {
                    "data": "",
                    "success": true,
                    "text": "**launch.system:snes",
                    "time": "2024-09-24T17:49:42.938167429+08:00",
                    "type": "",
                    "uid": ""
                }
            ]
        }"#;

        let result: TokensHistoryResult = serde_json::from_str(json).expect("parse");

        assert_eq!(result.entries.len(), 1);
        assert!(result.entries[0].success);
        assert_eq!(result.entries[0].text, "**launch.system:snes");
    }

    #[test]
    fn update_settings_params_serialises_system_defaults() {
        let params = UpdateSettingsParams {
            system_defaults: Some(vec![SystemDefault {
                system: "SNES".into(),
                launcher: "snes9x".into(),
                before_exit: String::new(),
            }]),
            ..Default::default()
        };
        let json = serde_json::to_value(&params).expect("serialise");
        let defaults = json
            .get("systemDefaults")
            .and_then(|v| v.as_array())
            .expect("defaults array");
        assert_eq!(defaults.len(), 1);
        assert_eq!(
            defaults[0].get("system").and_then(|v| v.as_str()),
            Some("SNES")
        );
        assert_eq!(
            defaults[0].get("launcher").and_then(|v| v.as_str()),
            Some("snes9x")
        );
        assert!(!defaults[0]
            .as_object()
            .expect("object")
            .contains_key("beforeExit"));
    }

    #[test]
    fn launchers_result_parses_payload() {
        let json = r#"{
            "launchers": [
                {"id":"snes9x","systemId":"SNES","systemName":"Super Nintendo","groups":["libretro"],
                 "available":true,"detected":true}
            ]
        }"#;
        let result: LaunchersResult = serde_json::from_str(json).expect("parse");
        assert_eq!(result.launchers.len(), 1);
        assert_eq!(result.launchers[0].id, "snes9x");
        assert_eq!(result.launchers[0].system_id, "SNES");
        assert_eq!(result.launchers[0].groups, vec!["libretro"]);
        assert!(result.launchers[0].available);
        assert_eq!(result.launchers[0].detected, Some(true));
    }

    #[test]
    fn launcher_unavailable_carries_a_reason_and_no_detection() {
        let json = r#"{"id":"x","availabilityReason":"not installed","available":false}"#;
        let launcher: LauncherInfo = serde_json::from_str(json).expect("parse");
        assert!(!launcher.available);
        assert_eq!(
            launcher.availability_reason.as_deref(),
            Some("not installed")
        );
        assert_eq!(launcher.detected, None, "the platform never checked");
    }

    #[test]
    fn launcher_missing_available_defaults_closed() {
        // `available` is required on the wire; a fixture or older Core that
        // omits it should never read as usable.
        let launcher: LauncherInfo = serde_json::from_str(r#"{"id":"x"}"#).expect("parse");
        assert!(!launcher.available);
        assert_eq!(launcher.detected, None);
        assert_eq!(launcher.availability_reason, None);
    }

    #[test]
    fn launcher_detected_false_is_distinct_from_absent() {
        let launcher: LauncherInfo =
            serde_json::from_str(r#"{"id":"x","available":false,"detected":false}"#)
                .expect("parse");
        assert_eq!(launcher.detected, Some(false));
    }

    #[test]
    fn version_result_parses_populated_payload() {
        let json = r#"{"version":"1.2.3","platform":"mister"}"#;
        let result: VersionResult = serde_json::from_str(json).expect("parse");
        assert_eq!(result.version, "1.2.3");
        assert_eq!(result.platform, "mister");
    }

    #[test]
    fn version_result_missing_fields_default_to_empty() {
        let result: VersionResult = serde_json::from_str("{}").expect("parse");
        assert_eq!(result.version, "");
        assert_eq!(result.platform, "");
    }

    #[test]
    fn media_index_params_defaults_to_empty_object() {
        let params = MediaIndexParams::default();
        let json = serde_json::to_value(&params).expect("serialise");
        let object = json.as_object().expect("object");
        assert!(object.is_empty());
        assert!(!object.contains_key("fuzzySystem"));
    }

    #[test]
    fn media_index_params_serialises_systems_when_set() {
        let params = MediaIndexParams {
            systems: Some(vec!["SNES".into(), "NES".into()]),
            queue: false,
        };
        let json = serde_json::to_value(&params).expect("serialise");
        let object = json.as_object().expect("object");
        assert_eq!(
            object
                .get("systems")
                .and_then(|v| v.as_array())
                .map(Vec::len),
            Some(2)
        );
        assert!(!object.contains_key("fuzzySystem"));
    }

    #[test]
    fn media_scrape_params_serialises_required_scraper_id() {
        let params = MediaScrapeParams {
            scraper_id: "screenscraper".into(),
            ..MediaScrapeParams::default()
        };
        let json = serde_json::to_value(&params).expect("serialise");
        let object = json.as_object().expect("object");
        assert_eq!(
            object.get("scraperId").and_then(|v| v.as_str()),
            Some("screenscraper")
        );
        // `force` is not skipped; default is `false`.
        assert_eq!(
            object.get("force").and_then(serde_json::Value::as_bool),
            Some(false)
        );
        // `systems` is skipped when empty.
        assert!(!object.contains_key("systems"));
        assert!(!object.contains_key("scope"));
    }

    #[test]
    fn media_scrape_params_serialises_one_scope_form_without_systems() {
        let by_id = MediaScrapeParams {
            scraper_id: "screenscraper".into(),
            scope: Some(MediaScrapeScope::MediaId(42)),
            ..MediaScrapeParams::default()
        };
        let json = serde_json::to_value(&by_id).expect("serialise");
        assert_eq!(json["scope"], serde_json::json!({ "mediaId": 42 }));
        // Core refuses `scope` beside `systems`, even an empty list.
        assert!(!json.as_object().expect("object").contains_key("systems"));

        let by_file = MediaScrapeParams {
            scraper_id: "screenscraper".into(),
            scope: Some(MediaScrapeScope::File {
                system: "SNES".into(),
                path: "/games/SNES/Game.sfc".into(),
            }),
            ..MediaScrapeParams::default()
        };
        let json = serde_json::to_value(&by_file).expect("serialise");
        assert_eq!(
            json["scope"],
            serde_json::json!({ "file": { "system": "SNES", "path": "/games/SNES/Game.sfc" } })
        );
    }

    #[test]
    fn media_scrape_params_serialises_systems_and_force() {
        let params = MediaScrapeParams {
            scraper_id: "screenscraper".into(),
            systems: vec!["SNES".into()],
            scope: None,
            force: true,
            queue: true,
        };
        let json = serde_json::to_value(&params).expect("serialise");
        let object = json.as_object().expect("object");
        assert_eq!(
            object.get("force").and_then(serde_json::Value::as_bool),
            Some(true)
        );
        assert_eq!(
            object
                .get("systems")
                .and_then(|v| v.as_array())
                .map(Vec::len),
            Some(1)
        );
    }

    #[test]
    fn indexing_status_response_parses_running_payload() {
        let json = r#"{
            "totalSteps": 4,
            "currentStep": 2,
            "currentStepDisplay": "Indexing SNES",
            "totalFiles": 1234,
            "totalMedia": 567,
            "exists": true,
            "indexing": true,
            "optimizing": false,
            "paused": false
        }"#;
        let result: IndexingStatusResponse = serde_json::from_str(json).expect("parse");
        assert_eq!(result.total_steps, Some(4));
        assert_eq!(result.current_step, Some(2));
        assert_eq!(
            result.current_step_display.as_deref(),
            Some("Indexing SNES")
        );
        assert_eq!(result.total_files, Some(1234));
        assert_eq!(result.total_media, Some(567));
        assert!(result.exists);
        assert!(result.indexing);
        assert!(!result.optimizing);
        assert!(!result.paused);
    }

    #[test]
    fn indexing_status_response_handles_idle_payload() {
        // Core sends `*int omitempty` for the counters; an idle Core
        // (no build in flight) reports only the booleans.
        let json = r#"{"exists": true, "indexing": false, "optimizing": false, "paused": false}"#;
        let result: IndexingStatusResponse = serde_json::from_str(json).expect("parse");
        assert!(result.total_steps.is_none());
        assert!(result.current_step.is_none());
        assert!(result.current_step_display.is_none());
        assert!(result.total_files.is_none());
        assert!(result.total_media.is_none());
        assert!(result.exists);
    }

    #[test]
    fn scraping_status_response_parses_running_payload() {
        let json = r#"{
            "scraperId": "screenscraper",
            "systemId": "SNES",
            "state": "running",
            "totalSteps": 5,
            "currentStep": 2,
            "currentStepDisplay": "Super Nintendo",
            "currentSystem": {"systemId": "SNES", "systemName": "Super Nintendo", "processed": 12, "total": 200, "matched": 10, "skipped": 2},
            "processed": 12,
            "total": 200,
            "matched": 10,
            "skipped": 2,
            "totalScraped": 50,
            "force": true,
            "scraping": true,
            "done": false,
            "paused": false
        }"#;
        let result: ScrapingStatusResponse = serde_json::from_str(json).expect("parse");
        assert_eq!(result.scraper_id, "screenscraper");
        assert_eq!(result.system_id, "SNES");
        assert_eq!(result.state, "running");
        assert_eq!(result.total_steps, Some(5));
        assert_eq!(result.current_step, Some(2));
        assert_eq!(
            result.current_step_display.as_deref(),
            Some("Super Nintendo")
        );
        let current = result.current_system.as_ref().expect("current system");
        assert_eq!(current.system_id, "SNES");
        assert_eq!(current.system_name, "Super Nintendo");
        assert_eq!(current.processed, 12);
        assert_eq!(result.processed, 12);
        assert_eq!(result.total, 200);
        assert_eq!(result.matched, 10);
        assert_eq!(result.skipped, 2);
        assert_eq!(result.total_scraped, Some(50));
        assert_eq!(result.force, Some(true));
        assert!(result.scraping);
        assert!(!result.done);
    }

    #[test]
    fn media_result_parses_envelope_with_database_and_active() {
        let json = r#"{
            "database": {"exists": true, "indexing": false, "optimizing": false, "paused": false, "totalMedia": 42},
            "active": [
                {
                    "started": "2026-05-03T12:00:00Z",
                    "launcherId": "SNES",
                    "systemId": "SNES",
                    "systemName": "Super Nintendo",
                    "mediaPath": "/p",
                    "mediaName": "X",
                    "zapScript": "@SNES/X"
                }
            ]
        }"#;
        let result: MediaResult = serde_json::from_str(json).expect("parse");
        assert!(result.database.exists);
        assert_eq!(result.database.total_media, Some(42));
        assert_eq!(result.active.len(), 1);
        assert_eq!(result.active[0].system_id, "SNES");
        assert_eq!(result.active[0].zap_script, "@SNES/X");
    }

    #[test]
    fn scrapers_result_parses_payload() {
        let json = r#"{
            "scrapers": [
                {"id":"screenscraper","name":"ScreenScraper","supportedSystems":["SNES","NES"]},
                {"id":"local","name":"Local"}
            ]
        }"#;
        let result: ScrapersResult = serde_json::from_str(json).expect("parse");
        assert_eq!(result.scrapers.len(), 2);
        assert_eq!(result.scrapers[0].id, "screenscraper");
        assert_eq!(result.scrapers[0].supported_systems, vec!["SNES", "NES"]);
        assert!(result.scrapers[1].supported_systems.is_empty());
    }

    #[test]
    fn media_meta_properties_null_defaults_to_empty_maps() {
        let json = r#"{
            "media": {
                "properties": null,
                "title": {"properties": null}
            }
        }"#;
        let result: MediaMetaResult = serde_json::from_str(json).expect("parse");
        assert!(result.media.properties.is_empty());
        assert!(result.media.title.properties.is_empty());
    }

    #[test]
    fn search_and_history_cover_defaults_are_backward_compatible() {
        let item: MediaItem =
            serde_json::from_str(r#"{"name":"Zelda","path":"/p"}"#).expect("search item");
        let history: MediaHistoryEntry =
            serde_json::from_str(r#"{"mediaPath":"/p"}"#).expect("history entry");
        assert!(item.has_cover);
        assert!(history.has_cover);
        assert!(MediaItem::default().has_cover);
        assert!(MediaHistoryEntry::default().has_cover);

        let item: MediaItem =
            serde_json::from_str(r#"{"name":"Zelda","path":"/p","hasCover":false}"#)
                .expect("search item");
        let history: MediaHistoryEntry =
            serde_json::from_str(r#"{"mediaPath":"/p","hasCover":false}"#).expect("history entry");
        assert!(!item.has_cover);
        assert!(!history.has_cover);
    }

    #[test]
    fn media_image_result_parses_local_path_delivery() {
        let result: MediaImageResult = serde_json::from_str(
            r#"{"delivery":"localPath","contentType":"image/webp","extension":"webp","localPath":"/tmp/cover.webp","typeTag":"property:image-boxart"}"#,
        )
        .expect("parse");
        assert_eq!(result.delivery, MEDIA_IMAGE_DELIVERY_LOCAL_PATH);
        assert_eq!(result.local_path.as_deref(), Some("/tmp/cover.webp"));
        assert!(result.data.is_empty());
    }

    #[test]
    fn browse_entry_has_cover_absent_defaults_to_true() {
        // Older Core builds don't send `hasCover`; the frontend must
        // still request covers for those entries.
        let json = r#"{"name":"Zelda","path":"/roms/NES/zelda.nes","type":"media"}"#;
        let entry: BrowseEntry = serde_json::from_str(json).expect("parse");
        assert!(entry.has_cover, "absent hasCover should default to true");
    }

    #[test]
    fn browse_entry_has_cover_false_is_honoured() {
        // Core sends hasCover=false when it has confirmed no image property
        // row for the entry. The frontend should skip the cover request.
        let json =
            r#"{"name":"Zelda","path":"/roms/NES/zelda.nes","type":"media","hasCover":false}"#;
        let entry: BrowseEntry = serde_json::from_str(json).expect("parse");
        assert!(!entry.has_cover, "hasCover=false must be preserved");
    }

    #[test]
    fn browse_entry_default_has_cover_true() {
        // BrowseEntry::default() must give has_cover=true so struct-update
        // syntax in tests/callers doesn't accidentally suppress cover requests.
        let entry = BrowseEntry::default();
        assert!(entry.has_cover, "Default::has_cover must be true");
    }

    #[test]
    fn cover_color_is_optional_on_every_row_shape() {
        let entry: BrowseEntry = serde_json::from_str(
            r##"{"name":"Zelda","path":"/z","type":"media","coverColor":"#a1b2c3"}"##,
        )
        .expect("browse entry");
        assert_eq!(entry.cover_color.as_deref(), Some("#a1b2c3"));
        let item: MediaItem =
            serde_json::from_str(r##"{"name":"Zelda","path":"/z","coverColor":"#000000"}"##)
                .expect("search item");
        assert_eq!(item.cover_color.as_deref(), Some("#000000"));
        let history: MediaHistoryEntry =
            serde_json::from_str(r##"{"mediaPath":"/z","coverColor":"#ffffff"}"##)
                .expect("history entry");
        assert_eq!(history.cover_color.as_deref(), Some("#ffffff"));
        // Older Core builds, and covers Core has not sized yet, omit it.
        let entry: BrowseEntry =
            serde_json::from_str(r#"{"name":"Zelda","path":"/z"}"#).expect("browse entry");
        assert_eq!(entry.cover_color, None);
        let item: MediaItem =
            serde_json::from_str(r#"{"name":"Zelda","path":"/z"}"#).expect("search item");
        assert_eq!(item.cover_color, None);
        let history: MediaHistoryEntry =
            serde_json::from_str(r#"{"mediaPath":"/z"}"#).expect("history entry");
        assert_eq!(history.cover_color, None);
    }
}
