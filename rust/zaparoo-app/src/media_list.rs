// Zaparoo Frontend
// Copyright (c) 2026 Wizzo Pty Ltd and the Zaparoo Project contributors.
// SPDX-License-Identifier: LicenseRef-PolyForm-Noncommercial-1.0.0

//! The media list rules shared by Games, Favorites and Recents: row
//! titles and suffixes, root handling, the linear and list paging math,
//! the focused-detail debounce policy, the selection persist debounce and
//! the item menu.

use crate::layouts::{Axis, List, View};

/// Rows a detailed list shows at once.
pub const LIST_VISIBLE_ROWS: usize = 10;
/// Portrait non-CRT lists show more rows along their long axis.
pub const TATE_LIST_VISIBLE_ROWS: usize = 16;
/// The same rows with the whole card's height to fill: no pane below them.
pub const TATE_FULL_LIST_VISIBLE_ROWS: usize = 23;
/// Rows fetched per chunk while held rapid scrolling or restoring.
pub const RAPID_FETCH_CHUNK: u32 = 300;
/// Rows fetched when a page move (left or right) in a list reaches the
/// loaded edge. A request's cost is mostly fixed, so one screenful per
/// trip cannot keep up with a held page move.
pub const LIST_PAGE_FETCH: u32 = 50;
/// Ceiling for one jump-to-letter fetch (Core's `max_results` cap).
pub const JUMP_FETCH_CEILING: u32 = 1000;
/// Core's `media.history` `limit` ceiling.
pub const HISTORY_FETCH_CAP: u32 = 100;
/// Rows fetched per chunk while a cold start walks to a deep saved row:
/// as many as Core allows at once, so the walk takes the fewest trips.
pub const RESTORE_FETCH_CHUNK: u32 = JUMP_FETCH_CEILING;
/// The focused-detail load waits this long after the last move.
pub const DETAIL_DEBOUNCE_MS: u64 = 150;
/// The most the detail pane's rows from Core may hold in memory.
pub const DETAIL_CACHE_BYTES: usize = 256 * 1024;

/// What the detail pane keeps of one game's `media.meta`: its rows, and the
/// image types Core can serve for it, in the order the pane steps through
/// them.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Detail {
    pub rows: Vec<(&'static str, String)>,
    pub image_types: Vec<String>,
}

/// The detail pane's rows from Core, by row identity, so a row the user
/// comes back to, or one fetched ahead beside the selection, shows its
/// metadata at once instead of blanking while it loads. Process memory
/// only, bounded by `cap` bytes, least recently used out first.
#[derive(Debug)]
pub struct DetailCache {
    entries: std::collections::VecDeque<(String, Detail)>,
    bytes: usize,
    cap: usize,
    /// Bumped by `clear`, so a fetch that started before it cannot put
    /// what it fetched back.
    generation: u64,
    /// The rows with a fetch in flight, one entry per fetch.
    loading: Vec<String>,
}

impl DetailCache {
    pub const fn new(cap: usize) -> Self {
        Self {
            entries: std::collections::VecDeque::new(),
            bytes: 0,
            cap,
            generation: 0,
            loading: Vec::new(),
        }
    }

    /// A fetch for `identity` starts; `end_load` must follow, however the
    /// fetch ends.
    pub fn begin_load(&mut self, identity: &str) {
        self.loading.push(identity.to_string());
    }

    pub fn end_load(&mut self, identity: &str) {
        if let Some(index) = self.loading.iter().position(|key| key == identity) {
            self.loading.swap_remove(index);
        }
    }

    pub fn is_loading(&self, identity: &str) -> bool {
        self.loading.iter().any(|key| key == identity)
    }

    /// Taken before a fetch and handed to `insert` with its result.
    pub const fn generation(&self) -> u64 {
        self.generation
    }

    /// Core's metadata may have changed: forget everything, including
    /// what fetches in flight bring back.
    pub fn clear(&mut self) {
        self.entries.clear();
        self.bytes = 0;
        self.generation = self.generation.wrapping_add(1);
    }

    fn cost(identity: &str, detail: &Detail) -> usize {
        identity.len()
            + detail
                .rows
                .iter()
                .map(|(_, value)| value.len() + 16)
                .sum::<usize>()
            + detail
                .image_types
                .iter()
                .map(|kind| kind.len() + 24)
                .sum::<usize>()
            + 48
    }

    pub fn contains(&self, identity: &str) -> bool {
        self.entries.iter().any(|(key, _)| key == identity)
    }

    /// The detail for `identity`, which becomes the most recently used.
    pub fn get(&mut self, identity: &str) -> Option<Detail> {
        let index = self.entries.iter().position(|(key, _)| key == identity)?;
        let entry = self.entries.remove(index)?;
        let detail = entry.1.clone();
        self.entries.push_back(entry);
        Some(detail)
    }

    /// The image types for `identity`, without touching its recency.
    pub fn image_types(&self, identity: &str) -> Option<&[String]> {
        self.entries
            .iter()
            .find(|(key, _)| key == identity)
            .map(|(_, detail)| detail.image_types.as_slice())
    }

    /// Keeps `detail`, fetched from `generation`, unless the cache has been
    /// cleared since that fetch started.
    pub fn insert(&mut self, generation: u64, identity: String, detail: Detail) {
        if generation != self.generation {
            return;
        }
        if let Some(index) = self.entries.iter().position(|(key, _)| *key == identity) {
            if let Some((key, old)) = self.entries.remove(index) {
                self.bytes -= Self::cost(&key, &old);
            }
        }
        let cost = Self::cost(&identity, &detail);
        if cost > self.cap {
            return;
        }
        while self.bytes + cost > self.cap {
            let Some((key, old)) = self.entries.pop_front() else {
                break;
            };
            self.bytes -= Self::cost(&key, &old);
        }
        self.bytes += cost;
        self.entries.push_back((identity, detail));
    }
}

/// The image types a cover asks Core for when it names none, best first.
/// The user's preferred artwork, when set, goes in front.
pub const COVER_LADDER: &[&str] = &["boxart", "image", "thumbnail", "boxart3d", "screenshot"];

/// Whether a plain cover request (no image type named) can come back as
/// `kind`: it is the preferred artwork or on the cover ladder.
pub fn plain_cover_serves(kind: &str, preferred: &str) -> bool {
    (!preferred.is_empty() && preferred != "auto" && kind == preferred)
        || COVER_LADDER.contains(&kind)
}

/// A game's image types in the order the detail pane steps through them:
/// Core's order, except that the one a plain cover request resolves to
/// leads, so the first image is the cover the pane already shows.
pub fn detail_image_order(types: &[String], preferred: &str) -> Vec<String> {
    let preferred = (!preferred.is_empty() && preferred != "auto").then_some(preferred);
    let rank = |kind: &str| {
        preferred
            .into_iter()
            .chain(COVER_LADDER.iter().copied())
            .position(|wanted| wanted == kind)
    };
    let mut ordered = types.to_vec();
    if let Some(lead) = ordered
        .iter()
        .enumerate()
        .filter_map(|(index, kind)| rank(kind).map(|rank| (rank, index)))
        .min()
        .map(|(_, index)| index)
    {
        let kind = ordered.remove(lead);
        ordered.insert(0, kind);
    }
    ordered
}

/// The pane's place among a game's `types` when the user chose `chosen` on
/// this or an earlier game: that type's, or the cover at the front when the
/// game has none of it or nothing is chosen.
pub fn detail_image_index(types: &[String], chosen: &str) -> usize {
    types.iter().position(|kind| kind == chosen).unwrap_or(0)
}

/// What a step onto `index` leaves chosen for the games after this one.
/// The front image is each game's own cover, so it chooses nothing.
pub fn chosen_image_type(types: &[String], index: usize) -> String {
    types
        .get(index)
        .filter(|_| index > 0)
        .cloned()
        .unwrap_or_default()
}

/// Selection writes coalesce over this window during a held move.
pub const PERSIST_DEBOUNCE_MS: u64 = 250;
/// The fast-scroll rail stays this long after the scroll stops, so the
/// letter it landed on can be read.
pub const RAIL_LINGER_MS: u64 = 600;
/// Prefetch this many pages of covers past the visible page.
pub const COVER_PREFETCH_NEXT_PAGES: usize = 1;
/// And this many before it.
pub const COVER_PREFETCH_PREVIOUS_PAGES: usize = 1;

/// Rows a list is fitted to. `pane` is where its detail pane sits, `None`
/// for a list without one.
pub fn list_visible_rows(crt_native_path: bool, rotated: bool, pane: Option<PaneSide>) -> usize {
    if crt_native_path || !rotated {
        LIST_VISIBLE_ROWS
    } else if pane == Some(PaneSide::Below) {
        TATE_LIST_VISIBLE_ROWS
    } else {
        TATE_FULL_LIST_VISIBLE_ROWS
    }
}

/// Core's browse entry kinds as the rules distinguish them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EntryType {
    Media,
    Directory,
    Root,
    Other,
}

impl EntryType {
    pub fn parse(raw: &str) -> Self {
        match raw {
            "media" => Self::Media,
            "directory" => Self::Directory,
            "root" => Self::Root,
            _ => Self::Other,
        }
    }

    /// Directories and system roots both browse.
    pub fn is_folder(self) -> bool {
        matches!(self, Self::Directory | Self::Root)
    }
}

/// `is_media_capable_entry`: media, or a directory that carries a media
/// identity or a zapscript (a folder or zip Core launches as one item).
pub fn is_media_capable(entry_type: EntryType, has_media_id: bool, zap_script: &str) -> bool {
    entry_type == EntryType::Media
        || (entry_type == EntryType::Directory && (has_media_id || !zap_script.is_empty()))
}

/// A `root` row addressing a real filesystem folder (one of the system's
/// configured game directories), as opposed to a virtual-scheme route.
pub fn is_filesystem_root(entry_type: EntryType, path: &str) -> bool {
    entry_type == EntryType::Root && !path.is_empty() && !path.contains("://")
}

/// Accept on this row browses into it (folders that are not media capable).
pub fn browses(entry_type: EntryType, has_media_id: bool, zap_script: &str) -> bool {
    entry_type.is_folder() && !is_media_capable(entry_type, has_media_id, zap_script)
}

/// The longest trailing token read as a file extension.
const MAX_EXTENSION_LEN: usize = 8;

/// The on-disk name, else `name`. A file loses its extension; a folder has
/// none, and neither does a tail that only follows a dot in the title
/// (`Marvel vs. Capcom`).
pub fn file_stem_or_name(path: &str, name: &str, is_folder: bool) -> String {
    let file = path
        .trim_end_matches(['/', '\\'])
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or_default();
    // A virtual path's segments are stored percent-escaped.
    let decoded = path.contains("://").then(|| percent_decoded(file));
    let file = decoded.as_deref().unwrap_or(file);
    let stem = if is_folder {
        file
    } else {
        file.rsplit_once('.')
            .filter(|(_, ext)| is_extension(ext))
            .map_or(file, |(stem, _)| stem)
    }
    .trim();
    if stem.is_empty() {
        name.to_string()
    } else {
        stem.to_string()
    }
}

fn is_extension(tail: &str) -> bool {
    (1..=MAX_EXTENSION_LEN).contains(&tail.len()) && tail.bytes().all(|b| b.is_ascii_alphanumeric())
}

/// Core's cleaned title, falling back to the on-disk name when Core sent none.
pub fn display_title(name: &str, path: &str, is_folder: bool) -> String {
    if name.is_empty() {
        file_stem_or_name(path, name, is_folder)
    } else {
        name.to_string()
    }
}

/// The row title honoring Show original filenames.
pub fn display_name(
    name: &str,
    path: &str,
    is_folder: bool,
    show_original_filenames: bool,
) -> String {
    if show_original_filenames {
        file_stem_or_name(path, name, is_folder)
    } else {
        display_title(name, path, is_folder)
    }
}

/// Appending can change suffixes in the preceding equal-title run, but never
/// in unrelated earlier rows. Empty appends need no projection work.
pub fn sibling_group_start<T>(
    rows: &[T],
    appended_from: usize,
    name: impl Fn(&T) -> &str,
) -> usize {
    let Some(first) = rows.get(appended_from) else {
        return rows.len();
    };
    let mut start = appended_from;
    while start > 0 && name(&rows[start - 1]) == name(first) {
        start -= 1;
    }
    start
}

/// The last path component. A virtual path's segments are stored
/// percent-escaped, so its component is decoded for display.
pub fn folder_name_for_path(path: &str) -> String {
    let trimmed = path.trim_end_matches(['/', '\\']);
    if trimmed.contains("://") {
        let segment = trimmed.rsplit('/').next().unwrap_or_default();
        return percent_decoded(segment);
    }
    trimmed
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or_default()
        .to_string()
}

/// `segment` with its `%XX` escapes decoded, or unchanged when it holds a
/// malformed escape or does not decode to UTF-8.
pub fn percent_decoded(segment: &str) -> String {
    if !segment.contains('%') {
        return segment.to_string();
    }
    let bytes = segment.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let hex = bytes
                .get(i + 1..i + 3)
                // from_str_radix also takes a sign, which is not an escape.
                .filter(|h| h.iter().all(u8::is_ascii_hexdigit))
                .and_then(|h| std::str::from_utf8(h).ok())
                .and_then(|h| u8::from_str_radix(h, 16).ok());
            let Some(byte) = hex else {
                return segment.to_string();
            };
            out.push(byte);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).unwrap_or_else(|_| segment.to_string())
}

/// Inside a navigated folder once the stack holds more than the root.
pub fn at_folder_level(path_stack_len: usize) -> bool {
    path_stack_len > 1
}

/// The screen title: the folder's own name below the system root, else
/// the system's display name.
pub fn screen_title(path_stack_len: usize, current_path: &str, system_name: &str) -> String {
    if at_folder_level(path_stack_len) {
        let folder = folder_name_for_path(current_path);
        if !folder.is_empty() {
            return folder;
        }
    }
    system_name.to_string()
}

/// `Format.rowSuffix`: folders show their distinguisher, else their file
/// count; media rows show their disambiguating tags.
pub fn row_suffix(
    entry_type: EntryType,
    tags_display: &str,
    file_count: u32,
    count: &dyn Fn(u32) -> String,
) -> String {
    if entry_type.is_folder() {
        if !tags_display.is_empty() {
            return tags_display.to_string();
        }
        return if file_count > 0 {
            count(file_count)
        } else {
            String::new()
        };
    }
    tags_display.to_string()
}

/// The file count a folder row carries: media-capable directories never
/// show one.
pub fn effective_file_count(media_capable: bool, file_count: u32) -> u32 {
    if media_capable {
        0
    } else {
        file_count
    }
}

/// Per-entry distinguisher for a page of identically named system roots:
/// the first path component where the roots disagree. `roots` holds the
/// root path for root entries with a path and `None` for every other row.
pub fn root_distinguishers(roots: &[Option<&str>]) -> Vec<String> {
    let mut result = vec![String::new(); roots.len()];
    let indexed: Vec<(usize, Vec<&str>)> = roots
        .iter()
        .enumerate()
        .filter_map(|(i, root)| {
            root.map(|path| (i, path.split('/').filter(|s| !s.is_empty()).collect()))
        })
        .collect();
    if indexed.len() < 2 {
        return result;
    }
    let max_len = indexed.iter().map(|(_, c)| c.len()).max().unwrap_or(0);
    let Some(diverge_at) = (0..max_len).find(|&idx| {
        let first = indexed[0].1.get(idx);
        indexed.iter().any(|(_, c)| c.get(idx) != first)
    }) else {
        return result;
    };
    for (entry_idx, comps) in &indexed {
        if let Some(part) = comps.get(diverge_at) {
            result[*entry_idx] = (*part).to_string();
        }
    }
    result
}

fn is_strict_ancestor_path(parent: &str, child: &str) -> bool {
    if parent.is_empty() || child.is_empty() || parent == child {
        return false;
    }
    child
        .strip_prefix(parent)
        .is_some_and(|rest| rest.starts_with('/'))
}

/// Keep flags for a roots page: a root that is a strict ancestor of a
/// sibling root is dropped (Core surfaced the shared parent alongside the
/// per-system folders). Non-root and blank-path rows always stay.
pub fn dedup_roots_drop_ancestors(roots: &[Option<&str>]) -> Vec<bool> {
    let paths: Vec<&str> = roots
        .iter()
        .flatten()
        .map(|p| p.trim_end_matches('/'))
        .collect();
    roots
        .iter()
        .map(|root| {
            root.is_none_or(|path| {
                let candidate = path.trim_end_matches('/');
                !paths
                    .iter()
                    .any(|other| is_strict_ancestor_path(candidate, other))
            })
        })
        .collect()
}

/// A single-root system skips its one-entry roots level.
pub fn single_root_auto_nav(at_root: bool, entry_types: &[EntryType]) -> bool {
    at_root && entry_types.len() == 1 && entry_types[0] == EntryType::Root
}

/// `jump_fetch_limit`: the gap to the target plus one page, in whole
/// pages, clamped to the Core ceiling.
pub fn jump_fetch_limit(target_index: usize, count: usize, page_size: usize) -> u32 {
    let page = page_size.max(1);
    let gap = target_index.saturating_sub(count) + page;
    let pages = gap.div_ceil(page);
    u32::try_from((pages * page).clamp(page, JUMP_FETCH_CEILING as usize)).unwrap_or(u32::MAX)
}

/// A letter bucket's first item sits after every leading directory.
pub fn jump_target(total_dirs: usize, item_offset: usize) -> usize {
    total_dirs + item_offset
}

/// The letter bucket holding browse position `index`, from the buckets'
/// first-item offsets (ascending, after `leading` directories and
/// virtual roots). None on a leading directory or with no buckets.
pub fn letter_at(offsets: &[u32], leading: usize, index: usize) -> Option<usize> {
    let item = u32::try_from(index.checked_sub(leading)?).ok()?;
    offsets.iter().rposition(|&offset| offset <= item)
}

/// The bucket a letter step lands on from browse position `index`: the
/// next bucket going down (the first from a leading directory), the
/// previous one going up. None at either end.
pub fn letter_step(offsets: &[u32], leading: usize, index: usize, forward: bool) -> Option<usize> {
    if offsets.is_empty() {
        return None;
    }
    match (letter_at(offsets, leading, index), forward) {
        (None, true) => Some(0),
        (None, false) => None,
        (Some(at), true) => (at + 1 < offsets.len()).then_some(at + 1),
        (Some(at), false) => at.checked_sub(1),
    }
}

/// Whether a list gets the fast-scroll rail at all. The rail stands for the
/// whole list, so it needs a total that holds still: Core's folder count on
/// Games. A list Core pages with no total (Favorites, Recently played,
/// Search results) would show a marker whose scale changes as pages load,
/// so it gets none.
pub fn rail_offered(known_total: Option<usize>) -> bool {
    known_total.is_some()
}

/// Where the fast-scroll rail's position marker sits, 0.0 at the top and
/// 1.0 at the last item of `total`.
pub fn rail_fraction(index: usize, total: usize) -> f32 {
    if total <= 1 {
        return 0.0;
    }
    (index.min(total - 1) as f32 / (total - 1) as f32).clamp(0.0, 1.0)
}

/// The rows to fetch covers for around the visible page: the page, the
/// next pages, then the previous ones (`prefetch_around_plan`).
pub fn prefetch_rows(count: usize, page_size: usize, first_visible_row: usize) -> Vec<usize> {
    if count == 0 {
        return Vec::new();
    }
    let page_size = page_size.max(1);
    let first = first_visible_row.min(count - 1);
    let current_end = (first + page_size).min(count);
    let next_end = (current_end + page_size * COVER_PREFETCH_NEXT_PAGES).min(count);
    let previous_start = first.saturating_sub(page_size * COVER_PREFETCH_PREVIOUS_PAGES);
    (first..current_end)
        .chain(current_end..next_end)
        .chain(previous_start..first)
        .collect()
}

/// Only the selected detail image is painted in a list. Warm its immediate
/// neighbors at the same decode size, with the next row ahead of the previous.
pub fn detail_prefetch_rows(count: usize, selected: usize) -> Vec<usize> {
    if selected >= count {
        return Vec::new();
    }
    std::iter::once(selected)
        .chain(selected.checked_add(1).filter(|&next| next < count))
        .chain(selected.checked_sub(1))
        .collect()
}

/// The games list profile's card for a scene, below a Menu chip band of
/// `row_block` (zero for a screen without chips). Every browse list sits
/// in it: the games-style lists, the file browser's, the music player's.
/// `pane` is where the detail pane sits, `None` for a list without one.
pub fn scene_list_geometry(
    inputs: &crate::sizing::Inputs,
    rotated: bool,
    row_block: i32,
    target_rows: usize,
    pane: Option<PaneSide>,
) -> ListGeometry {
    use crate::layouts::{self, Body, ThemeId};
    let derived = crate::sizing::derive(inputs);
    let view = list_view(ListFamily::Games, rotated, pane);
    let profile = layouts::profile(ThemeId::current(inputs), view, inputs);
    let Body::List { list, .. } = profile.body else {
        return ListGeometry::default();
    };
    list_geometry(
        &list,
        &ListFrame {
            screen_width: inputs.screen_width as i32,
            screen_height: inputs.screen_height as i32,
            header_bottom: derived.header_bottom,
            status_top_margin: profile.status.top_margin,
            // The Menu chip row sits between the strip and the card.
            strip_height: profile.status.strip_height + row_block,
            help_bar_height: derived.help_bar_height,
            tier_240: derived.tier == crate::sizing::Tier::T240,
            safe_bottom_gap: derived.help_bar_band,
            target_rows,
            min_row_height: inputs.pct_h(3.0),
            default_row_height: inputs.pct_h(6.0),
            pane,
        },
    )
}

/// Where a detailed list's detail pane sits (Settings > Browsing > Detail
/// pane side). Portrait has its own choice and is the only one with
/// `Below`, the pane under the rows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PaneSide {
    #[default]
    Right,
    Left,
    Below,
}

impl PaneSide {
    /// The side the scene uses, from the two persisted tokens. Anything
    /// unknown reads as that orientation's default: right in landscape,
    /// below in portrait.
    pub fn resolve(rotated: bool, landscape: &str, portrait: &str) -> Self {
        match (rotated, if rotated { portrait } else { landscape }) {
            (_, "left") => Self::Left,
            (true, "right") | (false, _) => Self::Right,
            (true, _) => Self::Below,
        }
    }
}

/// Which screens' tables a list resolves against.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ListFamily {
    Systems,
    Games,
}

/// The layout view of a list with its detail pane at `pane`, `None` for a
/// list without one.
pub fn list_view(family: ListFamily, rotated: bool, pane: Option<PaneSide>) -> View {
    let beside = matches!(pane, Some(PaneSide::Right | PaneSide::Left));
    match (family, rotated, beside) {
        (ListFamily::Systems, false, _) => View::SystemsList,
        (ListFamily::Systems, true, false) => View::SystemsListTate,
        (ListFamily::Systems, true, true) => View::SystemsListTateSide,
        (ListFamily::Games, false, _) => View::GamesList,
        (ListFamily::Games, true, false) => View::GamesListTate,
        (ListFamily::Games, true, true) => View::GamesListTateSide,
    }
}

/// The screen numbers `list_geometry` needs beside the list profile.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ListFrame {
    pub screen_width: i32,
    pub screen_height: i32,
    pub header_bottom: i32,
    pub status_top_margin: i32,
    pub strip_height: i32,
    pub help_bar_height: i32,
    pub tier_240: bool,
    /// The part of the 240p card bottom margin the help bar already covers.
    pub safe_bottom_gap: i32,
    /// Rows the screen wants on screen (0 lets the row height decide).
    pub target_rows: usize,
    /// Floor and fallback for a row's height.
    pub min_row_height: i32,
    pub default_row_height: i32,
    /// Where the detail pane sits; `None` for a list without one.
    pub pane: Option<PaneSide>,
}

/// The list card, its list and detail sections, and the row metrics.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ListGeometry {
    pub card_x: i32,
    pub card_y: i32,
    pub card_width: i32,
    pub card_height: i32,
    pub list_x: i32,
    pub list_y: i32,
    pub list_width: i32,
    pub list_height: i32,
    pub detail_x: i32,
    pub detail_y: i32,
    pub detail_width: i32,
    pub detail_height: i32,
    pub row_height: i32,
    pub visible_rows: usize,
}

/// The rows that fit the list section, up to `target_rows` (0 for no limit).
/// Rows fitted to a target stop shrinking at a minimum height, so a short
/// section can hold fewer than the target.
pub fn list_visible_count(
    content_height: i32,
    row_height: i32,
    row_spacing: i32,
    target_rows: usize,
) -> usize {
    let stride = (row_height + row_spacing).max(1);
    let fit = usize::try_from((content_height + row_spacing) / stride)
        .unwrap_or(0)
        .max(1);
    if target_rows > 0 {
        fit.min(target_rows)
    } else {
        fit
    }
}

/// The card and its sections. A rotated list without a pane has the whole
/// card: counting its rows against the stacked list's share would stop its
/// last page short of the card's end.
pub fn list_geometry(list: &List, frame: &ListFrame) -> ListGeometry {
    let card_x = list.card_side_margin;
    let card_y =
        frame.header_bottom + frame.status_top_margin + frame.strip_height + list.card_top_margin;
    let bottom = if frame.tier_240 {
        frame.help_bar_height + list.card_bottom_margin - frame.safe_bottom_gap
    } else {
        list.card_bottom_margin
    };
    let card_width = (frame.screen_width - 2 * card_x).max(0);
    let card_height = (frame.screen_height - card_y - bottom).max(0);
    let total = (list.list_share + list.detail_share).max(1);
    let vertical = list.content_axis == Axis::Vertical;
    let extent = if vertical { card_height } else { card_width };
    let list_span =
        ((extent - list.divider_width) * list.list_share / total + list.divider_margin).max(0);
    let detail_span = (extent - list_span - list.divider_width).max(0);
    let leading = !vertical && frame.pane == Some(PaneSide::Left);
    let (list_x, list_width, list_height, detail_x, detail_y, detail_width, detail_height) =
        if vertical && frame.pane.is_none() {
            (0, card_width, card_height, 0, card_height, card_width, 0)
        } else if vertical {
            (
                0,
                card_width,
                list_span,
                0,
                list_span + list.divider_width,
                card_width,
                detail_span,
            )
        } else if leading {
            // Mirrored: the pane, the divider, then the rows, with the same
            // spans as the default side.
            (
                detail_span + list.divider_width,
                list_span,
                card_height,
                0,
                0,
                detail_span,
                card_height,
            )
        } else {
            (
                0,
                list_span,
                card_height,
                list_span + list.divider_width,
                0,
                detail_span,
                card_height,
            )
        };
    let content_height = (list_height - list.card_padding_top - list.card_padding_bottom).max(0);
    let row_height = list_row_height(
        list.row_height,
        content_height,
        list.row_spacing,
        frame.target_rows,
        frame.min_row_height,
        frame.default_row_height,
    );
    ListGeometry {
        card_x,
        card_y,
        card_width,
        card_height,
        list_x,
        list_y: 0,
        list_width,
        list_height,
        detail_x,
        detail_y,
        detail_width,
        detail_height,
        row_height,
        // A profile with its own row height (the 240p tier's 12 px rows)
        // holds as many rows as its card is tall: a PAL scene is 48 lines
        // taller than an NTSC one and shows the rows that fit them. A
        // target count only applies where the row height is fitted to it.
        visible_rows: list_visible_count(
            content_height,
            row_height,
            list.row_spacing,
            if list.row_height > 0 {
                0
            } else {
                frame.target_rows
            },
        ),
    }
}

/// The detail table's fixed media rows (`detail_tags_from_tags`): each key
/// collects every tag whose type matches one of its aliases; empty rows
/// drop out. `tags` carries `(type, display value)` pairs.
pub fn detail_rows_from_tags(tags: &[(String, String)]) -> Vec<(&'static str, String)> {
    const ROWS: &[(&str, &[&str])] = &[
        ("year", &["year", "release date", "release_date"]),
        ("genre", &["genre", "gamegenre"]),
        ("players", &["players"]),
        ("developer", &["developer"]),
        ("publisher", &["publisher"]),
        ("rating", &["rating"]),
    ];
    ROWS.iter()
        .map(|(key, aliases)| {
            let value = tags
                .iter()
                .filter(|(tag_type, value)| {
                    aliases
                        .iter()
                        .any(|alias| tag_type.eq_ignore_ascii_case(alias))
                        && !value.trim().is_empty()
                })
                .map(|(_, value)| value.trim().to_string())
                .collect::<Vec<_>>()
                .join(", ");
            (*key, value)
        })
        .filter(|(_, value)| !value.is_empty())
        .collect()
}

/// Outcome of a linear (list) move.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LinearMove {
    /// Land on `index`; `fetch` asks for the next page as well.
    To { index: usize, fetch: bool },
    /// Nothing to land on yet: fetch the next page.
    FetchMore,
    /// Stay put; `fetch` still asks for the next page.
    Stay { fetch: bool },
    /// Wrap off the top onto the list's true last row, which is not
    /// loaded yet: the caller walks there.
    WrapToTail,
}

/// A linear move. A move past either end of the whole list lands on that
/// end first, and only a move from the end itself wraps; with
/// `stop_at_ends` (a held page move) it stays there instead. Off the top
/// with more coming, the wrap target is the unloaded tail. Past the last
/// loaded row with more coming, a move lands on that row and fetches, and
/// a move already on it only fetches. Near the loaded edge, fetch
/// alongside the move.
pub fn linear_move(
    current: usize,
    count: usize,
    delta: i64,
    has_more: bool,
    stop_at_ends: bool,
) -> LinearMove {
    if count == 0 {
        return LinearMove::Stay { fetch: false };
    }
    let count_i = count as i64;
    let mut next = current as i64 + delta;
    if next < 0 {
        if current > 0 {
            next = 0;
        } else if stop_at_ends {
            return LinearMove::Stay { fetch: false };
        } else if has_more {
            return LinearMove::WrapToTail;
        } else {
            next = count_i - 1;
        }
    } else if next >= count_i {
        if has_more {
            if current + 1 < count {
                return LinearMove::To {
                    index: count - 1,
                    fetch: true,
                };
            }
            return LinearMove::FetchMore;
        }
        if current + 1 < count {
            next = count_i - 1;
        } else if stop_at_ends {
            return LinearMove::Stay { fetch: false };
        } else {
            next = 0;
        }
    }
    let next = next as usize;
    let near_end = next + 2 >= count;
    if next == current {
        return LinearMove::Stay { fetch: near_end };
    }
    LinearMove::To {
        index: next,
        fetch: near_end && has_more,
    }
}

/// A list move of more than one row is a page move.
pub fn is_page_move(delta: i64) -> bool {
    delta.unsigned_abs() > 1
}

/// Rows a list move fetches: a page move outruns one screenful per trip,
/// so it takes at least `LIST_PAGE_FETCH`; a single step takes a page.
pub fn list_fetch_limit(delta: i64, page_size: u32) -> u32 {
    if is_page_move(delta) {
        page_size.max(LIST_PAGE_FETCH)
    } else {
        page_size
    }
}

/// Rows a list keeps loaded past the selection: a screenful for a single
/// step, and for a page move enough for several more jumps, so a held
/// page move does not reach the loaded edge before the next rows land.
pub fn list_lookahead(delta: i64, visible_rows: usize) -> usize {
    if is_page_move(delta) {
        visible_rows.max(LIST_PAGE_FETCH as usize)
    } else {
        visible_rows
    }
}

/// The list keeps `lookahead` rows (`list_lookahead`) loaded past the
/// selection.
pub fn list_tail_prefetch(
    index: usize,
    count: usize,
    lookahead: usize,
    has_more: bool,
    loading_more: bool,
) -> bool {
    !loading_more && has_more && index + lookahead >= count
}

/// The first fetch of a list, sized so its answer already holds the
/// rows the screen keeps loaded: a grid's page plus its lookahead pages,
/// or two screens of a list. Capped at Core's `max_results` ceiling.
pub fn first_fill_limit(page_size: u32, list: bool, load_ahead_pages: usize) -> u32 {
    let page = page_size.max(1);
    let pages = if list {
        2
    } else {
        u32::try_from(load_ahead_pages)
            .unwrap_or(u32::MAX)
            .saturating_add(1)
    };
    page.saturating_mul(pages).min(JUMP_FETCH_CEILING)
}

/// One list page holds fewer rows than a screenful: fill it.
pub fn list_fill_page(count: usize, visible_rows: usize, has_more: bool) -> bool {
    count > 0 && count <= visible_rows && has_more
}

/// More rows exist beyond the loaded count.
pub fn list_has_more(count: usize, known_total: Option<usize>, has_next_page: bool) -> bool {
    has_next_page || known_total.is_some_and(|total| total > count)
}

/// The row window: the selection sits on the center slot and the window
/// clamps to the loaded rows.
pub fn list_view_top(
    current: usize,
    count: usize,
    visible_rows: usize,
    center_slot: Option<usize>,
) -> usize {
    let visible = visible_rows.max(1);
    let center = center_slot.map_or((visible - 1) / 2, |slot| slot.min(visible - 1));
    let max_top = count.saturating_sub(visible);
    current.saturating_sub(center).min(max_top)
}

/// A row's height: the profile's fixed height, else the rows that fit the
/// target count (never below `min_height`), else `default_height`.
pub fn list_row_height(
    profile_row_height: i32,
    content_height: i32,
    row_spacing: i32,
    target_rows: usize,
    min_height: i32,
    default_height: i32,
) -> i32 {
    if profile_row_height > 0 {
        return profile_row_height;
    }
    if target_rows == 0 {
        return default_height;
    }
    let rows = i32::try_from(target_rows).unwrap_or(i32::MAX);
    ((content_height - row_spacing * (rows - 1)) / rows).max(min_height)
}

/// The detailed list's page and item cues.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(
    clippy::struct_excessive_bools,
    reason = "one flag per chevron and page cue the strip binds"
)]
pub struct ListPaging {
    pub total_items: usize,
    pub total_pages: usize,
    pub current_page: usize,
    pub has_pages_above: bool,
    pub has_pages_below: bool,
    pub has_items_above: bool,
    pub has_items_below: bool,
}

pub fn list_paging(
    current: usize,
    count: usize,
    total_override: Option<usize>,
    total_known: bool,
    page_size: usize,
    has_more: bool,
) -> ListPaging {
    let page_size = page_size.max(1);
    let total_items = match total_override {
        Some(total) if total_known => total,
        _ => count,
    };
    let total_pages = total_items.div_ceil(page_size).max(1);
    let current_page = current / page_size;
    ListPaging {
        total_items,
        total_pages,
        current_page,
        has_pages_above: current_page > 0,
        has_pages_below: current_page + 1 < total_pages || has_more,
        has_items_above: current > 0,
        has_items_below: current + 1 < total_items || has_more,
    }
}

/// The list's load state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Loading,
    Error,
    Empty,
    Ready,
}

impl State {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Loading => "loading",
            Self::Error => "error",
            Self::Empty => "empty",
            Self::Ready => "",
        }
    }
}

pub fn screen_state(loading: bool, cue_visible: bool, has_error: bool, count: usize) -> State {
    if loading || cue_visible {
        State::Loading
    } else if has_error {
        State::Error
    } else if count == 0 {
        State::Empty
    } else {
        State::Ready
    }
}

/// The page menu opens on a ready list, or an empty one when the screen
/// opted in (a filter that matches nothing must stay clearable).
pub fn page_menu_allowed(state: State, enabled_when_empty: bool) -> bool {
    state == State::Ready || (enabled_when_empty && state == State::Empty)
}

/// Keep focus near a newly hidden row: next visible sibling, then previous.
/// Returning none lets a refill clear an empty list's saved selection.
pub fn selection_after_hide(index: usize, hidden: &[bool]) -> Option<usize> {
    (index.saturating_add(1)..hidden.len())
        .chain((0..index.min(hidden.len())).rev())
        .find(|&candidate| !hidden[candidate])
}

/// What kind of thing a row is to its Options menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MenuTarget {
    /// A game, or a folder or archive Core launches as one.
    Game,
    Folder(crate::options_menu::Folder),
    /// Nothing the menu has an action for.
    None,
}

pub fn menu_target(entry_type: EntryType, media_capable: bool, path: &str) -> MenuTarget {
    use crate::options_menu::Folder;
    if media_capable {
        return MenuTarget::Game;
    }
    match entry_type {
        EntryType::Directory => MenuTarget::Folder(Folder::Directory),
        EntryType::Root if is_filesystem_root(entry_type, path) => {
            MenuTarget::Folder(Folder::FilesystemRoot)
        }
        EntryType::Root => MenuTarget::Folder(Folder::VirtualRoot),
        EntryType::Media | EntryType::Other => MenuTarget::None,
    }
}

use crate::zapscript::escape_arg as escape_zapscript_arg;

/// Core-backed random launch for the browse scope: the folder when inside
/// one (recursive), else the whole system; favorites-only adds the tag.
pub fn random_launch_text(
    current_path: &str,
    current_system_id: &str,
    favorites_only: bool,
) -> Option<String> {
    let scope = if !current_path.is_empty() {
        escape_zapscript_arg(current_path)
    } else if !current_system_id.is_empty() {
        escape_zapscript_arg(current_system_id)
    } else {
        return None;
    };
    let tags = if favorites_only {
        "?tags=user:favorite"
    } else {
        ""
    };
    Some(format!("**launch.random:{scope}{tags}"))
}

/// What a row's cover slot shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CoverState {
    /// A plain folder: the folder glyph.
    Folder,
    /// Art is cached: paint it.
    Art,
    /// A fetch may still land: stay blank.
    Pending,
    /// Core confirmed there is no cover: what [`missing_art`] says.
    Absent,
}

/// What a stand-in icon speaks for, where an item has no picture of its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StandIn {
    Game,
    /// An item of a `Media` system: a movie, an album.
    Media,
    /// An item of a `Software` system: an app.
    Software,
    Script,
    Card,
    File,
    /// An image file that could not be read.
    UnreadableImage,
    /// Nothing better is known of it.
    Unknown,
}

impl StandIn {
    pub const ALL: [Self; 8] = [
        Self::Game,
        Self::Media,
        Self::Software,
        Self::Script,
        Self::Card,
        Self::File,
        Self::UnreadableImage,
        Self::Unknown,
    ];

    /// For something that launches from a system of this category. A
    /// category not known here holds games.
    pub fn for_category(category: &str) -> Self {
        if category.eq_ignore_ascii_case("Media") {
            Self::Media
        } else if category.eq_ignore_ascii_case("Software") {
            Self::Software
        } else {
            Self::Game
        }
    }

    pub fn glyph(self) -> &'static str {
        match self {
            Self::Game => "icons/Game",
            Self::Media => "categories/Media",
            Self::Software => "categories/Software",
            Self::Script => "icons/Script",
            Self::Card => "icons/Card",
            Self::File => "icons/Document",
            Self::UnreadableImage => "icons/ImageOff",
            Self::Unknown => "icons/File",
        }
    }
}

/// Where the picture for an item without art comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MissingArt {
    /// The user's `custom/covers/` image for the system.
    SystemCover,
    /// The system's logo.
    Logo,
    /// The user's `custom/covers/default` image.
    DefaultCover,
    /// The small stand-in icon.
    Icon,
}

/// The order those are tried in. A list that mixes systems shows the
/// system's logo, which says whose item it is, so there the user's image
/// for every system comes after it.
pub fn missing_art(mixed_systems: bool) -> &'static [MissingArt] {
    use MissingArt::{DefaultCover, Icon, Logo, SystemCover};
    if mixed_systems {
        &[SystemCover, Logo, DefaultCover, Icon]
    } else {
        &[SystemCover, DefaultCover, Icon]
    }
}

/// The cover-key policy: a folder keeps its glyph until artwork of its own
/// has arrived; otherwise cached art wins, a confirmed miss shows a stand-in
/// and everything else stays blank.
#[allow(
    clippy::fn_params_excessive_bools,
    reason = "media capable, has cover, cached, and confirmed miss, one bool each"
)]
pub fn cover_state(
    entry_type: EntryType,
    media_capable: bool,
    has_cover: bool,
    cached: bool,
    negative: bool,
) -> CoverState {
    if !media_capable && entry_type.is_folder() {
        return if cached && has_cover {
            CoverState::Art
        } else {
            CoverState::Folder
        };
    }
    if cached && has_cover {
        CoverState::Art
    } else if !has_cover || negative {
        CoverState::Absent
    } else {
        CoverState::Pending
    }
}

/// What the focused-detail controller asks its host to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DetailStep {
    /// Drop the pane's transient rows.
    Clear,
    /// Show the row's local metadata at once.
    Peek(usize),
    /// Start (or restart) the debounce timer.
    Arm,
    /// Stop the debounce timer.
    Disarm,
}

/// What the detailed list does about artwork for the row in focus.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CoverSettleStep {
    /// The selection has rested here: ask for its artwork.
    Request,
    /// The selection moved and its timer is already running: ask for none.
    Hold,
    /// The selection moved: ask for none and start the timer for this
    /// sequence number.
    Arm(u64),
}

/// Holds the detailed list's artwork demand until the selection rests for
/// `DETAIL_DEBOUNCE_MS`. Core resizes one cold image at a time and a
/// request in flight cannot be withdrawn, so artwork asked for on every
/// row passed queues ahead of the row the user stops on.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CoverSettle {
    settled: Option<usize>,
    pending: Option<usize>,
    seq: u64,
}

impl CoverSettle {
    /// A new list: its first selection needs no wait.
    pub fn reset(&mut self) {
        self.settled = None;
        self.pending = None;
        self.seq += 1;
    }

    /// The selection is known to have rested on `index` already.
    pub fn settle_now(&mut self, index: usize) {
        self.settled = Some(index);
        self.pending = None;
        self.seq += 1;
    }

    /// The list is about to draw with `index` in focus.
    pub fn observe(&mut self, index: usize) -> CoverSettleStep {
        match self.settled {
            None => {
                self.settle_now(index);
                CoverSettleStep::Request
            }
            Some(settled) if settled == index => {
                self.pending = None;
                CoverSettleStep::Request
            }
            Some(_) if self.pending == Some(index) => CoverSettleStep::Hold,
            Some(_) => {
                self.pending = Some(index);
                self.seq += 1;
                CoverSettleStep::Arm(self.seq)
            }
        }
    }

    /// The timer armed with `seq` ran out. True when the selection is
    /// still where that timer left it, so its artwork may be asked for.
    pub fn fire(&mut self, seq: u64) -> bool {
        if self.seq != seq {
            return false;
        }
        match self.pending.take() {
            Some(index) => {
                self.settled = Some(index);
                true
            }
            None => false,
        }
    }
}

/// The focused-detail policy: peek immediately, load after the debounce,
/// never reload the same identity, clear on empty. A fast scroll peeks
/// but never loads: the row's own metadata is local, Core's is not.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FocusedDetail {
    requested: String,
    pending: Option<(String, usize)>,
    peeked: String,
}

impl FocusedDetail {
    pub fn new() -> Self {
        Self::default()
    }

    fn reset(&mut self, clear: bool) -> Vec<DetailStep> {
        self.requested.clear();
        self.pending = None;
        self.peeked.clear();
        let mut steps = vec![DetailStep::Disarm];
        if clear {
            steps.push(DetailStep::Clear);
        }
        steps
    }

    /// The selection, count, layout or rapid state changed.
    pub fn schedule(
        &mut self,
        enabled: bool,
        rapid: bool,
        identity: &str,
        index: usize,
        force: bool,
    ) -> Vec<DetailStep> {
        if !enabled {
            return Vec::new();
        }
        if identity.is_empty() {
            return self.reset(true);
        }
        let mut steps = Vec::new();
        if rapid && self.pending.take().is_some() {
            steps.push(DetailStep::Disarm);
        }
        if self.peeked != identity {
            self.peeked = identity.to_string();
            steps.push(DetailStep::Peek(index));
        }
        if rapid {
            return steps;
        }
        if !force && identity == self.requested {
            return steps;
        }
        self.pending = Some((identity.to_string(), index));
        steps.push(DetailStep::Arm);
        steps
    }

    /// The controller was turned off; `clear` mirrors `clearOnDisable`.
    pub fn disable(&mut self, clear: bool) -> Vec<DetailStep> {
        self.reset(clear)
    }

    /// Whether `identity`'s load has yet to start: it waits for the
    /// debounce, or the selection has only just reached it.
    pub fn is_due(&self, identity: &str) -> bool {
        self.requested != identity
            || self
                .pending
                .as_ref()
                .is_some_and(|(pending, _)| pending == identity)
    }

    /// The debounce fired: the row to load, if the selection still matches.
    pub fn fire(&mut self, enabled: bool, identity_now: &str) -> Option<usize> {
        let (identity, index) = self.pending.take()?;
        if !enabled || identity.is_empty() || identity != identity_now {
            return None;
        }
        self.requested = identity;
        Some(index)
    }
}

/// The debounced selection persist:
/// moves schedule a path, hold release and Accept flush it, a scope
/// replacement discards it so the outgoing folder's snap never lands in
/// the incoming level's slot.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SelectionPersist {
    pending: Option<String>,
    /// The router is restoring a selection: writes are bookkeeping.
    pub suppressed: bool,
    replacing: bool,
}

impl SelectionPersist {
    pub fn new() -> Self {
        Self::default()
    }

    /// A move landed on `path`; true when the write was scheduled.
    pub fn schedule(&mut self, path: &str) -> bool {
        if self.suppressed || self.replacing || path.is_empty() {
            return false;
        }
        self.pending = Some(path.to_string());
        true
    }

    /// Drop the scheduled write without committing it.
    pub fn discard(&mut self) {
        self.pending = None;
    }

    /// Commit now: the path to write, if any.
    pub fn flush(&mut self) -> Option<String> {
        self.pending.take()
    }

    /// The model is about to replace its rows.
    pub fn begin_replacement(&mut self) {
        self.discard();
        self.replacing = true;
    }

    pub fn end_replacement(&mut self) {
        self.replacing = false;
    }
}

#[cfg(test)]
mod tests {
    use super::{Detail, DetailCache};

    #[test]
    fn the_detail_cache_keeps_recent_rows_within_its_bytes() {
        let rows = |value: &str| Detail {
            rows: vec![("year", value.to_string())],
            image_types: vec!["boxart".into()],
        };
        let cost = DetailCache::cost("a", &rows("1991"));
        let mut cache = DetailCache::new(cost * 2);
        let generation = cache.generation();
        cache.insert(generation, "a".into(), rows("1991"));
        cache.insert(generation, "b".into(), rows("1992"));
        assert_eq!(
            cache.get("a"),
            Some(rows("1991")),
            "a is now the most recent"
        );
        cache.insert(generation, "c".into(), rows("1993"));
        assert!(!cache.contains("b"), "the least recently used goes first");
        assert!(cache.contains("a") && cache.contains("c"));
        cache.insert(generation, "a".into(), rows("1994"));
        assert_eq!(
            cache.get("a"),
            Some(rows("1994")),
            "a refetch replaces the rows"
        );
        assert!(cache.bytes <= cost * 2);
    }

    #[test]
    fn only_the_ladder_or_the_preference_comes_back_from_a_plain_cover() {
        assert!(plain_cover_serves("boxart", "auto"));
        assert!(plain_cover_serves("titleshot", "titleshot"));
        assert!(!plain_cover_serves("map", "auto"));
        assert!(!plain_cover_serves("titleshot", "boxart"));
    }

    #[test]
    fn the_detail_image_order_leads_with_the_plain_cover() {
        let types = |list: &[&str]| list.iter().map(ToString::to_string).collect::<Vec<_>>();
        let core = types(&["screenshot", "titleshot", "boxart", "marquee"]);
        assert_eq!(
            detail_image_order(&core, "auto"),
            types(&["boxart", "screenshot", "titleshot", "marquee"])
        );
        assert_eq!(
            detail_image_order(&core, "titleshot"),
            types(&["titleshot", "screenshot", "boxart", "marquee"])
        );
        assert_eq!(
            detail_image_order(&types(&["map", "fanart"]), "auto"),
            types(&["map", "fanart"])
        );
    }

    #[test]
    fn a_chosen_image_type_carries_to_the_games_that_have_it() {
        let types = |list: &[&str]| list.iter().map(ToString::to_string).collect::<Vec<_>>();
        let game = types(&["boxart", "titleshot", "screenshot"]);
        let chosen = chosen_image_type(&game, 2);
        assert_eq!(chosen, "screenshot");
        // Another place in another game's order, and the cover without it.
        assert_eq!(
            detail_image_index(&types(&["boxart", "screenshot"]), &chosen),
            1
        );
        assert_eq!(detail_image_index(&types(&["boxart", "map"]), &chosen), 0);
        assert_eq!(detail_image_index(&[], &chosen), 0);
        assert_eq!(detail_image_index(&game, ""), 0);
        // Back on the cover, nothing is chosen; nor off the end.
        assert_eq!(chosen_image_type(&game, 0), "");
        assert_eq!(chosen_image_type(&game, 3), "");
    }

    #[test]
    fn a_load_is_in_flight_until_each_of_its_fetches_ends() {
        let mut cache = DetailCache::new(1024);
        cache.begin_load("a");
        cache.begin_load("a");
        cache.end_load("a");
        assert!(cache.is_loading("a"));
        assert!(!cache.is_loading("b"));
        cache.clear();
        cache.end_load("a");
        assert!(!cache.is_loading("a"));
    }

    #[test]
    fn a_fetch_from_before_a_clear_is_not_kept() {
        let mut cache = DetailCache::new(1024);
        let before = cache.generation();
        cache.clear();
        let detail = |year: &str| Detail {
            rows: vec![("year", year.into())],
            image_types: Vec::new(),
        };
        cache.insert(before, "a".into(), detail("1991"));
        assert!(
            !cache.contains("a"),
            "it may hold what Core has since changed"
        );
        cache.insert(cache.generation(), "a".into(), detail("1992"));
        assert!(cache.contains("a"));
    }

    use super::*;

    fn count(n: u32) -> String {
        n.to_string()
    }

    #[test]
    fn media_capable_rule() {
        assert!(is_media_capable(EntryType::Media, false, ""));
        assert!(is_media_capable(EntryType::Directory, true, ""));
        assert!(is_media_capable(EntryType::Directory, false, "**launch:x"));
        assert!(!is_media_capable(EntryType::Directory, false, ""));
        assert!(!is_media_capable(EntryType::Root, true, ""));
    }

    #[test]
    fn filesystem_root_excludes_virtual_schemes() {
        assert!(is_filesystem_root(EntryType::Root, "/media/fat/games/NES"));
        assert!(!is_filesystem_root(EntryType::Root, "mame-arcade://"));
        assert!(!is_filesystem_root(EntryType::Root, ""));
        assert!(!is_filesystem_root(EntryType::Directory, "/x"));
    }

    #[test]
    fn file_stem_handles_separators_and_blank_stems() {
        assert_eq!(
            file_stem_or_name("/g/Sonic (USA).md", "Sonic", false),
            "Sonic (USA)"
        );
        assert_eq!(
            file_stem_or_name("C:\\g\\Sonic.md\\", "Sonic", false),
            "Sonic"
        );
        assert_eq!(file_stem_or_name("", "Sonic", false), "Sonic");
        assert_eq!(
            file_stem_or_name("source://abc/NES/Super%20Mario%20%28USA%29.nes", "x", false),
            "Super Mario (USA)"
        );
        assert_eq!(
            file_stem_or_name("source://abc/Music/Toby%20Fox/", "x", true),
            "Toby Fox"
        );
        assert_eq!(
            file_stem_or_name("/g/100%25 Done.nes", "x", false),
            "100%25 Done"
        );
        assert_eq!(file_stem_or_name("", "Sonic", true), "Sonic");
        assert_eq!(
            file_stem_or_name("/g/.hidden", "Fallback", false),
            "Fallback"
        );
    }

    #[test]
    fn file_stem_keeps_a_dot_that_is_part_of_the_title() {
        for title in ["Dr. Slump (Japan)", "Marvel vs. Capcom"] {
            let folder = format!("/g/PSX/{title}");
            assert_eq!(file_stem_or_name(&folder, "x", true), title);
            assert_eq!(file_stem_or_name(&format!("{folder}/"), "x", true), title);
            assert_eq!(
                file_stem_or_name(&format!("{folder}.chd"), "x", false),
                title
            );
            assert_eq!(file_stem_or_name(&folder, "x", false), title);
        }
        assert_eq!(file_stem_or_name("/g/Game.v1.2", "x", true), "Game.v1.2");
        assert_eq!(file_stem_or_name("/g/Game.", "x", false), "Game.");
    }

    #[test]
    fn display_name_prefers_core_title_unless_original_filenames() {
        assert_eq!(
            display_name("Friendly Alias", "/g/InternalContainer.zip", false, false),
            "Friendly Alias"
        );
        assert_eq!(
            display_name("Friendly Alias", "/g/InternalContainer.zip", false, true),
            "InternalContainer"
        );
        assert_eq!(
            display_name("Dr Slump", "/g/Dr. Slump (Japan)", true, true),
            "Dr. Slump (Japan)"
        );
        assert_eq!(
            display_name("", "/g/D (Disc 1).chd", false, false),
            "D (Disc 1)"
        );
    }

    #[test]
    fn screen_title_uses_the_folder_name_only_below_the_root() {
        assert_eq!(
            screen_title(1, "/media/fat/games/SMS", "Master System"),
            "Master System"
        );
        assert_eq!(
            screen_title(2, "/media/fat/games/SMS/RPGs/", "Master System"),
            "RPGs"
        );
        assert_eq!(screen_title(2, "", "Master System"), "Master System");
    }

    #[test]
    fn virtual_folder_names_are_percent_decoded() {
        assert_eq!(
            folder_name_for_path("source://abc/Music/Toby%20Fox/"),
            "Toby Fox"
        );
        assert_eq!(
            folder_name_for_path("source://abc/Music/UNDERTALE%20%282015%29"),
            "UNDERTALE (2015)"
        );
        assert_eq!(folder_name_for_path("/games/100%25 Done"), "100%25 Done");
        assert_eq!(percent_decoded("Caf%C3%A9"), "Café");
        assert_eq!(percent_decoded("50%"), "50%");
        assert_eq!(percent_decoded("bad%ZZ"), "bad%ZZ");
        assert_eq!(percent_decoded("Folder%+A"), "Folder%+A");
        assert_eq!(percent_decoded("%FF"), "%FF");
    }

    #[test]
    fn row_suffix_folds_folder_counts_and_ignores_them_for_media() {
        assert_eq!(row_suffix(EntryType::Directory, "", 5, &count), "5");
        assert_eq!(row_suffix(EntryType::Root, "usb0", 5, &count), "usb0");
        assert_eq!(row_suffix(EntryType::Directory, "", 0, &count), "");
        assert_eq!(row_suffix(EntryType::Media, "US", 5, &count), "US");
        assert_eq!(row_suffix(EntryType::Media, "", 5, &count), "");
        assert_eq!(effective_file_count(true, 5), 0);
        assert_eq!(effective_file_count(false, 5), 5);
    }

    #[test]
    fn root_distinguishers_finds_the_first_diverging_component() {
        let roots = [Some("/media/fat/games/NES"), Some("/media/usb0/games/NES")];
        assert_eq!(root_distinguishers(&roots), vec!["fat", "usb0"]);
    }

    #[test]
    fn root_distinguishers_uses_a_later_component_when_the_earlier_ones_match() {
        let roots = [Some("/media/fat/games/NES"), Some("/media/fat/games2/NES")];
        assert_eq!(root_distinguishers(&roots), vec!["games", "games2"]);
    }

    #[test]
    fn root_distinguishers_blank_for_a_single_root() {
        assert_eq!(
            root_distinguishers(&[Some("/media/fat/games/NES")]),
            vec![""]
        );
    }

    #[test]
    fn root_distinguishers_blank_when_every_root_is_identical() {
        let roots = [Some("/media/fat/games/NES"), Some("/media/fat/games/NES")];
        assert_eq!(root_distinguishers(&roots), vec!["", ""]);
    }

    #[test]
    fn root_distinguishers_ignores_non_root_and_blank_path_entries() {
        let roots = [
            None,
            Some("/media/fat/games/NES"),
            None,
            Some("/media/usb0/games/NES"),
        ];
        assert_eq!(root_distinguishers(&roots), vec!["", "fat", "", "usb0"]);
    }

    #[test]
    fn root_distinguishers_three_way_split() {
        let roots = [
            Some("/media/fat/games/NES"),
            Some("/media/usb0/games/NES"),
            Some("/media/usb1/games/NES"),
        ];
        assert_eq!(root_distinguishers(&roots), vec!["fat", "usb0", "usb1"]);
    }

    #[test]
    fn dedup_roots_drops_ancestor_root_when_sibling_is_descendant() {
        let roots = [
            Some("/media/fat/games/MegaDrive"),
            Some("/media/fat/games/Genesis"),
            Some("/media/fat/games"),
        ];
        assert_eq!(dedup_roots_drop_ancestors(&roots), vec![true, true, false]);
    }

    #[test]
    fn dedup_roots_passes_through_unrelated_roots() {
        let roots = [Some("/media/fat/games/NES"), Some("/media/usb0/games/NES")];
        assert_eq!(dedup_roots_drop_ancestors(&roots), vec![true, true]);
    }

    #[test]
    fn dedup_roots_ignores_non_root_entries_and_keeps_blank_paths() {
        let roots = [None, Some("/media/fat/games/NES/sub"), Some("")];
        assert_eq!(dedup_roots_drop_ancestors(&roots), vec![true, true, true]);
    }

    #[test]
    fn jump_fetch_limit_sizes_to_gap_plus_one_page_rounded_up() {
        assert_eq!(jump_fetch_limit(570, 113, 100), 600);
    }

    #[test]
    fn jump_fetch_limit_clamps_to_ceiling_for_far_targets() {
        assert_eq!(jump_fetch_limit(5000, 113, 100), JUMP_FETCH_CEILING);
    }

    #[test]
    fn jump_fetch_limit_floors_at_one_page_when_target_already_loaded() {
        assert_eq!(jump_fetch_limit(113, 113, 100), 100);
        assert_eq!(jump_fetch_limit(50, 113, 100), 100);
    }

    #[test]
    fn letter_at_finds_the_bucket_after_leading_directories() {
        // #: 0..3, A: 3..10, C: 10..
        let offsets = [0, 3, 10];
        assert_eq!(letter_at(&offsets, 2, 0), None, "a leading directory");
        assert_eq!(letter_at(&offsets, 2, 2), Some(0));
        assert_eq!(letter_at(&offsets, 2, 5), Some(1));
        assert_eq!(letter_at(&offsets, 2, 11), Some(1));
        assert_eq!(letter_at(&offsets, 2, 12), Some(2));
        assert_eq!(letter_at(&offsets, 2, 500), Some(2));
        assert_eq!(letter_at(&[], 0, 5), None);
    }

    #[test]
    fn letter_step_moves_one_bucket_and_stops_at_the_ends() {
        let offsets = [0, 3, 10];
        assert_eq!(letter_step(&offsets, 2, 0, true), Some(0));
        assert_eq!(letter_step(&offsets, 2, 0, false), None);
        assert_eq!(letter_step(&offsets, 2, 5, true), Some(2));
        assert_eq!(letter_step(&offsets, 2, 5, false), Some(0));
        assert_eq!(letter_step(&offsets, 2, 12, true), None);
        assert_eq!(letter_step(&offsets, 2, 2, false), None);
        assert_eq!(letter_step(&[], 0, 2, true), None);
    }

    #[test]
    fn only_a_list_with_a_fixed_total_gets_the_rail() {
        assert!(rail_offered(Some(120)));
        assert!(rail_offered(Some(0)));
        assert!(!rail_offered(None));
    }

    #[test]
    fn rail_fraction_spans_first_to_last_item() {
        assert!(rail_fraction(0, 0).abs() < f32::EPSILON);
        assert!(rail_fraction(0, 1).abs() < f32::EPSILON);
        assert!(rail_fraction(0, 101).abs() < f32::EPSILON);
        assert!((rail_fraction(50, 101) - 0.5).abs() < f32::EPSILON);
        assert!((rail_fraction(100, 101) - 1.0).abs() < f32::EPSILON);
        assert!((rail_fraction(500, 101) - 1.0).abs() < f32::EPSILON);
    }

    #[test]
    fn append_projection_only_revisits_the_boundary_sibling_group() {
        let names = ["Alpha", "Beta", "Beta", "Beta", "Gamma"];
        assert_eq!(sibling_group_start(&names, 3, |name| *name), 1);
        assert_eq!(sibling_group_start(&names, 4, |name| *name), 4);
        assert_eq!(sibling_group_start(&names, 0, |name| *name), 0);
        assert_eq!(sibling_group_start(&names, 5, |name| *name), 5);
    }

    #[test]
    fn detail_prefetch_is_selected_then_immediate_neighbors() {
        assert_eq!(detail_prefetch_rows(50, 10), vec![10, 11, 9]);
        assert_eq!(detail_prefetch_rows(3, 0), vec![0, 1]);
        assert_eq!(detail_prefetch_rows(3, 2), vec![2, 1]);
        assert_eq!(detail_prefetch_rows(1, 0), vec![0]);
        assert!(detail_prefetch_rows(0, 0).is_empty());
        assert!(detail_prefetch_rows(3, 3).is_empty());
    }

    #[test]
    fn prefetch_rows_orders_current_next_then_previous() {
        assert_eq!(
            prefetch_rows(50, 4, 8),
            vec![8, 9, 10, 11, 12, 13, 14, 15, 4, 5, 6, 7]
        );
        assert_eq!(prefetch_rows(6, 4, 4), vec![4, 5, 0, 1, 2, 3]);
        assert!(prefetch_rows(0, 4, 0).is_empty());
    }

    fn frame() -> ListFrame {
        ListFrame {
            screen_width: 1280,
            screen_height: 720,
            header_bottom: 68,
            status_top_margin: 7,
            strip_height: 50,
            help_bar_height: 43,
            tier_240: false,
            safe_bottom_gap: 43,
            target_rows: 10,
            min_row_height: 22,
            default_row_height: 43,
            pane: Some(PaneSide::Right),
        }
    }

    /// The left side swaps the two sections and nothing else: the same
    /// spans, rows and card, the pane at the card's start, and pane,
    /// divider and rows tiling the card exactly.
    #[test]
    fn list_geometry_mirrors_the_pane_to_the_left() {
        let cases = [
            (
                crate::sizing::Inputs {
                    screen_width: 1280.0,
                    screen_height: 720.0,
                    menu_row: true,
                    help_bar: true,
                    hub_tile_size: crate::sizing::TileSize::Medium,
                    grid_tile_size: crate::sizing::TileSize::Medium,
                    ..crate::sizing::Inputs::default()
                },
                frame(),
            ),
            (
                crate::sizing::Inputs {
                    screen_width: 316.0,
                    screen_height: 216.0,
                    bitmap_type: true,
                    ..crate::sizing::Inputs::default()
                },
                ListFrame {
                    screen_width: 316,
                    screen_height: 216,
                    header_bottom: 30,
                    status_top_margin: 2,
                    strip_height: 0,
                    help_bar_height: 20,
                    tier_240: true,
                    safe_bottom_gap: 13,
                    ..frame()
                },
            ),
        ];
        for (inputs, base) in cases {
            for view in [View::GamesList, View::SystemsList] {
                let profile = crate::layouts::profile(
                    crate::layouts::ThemeId::current(&inputs),
                    view,
                    &inputs,
                );
                let crate::layouts::Body::List { list, .. } = profile.body else {
                    unreachable!("a list view resolves to a list body");
                };
                let right = list_geometry(&list, &base);
                let left = list_geometry(
                    &list,
                    &ListFrame {
                        pane: Some(PaneSide::Left),
                        ..base
                    },
                );
                assert_eq!(right.list_x, 0);
                assert_eq!(left.detail_x, 0);
                assert_eq!(left.list_x, left.detail_width + list.divider_width);
                assert_eq!(
                    left.list_x + left.list_width,
                    left.card_width,
                    "{view:?} at {}",
                    inputs.screen_height
                );
                assert_eq!(
                    ListGeometry {
                        list_x: 0,
                        detail_x: right.detail_x,
                        ..left
                    },
                    right,
                    "{view:?} at {}",
                    inputs.screen_height
                );
            }
        }
    }

    /// The rotated scenes the pane tests run at: 240p with the CRT's
    /// action-safe insets taken off, and 720p.
    fn rotated_scenes() -> [crate::sizing::Inputs; 2] {
        [(216.0, 340.0, true), (720.0, 1280.0, false)].map(|(w, h, crt)| crate::sizing::Inputs {
            screen_width: w,
            screen_height: h,
            crt_native_path: crt,
            bitmap_type: crt,
            swap_percentage_axes: true,
            ..crate::sizing::Inputs::default()
        })
    }

    fn rotated_geometry(inputs: &crate::sizing::Inputs, pane: Option<PaneSide>) -> ListGeometry {
        let rows = list_visible_rows(inputs.crt_native_path, true, pane);
        scene_list_geometry(inputs, true, 0, rows, pane)
    }

    #[test]
    fn a_rotated_pane_sits_below_or_beside_the_rows() {
        for inputs in rotated_scenes() {
            let below = rotated_geometry(&inputs, Some(PaneSide::Below));
            let right = rotated_geometry(&inputs, Some(PaneSide::Right));
            let left = rotated_geometry(&inputs, Some(PaneSide::Left));
            let at = inputs.screen_width;

            assert_eq!(below.list_width, below.card_width, "{at}");
            assert_eq!(
                below.list_height + 1 + below.detail_height,
                below.card_height,
                "{at}"
            );
            for g in [&right, &left] {
                assert_eq!((g.card_x, g.card_y), (below.card_x, below.card_y), "{at}");
                assert_eq!(g.card_width, below.card_width, "{at}");
                assert_eq!(g.card_height, below.card_height, "{at}");
                assert_eq!(g.list_height, g.card_height, "{at}");
                assert_eq!(g.detail_height, g.card_height, "{at}");
                assert_eq!(g.list_width + 1 + g.detail_width, g.card_width, "{at}");
                assert!(g.visible_rows > below.visible_rows, "{at}");
                // The taller list holds more rows, not taller ones.
                assert!((g.row_height - below.row_height).abs() <= 2, "{at}: {g:?}");
            }
            assert_eq!((right.list_x, left.detail_x), (0, 0), "{at}");
            assert_eq!(right.detail_x, right.list_width + 1, "{at}");
            assert_eq!(left.list_x, left.detail_width + 1, "{at}");
        }
        let crt = rotated_geometry(&rotated_scenes()[0], Some(PaneSide::Right));
        assert_eq!((crt.list_width, crt.detail_width), (126, 85));
    }

    /// A rotated list without a pane fills its card, so its last page ends
    /// where the card does.
    #[test]
    fn a_rotated_list_without_a_pane_fills_its_card() {
        for inputs in rotated_scenes() {
            for family in [ListFamily::Games, ListFamily::Systems] {
                let profile = crate::layouts::profile(
                    crate::layouts::ThemeId::current(&inputs),
                    list_view(family, true, None),
                    &inputs,
                );
                let crate::layouts::Body::List { list, .. } = profile.body else {
                    unreachable!("a list view resolves to a list body");
                };
                let target_rows = match family {
                    ListFamily::Games => list_visible_rows(inputs.crt_native_path, true, None),
                    ListFamily::Systems => 0,
                };
                let g = list_geometry(
                    &list,
                    &ListFrame {
                        screen_width: inputs.screen_width as i32,
                        screen_height: inputs.screen_height as i32,
                        tier_240: inputs.crt_native_path,
                        target_rows,
                        min_row_height: inputs.pct_h(3.0),
                        default_row_height: inputs.pct_h(6.0),
                        pane: None,
                        ..frame()
                    },
                );
                assert_eq!((g.list_x, g.list_width), (0, g.card_width));
                assert_eq!(g.list_height, g.card_height);
                let rows = g.visible_rows as i32;
                let used = rows * g.row_height + (rows - 1) * list.row_spacing;
                let room = g.card_height - list.card_padding_top - list.card_padding_bottom;
                assert!(
                    used <= room && room - used < g.row_height + list.row_spacing,
                    "{family:?} at {}: {used} of {room}",
                    inputs.screen_width
                );
            }
        }
    }

    /// On a nearly square rotated scene the rows stop at their minimum
    /// height before the target count fits. The list then counts only the
    /// rows it has room for, so focus can scroll to the last one.
    #[test]
    fn a_rotated_list_counts_only_the_rows_that_fit() {
        let inputs = crate::sizing::Inputs {
            screen_width: 700.0,
            screen_height: 700.0,
            swap_percentage_axes: true,
            ..crate::sizing::Inputs::default()
        };
        for pane in [None, Some(PaneSide::Below), Some(PaneSide::Right)] {
            let profile = crate::layouts::profile(
                crate::layouts::ThemeId::current(&inputs),
                list_view(ListFamily::Games, true, pane),
                &inputs,
            );
            let crate::layouts::Body::List { list, .. } = profile.body else {
                unreachable!("a list view resolves to a list body");
            };
            let g = rotated_geometry(&inputs, pane);
            let rows = g.visible_rows as i32;
            let used = rows * g.row_height + (rows - 1) * list.row_spacing;
            let room = g.list_height - list.card_padding_top - list.card_padding_bottom;
            assert_eq!(g.row_height, inputs.pct_h(3.0), "{pane:?}");
            assert!(
                used <= room && room - used < g.row_height + list.row_spacing,
                "{pane:?}: {rows} rows take {used} of {room}"
            );
        }
    }

    /// Landscape has one list height, so a list without a pane keeps the
    /// detailed list's rows and geometry.
    #[test]
    fn a_landscape_list_without_a_pane_is_unchanged() {
        let inputs = crate::sizing::Inputs {
            screen_width: 1280.0,
            screen_height: 720.0,
            ..crate::sizing::Inputs::default()
        };
        assert_eq!(
            list_visible_rows(false, false, None),
            list_visible_rows(false, false, Some(PaneSide::Left))
        );
        assert_eq!(
            scene_list_geometry(&inputs, false, 0, 10, None),
            scene_list_geometry(&inputs, false, 0, 10, Some(PaneSide::Right))
        );
    }

    #[test]
    fn each_orientation_reads_its_own_pane_side() {
        let landscape = |token| PaneSide::resolve(false, token, "below");
        assert_eq!(landscape("left"), PaneSide::Left);
        for token in ["right", "", "Left", "below"] {
            assert_eq!(landscape(token), PaneSide::Right, "{token}");
        }
        let portrait = |token| PaneSide::resolve(true, "left", token);
        assert_eq!(portrait("left"), PaneSide::Left);
        assert_eq!(portrait("right"), PaneSide::Right);
        for token in ["below", "", "Left"] {
            assert_eq!(portrait(token), PaneSide::Below, "{token}");
        }
    }

    #[test]
    fn list_geometry_splits_the_card_by_shares_and_fits_the_target_rows() {
        let inputs = crate::sizing::Inputs {
            screen_width: 1280.0,
            screen_height: 720.0,
            crt_native_path: false,
            crt_margin_v: 0,
            bitmap_type: false,
            swap_percentage_axes: false,
            interface_profile: crate::sizing::InterfaceProfile::Standard,
            help_bar_two_rows: false,
            menu_row: true,
            help_bar: true,
            hub_tile_size: crate::sizing::TileSize::Medium,
            grid_tile_size: crate::sizing::TileSize::Medium,
        };
        let profile =
            crate::layouts::profile(crate::layouts::ThemeId::Default, View::GamesList, &inputs);
        let crate::layouts::Body::List { list, .. } = profile.body else {
            unreachable!("games list resolves to a list body");
        };
        let g = list_geometry(&list, &frame());
        assert_eq!(g.card_x, list.card_side_margin);
        assert_eq!(g.card_y, 68 + 7 + 50 + list.card_top_margin);
        assert_eq!(g.card_width, 1280 - 2 * list.card_side_margin);
        assert_eq!(g.card_height, 720 - g.card_y - list.card_bottom_margin);
        assert_eq!(g.list_width, (g.card_width - 1) * 2 / 3);
        assert_eq!(g.detail_x, g.list_width + 1);
        assert_eq!(g.detail_width, g.card_width - g.list_width - 1);
        assert_eq!(g.visible_rows, 10);
        let content = g.list_height - list.card_padding_top - list.card_padding_bottom;
        assert_eq!(g.row_height, (content - 9 * list.row_spacing) / 10);
    }

    #[test]
    fn list_geometry_derives_the_row_count_without_a_target() {
        let inputs = crate::sizing::Inputs {
            screen_width: 1280.0,
            screen_height: 720.0,
            crt_native_path: false,
            crt_margin_v: 0,
            bitmap_type: false,
            swap_percentage_axes: false,
            interface_profile: crate::sizing::InterfaceProfile::Standard,
            help_bar_two_rows: false,
            menu_row: true,
            help_bar: true,
            hub_tile_size: crate::sizing::TileSize::Medium,
            grid_tile_size: crate::sizing::TileSize::Medium,
        };
        let profile =
            crate::layouts::profile(crate::layouts::ThemeId::Default, View::SystemsList, &inputs);
        let crate::layouts::Body::List { list, .. } = profile.body else {
            unreachable!("systems list resolves to a list body");
        };
        let g = list_geometry(
            &list,
            &ListFrame {
                target_rows: 0,
                ..frame()
            },
        );
        assert_eq!(g.row_height, 43);
        let content = g.list_height - list.card_padding_top - list.card_padding_bottom;
        assert_eq!(
            i32::try_from(g.visible_rows).unwrap_or(0),
            (content + list.row_spacing) / (43 + list.row_spacing)
        );
        assert_eq!(list_visible_count(100, 43, 5, 0), 2);
        assert_eq!(list_visible_count(10, 43, 5, 0), 1);
    }

    #[test]
    fn detail_rows_collect_aliases_and_drop_empties() {
        let tags = vec![
            ("Year".to_string(), "1991".to_string()),
            ("release_date".to_string(), "1991-06-23".to_string()),
            ("genre".to_string(), " Platformer ".to_string()),
            ("players".to_string(), String::new()),
            ("cheevos".to_string(), "yes".to_string()),
        ];
        assert_eq!(
            detail_rows_from_tags(&tags),
            vec![
                ("year", "1991, 1991-06-23".to_string()),
                ("genre", "Platformer".to_string())
            ]
        );
        assert!(detail_rows_from_tags(&[]).is_empty());
    }

    #[test]
    fn linear_move_wraps_and_fetches_at_the_loaded_edge() {
        assert_eq!(
            linear_move(0, 30, -1, false, false),
            LinearMove::To {
                index: 29,
                fetch: false
            }
        );
        assert_eq!(
            linear_move(29, 30, 1, false, false),
            LinearMove::To {
                index: 0,
                fetch: false
            }
        );
        assert_eq!(linear_move(29, 30, 1, true, false), LinearMove::FetchMore);
        assert_eq!(linear_move(29, 30, 10, true, false), LinearMove::FetchMore);
        assert_eq!(
            linear_move(27, 30, 1, true, false),
            LinearMove::To {
                index: 28,
                fetch: true
            }
        );
        assert_eq!(
            linear_move(27, 30, 1, false, false),
            LinearMove::To {
                index: 28,
                fetch: false
            }
        );
        assert_eq!(
            linear_move(0, 0, 1, true, false),
            LinearMove::Stay { fetch: false }
        );
        assert_eq!(
            linear_move(0, 1, 1, false, false),
            LinearMove::Stay { fetch: true }
        );
        assert_eq!(
            linear_move(0, 30, 10, false, false),
            LinearMove::To {
                index: 10,
                fetch: false
            }
        );
    }

    #[test]
    fn page_moves_land_on_the_end_before_wrapping() {
        let to = |index| LinearMove::To {
            index,
            fetch: false,
        };
        // 19 rows, a 10-row page: 0 -> 10 -> 18 -> 0.
        assert_eq!(linear_move(0, 19, 10, false, false), to(10));
        assert_eq!(linear_move(10, 19, 10, false, false), to(18));
        assert_eq!(linear_move(18, 19, 10, false, false), to(0));
        // Back: 5 -> 0 -> 18.
        assert_eq!(linear_move(5, 19, -10, false, false), to(0));
        assert_eq!(linear_move(0, 19, -10, false, false), to(18));
        // Back with more coming lands on the top, then wraps to the tail.
        assert_eq!(linear_move(5, 30, -10, true, false), to(0));
        assert_eq!(linear_move(0, 30, -10, true, false), LinearMove::WrapToTail);
    }

    #[test]
    fn held_page_moves_stop_at_the_ends() {
        let stay = LinearMove::Stay { fetch: false };
        assert_eq!(
            linear_move(10, 19, 10, false, true),
            LinearMove::To {
                index: 18,
                fetch: false
            }
        );
        assert_eq!(linear_move(18, 19, 10, false, true), stay);
        assert_eq!(linear_move(0, 19, -10, false, true), stay);
        assert_eq!(linear_move(0, 30, -10, true, true), stay);
        // The last loaded row is not an end while more rows are coming.
        assert_eq!(linear_move(29, 30, 10, true, true), LinearMove::FetchMore);
    }

    #[test]
    fn page_moves_fetch_at_least_a_list_page() {
        assert!(!is_page_move(0));
        assert!(!is_page_move(1));
        assert!(!is_page_move(-1));
        assert!(is_page_move(10));
        assert!(is_page_move(-10));
        assert_eq!(list_fetch_limit(1, 10), 10);
        assert_eq!(list_fetch_limit(10, 10), LIST_PAGE_FETCH);
        assert_eq!(list_fetch_limit(-10, 80), 80);
    }

    #[test]
    fn page_moves_keep_more_rows_loaded_ahead() {
        assert_eq!(list_lookahead(1, 10), 10);
        assert_eq!(list_lookahead(-1, 10), 10);
        assert_eq!(list_lookahead(10, 10), LIST_PAGE_FETCH as usize);
        assert_eq!(list_lookahead(-10, 10), LIST_PAGE_FETCH as usize);
        assert_eq!(list_lookahead(60, 60), 60);
        // A page move 30 rows short of the loaded edge already fetches.
        assert!(list_tail_prefetch(
            70,
            100,
            list_lookahead(10, 10),
            true,
            false
        ));
        assert!(!list_tail_prefetch(
            70,
            100,
            list_lookahead(1, 10),
            true,
            false
        ));
    }

    #[test]
    fn a_burst_of_moves_asks_for_artwork_only_where_it_stops() {
        let mut settle = CoverSettle::default();
        // The first row of a new list is asked for at once.
        assert_eq!(settle.observe(0), CoverSettleStep::Request);
        assert_eq!(settle.observe(0), CoverSettleStep::Request);
        // Each row passed re-arms; a redraw on the same row holds.
        let step = settle.observe(1);
        assert!(matches!(step, CoverSettleStep::Arm(_)), "a move arms");
        let CoverSettleStep::Arm(first) = step else {
            return;
        };
        assert_eq!(settle.observe(1), CoverSettleStep::Hold);
        let step = settle.observe(2);
        assert!(
            matches!(step, CoverSettleStep::Arm(_)),
            "a new move re-arms"
        );
        let CoverSettleStep::Arm(second) = step else {
            return;
        };
        // Only the timer of the row it stopped on releases the demand.
        assert!(!settle.fire(first));
        assert_eq!(settle.observe(2), CoverSettleStep::Hold);
        assert!(settle.fire(second));
        assert_eq!(settle.observe(2), CoverSettleStep::Request);
        assert!(!settle.fire(second));
    }

    #[test]
    fn returning_to_the_settled_row_cancels_the_wait() {
        let mut settle = CoverSettle::default();
        assert_eq!(settle.observe(4), CoverSettleStep::Request);
        let step = settle.observe(5);
        assert!(matches!(step, CoverSettleStep::Arm(_)), "a move arms");
        let CoverSettleStep::Arm(seq) = step else {
            return;
        };
        assert_eq!(settle.observe(4), CoverSettleStep::Request);
        assert!(!settle.fire(seq));
        // A new list starts settled on whatever row it opens on.
        settle.reset();
        assert_eq!(settle.observe(9), CoverSettleStep::Request);
        // A fast scroll that just ended has already rested.
        settle.settle_now(30);
        assert_eq!(settle.observe(30), CoverSettleStep::Request);
    }

    #[test]
    fn linear_move_wraps_over_the_whole_list_not_the_loaded_rows() {
        // Off the top of a partly loaded list the target is the true tail.
        assert_eq!(linear_move(0, 20, -1, true, false), LinearMove::WrapToTail);
        assert_eq!(linear_move(0, 20, -10, true, false), LinearMove::WrapToTail);
        // A page move short of the top lands on it first.
        assert_eq!(
            linear_move(3, 20, -10, true, false),
            LinearMove::To {
                index: 0,
                fetch: false
            }
        );
        // Fully loaded, the last loaded row is the tail.
        assert_eq!(
            linear_move(0, 20, -10, false, false),
            LinearMove::To {
                index: 19,
                fetch: false
            }
        );
    }

    #[test]
    fn a_page_move_past_the_loaded_edge_lands_on_the_last_loaded_row() {
        assert_eq!(
            linear_move(126, 130, 10, true, false),
            LinearMove::To {
                index: 129,
                fetch: true
            }
        );
        // Already on the last loaded row: nothing to land on yet.
        assert_eq!(
            linear_move(129, 130, 10, true, false),
            LinearMove::FetchMore
        );
        // Nothing more is coming: land on the last row, not the top.
        assert_eq!(
            linear_move(126, 130, 10, false, false),
            LinearMove::To {
                index: 129,
                fetch: false
            }
        );
    }

    #[test]
    fn the_first_fill_covers_the_lookahead_in_one_fetch() {
        // A 7x3 grid keeps its page plus two lookahead pages loaded.
        assert_eq!(first_fill_limit(21, false, 2), 63);
        assert_eq!(first_fill_limit(21, false, 0), 21);
        // A list asks for two screens, so no fill-page follow-up runs.
        assert_eq!(first_fill_limit(10, true, 2), 20);
        assert!(!list_fill_page(20, 10, true));
        // Never past Core's cap, never zero.
        assert_eq!(first_fill_limit(600, false, 2), JUMP_FETCH_CEILING);
        assert_eq!(first_fill_limit(0, false, 2), 3);
        assert_eq!(RESTORE_FETCH_CHUNK, JUMP_FETCH_CEILING);
        assert_eq!(DETAIL_DEBOUNCE_MS, 150);
    }

    #[test]
    fn list_tail_and_fill_rules() {
        assert!(list_tail_prefetch(25, 30, 10, true, false));
        assert!(!list_tail_prefetch(25, 30, 10, true, true));
        assert!(!list_tail_prefetch(10, 30, 10, true, false));
        assert!(list_fill_page(6, 10, true));
        assert!(!list_fill_page(11, 10, true));
        assert!(list_has_more(30, Some(31), false));
        assert!(!list_has_more(30, Some(30), false));
        assert!(list_has_more(30, None, true));
    }

    #[test]
    fn list_view_top_centers_and_clamps() {
        assert_eq!(list_view_top(0, 60, 10, None), 0);
        assert_eq!(list_view_top(5, 60, 10, None), 1);
        assert_eq!(list_view_top(59, 60, 10, None), 50);
        assert_eq!(list_view_top(5, 60, 10, Some(0)), 5);
        assert_eq!(list_view_top(3, 5, 10, None), 0);
    }

    #[test]
    fn a_fixed_row_height_fills_the_card_whatever_the_target_count() {
        let frame = |screen_height: i32| ListFrame {
            screen_width: 316,
            screen_height,
            header_bottom: 30,
            status_top_margin: 2,
            strip_height: 0,
            help_bar_height: 20,
            tier_240: true,
            safe_bottom_gap: 13,
            target_rows: 10,
            min_row_height: 6,
            default_row_height: 13,
            pane: Some(PaneSide::Right),
        };
        let inputs = crate::sizing::Inputs {
            screen_width: 316.0,
            screen_height: 216.0,
            bitmap_type: true,
            ..crate::sizing::Inputs::default()
        };
        let profile = crate::layouts::profile(
            crate::layouts::ThemeId::current(&inputs),
            View::GamesList,
            &inputs,
        );
        let crate::layouts::Body::List { list, .. } = profile.body else {
            unreachable!("the games list resolves to a list body");
        };
        assert!(list.row_height > 0, "the 240p tier fixes its row height");
        let mut previous = 0;
        // NTSC and PAL scenes after the action-safe inset.
        for screen_height in [216, 260] {
            let geometry = list_geometry(&list, &frame(screen_height));
            let content = geometry.list_height - list.card_padding_top - list.card_padding_bottom;
            let rows = i32::try_from(geometry.visible_rows).unwrap_or(0);
            assert!(rows * geometry.row_height <= content, "{screen_height}");
            assert!(
                (rows + 1) * geometry.row_height > content,
                "{screen_height}"
            );
            assert!(
                geometry.visible_rows > previous,
                "a taller card holds more rows"
            );
            previous = geometry.visible_rows;
        }
    }

    #[test]
    fn list_row_height_prefers_profile_then_target_fit() {
        assert_eq!(list_row_height(12, 300, 2, 10, 20, 40), 12);
        assert_eq!(list_row_height(0, 300, 2, 10, 20, 40), 28);
        assert_eq!(list_row_height(0, 100, 2, 10, 20, 40), 20);
        assert_eq!(list_row_height(0, 300, 2, 0, 20, 40), 40);
    }

    #[test]
    fn list_paging_tracks_the_lists_own_page_size() {
        let paging = list_paging(0, 30, Some(30), true, 10, false);
        assert_eq!(paging.current_page, 0);
        assert!(!paging.has_pages_above);
        assert_eq!(paging.total_pages, 3);
        let paging = list_paging(10, 30, Some(30), true, 10, false);
        assert_eq!(paging.current_page, 1);
        assert!(paging.has_pages_above);
        assert!(paging.has_pages_below);
        let paging = list_paging(29, 30, None, false, 10, true);
        assert_eq!(paging.total_items, 30);
        assert!(paging.has_pages_below);
        assert!(paging.has_items_below);
        let paging = list_paging(29, 30, Some(200), false, 10, false);
        assert_eq!(paging.total_items, 30);
        assert!(!paging.has_items_below);
    }

    #[test]
    fn screen_state_and_page_menu_gate() {
        assert_eq!(screen_state(true, false, false, 3), State::Loading);
        assert_eq!(screen_state(false, true, false, 3), State::Loading);
        assert_eq!(screen_state(false, false, true, 3), State::Error);
        assert_eq!(screen_state(false, false, false, 0), State::Empty);
        assert_eq!(screen_state(false, false, false, 3), State::Ready);
        assert!(page_menu_allowed(State::Ready, false));
        assert!(!page_menu_allowed(State::Empty, false));
        assert!(page_menu_allowed(State::Empty, true));
        assert!(!page_menu_allowed(State::Loading, true));
    }

    #[test]
    fn a_row_is_a_game_a_folder_or_nothing_to_the_menu() {
        use crate::options_menu::Folder;
        assert_eq!(
            menu_target(EntryType::Media, true, "/x.rom"),
            MenuTarget::Game
        );
        // A folder or archive Core launches as one item is a game.
        assert_eq!(
            menu_target(EntryType::Directory, true, "/x"),
            MenuTarget::Game
        );
        assert_eq!(
            menu_target(EntryType::Directory, false, "/x"),
            MenuTarget::Folder(Folder::Directory)
        );
        assert_eq!(
            menu_target(EntryType::Root, false, "/x"),
            MenuTarget::Folder(Folder::FilesystemRoot)
        );
        assert_eq!(
            menu_target(EntryType::Root, false, "mame://"),
            MenuTarget::Folder(Folder::VirtualRoot)
        );
        assert_eq!(menu_target(EntryType::Other, false, "/x"), MenuTarget::None);
    }

    #[test]
    fn hiding_keeps_focus_on_the_nearest_visible_sibling() {
        assert_eq!(selection_after_hide(1, &[false, true, false]), Some(2));
        assert_eq!(selection_after_hide(2, &[false, false, true]), Some(1));
        assert_eq!(selection_after_hide(0, &[true, true, false]), Some(2));
        assert_eq!(selection_after_hide(1, &[true, true]), None);
        assert_eq!(selection_after_hide(0, &[]), None);
    }

    #[test]
    fn random_launch_scopes_to_folder_then_system() {
        assert_eq!(
            random_launch_text("/games/a,b", "NES", false).as_deref(),
            Some("**launch.random:/games/a^,b")
        );
        assert_eq!(
            random_launch_text("", "NES", true).as_deref(),
            Some("**launch.random:NES?tags=user:favorite")
        );
        assert_eq!(random_launch_text("", "", false), None);
    }

    #[test]
    fn missing_art_prefers_the_users_image_and_names_the_system_in_mixed_lists() {
        use MissingArt::{DefaultCover, Icon, Logo, SystemCover};
        assert_eq!(missing_art(false), [SystemCover, DefaultCover, Icon]);
        assert_eq!(missing_art(true), [SystemCover, Logo, DefaultCover, Icon]);
        assert_eq!(StandIn::for_category("Media"), StandIn::Media);
        assert_eq!(StandIn::for_category("software"), StandIn::Software);
        for category in ["Console", "Other", "Racing", ""] {
            assert_eq!(StandIn::for_category(category), StandIn::Game);
        }
    }

    #[test]
    fn cover_state_follows_the_qt_key_policy() {
        assert_eq!(
            cover_state(EntryType::Directory, false, true, true, false),
            CoverState::Art
        );
        // A folder is never blank: the glyph holds until its art lands,
        // and stays when Core has none.
        for (cached, negative) in [(false, false), (false, true)] {
            assert_eq!(
                cover_state(EntryType::Directory, false, true, cached, negative),
                CoverState::Folder
            );
        }
        assert_eq!(
            cover_state(EntryType::Directory, false, false, true, false),
            CoverState::Folder
        );
        assert_eq!(
            cover_state(EntryType::Directory, true, true, false, false),
            CoverState::Pending
        );
        assert_eq!(
            cover_state(EntryType::Media, true, true, true, false),
            CoverState::Art
        );
        assert_eq!(
            cover_state(EntryType::Media, true, false, true, false),
            CoverState::Absent
        );
        assert_eq!(
            cover_state(EntryType::Media, true, true, false, true),
            CoverState::Absent
        );
        assert_eq!(
            cover_state(EntryType::Media, true, true, false, false),
            CoverState::Pending
        );
    }

    #[test]
    fn detail_loads_after_debounce_for_selected_identity() {
        let mut d = FocusedDetail::new();
        let steps = d.schedule(true, false, "NES\n/a", 0, false);
        assert_eq!(steps, vec![DetailStep::Peek(0), DetailStep::Arm]);
        assert_eq!(d.fire(true, "NES\n/a"), Some(0));
    }

    #[test]
    fn detail_count_change_with_same_identity_does_not_reload() {
        let mut d = FocusedDetail::new();
        d.schedule(true, false, "NES\n/a", 0, false);
        assert_eq!(d.fire(true, "NES\n/a"), Some(0));
        assert!(d.schedule(true, false, "NES\n/a", 0, false).is_empty());
        assert_eq!(d.fire(true, "NES\n/a"), None);
    }

    #[test]
    fn detail_index_change_loads_new_identity_once() {
        let mut d = FocusedDetail::new();
        d.schedule(true, false, "NES\n/a", 0, false);
        assert_eq!(d.fire(true, "NES\n/a"), Some(0));
        let steps = d.schedule(true, false, "NES\n/b", 1, false);
        assert_eq!(steps, vec![DetailStep::Peek(1), DetailStep::Arm]);
        assert_eq!(d.fire(true, "NES\n/b"), Some(1));
    }

    #[test]
    fn detail_empty_identity_clears_and_suppresses_load() {
        let mut d = FocusedDetail::new();
        let steps = d.schedule(true, false, "", 0, false);
        assert_eq!(steps, vec![DetailStep::Disarm, DetailStep::Clear]);
        assert_eq!(d.fire(true, ""), None);
    }

    #[test]
    fn detail_disable_clears_detail() {
        let mut d = FocusedDetail::new();
        d.schedule(true, false, "NES\n/a", 0, false);
        assert_eq!(d.disable(true), vec![DetailStep::Disarm, DetailStep::Clear]);
        assert!(d.schedule(false, false, "NES\n/a", 0, false).is_empty());
    }

    #[test]
    fn detail_rapid_scroll_peeks_without_loading_and_loads_after_stop() {
        let mut d = FocusedDetail::new();
        d.schedule(true, false, "NES\n/a", 0, false);
        assert_eq!(d.fire(true, "NES\n/a"), Some(0));
        let steps = d.schedule(true, true, "NES\n/b", 1, false);
        assert_eq!(steps, vec![DetailStep::Peek(1)]);
        assert_eq!(d.fire(true, "NES\n/b"), None);
        // A load armed before the scroll turned fast is dropped.
        d.schedule(true, false, "NES\n/c", 2, false);
        let steps = d.schedule(true, true, "NES\n/d", 3, false);
        assert_eq!(steps, vec![DetailStep::Disarm, DetailStep::Peek(3)]);
        // Stopping loads the row the scroll landed on.
        let steps = d.schedule(true, false, "NES\n/d", 3, false);
        assert_eq!(steps, vec![DetailStep::Arm]);
        assert_eq!(d.fire(true, "NES\n/d"), Some(3));
    }

    #[test]
    fn detail_stale_fire_is_dropped() {
        let mut d = FocusedDetail::new();
        d.schedule(true, false, "NES\n/a", 0, false);
        assert_eq!(d.fire(true, "NES\n/b"), None);
    }

    #[test]
    fn persist_user_move_still_persists_its_row() {
        let mut p = SelectionPersist::new();
        assert!(p.schedule("/child/game3"));
        assert_eq!(p.flush().as_deref(), Some("/child/game3"));
        assert_eq!(p.flush(), None);
    }

    #[test]
    fn persist_model_replacement_does_not_persist_the_index_snap() {
        let mut p = SelectionPersist::new();
        assert!(p.schedule("/child/game5"));
        assert_eq!(p.flush().as_deref(), Some("/child/game5"));
        p.begin_replacement();
        assert!(!p.schedule("/child/game0"));
        assert_eq!(p.flush(), None);
    }

    #[test]
    fn persist_model_replacement_discards_a_pending_write() {
        let mut p = SelectionPersist::new();
        p.schedule("/child/game2");
        p.begin_replacement();
        assert_eq!(p.flush(), None);
    }

    #[test]
    fn persist_resumes_after_the_replacement_settles() {
        let mut p = SelectionPersist::new();
        p.begin_replacement();
        p.end_replacement();
        assert!(p.schedule("/child/game4"));
        assert_eq!(p.flush().as_deref(), Some("/child/game4"));
    }

    #[test]
    fn persist_router_suppression_still_blocks_persist() {
        let mut p = SelectionPersist::new();
        p.suppressed = true;
        assert!(!p.schedule("/child/game6"));
        assert_eq!(p.flush(), None);
    }
}
