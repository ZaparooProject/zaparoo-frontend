// Zaparoo Frontend
// Copyright (c) 2026 Wizzo Pty Ltd and the Zaparoo Project contributors.
// SPDX-License-Identifier: LicenseRef-PolyForm-Noncommercial-1.0.0
//
// The Hub's persisted layout: a flat, user-ordered list of tiles stored as
// `[[hub.items]]` in `frontend.toml`. This replaces the older
// hide/order-by-composite-key storage: the layout itself is now the source
// of truth for what shows on the Hub and in what order, snapshotted from
// whatever Core reported at first load and hand-editable (or, later,
// edit-UI-editable) from then on.
//
// Deliberately a plain, reusable entry schema rather than a Hub-specific
// one: `HubItem`/`HubItemKind` describe "an addressable target with an
// optional name/icon override". A `collection` tile is one of Core's
// decks, pinned by its id; the deck itself lives in Core.
//
// Read side uses plain `toml`+serde (`RawHub` below), like `config.rs`'s
// `RawConfig` — round-tripping formatting only matters on the write side,
// handled by `save_hub_layout` via `toml_edit`.

use serde::Deserialize;
use std::path::Path;

/// What an entry points at. `Collection` is a deck pinned to the Hub, by
/// its Core deck id in `id`. `Unknown` preserves any `type` this
/// build doesn't recognise (a newer build's item, or a typo) so it
/// round-trips on save instead of silently vanishing from the user's file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HubItemKind {
    Category,
    Action,
    System,
    Folder,
    ZapScript,
    Search,
    /// A Settings root tile pinned to the Hub; `id` is its page id
    /// (`pageMusic`, `pageDisplayInterface`, ...).
    Setting,
    Blank,
    Collection,
    Unknown(String),
}

impl HubItemKind {
    fn as_str(&self) -> &str {
        match self {
            Self::Category => "category",
            Self::Action => "action",
            Self::System => "system",
            Self::Folder => "folder",
            Self::ZapScript => "zapscript",
            Self::Search => "search",
            Self::Setting => "setting",
            Self::Blank => "blank",
            Self::Collection => "collection",
            Self::Unknown(raw) => raw.as_str(),
        }
    }

    fn from_str(raw: &str) -> Self {
        match raw {
            "category" => Self::Category,
            "action" => Self::Action,
            "system" => Self::System,
            "folder" => Self::Folder,
            "zapscript" => Self::ZapScript,
            "search" => Self::Search,
            "setting" => Self::Setting,
            "blank" => Self::Blank,
            "collection" => Self::Collection,
            other => Self::Unknown(other.to_string()),
        }
    }

    /// True for kinds this build actually knows how to render and target.
    /// `Unknown` (a newer build's item, or a typo) still round-trips on save
    /// but is skipped when projecting the layout for display: see
    /// `HubLayout::visible`.
    fn renderable(&self) -> bool {
        !matches!(self, Self::Unknown(_))
    }
}

/// One Hub tile. Fields are used per-kind: `id` for `category`/`action`/
/// `system` and for `collection` (the deck id), `path` for `folder`, `script` (+ optional `system`/`path` as a
/// cover-art hint) for `zapscript`, and `query`/`systems`/`tags` (+ optional
/// `path` as a folder limit) for `search`. `name`/`icon` are optional
/// overrides available on any kind. `Blank` uses none of them.
///
/// `relative` is Core's launcher-relative path for a pinned game or folder
/// (`SNES/USA/Game.sfc`, `SNES/USA`), stored verbatim as Core reported it.
/// It survives the media moving to another drive, which `path` (Core's
/// absolute path at pin time) does not. Empty on a hand-written tile and on
/// one pinned before Core reported it.
///
/// `live` marks a `folder` read straight from disk (`media.browse` `live`)
/// instead of from Core's index: a `MiSTer` menu folder of `.mgl` or `.rbf`
/// files. A live folder has no `system` and no `relative`; `path` is the
/// folder as picked.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HubItem {
    pub kind_raw: String,
    pub id: String,
    pub path: String,
    pub relative: String,
    pub script: String,
    pub name: String,
    pub icon: String,
    pub system: String,
    /// A saved search's text; empty matches every name.
    pub query: String,
    /// The systems a saved search covers; empty searches all of them.
    pub systems: Vec<String>,
    /// A saved search's `type:value` tags, sent to Core as written.
    pub tags: Vec<String>,
    pub live: bool,
}

/// A list as a set: trimmed, without blanks or repeats, in one order.
fn as_set(values: &[String]) -> Vec<&str> {
    let mut values: Vec<&str> = values
        .iter()
        .map(|v| v.trim())
        .filter(|v| !v.is_empty())
        .collect();
    values.sort_unstable();
    values.dedup();
    values
}

/// Whether `item` runs this search: the query however it is cased, the
/// systems and tags in any order, and the same folder limit.
fn same_search(
    item: &HubItem,
    query: &str,
    systems: &[String],
    tags: &[String],
    path: &str,
) -> bool {
    item.query.trim().to_lowercase() == query.trim().to_lowercase()
        && as_set(&item.systems) == as_set(systems)
        && as_set(&item.tags) == as_set(tags)
        && item.path == path
}

impl HubItem {
    pub fn kind(&self) -> HubItemKind {
        HubItemKind::from_str(&self.kind_raw)
    }

    fn category(id: &str) -> Self {
        Self {
            kind_raw: HubItemKind::Category.as_str().to_string(),
            id: id.to_string(),
            ..Self::default()
        }
    }

    fn action(id: &str) -> Self {
        Self {
            kind_raw: HubItemKind::Action.as_str().to_string(),
            id: id.to_string(),
            ..Self::default()
        }
    }

    fn live_folder(path: &str) -> Self {
        Self {
            kind_raw: HubItemKind::Folder.as_str().to_string(),
            path: path.to_string(),
            live: true,
            ..Self::default()
        }
    }

    /// A `folder` read straight from disk; see the struct doc comment.
    pub fn is_live_folder(&self) -> bool {
        self.live && self.kind() == HubItemKind::Folder
    }
}

/// The built-in action ids, in the order a fresh layout seeds them.
/// Visibility of some of these (`resume`, `update`) is conditional and
/// decided at render time from live state (Recents/internet/build
/// flags) — the layout just records that the tile exists and where it
/// sits.
pub const BUILT_IN_ACTIONS: &[&str] = &[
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

/// Built-in actions a layout never gets on its own: "Add item…" offers
/// them, and once added they are tracked in `known` like any other.
/// Disliked is here because nobody plays from it; it is where a dislike
/// is reviewed or taken back. Music and Switch profile are for the people
/// who want them one press from the Hub.
pub const OFFERED_ACTIONS: &[&str] = &["disliked", "music", "switchprofile"];

/// The persisted Hub layout.
///
/// `known` is a reconciliation ledger, not a visibility list: every
/// `category`/`action` key the user has EVER seen, whether or not it's
/// currently in `items`. On boot, once Core's category list has actually
/// loaded, `HubLayout::reconcile` diffs the detected categories against
/// `known` — anything new gets appended to `items` (landing at the end,
/// like an app installed on a phone) and added to `known`. A category the
/// user removed from `items` stays in `known`, so it does NOT come back —
/// that's what makes "delete a tile" stick. `known` never tracks
/// `system`/`folder`/`zapscript`/`search`/`blank` entries; those are always
/// explicitly user-authored (by hand-editing config, or later an edit UI),
/// never auto-discovered, so there's nothing to reconcile them against.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HubLayout {
    pub known: Vec<String>,
    pub items: Vec<HubItem>,
}

impl HubLayout {
    /// Layout entries this build can actually render, in order — skips
    /// `Collection`/`Unknown` kinds (see `HubItemKind::renderable`). What
    /// the Hub renders.
    pub fn visible(&self) -> impl Iterator<Item = &HubItem> {
        self.items.iter().filter(|item| item.kind().renderable())
    }

    /// True when this layout has never been seeded at all: the state a
    /// brand-new install (or a config predating this feature) starts in.
    /// Distinct from "seeded but the user emptied it": an empty `items`
    /// with a non-empty `known` is a deliberate empty Hub, not a fresh
    /// install, and must NOT be re-seeded. The Hub driver reads it so the
    /// bootstrap placeholder branch can key off this instead of
    /// `item_count() == 0`: with remove-leaves-a-gap plus trailing-blank
    /// trimming, a seeded layout the user has emptied out (every item a
    /// trailing blank, all trimmed away) is a real, reachable
    /// `item_count() == 0` state now, and must render as an empty Hub, not
    /// snap back to fake placeholder tiles.
    pub fn is_unseeded(&self) -> bool {
        self.known.is_empty() && self.items.is_empty()
    }

    /// Reconcile against Core's currently-detected category list. Returns
    /// `true` when the layout changed (the caller should persist).
    ///
    /// Two cases, both additive-only — this never removes an item or a
    /// `known` entry, so an unreachable/mid-scan Core (which reports zero
    /// or a partial category list) can never destroy a hand-arranged
    /// layout:
    ///
    /// - **Unseeded** (`is_unseeded`): take a full snapshot — every
    ///   detected category not in `migrate_hidden_categories`, then every
    ///   built-in action — as the layout's starting point. Skipped entirely
    ///   when `detected_categories` is empty, so a first-ever boot with
    ///   Core down or mid-scan does not seed an actions-only layout; the
    ///   caller should call this again on the next real category refresh
    ///   until it returns `true`.
    /// - **Already seeded**: append any detected category whose
    ///   `"category:<id>"` key isn't in `known` yet — same "lands at the
    ///   end" rule, new items only. A built-in action this layout has never
    ///   seen (one a newer build introduced) lands the same way, once.
    pub fn reconcile(
        &mut self,
        detected_categories: &[String],
        migrate_hidden_categories: &[String],
    ) -> bool {
        if self.is_unseeded() {
            if detected_categories.is_empty() {
                return false;
            }
            // Resume seeds first, ahead of every category, so it lands in
            // the top-left cell by default: the highest-value action, and
            // the one the startup focus special case already seats on
            // regardless of where it sits. Depends on
            // `BUILT_IN_ACTIONS[0] == "resume"`.
            let resume_id = BUILT_IN_ACTIONS[0];
            self.known.push(format!("action:{resume_id}"));
            self.items.push(HubItem::action(resume_id));
            for id in detected_categories {
                let key = format!("category:{id}");
                self.known.push(key.clone());
                if !migrate_hidden_categories.iter().any(|hidden| hidden == id) {
                    self.items.push(HubItem::category(id));
                }
            }
            for id in &BUILT_IN_ACTIONS[1..] {
                self.known.push(format!("action:{id}"));
                self.items.push(HubItem::action(id));
            }
            return true;
        }

        let mut changed = false;
        for id in detected_categories {
            let key = format!("category:{id}");
            if self.known.iter().any(|k| k == &key) {
                continue;
            }
            self.known.push(key);
            self.items.push(HubItem::category(id));
            changed = true;
        }
        for id in BUILT_IN_ACTIONS {
            let key = format!("action:{id}");
            if self.known.iter().any(|k| k == &key) {
                continue;
            }
            self.known.push(key);
            self.items.push(HubItem::action(id));
            changed = true;
        }
        changed
    }

    /// Indices into `items` for entries `visible()` yields, in order — the
    /// mapping from a UI-facing visible index back to the real position in
    /// `items`. Needed because `visible()` filters out unrenderable kinds
    /// (`Collection`/`Unknown`) this build never creates but must still
    /// round-trip, so a visible index and an `items` index can diverge
    /// whenever one is present.
    fn visible_indices(&self) -> Vec<usize> {
        self.items
            .iter()
            .enumerate()
            .filter(|(_, item)| item.kind().renderable())
            .map(|(i, _)| i)
            .collect()
    }

    /// Board-model move: swap the `from`-th visible item with whatever
    /// occupies the `to`-th visible position — a tile, or a `blank`. Always
    /// exactly two cells change; nothing else in the layout ever shifts, so
    /// a gap the user deliberately left stays exactly where they left it.
    /// `to` past the current visible end pads with fresh `blank` entries
    /// until it exists (pushing onto a brand-new page mid-move), so the
    /// only rejected input is an out-of-range `from` or `from == to`.
    pub fn place_visible_item(&mut self, from: usize, to: usize) -> bool {
        let indices = self.visible_indices();
        if from >= indices.len() || from == to {
            return false;
        }
        while self.visible_indices().len() <= to {
            self.items.push(HubItem {
                kind_raw: HubItemKind::Blank.as_str().to_string(),
                ..HubItem::default()
            });
        }
        let indices = self.visible_indices();
        self.items.swap(indices[from], indices[to]);
        true
    }

    /// Origin-anchored placement for a Move session. Rebuilds `self` from
    /// `base` — the layout exactly as it stood when the move was armed —
    /// then places the item at `base`'s `origin`-th visible position onto
    /// the `to`-th visible position. Unlike `place_visible_item`, repeated
    /// calls with the same `base`/`origin` and a changing `to` are NOT
    /// chained: every call starts over from `base`, so at most one other
    /// tile is ever displaced from where `base` had it — the one currently
    /// occupying `to` — and any tile a previous call displaced snaps back
    /// home. This is what makes a Move session read as "carrying one tile
    /// around a static board" instead of dragging a trail of swaps behind
    /// it. `origin == to` is a legal no-op that still returns `true` — a
    /// held tile landing back on its own cell is a full restore, not a
    /// rejected move (contrast `place_visible_item`, which rejects
    /// `from == to`). Only an out-of-range `origin` (against `base`) fails.
    pub fn reseat_held_item(&mut self, base: &Self, origin: usize, to: usize) -> bool {
        if origin >= base.visible_indices().len() {
            return false;
        }
        self.clone_from(base);
        if origin == to {
            return true;
        }
        self.place_visible_item(origin, to)
    }

    /// Drop trailing `blank` entries — ones after the last non-blank item.
    /// Leading and interior blanks are the user's deliberate gaps and are
    /// never touched; a trailing blank is indistinguishable on screen from
    /// ordinary page padding, so it doesn't belong in the saved file. Also
    /// what cleans up a blank a move created (to reach a new page) and then
    /// moved away from again.
    pub fn trim_trailing_blanks(&mut self) {
        while matches!(self.items.last(), Some(item) if item.kind() == HubItemKind::Blank) {
            self.items.pop();
        }
    }

    /// Remove the `index`-th visible item by turning its cell into a
    /// `blank` — board-model removal, so nothing after it shifts. `known`
    /// is left untouched for `category`/`action` kinds — see the struct doc
    /// comment for why that's what makes a removal stick instead of the
    /// item reappearing on the next `reconcile`. Trims trailing blanks
    /// afterward (see `trim_trailing_blanks`), so removing the last real
    /// tile on the page shrinks the layout rather than leaving a dangling
    /// blank at the end.
    pub fn remove_visible_item(&mut self, index: usize) -> bool {
        let indices = self.visible_indices();
        let Some(&real) = indices.get(index) else {
            return false;
        };
        self.items[real] = HubItem {
            kind_raw: HubItemKind::Blank.as_str().to_string(),
            ..HubItem::default()
        };
        self.trim_trailing_blanks();
        true
    }

    /// Set the `index`-th visible item's display name. An empty `name`
    /// restores the kind's own name, and the key leaves the saved file.
    /// A blank cell has no name to set.
    pub fn set_visible_name(&mut self, index: usize, name: &str) -> bool {
        self.set_visible_field(index, name, |item| &mut item.name)
    }

    /// Set the `index`-th visible item's icon: an absolute image path, or a
    /// file name matched in the custom `hub` folder. Empty restores the
    /// kind's own art.
    pub fn set_visible_icon(&mut self, index: usize, icon: &str) -> bool {
        self.set_visible_field(index, icon, |item| &mut item.icon)
    }

    fn set_visible_field(
        &mut self,
        index: usize,
        value: &str,
        field: impl Fn(&mut HubItem) -> &mut String,
    ) -> bool {
        let indices = self.visible_indices();
        let Some(&real) = indices.get(index) else {
            return false;
        };
        let item = &mut self.items[real];
        if item.kind() == HubItemKind::Blank {
            return false;
        }
        let slot = field(item);
        if slot == value {
            return false;
        }
        value.clone_into(slot);
        true
    }

    /// Keys from `known` (`"category:<id>"` / `"action:<id>"`) not
    /// currently present in `items` — the "Add item…" grab bag's contents,
    /// in `known` order. A removed tile only ever comes back through this
    /// path, never automatically (see `reconcile`).
    pub fn available_known(&self) -> Vec<String> {
        let offered = OFFERED_ACTIONS
            .iter()
            .map(|id| format!("action:{id}"))
            .filter(|key| !self.known.contains(key));
        self.known
            .iter()
            .cloned()
            .chain(offered)
            .filter(|key| {
                !self
                    .items
                    .iter()
                    .any(|item| &format!("{}:{}", item.kind_raw, item.id) == key)
            })
            .collect()
    }

    /// Board-model add: a `category`/`action` entry from `known` (see
    /// `available_known`), or a fresh, untracked `blank` spacer
    /// (`kind == "blank"`, `id` ignored — blanks are never tracked in
    /// `known`, see the struct doc comment). Lands on the `target`-th
    /// visible position when that cell is currently a `blank` (the cell the
    /// user's cursor is on); otherwise appended after the last real tile.
    /// Returns `false` for a `category`/`action` key not actually in
    /// `known`, or already present in `items`.
    pub fn add_item(&mut self, kind: &str, id: &str, target: usize) -> bool {
        let is_blank_entry = kind == "blank";
        let entry = if is_blank_entry {
            HubItem {
                kind_raw: HubItemKind::Blank.as_str().to_string(),
                ..HubItem::default()
            }
        } else {
            let key = format!("{kind}:{id}");
            let offered = kind == "action" && OFFERED_ACTIONS.contains(&id);
            if !offered && !self.known.iter().any(|k| k == &key) {
                return false;
            }
            if self
                .items
                .iter()
                .any(|item| item.kind_raw == kind && item.id == id)
            {
                return false;
            }
            let entry = match kind {
                "category" => HubItem::category(id),
                "action" => HubItem::action(id),
                _ => return false,
            };
            if !self.known.contains(&key) {
                self.known.push(key);
            }
            entry
        };
        let indices = self.visible_indices();
        if let Some(&real) = indices.get(target) {
            if self.items[real].kind() == HubItemKind::Blank {
                self.items[real] = entry;
                // Trimming here can only ever remove blanks that come
                // AFTER what was just placed (the invariant: nothing
                // before the placed cell ever shifts), so it's always
                // safe, even for a blank-kind entry replacing another
                // blank — a self-canceling no-op nobody would actually do.
                self.trim_trailing_blanks();
                return true;
            }
        }
        self.items.push(entry);
        // A freshly appended blank spacer IS the trailing entry right
        // now — trimming here would delete the very thing the user just
        // asked to add. Only clean up pre-existing dangling blanks when
        // what landed at the end is a real tile.
        if !is_blank_entry {
            self.trim_trailing_blanks();
        }
        true
    }

    /// Place a fully-specified `system`/`folder`/`zapscript` shortcut
    /// created from a browse screen's "Add to Hub" context-menu action.
    /// Unlike `add_item`, these kinds are never tracked in `known` (see the
    /// struct doc comment — they're always user-authored, never
    /// auto-discovered), so there is no key to validate against here.
    /// A context menu on Systems/Games has no Hub cursor cell to target the
    /// way the Hub's own "Add item…" does, so the tile takes the first
    /// visible `blank` (the gap a removed tile left) and is appended after
    /// the last tile only when there is none. Returns `false` only for a
    /// `kind` this isn't valid for.
    #[allow(
        clippy::too_many_arguments,
        reason = "one field per HubItem column, mirrors the struct shape directly"
    )]
    pub fn add_target_item(
        &mut self,
        kind: &str,
        id: &str,
        path: &str,
        relative: &str,
        script: &str,
        name: &str,
        icon: &str,
        system: &str,
    ) -> bool {
        let kind_enum = HubItemKind::from_str(kind);
        if !matches!(
            kind_enum,
            HubItemKind::System
                | HubItemKind::Folder
                | HubItemKind::ZapScript
                | HubItemKind::Collection
        ) {
            return false;
        }
        self.place_in_first_gap(HubItem {
            kind_raw: kind.to_string(),
            id: id.to_string(),
            path: path.to_string(),
            relative: relative.to_string(),
            script: script.to_string(),
            name: name.to_string(),
            icon: icon.to_string(),
            system: system.to_string(),
            ..HubItem::default()
        });
        true
    }

    /// Filling a blank changes that one cell and nothing else; a push lands
    /// at the true end. Neither leaves a trailing blank behind, so there is
    /// nothing to trim.
    fn place_in_first_gap(&mut self, entry: HubItem) {
        let gap = self
            .visible_indices()
            .into_iter()
            .find(|&real| self.items[real].kind() == HubItemKind::Blank);
        match gap {
            Some(real) => self.items[real] = entry,
            None => self.items.push(entry),
        }
    }

    /// Place a `search` tile created from the Search results' "Add to Hub",
    /// where `add_target_item` would place a shortcut. `path` limits the
    /// search to a folder. Returns `false` for a search with nothing to
    /// search on.
    pub fn add_search_item(
        &mut self,
        query: &str,
        systems: &[String],
        tags: &[String],
        path: &str,
        name: &str,
    ) -> bool {
        let query = query.trim();
        if query.is_empty() && systems.is_empty() && tags.is_empty() && path.is_empty() {
            return false;
        }
        self.place_in_first_gap(HubItem {
            kind_raw: HubItemKind::Search.as_str().to_string(),
            path: path.to_string(),
            name: name.to_string(),
            query: query.to_string(),
            systems: systems.to_vec(),
            tags: tags.to_vec(),
            ..HubItem::default()
        });
        true
    }

    /// Place a live `folder` tile for `path`. With a `target`, it lands
    /// where the Hub's own "Add item…" puts a tile: on that visible cell
    /// when it is a `blank`, after the last tile otherwise. Without one, as
    /// a browse screen's "Add to Hub" places a shortcut: the first gap, or
    /// the end. Returns `false` for an empty path or a folder already
    /// pinned live.
    pub fn add_live_folder(&mut self, path: &str, target: Option<usize>) -> bool {
        if path.is_empty() || self.live_folder_position(path).is_some() {
            return false;
        }
        let entry = HubItem::live_folder(path);
        match target {
            Some(target) => self.place_at_target(entry, target),
            None => self.place_in_first_gap(entry),
        }
        true
    }

    /// Place a `zapscript` tile for one file picked on the Hub's own "Add
    /// item…" browser, where `add_live_folder` puts a tile with a target.
    /// `script` is Core's launch text for `path`. Returns `false` when
    /// either is empty or the file already has a tile.
    pub fn add_picked_file(&mut self, path: &str, script: &str, name: &str, target: usize) -> bool {
        if path.is_empty()
            || script.trim().is_empty()
            || self
                .target_position(HubItemKind::ZapScript.as_str(), "", path, "", script, "")
                .is_some()
        {
            return false;
        }
        let entry = HubItem {
            kind_raw: HubItemKind::ZapScript.as_str().to_string(),
            path: path.to_string(),
            script: script.to_string(),
            name: name.to_string(),
            ..HubItem::default()
        };
        self.place_at_target(entry, target);
        true
    }

    /// The Hub's own "Add item…" placement: the `target`-th visible cell
    /// when it is a `blank`, after the last tile otherwise.
    fn place_at_target(&mut self, entry: HubItem, target: usize) {
        let indices = self.visible_indices();
        match indices.get(target) {
            Some(&real) if self.items[real].kind() == HubItemKind::Blank => {
                self.items[real] = entry;
            }
            _ => self.items.push(entry),
        }
        self.trim_trailing_blanks();
    }

    /// The visible position of the live `folder` tile for `path`.
    pub fn live_folder_position(&self, path: &str) -> Option<usize> {
        self.visible_indices()
            .into_iter()
            .position(|real| self.items[real].is_live_folder() && self.items[real].path == path)
    }

    /// Pin a Settings root tile. It lands on the `target`-th visible cell
    /// when that cell is a blank (the Hub's own "Add item" on an empty
    /// cell), otherwise in the first gap, otherwise at the end. Returns
    /// `false` for an empty id or a page already pinned.
    pub fn add_setting_item(&mut self, id: &str, target: Option<usize>) -> bool {
        if id.is_empty() || self.setting_position(id).is_some() {
            return false;
        }
        let entry = HubItem {
            kind_raw: HubItemKind::Setting.as_str().to_string(),
            id: id.to_string(),
            ..HubItem::default()
        };
        let cell = target.and_then(|target| self.visible_indices().get(target).copied());
        if let Some(real) = cell {
            if self.items[real].kind() == HubItemKind::Blank {
                self.items[real] = entry;
                self.trim_trailing_blanks();
                return true;
            }
        }
        self.place_in_first_gap(entry);
        true
    }

    /// The visible position of the pinned Settings tile for page `id`.
    pub fn setting_position(&self, id: &str) -> Option<usize> {
        self.visible_indices().into_iter().position(|real| {
            let item = &self.items[real];
            item.kind() == HubItemKind::Setting && item.id == id
        })
    }

    /// The visible position of the `search` tile that runs this search,
    /// when one is already on the Hub.
    pub fn search_position(
        &self,
        query: &str,
        systems: &[String],
        tags: &[String],
        path: &str,
    ) -> Option<usize> {
        self.visible_indices().into_iter().position(|real| {
            let item = &self.items[real];
            item.kind() == HubItemKind::Search && same_search(item, query, systems, tags, path)
        })
    }

    /// The visible position of the tile a browse screen's "Add to Hub"
    /// would create for this target, when one is already on the Hub. A
    /// system matches by id. A game or folder matches by system and
    /// launcher-relative path when both sides carry one (the only identity
    /// that survives the media moving drives), then by absolute path, and
    /// a game last by its launch script. A hand-written `zapscript` tile
    /// with other wording for the same game is not found.
    #[allow(
        clippy::too_many_arguments,
        reason = "one field per HubItem column, mirrors add_target_item"
    )]
    pub fn target_position(
        &self,
        kind: &str,
        id: &str,
        path: &str,
        relative: &str,
        script: &str,
        system: &str,
    ) -> Option<usize> {
        let wanted = HubItemKind::from_str(kind);
        self.visible_indices().into_iter().position(|real| {
            let item = &self.items[real];
            // A live folder is found by `live_folder_position` only: the
            // same path pinned from the index is a different tile.
            if item.kind() != wanted || item.live {
                return false;
            }
            match wanted {
                HubItemKind::System => !id.is_empty() && item.id == id,
                // Deck ids are case-insensitive.
                HubItemKind::Collection => !id.is_empty() && item.id.eq_ignore_ascii_case(id),
                HubItemKind::Folder | HubItemKind::ZapScript => {
                    let both_relative = !item.relative.is_empty() && !relative.is_empty();
                    if both_relative
                        && item.relative == relative
                        && (item.system.is_empty() || system.is_empty() || item.system == system)
                    {
                        return true;
                    }
                    if !item.path.is_empty() && !path.is_empty() {
                        return item.path == path;
                    }
                    // Two relative paths that differ name two files; the
                    // script cannot make them one.
                    !both_relative
                        && wanted == HubItemKind::ZapScript
                        && !script.is_empty()
                        && item.script == script
                }
                _ => false,
            }
        })
    }

    /// Re-seed the layout from scratch — "Reset layout" in the View menu.
    /// Drops every existing item and `known` entry (folders, `ZapScript`
    /// tiles, and blanks included, none of which `known` tracks in the
    /// first place) and reseeds from `detected_categories` plus the
    /// built-in actions, the same starting point a fresh install seeds to.
    /// Unlike `reconcile`, this is unconditional even on an already-seeded
    /// layout; empty `detected_categories` still clears down to just the
    /// built-in actions rather than leaving stale categories behind.
    pub fn reset(&mut self, detected_categories: &[String]) {
        self.known.clear();
        self.items.clear();
        // Resume first — see `reconcile`'s unseeded branch for why.
        let resume_id = BUILT_IN_ACTIONS[0];
        self.known.push(format!("action:{resume_id}"));
        self.items.push(HubItem::action(resume_id));
        for id in detected_categories {
            self.known.push(format!("category:{id}"));
            self.items.push(HubItem::category(id));
        }
        for id in &BUILT_IN_ACTIONS[1..] {
            self.known.push(format!("action:{id}"));
            self.items.push(HubItem::action(id));
        }
    }
}

#[derive(Deserialize, Default)]
struct RawHub {
    #[serde(default)]
    known: Vec<String>,
    #[serde(default)]
    items: Vec<RawHubItem>,
}

#[derive(Deserialize, Default)]
struct RawHubItem {
    #[serde(rename = "type", default)]
    kind: String,
    #[serde(default)]
    id: String,
    #[serde(default)]
    path: String,
    #[serde(default)]
    relative: String,
    #[serde(default)]
    script: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    icon: String,
    #[serde(default)]
    system: String,
    #[serde(default)]
    query: String,
    #[serde(default, deserialize_with = "string_or_list")]
    systems: Vec<String>,
    #[serde(default, deserialize_with = "string_or_list")]
    tags: Vec<String>,
    #[serde(default)]
    live: bool,
}

/// A list key that also takes one bare string, so a hand-written
/// `systems = "SNES"` reads as one system instead of failing the whole
/// layout. Blank entries are dropped.
fn string_or_list<'de, D>(deserializer: D) -> Result<Vec<String>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum OneOrMany {
        One(String),
        Many(Vec<String>),
    }
    let values = match OneOrMany::deserialize(deserializer)? {
        OneOrMany::One(value) => vec![value],
        OneOrMany::Many(values) => values,
    };
    Ok(values
        .into_iter()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
        .collect())
}

#[derive(Deserialize, Default)]
struct RawHubRoot {
    #[serde(default)]
    hub: RawHub,
}

/// Whether `[hub]` in this config text parses. `config::load_config` runs
/// it so a layout that will not load is part of the one reported fault.
pub(crate) fn check_source(src: &str) -> Result<(), toml::de::Error> {
    toml::from_str::<RawHubRoot>(src).map(|_| ())
}

/// Load the Hub layout from `frontend.toml`. Read side only: an
/// independent top-level parse of the same file `config.rs::load_config`
/// reads, re-reading config rather than threading a shared parse through.
/// A missing or malformed file returns an empty (unseeded) layout, the
/// same fallback shape `load_config` uses; `load_config` reports why.
pub fn load_hub_layout(path: &Path) -> HubLayout {
    let raw: RawHubRoot = match crate::config::read_config_source(path) {
        Ok(Some(source)) => toml::from_str(&source.text).unwrap_or_default(),
        Ok(None) | Err(_) => RawHubRoot::default(),
    };
    HubLayout {
        known: raw.hub.known,
        items: raw
            .hub
            .items
            .into_iter()
            .map(|raw| HubItem {
                kind_raw: raw.kind,
                id: raw.id,
                path: raw.path,
                relative: raw.relative,
                script: raw.script,
                name: raw.name,
                icon: raw.icon,
                system: raw.system,
                query: raw.query,
                systems: raw.systems,
                tags: raw.tags,
                live: raw.live,
            })
            .collect(),
    }
}

/// Persist the Hub layout into `frontend.toml`, format-preserving (see
/// `config.rs`'s "Format-preserving writes" section — `[hub]` gets the same
/// treatment as `[settings]`). Rewrites `[hub.known]` and the full
/// `[[hub.items]]` array of tables unconditionally when either changed;
/// unrelated sections and their comments/formatting are untouched.
pub fn save_hub_layout(path: &Path, layout: &HubLayout) -> Result<(), String> {
    let mut file = crate::config::read_config_document(path)?;

    let hub = crate::config::section_mut(&mut file.doc, "hub", path)?;

    crate::config::set_string_list(hub, "known", &layout.known);

    let mut items = toml_edit::ArrayOfTables::new();
    for item in &layout.items {
        let mut table = toml_edit::Table::new();
        table.insert("type", toml_edit::value(item.kind_raw.as_str()));
        if !item.id.is_empty() {
            table.insert("id", toml_edit::value(item.id.as_str()));
        }
        if !item.path.is_empty() {
            table.insert("path", toml_edit::value(item.path.as_str()));
        }
        if !item.relative.is_empty() {
            table.insert("relative", toml_edit::value(item.relative.as_str()));
        }
        if !item.script.is_empty() {
            table.insert("script", toml_edit::value(item.script.as_str()));
        }
        if !item.name.is_empty() {
            table.insert("name", toml_edit::value(item.name.as_str()));
        }
        if !item.icon.is_empty() {
            table.insert("icon", toml_edit::value(item.icon.as_str()));
        }
        if !item.system.is_empty() {
            table.insert("system", toml_edit::value(item.system.as_str()));
        }
        if !item.query.is_empty() {
            table.insert("query", toml_edit::value(item.query.as_str()));
        }
        if item.live {
            table.insert("live", toml_edit::value(true));
        }
        for (key, values) in [("systems", &item.systems), ("tags", &item.tags)] {
            if !values.is_empty() {
                let list: toml_edit::Array = values.iter().map(String::as_str).collect();
                table.insert(key, toml_edit::value(list));
            }
        }
        items.push(table);
    }
    hub.insert("items", toml_edit::Item::ArrayOfTables(items));

    file.write_if_changed(path)
}

#[cfg(test)]
mod tests {
    #![allow(
        clippy::expect_used,
        clippy::unwrap_used,
        reason = "tests should fail-fast on unexpected errors"
    )]

    use super::{load_hub_layout, save_hub_layout, HubItem, HubItemKind, HubLayout};
    use std::io::Write;

    fn write_tmp(contents: &str) -> tempfile::NamedTempFile {
        let mut f = tempfile::NamedTempFile::new().expect("tempfile");
        f.write_all(contents.as_bytes()).expect("write");
        f
    }

    #[test]
    fn missing_file_returns_unseeded_layout() {
        let layout = load_hub_layout(std::path::Path::new("/nonexistent/frontend.toml"));
        assert!(layout.known.is_empty());
        assert!(layout.items.is_empty());
    }

    #[test]
    fn a_file_that_is_not_utf8_keeps_its_layout_through_a_save() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("frontend.toml");
        let original: &[u8] =
            b"[[hub.items]]\ntype = \"folder\"\npath = \"/media/fat/games/SNES\"\nname = \"Pok\xE9mon\"\n";
        std::fs::write(&path, original).expect("write");

        let layout = load_hub_layout(&path);
        assert_eq!(layout.items.len(), 1);
        assert_eq!(layout.items[0].path, "/media/fat/games/SNES");
        assert_eq!(layout.items[0].name, "Pok\u{fffd}mon");

        save_hub_layout(&path, &layout).expect("save");
        assert!(String::from_utf8(std::fs::read(&path).expect("read")).is_ok());
        assert_eq!(load_hub_layout(&path), layout);
        assert_eq!(
            std::fs::read(crate::config::backup_path(&path)).expect("backup"),
            original
        );
    }

    #[test]
    fn a_save_over_a_file_that_will_not_parse_leaves_it_alone() {
        let src = "[hub\nknown = [\"category:Arcade\"]\n";
        let f = write_tmp(src);
        assert!(load_hub_layout(f.path()).items.is_empty());
        let mut layout = HubLayout::default();
        layout.items.push(HubItem::category("Arcade"));
        assert!(save_hub_layout(f.path(), &layout).is_err());
        assert_eq!(std::fs::read_to_string(f.path()).expect("read"), src);
    }

    #[test]
    fn round_trips_every_field() {
        let f = write_tmp(
            r#"
[hub]
known = ["category:Arcade", "action:resume"]

[[hub.items]]
type = "category"
id = "Arcade"

[[hub.items]]
type = "folder"
path = "/media/fat/games/SNES/Homebrew"
name = "Homebrew"

[[hub.items]]
type = "zapscript"
name = "Random NES"
script = "**launch.random:NES"
icon = "Dice"

[[hub.items]]
type = "blank"
"#,
        );
        let layout = load_hub_layout(f.path());
        assert_eq!(layout.known, vec!["category:Arcade", "action:resume"]);
        assert_eq!(layout.items.len(), 4);
        assert_eq!(layout.items[0].kind(), HubItemKind::Category);
        assert_eq!(layout.items[0].id, "Arcade");
        assert_eq!(layout.items[1].kind(), HubItemKind::Folder);
        assert_eq!(layout.items[1].path, "/media/fat/games/SNES/Homebrew");
        assert_eq!(layout.items[1].name, "Homebrew");
        assert_eq!(layout.items[2].kind(), HubItemKind::ZapScript);
        assert_eq!(layout.items[2].script, "**launch.random:NES");
        assert_eq!(layout.items[2].icon, "Dice");
        assert_eq!(layout.items[3].kind(), HubItemKind::Blank);
    }

    #[test]
    fn a_live_folder_round_trips_and_an_indexed_one_stays_unmarked() {
        let f = write_tmp(
            "[[hub.items]]\ntype = \"folder\"\npath = \"/media/fat/_RA_Cores\"\nlive = true\n\n\
             [[hub.items]]\ntype = \"folder\"\npath = \"/media/fat/games/SNES\"\nsystem = \"SNES\"\n",
        );
        let layout = load_hub_layout(f.path());
        assert!(layout.items[0].is_live_folder());
        assert!(!layout.items[1].live);
        save_hub_layout(f.path(), &layout).expect("save");
        let text = std::fs::read_to_string(f.path()).expect("read");
        assert_eq!(text.matches("live = true").count(), 1);
        assert_eq!(load_hub_layout(f.path()), layout);
    }

    #[test]
    fn a_live_folder_lands_on_the_focused_gap_or_the_first_one() {
        let mut layout = HubLayout::default();
        layout.items.push(HubItem::category("Arcade"));
        layout.items.push(HubItem {
            kind_raw: "blank".into(),
            ..HubItem::default()
        });
        layout.items.push(HubItem::action("settings"));
        assert!(layout.add_live_folder("/media/fat/_RA_Cores", Some(1)));
        assert!(layout.items[1].is_live_folder());
        // Focus on a tile: appended.
        assert!(layout.add_live_folder("/media/fat/_Favorites", Some(0)));
        assert_eq!(layout.items[3].path, "/media/fat/_Favorites");
        // Already pinned live: refused.
        assert!(!layout.add_live_folder("/media/fat/_RA_Cores", None));
        assert!(!layout.add_live_folder("", None));
        assert_eq!(
            layout.live_folder_position("/media/fat/_Favorites"),
            Some(3)
        );
    }

    #[test]
    fn a_picked_file_lands_on_the_target_gap_as_a_zapscript_tile() {
        let mut layout = HubLayout::default();
        layout.items.push(HubItem::category("Arcade"));
        layout.items.push(HubItem {
            kind_raw: "blank".into(),
            ..HubItem::default()
        });
        layout.items.push(HubItem::action("settings"));
        let path = "/media/fat/games/SNES/Super Metroid.sfc";
        let script = "**launch:\"/media/fat/games/SNES/Super Metroid.sfc\"";
        assert!(layout.add_picked_file(path, script, "Super Metroid", 1));
        let tile = &layout.items[1];
        assert_eq!(tile.kind(), HubItemKind::ZapScript);
        assert_eq!(tile.path, path);
        assert_eq!(tile.script, script);
        assert_eq!(tile.name, "Super Metroid");
        assert_eq!(
            layout.target_position("zapscript", "", path, "", script, ""),
            Some(1)
        );
        // Already pinned, or nothing to launch: refused.
        assert!(!layout.add_picked_file(path, script, "Super Metroid", 0));
        assert!(!layout.add_picked_file("/media/fat/a.sfc", " ", "a", 0));
        assert!(!layout.add_picked_file("", script, "a", 0));
        // Target on a tile: appended.
        assert!(layout.add_picked_file("/media/fat/b.sfc", "b", "b", 0));
        assert_eq!(layout.items[3].path, "/media/fat/b.sfc");
    }

    #[test]
    fn a_live_folder_and_an_indexed_folder_on_one_path_are_different_tiles() {
        let mut layout = HubLayout::default();
        assert!(layout.add_live_folder("/media/fat/games/SNES", None));
        assert_eq!(
            layout.target_position("folder", "", "/media/fat/games/SNES", "", "", "SNES"),
            None
        );
        assert!(layout.add_target_item(
            "folder",
            "",
            "/media/fat/games/SNES",
            "SNES",
            "",
            "",
            "",
            "SNES"
        ));
        assert_eq!(
            layout.target_position("folder", "", "/media/fat/games/SNES", "", "", "SNES"),
            Some(1)
        );
        assert_eq!(
            layout.live_folder_position("/media/fat/games/SNES"),
            Some(0)
        );
    }

    #[test]
    fn a_pinned_setting_takes_the_first_gap_once() {
        let mut layout = HubLayout {
            known: Vec::new(),
            items: vec![
                HubItem::action("favorites"),
                HubItem {
                    kind_raw: "blank".into(),
                    ..HubItem::default()
                },
                HubItem::action("settings"),
            ],
        };
        assert!(layout.add_setting_item("pageMusic", None));
        assert_eq!(layout.items[1].kind(), HubItemKind::Setting);
        assert_eq!(layout.items[1].id, "pageMusic");
        assert_eq!(layout.setting_position("pageMusic"), Some(1));
        assert!(!layout.add_setting_item("pageMusic", None), "pinned once");
        assert!(!layout.add_setting_item("", None));
        assert!(layout.add_setting_item("pageDisplayInterface", Some(0)));
        assert_eq!(
            layout.items.last().map(|item| item.id.as_str()),
            Some("pageDisplayInterface"),
            "a tile under the target is never replaced"
        );
    }

    #[test]
    fn a_pinned_setting_fills_the_blank_it_was_added_on() {
        let mut layout = HubLayout {
            known: Vec::new(),
            items: vec![
                HubItem {
                    kind_raw: "blank".into(),
                    ..HubItem::default()
                },
                HubItem {
                    kind_raw: "blank".into(),
                    ..HubItem::default()
                },
                HubItem::action("settings"),
            ],
        };
        assert!(layout.add_setting_item("pageMusic", Some(1)));
        assert_eq!(layout.items[1].kind(), HubItemKind::Setting);
        assert_eq!(layout.items[0].kind(), HubItemKind::Blank);
    }

    #[test]
    fn a_setting_tile_round_trips() {
        let mut layout = HubLayout::default();
        assert!(layout.add_setting_item("pageMusic", None));
        let file = write_tmp("");
        save_hub_layout(file.path(), &layout).expect("save");
        let loaded = load_hub_layout(file.path());
        assert_eq!(loaded.items, layout.items);
        assert_eq!(loaded.visible().count(), 1, "a setting tile renders");
    }

    #[test]
    fn unknown_type_parses_as_unknown_and_is_not_renderable() {
        let f = write_tmp("[[hub.items]]\ntype = \"future-kind\"\nid = \"x\"\n");
        let layout = load_hub_layout(f.path());
        assert_eq!(
            layout.items[0].kind(),
            HubItemKind::Unknown("future-kind".to_string())
        );
        assert_eq!(layout.visible().count(), 0);
    }

    #[test]
    fn a_pinned_deck_parses_renders_and_is_found_by_its_id() {
        let f = write_tmp("[[hub.items]]\ntype = \"collection\"\nid = \"0k3v9x2rq7bm\"\n");
        let mut layout = load_hub_layout(f.path());
        assert_eq!(layout.items[0].kind(), HubItemKind::Collection);
        assert_eq!(layout.visible().count(), 1);
        assert_eq!(
            layout.target_position("collection", "0K3V9X2RQ7BM", "", "", "", ""),
            Some(0)
        );
        assert!(layout.add_target_item("collection", "w3k8e7nd2p4x", "", "", "", "", "", ""));
        assert_eq!(layout.items[1].kind(), HubItemKind::Collection);
        assert_eq!(layout.items[1].id, "w3k8e7nd2p4x");
    }

    #[test]
    fn visible_skips_unrenderable_kinds_but_keeps_order_of_the_rest() {
        let mut layout = HubLayout::default();
        layout.items.push(HubItem::category("Arcade"));
        layout.items.push(HubItem {
            kind_raw: "future-kind".to_string(),
            ..HubItem::default()
        });
        layout.items.push(HubItem::action("settings"));
        let visible: Vec<&str> = layout.visible().map(|i| i.id.as_str()).collect();
        assert_eq!(visible, vec!["Arcade", "settings"]);
    }

    #[test]
    fn reconcile_seeds_a_fresh_layout_with_resume_first_then_categories_then_actions() {
        let mut layout = HubLayout::default();
        let changed = layout.reconcile(&["Arcade".to_string(), "Console".to_string()], &[]);
        assert!(changed);
        assert_eq!(
            layout.known,
            vec![
                "action:resume",
                "category:Arcade",
                "category:Console",
                "action:favorites",
                "action:liked",
                "action:playlater",
                "action:decks",
                "action:recents",
                "action:topplayed",
                "action:recommended",
                "action:search",
                "action:update",
                "action:settings",
            ]
        );
        let ids: Vec<&str> = layout.items.iter().map(|i| i.id.as_str()).collect();
        assert_eq!(
            ids,
            vec![
                "resume",
                "Arcade",
                "Console",
                "favorites",
                "liked",
                "playlater",
                "decks",
                "recents",
                "topplayed",
                "recommended",
                "search",
                "update",
                "settings"
            ]
        );
    }

    #[test]
    fn reconcile_does_not_seed_while_core_reports_zero_categories() {
        let mut layout = HubLayout::default();
        let changed = layout.reconcile(&[], &[]);
        assert!(!changed);
        assert!(layout.known.is_empty());
        assert!(layout.items.is_empty());
    }

    #[test]
    fn reconcile_migrates_previously_hidden_categories_as_known_but_absent() {
        let mut layout = HubLayout::default();
        layout.reconcile(
            &["Arcade".to_string(), "Console".to_string()],
            &["Console".to_string()],
        );
        // Known (so it won't re-seed later), but not in items (so it
        // doesn't reappear despite having been hidden pre-migration).
        assert!(layout.known.contains(&"category:Console".to_string()));
        assert!(!layout.items.iter().any(|i| i.id == "Console"));
        assert!(layout.items.iter().any(|i| i.id == "Arcade"));
    }

    #[test]
    fn reconcile_on_an_already_seeded_layout_only_appends_new_categories() {
        let mut layout = HubLayout::default();
        layout.reconcile(&["Arcade".to_string()], &[]);
        let seeded_len = layout.items.len();

        // Re-detecting the same category changes nothing.
        assert!(!layout.reconcile(&["Arcade".to_string()], &[]));
        assert_eq!(layout.items.len(), seeded_len);

        // A genuinely new category appends at the END, after the actions
        // the first seed already placed — not grouped back with Arcade.
        assert!(layout.reconcile(&["Arcade".to_string(), "Handheld".to_string()], &[]));
        assert_eq!(layout.items.last().unwrap().id, "Handheld");
        assert!(layout.known.contains(&"category:Handheld".to_string()));
    }

    #[test]
    fn reconcile_appends_a_new_built_in_action_to_a_seeded_layout_once() {
        let mut layout = HubLayout::default();
        layout.reconcile(&["Arcade".to_string()], &[]);
        // A layout an older build seeded: it has never seen Search.
        layout.known.retain(|k| k != "action:search");
        layout.items.retain(|i| i.id != "search");

        assert!(layout.reconcile(&["Arcade".to_string()], &[]));
        assert_eq!(layout.items.last().unwrap().id, "search");
        assert!(layout.known.contains(&"action:search".to_string()));

        // Removed by the user afterwards: `known` keeps it out for good.
        layout.items.retain(|i| i.id != "search");
        assert!(!layout.reconcile(&["Arcade".to_string()], &[]));
        assert!(!layout.items.iter().any(|i| i.id == "search"));
    }

    #[test]
    fn reconcile_never_re_adds_a_removed_item_because_known_still_has_it() {
        let mut layout = HubLayout::default();
        layout.reconcile(&["Arcade".to_string()], &[]);
        // Simulate the user deleting the Arcade tile (Phase D): drop from
        // items, `known` untouched.
        layout.items.retain(|i| i.id != "Arcade");
        assert!(!layout.items.iter().any(|i| i.id == "Arcade"));

        // Core reporting Arcade again (a later refresh) must not bring it
        // back — it's already in `known`.
        let changed = layout.reconcile(&["Arcade".to_string()], &[]);
        assert!(!changed);
        assert!(!layout.items.iter().any(|i| i.id == "Arcade"));
    }

    #[test]
    fn place_visible_item_swaps_the_two_cells_only() {
        let mut layout = HubLayout::default();
        layout.reconcile(&["A".to_string(), "B".to_string(), "C".to_string()], &[]);
        // resume, A, B, C, favorites, recents, update, settings
        assert!(layout.place_visible_item(1, 3));
        let ids: Vec<&str> = layout.items.iter().map(|i| i.id.as_str()).collect();
        // A and C trade places; nothing else moves.
        assert_eq!(
            ids,
            vec![
                "resume",
                "C",
                "B",
                "A",
                "favorites",
                "liked",
                "playlater",
                "decks",
                "recents",
                "topplayed",
                "recommended",
                "search",
                "update",
                "settings"
            ]
        );
    }

    #[test]
    fn place_visible_item_onto_an_interior_blank_replaces_only_that_blank() {
        let mut layout = HubLayout::default();
        layout.items.push(HubItem::action("resume"));
        layout.items.push(HubItem {
            kind_raw: "blank".to_string(),
            ..HubItem::default()
        });
        layout.items.push(HubItem {
            kind_raw: "blank".to_string(),
            ..HubItem::default()
        });
        layout.items.push(HubItem {
            kind_raw: "blank".to_string(),
            ..HubItem::default()
        });
        layout.items.push(HubItem::action("settings"));
        // resume, blank, blank, blank, settings
        assert!(layout.place_visible_item(4, 2));
        let ids: Vec<&str> = layout.items.iter().map(|i| i.id.as_str()).collect();
        let kinds: Vec<HubItemKind> = layout.items.iter().map(HubItem::kind).collect();
        assert_eq!(ids, vec!["resume", "", "settings", "", ""]);
        assert_eq!(
            kinds,
            vec![
                HubItemKind::Action,
                HubItemKind::Blank,
                HubItemKind::Action,
                HubItemKind::Blank,
                HubItemKind::Blank,
            ],
            "only the middle blank was consumed; the other two gaps must not move or vanish"
        );
    }

    #[test]
    fn place_visible_item_off_a_slot_leaves_a_blank_behind() {
        let mut layout = HubLayout::default();
        layout.reconcile(&["A".to_string(), "B".to_string()], &[]);
        layout.items.push(HubItem {
            kind_raw: "blank".to_string(),
            ..HubItem::default()
        });
        // resume, A, B, favorites, liked, playlater, decks, recents,
        // topplayed, recommended, search, update, settings, blank
        assert!(layout.place_visible_item(1, 13));
        assert_eq!(
            layout.items[1].kind(),
            HubItemKind::Blank,
            "A's old cell must become a blank, not shift anything else"
        );
        assert_eq!(layout.items[13].id, "A");
    }

    #[test]
    fn place_visible_item_past_the_end_pads_with_blanks() {
        let mut layout = HubLayout::default();
        layout.reconcile(&["A".to_string()], &[]);
        let count_before = layout.items.len();
        assert!(layout.place_visible_item(0, count_before + 2));
        assert_eq!(layout.items.len(), count_before + 3);
        assert_eq!(layout.items[count_before + 2].id, "resume");
        assert_eq!(layout.items[0].kind(), HubItemKind::Blank);
    }

    #[test]
    fn place_visible_item_no_ops_on_out_of_range_from_or_identical_indices() {
        let mut layout = HubLayout::default();
        layout.reconcile(&["A".to_string()], &[]);
        let before = layout.items.clone();
        assert!(!layout.place_visible_item(0, 0));
        assert!(!layout.place_visible_item(999, 0));
        assert_eq!(layout.items, before);
    }

    #[test]
    fn reseat_held_item_wraps_past_the_end_and_back_without_leftovers() {
        let mut base = HubLayout::default();
        base.reconcile(&["A".to_string()], &[]);
        let len = base.items.len();
        let mut layout = base.clone();

        // Wrapping up from the first page lands the held tile on the
        // reserve page, past the layout's end.
        let far = len + 9;
        assert!(layout.reseat_held_item(&base, 0, far));
        assert_eq!(layout.items.len(), far + 1);
        assert_eq!(layout.items[far].id, "resume");
        assert_eq!(layout.items[0].kind(), HubItemKind::Blank);

        // Wrapping back down restores the board; Accept's trim then
        // leaves nothing of the trip behind.
        assert!(layout.reseat_held_item(&base, 0, 0));
        layout.trim_trailing_blanks();
        assert_eq!(layout, base);
    }

    #[test]
    fn reseat_held_item_displaces_only_the_tile_currently_under_the_press() {
        let mut base = HubLayout::default();
        base.reconcile(&["A".to_string(), "B".to_string(), "C".to_string()], &[]);
        // resume, A, B, C, favorites, recents, update, settings
        let mut layout = base.clone();
        assert!(layout.reseat_held_item(&base, 1, 2));
        let ids: Vec<&str> = layout.items.iter().map(|i| i.id.as_str()).collect();
        assert_eq!(
            ids,
            vec![
                "resume",
                "B",
                "A",
                "C",
                "favorites",
                "liked",
                "playlater",
                "decks",
                "recents",
                "topplayed",
                "recommended",
                "search",
                "update",
                "settings"
            ],
            "one step: A and B trade places"
        );

        // A second press further along must NOT chain off the first
        // press's result -- B must snap back home and only C, the tile now
        // under the press, gets displaced.
        assert!(layout.reseat_held_item(&base, 1, 3));
        let ids: Vec<&str> = layout.items.iter().map(|i| i.id.as_str()).collect();
        assert_eq!(
            ids,
            vec![
                "resume",
                "C",
                "B",
                "A",
                "favorites",
                "liked",
                "playlater",
                "decks",
                "recents",
                "topplayed",
                "recommended",
                "search",
                "update",
                "settings"
            ],
            "B must return home; only C (currently under the press) is displaced"
        );
    }

    #[test]
    fn reseat_held_item_onto_its_own_origin_is_a_full_restore() {
        let mut base = HubLayout::default();
        base.reconcile(&["A".to_string(), "B".to_string()], &[]);
        let mut layout = base.clone();
        assert!(layout.reseat_held_item(&base, 1, 4));
        assert_ne!(
            layout.items, base.items,
            "sanity: the move actually changed something"
        );
        assert!(
            layout.reseat_held_item(&base, 1, 1),
            "landing back on the origin must succeed, unlike place_visible_item's from == to rejection"
        );
        assert_eq!(layout.items, base.items, "must reproduce base exactly");
    }

    #[test]
    fn reseat_held_item_past_the_end_does_not_accumulate_padding() {
        let mut base = HubLayout::default();
        base.reconcile(&["A".to_string()], &[]);
        let base_len = base.items.len();
        let mut layout = base.clone();
        assert!(layout.reseat_held_item(&base, 0, base_len + 2));
        assert_eq!(
            layout.items.len(),
            base_len + 3,
            "one press past the end pads exactly to the target"
        );

        // Stepping back inside base's range must drop that padding again,
        // not add to it -- each call rebuilds from `base`, it never chains.
        assert!(layout.reseat_held_item(&base, 0, 1));
        assert_eq!(
            layout.items.len(),
            base_len,
            "padding must not accumulate across presses"
        );
    }

    #[test]
    fn reseat_held_item_leaves_interior_blanks_the_user_left_untouched() {
        let mut base = HubLayout::default();
        base.items.push(HubItem::action("resume"));
        base.items.push(HubItem {
            kind_raw: "blank".to_string(),
            ..HubItem::default()
        });
        base.items.push(HubItem::action("settings"));
        // resume, blank, settings -- moving "resume" across the interior
        // blank onto "settings" must not disturb the blank.
        let mut layout = base.clone();
        assert!(layout.reseat_held_item(&base, 0, 2));
        let ids: Vec<&str> = layout.items.iter().map(|i| i.id.as_str()).collect();
        let kinds: Vec<HubItemKind> = layout.items.iter().map(HubItem::kind).collect();
        assert_eq!(ids, vec!["settings", "", "resume"]);
        assert_eq!(
            kinds,
            vec![HubItemKind::Action, HubItemKind::Blank, HubItemKind::Action,],
            "the interior blank must stay in place, untouched; only resume/settings trade"
        );
    }

    #[test]
    fn reseat_held_item_rejects_an_out_of_range_origin() {
        let mut base = HubLayout::default();
        base.reconcile(&["A".to_string()], &[]);
        let mut layout = base.clone();
        let before = layout.items.clone();
        assert!(!layout.reseat_held_item(&base, 999, 0));
        assert_eq!(
            layout.items, before,
            "a rejected reseat must not mutate `self`"
        );
    }

    #[test]
    fn trim_trailing_blanks_drops_only_the_run_after_the_last_real_item() {
        let mut layout = HubLayout::default();
        layout.items.push(HubItem {
            kind_raw: "blank".to_string(),
            ..HubItem::default()
        });
        layout.items.push(HubItem::action("resume"));
        layout.items.push(HubItem {
            kind_raw: "blank".to_string(),
            ..HubItem::default()
        });
        layout.items.push(HubItem {
            kind_raw: "blank".to_string(),
            ..HubItem::default()
        });
        layout.trim_trailing_blanks();
        let kinds: Vec<HubItemKind> = layout.items.iter().map(HubItem::kind).collect();
        assert_eq!(
            kinds,
            vec![HubItemKind::Blank, HubItemKind::Action],
            "the leading blank must survive; only the trailing run is dropped"
        );
    }

    #[test]
    fn remove_visible_item_leaves_a_gap_and_shifts_nothing() {
        let mut layout = HubLayout::default();
        layout.reconcile(&["Arcade".to_string(), "Console".to_string()], &[]);
        // resume, Arcade, Console, favorites, recents, update, settings
        assert!(layout.remove_visible_item(1));
        assert_eq!(layout.items[1].kind(), HubItemKind::Blank);
        assert_eq!(layout.items[2].id, "Console");
        assert!(layout.known.contains(&"category:Arcade".to_string()));
    }

    #[test]
    fn remove_visible_item_at_the_end_trims_rather_than_leaving_a_dangling_blank() {
        let mut layout = HubLayout::default();
        layout.reconcile(&["Arcade".to_string()], &[]);
        let last = layout.items.len() - 1;
        assert_eq!(layout.items[last].id, "settings");
        assert!(layout.remove_visible_item(last));
        assert_eq!(layout.items.last().unwrap().id, "update");
    }

    #[test]
    fn remove_visible_item_out_of_range_is_a_no_op() {
        let mut layout = HubLayout::default();
        layout.reconcile(&["Arcade".to_string()], &[]);
        assert!(!layout.remove_visible_item(999));
    }

    #[test]
    fn set_visible_name_and_icon_land_on_the_visible_item_and_round_trip() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("frontend.toml");
        let mut layout = HubLayout::default();
        layout.reconcile(&["Arcade".to_string()], &[]);
        // An unrenderable kind ahead of the target: visible index 1 is
        // still Arcade.
        layout.items.insert(
            0,
            HubItem {
                kind_raw: "future-kind".into(),
                ..HubItem::default()
            },
        );
        assert!(layout.set_visible_name(1, "Coin-op"));
        assert!(layout.set_visible_icon(1, "/media/usb0/art/arcade.png"));
        assert!(!layout.set_visible_name(1, "Coin-op"), "unchanged");
        assert_eq!(layout.items[2].id, "Arcade");
        assert_eq!(layout.items[2].name, "Coin-op");

        save_hub_layout(&path, &layout).expect("save");
        let loaded = load_hub_layout(&path);
        assert_eq!(loaded, layout);

        let mut reset = loaded;
        assert!(reset.set_visible_name(1, ""));
        assert!(reset.set_visible_icon(1, ""));
        save_hub_layout(&path, &reset).expect("save");
        let text = std::fs::read_to_string(&path).expect("read");
        assert!(!text.contains("name ="), "an empty name leaves the file");
        assert!(!text.contains("icon ="), "an empty icon leaves the file");
    }

    #[test]
    fn set_visible_name_skips_blanks_and_out_of_range() {
        let mut layout = HubLayout::default();
        layout.reconcile(&["Arcade".to_string(), "Console".to_string()], &[]);
        assert!(layout.remove_visible_item(1));
        assert!(!layout.set_visible_name(1, "Gap"));
        assert!(!layout.set_visible_icon(999, "/x.png"));
    }

    #[test]
    fn new_built_ins_seed_after_favorites_and_land_once_on_old_layouts() {
        let mut fresh = HubLayout::default();
        fresh.reconcile(&["Arcade".to_string()], &[]);
        let ids: Vec<&str> = fresh.items.iter().map(|i| i.id.as_str()).collect();
        assert_eq!(
            ids,
            [
                "resume",
                "Arcade",
                "favorites",
                "liked",
                "playlater",
                "decks",
                "recents",
                "topplayed",
                "recommended",
                "search",
                "update",
                "settings"
            ]
        );
        // A layout from before the lists: they land at the end, once, and a
        // removed one stays removed.
        let mut old = HubLayout {
            known: vec!["action:resume".into(), "action:favorites".into()],
            items: vec![HubItem::action("resume"), HubItem::action("favorites")],
        };
        assert!(old.reconcile(&[], &[]));
        assert!(old.items.iter().any(|i| i.id == "liked"));
        let liked = old
            .items
            .iter()
            .position(|i| i.id == "liked")
            .expect("liked");
        old.remove_visible_item(liked);
        assert!(!old.reconcile(&[], &[]));
        assert!(!old.items.iter().any(|i| i.id == "liked"));
    }

    #[test]
    fn disliked_is_offered_but_never_seeded() {
        let mut layout = HubLayout::default();
        layout.reconcile(&["Arcade".to_string()], &[]);
        assert!(!layout.items.iter().any(|i| i.id == "disliked"));
        assert!(!layout.reconcile(&["Arcade".to_string()], &[]));
        assert_eq!(
            layout.available_known(),
            vec!["action:disliked", "action:music", "action:switchprofile"]
        );
        assert!(layout.add_item("action", "disliked", 0));
        assert!(layout.items.iter().any(|i| i.id == "disliked"));
        assert_eq!(
            layout.available_known(),
            vec!["action:music", "action:switchprofile"]
        );
        let at = layout
            .items
            .iter()
            .position(|i| i.id == "disliked")
            .expect("disliked");
        layout.remove_visible_item(at);
        assert_eq!(
            layout.available_known(),
            vec!["action:disliked", "action:music", "action:switchprofile"]
        );
        let mut reset = HubLayout::default();
        reset.reset(&["Arcade".to_string()]);
        assert!(!reset.items.iter().any(|i| i.id == "disliked"));
    }

    #[test]
    fn available_known_lists_only_known_keys_missing_from_items() {
        let mut layout = HubLayout::default();
        layout.reconcile(&["Arcade".to_string()], &[]);
        // Disliked, Music and Switch profile are always on offer until
        // they are on the Hub.
        assert_eq!(
            layout.available_known(),
            vec!["action:disliked", "action:music", "action:switchprofile"]
        );
        let arcade_index = layout
            .items
            .iter()
            .position(|i| i.id == "Arcade")
            .expect("Arcade seeded");
        layout.remove_visible_item(arcade_index);
        assert_eq!(
            layout.available_known(),
            vec![
                "category:Arcade",
                "action:disliked",
                "action:music",
                "action:switchprofile"
            ]
        );
    }

    #[test]
    fn add_item_restores_a_removed_known_entry_into_the_gap_it_left() {
        let mut layout = HubLayout::default();
        layout.reconcile(&["Arcade".to_string()], &[]);
        let arcade_index = layout
            .items
            .iter()
            .position(|i| i.id == "Arcade")
            .expect("Arcade seeded");
        layout.remove_visible_item(arcade_index);
        assert_eq!(layout.items[arcade_index].kind(), HubItemKind::Blank);
        assert!(layout.add_item("category", "Arcade", arcade_index));
        assert_eq!(layout.items[arcade_index].id, "Arcade");
        assert_eq!(
            layout.available_known(),
            vec!["action:disliked", "action:music", "action:switchprofile"]
        );
    }

    #[test]
    fn add_item_targeting_a_non_blank_cell_appends_after_the_last_tile_instead() {
        let mut layout = HubLayout::default();
        layout.reconcile(
            &[
                "Arcade".to_string(),
                "Console".to_string(),
                "Handheld".to_string(),
            ],
            &[],
        );
        let handheld_index = layout
            .items
            .iter()
            .position(|i| i.id == "Handheld")
            .expect("Handheld seeded");
        layout.remove_visible_item(handheld_index);
        let before = layout.items.clone();
        // Target the "resume" cell (index 0) — not a blank, so the new
        // entry must not displace it.
        assert!(layout.add_item("category", "Handheld", 0));
        assert_eq!(&layout.items[..before.len()], before.as_slice());
        assert_eq!(layout.items.last().unwrap().id, "Handheld");
    }

    #[test]
    fn add_item_rejects_unknown_keys_and_duplicates() {
        let mut layout = HubLayout::default();
        layout.reconcile(&["Arcade".to_string()], &[]);
        let end = layout.items.len();
        assert!(!layout.add_item("category", "Console", end));
        assert!(!layout.add_item("category", "Arcade", end));
    }

    #[test]
    fn add_item_blank_appended_at_the_end_is_not_immediately_trimmed_away() {
        let mut layout = HubLayout::default();
        layout.reconcile(&["Arcade".to_string()], &[]);
        let end = layout.items.len();
        assert!(layout.add_item("blank", "", end));
        assert_eq!(
            layout.items.last().map(HubItem::kind),
            Some(HubItemKind::Blank),
            "a blank spacer the user just asked to add must survive, not be trimmed on arrival"
        );
    }

    #[test]
    fn add_item_blank_always_adds_an_untracked_spacer() {
        let mut layout = HubLayout::default();
        assert!(layout.add_item("blank", "", 0));
        assert!(layout.add_item("blank", "", 1));
        assert_eq!(
            layout
                .items
                .iter()
                .filter(|i| i.kind() == HubItemKind::Blank)
                .count(),
            2
        );
        assert!(layout.known.is_empty());
    }

    #[test]
    fn add_target_item_appends_a_system_shortcut() {
        let mut layout = HubLayout::default();
        layout.reconcile(&["Arcade".to_string()], &[]);
        let before_len = layout.items.len();
        assert!(layout.add_target_item("system", "NES", "", "", "", "", "", ""));
        assert_eq!(layout.items.len(), before_len + 1);
        let added = layout.items.last().unwrap();
        assert_eq!(added.kind(), HubItemKind::System);
        assert_eq!(added.id, "NES");
    }

    #[test]
    fn add_target_item_appends_a_folder_shortcut_with_system_hint() {
        let mut layout = HubLayout::default();
        assert!(layout.add_target_item(
            "folder",
            "",
            "/media/fat/games/SNES/Homebrew",
            "SNES/Homebrew",
            "",
            "",
            "",
            "SNES"
        ));
        let added = layout.items.last().unwrap();
        assert_eq!(added.kind(), HubItemKind::Folder);
        assert_eq!(added.path, "/media/fat/games/SNES/Homebrew");
        assert_eq!(added.relative, "SNES/Homebrew");
        assert_eq!(added.system, "SNES");
    }

    #[test]
    fn add_target_item_appends_a_game_shortcut_with_cached_name() {
        let mut layout = HubLayout::default();
        assert!(layout.add_target_item(
            "zapscript",
            "",
            "/media/fat/games/NES/Zelda.nes",
            "NES/Zelda.nes",
            "@NES/The Legend of Zelda",
            "The Legend of Zelda",
            "",
            "NES"
        ));
        let added = layout.items.last().unwrap();
        assert_eq!(added.kind(), HubItemKind::ZapScript);
        assert_eq!(added.path, "/media/fat/games/NES/Zelda.nes");
        assert_eq!(added.relative, "NES/Zelda.nes");
        assert_eq!(added.script, "@NES/The Legend of Zelda");
        assert_eq!(added.name, "The Legend of Zelda");
        assert_eq!(added.system, "NES");
    }

    #[test]
    fn add_target_item_rejects_a_kind_it_is_not_valid_for() {
        let mut layout = HubLayout::default();
        assert!(!layout.add_target_item("category", "Arcade", "", "", "", "", "", ""));
        assert!(!layout.add_target_item("action", "resume", "", "", "", "", "", ""));
        assert!(!layout.add_target_item("blank", "", "", "", "", "", "", ""));
        assert!(layout.items.is_empty());
    }

    #[test]
    fn add_target_item_never_consults_known() {
        // system/folder/zapscript are never tracked in `known` -- a target
        // shortcut must succeed against a layout that has never seen this
        // id before, unlike `add_item`'s category/action path.
        let mut layout = HubLayout::default();
        assert!(layout.known.is_empty());
        assert!(layout.add_target_item("system", "NES", "", "", "", "", "", ""));
        assert!(
            layout.known.is_empty(),
            "target shortcuts must not touch known"
        );
    }

    #[test]
    fn add_target_item_fills_the_first_gap_and_moves_nothing_else() {
        let mut layout = HubLayout::default();
        layout.reconcile(&["Arcade".to_string(), "Consoles".to_string()], &[]);
        // Two gaps, as removing two tiles leaves them.
        assert!(layout.remove_visible_item(0));
        assert!(layout.remove_visible_item(2));
        let before = layout.clone();
        assert!(layout.add_target_item("system", "NES", "", "", "", "", "", ""));
        assert_eq!(layout.items.len(), before.items.len());
        assert_eq!(layout.items[0].kind(), HubItemKind::System);
        assert_eq!(layout.items[0].id, "NES");
        assert_eq!(layout.items[1..], before.items[1..]);
        // The second add takes the remaining gap; the third has none left.
        assert!(layout.add_target_item("system", "SNES", "", "", "", "", "", ""));
        assert_eq!(layout.items[2].id, "SNES");
        assert_eq!(layout.items.len(), before.items.len());
        assert!(layout.add_target_item("system", "Genesis", "", "", "", "", "", ""));
        assert_eq!(layout.items.len(), before.items.len() + 1);
        assert_eq!(layout.items.last().unwrap().id, "Genesis");
    }

    #[test]
    fn target_position_finds_what_add_to_hub_would_create() {
        let mut layout = HubLayout::default();
        layout.reconcile(&["Arcade".to_string()], &[]);
        let first = layout.items.len();
        assert!(layout.add_target_item("system", "NES", "", "", "", "", "", ""));
        assert!(layout.add_target_item(
            "zapscript",
            "",
            "/media/fat/games/NES/Zelda.nes",
            "NES/Zelda.nes",
            "@NES/The Legend of Zelda",
            "The Legend of Zelda",
            "",
            "NES"
        ));
        assert!(layout.add_target_item(
            "folder",
            "",
            "/media/fat/games/SNES/Homebrew",
            "",
            "",
            "",
            "",
            "SNES"
        ));
        assert!(layout.add_target_item(
            "zapscript",
            "",
            "",
            "",
            "@PSX/Wipeout",
            "Wipeout",
            "",
            "PSX"
        ));

        assert_eq!(
            layout.target_position("system", "NES", "", "", "", ""),
            Some(first)
        );
        assert_eq!(
            layout.target_position("system", "SNES", "", "", "", ""),
            None
        );
        // The relative path survives the game moving to another drive.
        assert_eq!(
            layout.target_position(
                "zapscript",
                "",
                "/media/usb0/games/NES/Zelda.nes",
                "NES/Zelda.nes",
                "",
                "NES"
            ),
            Some(first + 1)
        );
        // A different file is a different tile, whatever its script says.
        assert_eq!(
            layout.target_position(
                "zapscript",
                "",
                "/media/fat/games/NES/Zelda (Rev 1).nes",
                "NES/Zelda (Rev 1).nes",
                "@NES/The Legend of Zelda",
                "NES"
            ),
            None
        );
        // No relative path on the tile: the absolute path decides.
        assert_eq!(
            layout.target_position(
                "folder",
                "",
                "/media/fat/games/SNES/Homebrew",
                "SNES/Homebrew",
                "",
                "SNES"
            ),
            Some(first + 2)
        );
        // A game is never a folder tile, and the reverse.
        assert_eq!(
            layout.target_position(
                "zapscript",
                "",
                "/media/fat/games/SNES/Homebrew",
                "",
                "",
                "SNES"
            ),
            None
        );
        // Neither path on the tile: the launch script is all there is.
        assert_eq!(
            layout.target_position("zapscript", "", "", "", "@PSX/Wipeout", "PSX"),
            Some(first + 3)
        );
        assert_eq!(
            layout.target_position("zapscript", "", "", "", "", "PSX"),
            None
        );
    }

    #[test]
    fn target_position_falls_back_to_the_path_when_relative_paths_differ() {
        let mut layout = HubLayout::default();
        layout.reconcile(&["Arcade".to_string()], &[]);
        let first = layout.items.len();
        assert!(layout.add_target_item(
            "zapscript",
            "",
            "/media/fat/games/NES/Zelda.nes",
            "NES/Zelda.nes",
            "@NES/The Legend of Zelda",
            "The Legend of Zelda",
            "",
            "NES"
        ));
        // The same file under another relative path is still that tile.
        assert_eq!(
            layout.target_position(
                "zapscript",
                "",
                "/media/fat/games/NES/Zelda.nes",
                "Zelda.nes",
                "",
                "NES"
            ),
            Some(first)
        );
        // Relative paths that differ are not rescued by the script alone.
        assert_eq!(
            layout.target_position(
                "zapscript",
                "",
                "",
                "NES/Zelda (Rev 1).nes",
                "@NES/The Legend of Zelda",
                "NES"
            ),
            None
        );
    }

    #[test]
    fn add_target_item_fills_a_trailing_blank_too() {
        let mut layout = HubLayout::default();
        layout.reconcile(&["Arcade".to_string()], &[]);
        layout.items.push(HubItem {
            kind_raw: "blank".to_string(),
            ..HubItem::default()
        });
        let blank_index = layout.items.len() - 1;
        assert!(layout.add_target_item("system", "NES", "", "", "", "", "", ""));
        assert_eq!(layout.items[blank_index].kind(), HubItemKind::System);
        assert_eq!(layout.items.len(), blank_index + 1);
    }

    #[test]
    fn reset_wipes_and_reseeds_from_detected_categories() {
        let mut layout = HubLayout::default();
        layout.reconcile(&["Arcade".to_string()], &[]);
        layout.items.push(HubItem {
            kind_raw: "blank".to_string(),
            ..HubItem::default()
        });
        layout.reset(&["Console".to_string()]);
        let ids: Vec<&str> = layout.items.iter().map(|i| i.id.as_str()).collect();
        assert_eq!(
            ids,
            vec![
                "resume",
                "Console",
                "favorites",
                "liked",
                "playlater",
                "decks",
                "recents",
                "topplayed",
                "recommended",
                "search",
                "update",
                "settings"
            ]
        );
        assert!(!layout.items.iter().any(|i| i.kind() == HubItemKind::Blank));
        assert_eq!(
            layout.known,
            vec![
                "action:resume",
                "category:Console",
                "action:favorites",
                "action:liked",
                "action:playlater",
                "action:decks",
                "action:recents",
                "action:topplayed",
                "action:recommended",
                "action:search",
                "action:update",
                "action:settings"
            ]
        );
    }

    #[test]
    fn move_add_remove_never_shift_a_tile_that_was_not_touched() {
        // The board-model invariant: no cell you didn't explicitly target
        // ever changes position, whether that's from a move, a removal, or
        // an add landing elsewhere.
        let mut layout = HubLayout::default();
        layout.reconcile(
            &[
                "Arcade".to_string(),
                "Console".to_string(),
                "Handheld".to_string(),
            ],
            &[],
        );
        // resume, Arcade, Console, Handheld, favorites, recents, update, settings
        let snapshot = |l: &HubLayout| -> Vec<(usize, String)> {
            l.items
                .iter()
                .enumerate()
                .map(|(i, item)| (i, format!("{}:{}", item.kind_raw, item.id)))
                .collect()
        };

        // Move: swap indices 2 and 6. Every other index must be identical.
        let before = snapshot(&layout);
        assert!(layout.place_visible_item(2, 6));
        let after = snapshot(&layout);
        for (i, key) in &before {
            if *i == 2 || *i == 6 {
                continue;
            }
            assert_eq!(
                after[*i].1, *key,
                "index {i} moved from a swap it wasn't part of"
            );
        }

        // Remove: only index 1 changes.
        let before = snapshot(&layout);
        assert!(layout.remove_visible_item(1));
        let after = snapshot(&layout);
        for (i, key) in &before {
            if *i == 1 {
                continue;
            }
            assert_eq!(
                after[*i].1, *key,
                "index {i} moved from a removal elsewhere"
            );
        }

        // Add landing on the gap the removal (of Arcade, originally at
        // index 1) just left: only index 1 changes.
        let before = snapshot(&layout);
        assert!(layout.add_item("category", "Arcade", 1));
        let after = snapshot(&layout);
        for (i, key) in &before {
            if *i == 1 {
                continue;
            }
            assert_eq!(after[*i].1, *key, "index {i} moved from an add elsewhere");
        }
    }

    #[test]
    fn relative_round_trips_and_is_omitted_when_empty() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("frontend.toml");
        let mut layout = HubLayout::default();
        assert!(layout.add_target_item(
            "zapscript",
            "",
            "/media/fat/games/NES/Zelda.nes",
            "NES/Zelda.nes",
            "@NES/The Legend of Zelda",
            "The Legend of Zelda",
            "",
            "NES"
        ));
        assert!(layout.add_target_item("system", "NES", "", "", "", "", "", ""));
        save_hub_layout(&path, &layout).expect("save");

        let contents = std::fs::read_to_string(&path).expect("read");
        assert_eq!(
            contents.matches("relative = ").count(),
            1,
            "only the tile that has one writes the key: {contents}"
        );
        assert!(contents.contains("relative = \"NES/Zelda.nes\""));
        assert_eq!(load_hub_layout(&path).items, layout.items);
    }

    #[test]
    fn a_tile_saved_before_relative_existed_loads_without_one() {
        let f = write_tmp(
            r#"
[[hub.items]]
type = "zapscript"
path = "/media/fat/games/NES/Zelda.nes"
script = "/media/fat/games/NES/Zelda.nes"
name = "The Legend of Zelda"
system = "NES"
"#,
        );
        let layout = load_hub_layout(f.path());
        assert_eq!(layout.items.len(), 1);
        assert!(layout.items[0].relative.is_empty());
        assert_eq!(layout.items[0].script, "/media/fat/games/NES/Zelda.nes");
    }

    fn strings(values: &[&str]) -> Vec<String> {
        values.iter().map(ToString::to_string).collect()
    }

    #[test]
    fn a_search_tile_round_trips_every_key() {
        let f = write_tmp(
            r#"
[[hub.items]]
type = "search"
name = "SNES and Genesis RPGs"
query = "final"
systems = ["SNES", "Genesis"]
tags = ["genre:rpg", "year:1994"]
path = "/media/fat/games/SNES/Homebrew"
icon = "rpgs"
"#,
        );
        let layout = load_hub_layout(f.path());
        let item = &layout.items[0];
        assert_eq!(item.kind(), HubItemKind::Search);
        assert_eq!(layout.visible().count(), 1);
        assert_eq!(item.name, "SNES and Genesis RPGs");
        assert_eq!(item.query, "final");
        assert_eq!(item.systems, strings(&["SNES", "Genesis"]));
        assert_eq!(item.tags, strings(&["genre:rpg", "year:1994"]));
        assert_eq!(item.path, "/media/fat/games/SNES/Homebrew");
        assert_eq!(item.icon, "rpgs");

        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("frontend.toml");
        save_hub_layout(&path, &layout).expect("save");
        let written = std::fs::read_to_string(&path).expect("read");
        assert!(written.contains(r#"systems = ["SNES", "Genesis"]"#));
        assert!(written.contains(r#"tags = ["genre:rpg", "year:1994"]"#));
        assert_eq!(load_hub_layout(&path).items, layout.items);
    }

    #[test]
    fn a_search_tiles_lists_take_one_bare_string_and_drop_blanks() {
        let f = write_tmp(
            "[[hub.items]]\ntype = \"search\"\nsystems = \"SNES\"\ntags = [\" genre:rpg \", \"\"]\n",
        );
        let layout = load_hub_layout(f.path());
        assert_eq!(layout.items[0].systems, strings(&["SNES"]));
        assert_eq!(layout.items[0].tags, strings(&["genre:rpg"]));
    }

    #[test]
    fn a_search_tiles_empty_keys_are_not_written() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("frontend.toml");
        let mut layout = HubLayout::default();
        assert!(layout.add_search_item(" mario ", &[], &[], "", "Mario"));
        save_hub_layout(&path, &layout).expect("save");
        let written = std::fs::read_to_string(&path).expect("read");
        assert!(written.contains("query = \"mario\""));
        for key in ["systems", "tags", "path", "icon"] {
            assert!(!written.contains(key), "{key} written for an empty value");
        }
    }

    #[test]
    fn a_saved_search_takes_the_first_gap_and_needs_something_to_search_on() {
        let mut layout = HubLayout::default();
        layout.items.push(HubItem::action("search"));
        layout.items.push(HubItem {
            kind_raw: "blank".to_string(),
            ..HubItem::default()
        });
        layout.items.push(HubItem::action("settings"));

        assert!(!layout.add_search_item("  ", &[], &[], "", "Nothing"));
        assert!(layout.add_search_item("", &strings(&["SNES"]), &[], "", "SNES"));
        assert_eq!(layout.items.len(), 3);
        assert_eq!(layout.items[1].kind(), HubItemKind::Search);
        assert!(layout.add_search_item("zelda", &[], &[], "", "Zelda"));
        assert_eq!(layout.items[3].query, "zelda");
        assert!(!layout.add_target_item("search", "", "", "", "", "Zelda", "", ""));
    }

    #[test]
    fn search_position_ignores_case_and_order_but_not_the_folder() {
        let mut layout = HubLayout::default();
        layout.items.push(HubItem::action("search"));
        let systems = strings(&["SNES", "Genesis"]);
        let tags = strings(&["genre:rpg", "year:1994"]);
        assert!(layout.add_search_item("Final", &systems, &tags, "/roms/SNES", "RPGs"));

        let swapped_systems = strings(&["Genesis", "SNES"]);
        let swapped_tags = strings(&["year:1994", "genre:rpg"]);
        assert_eq!(
            layout.search_position(" final ", &swapped_systems, &swapped_tags, "/roms/SNES"),
            Some(1)
        );
        assert_eq!(layout.search_position("final", &systems, &tags, ""), None);
        assert_eq!(
            layout.search_position("fina", &systems, &tags, "/roms/SNES"),
            None
        );
        assert_eq!(
            layout.search_position("final", &strings(&["SNES"]), &tags, "/roms/SNES"),
            None
        );
        // The built-in Search action is a different tile.
        assert_eq!(layout.search_position("", &[], &[], ""), None);
    }

    #[test]
    fn save_then_load_round_trips() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("frontend.toml");
        let mut layout = HubLayout::default();
        layout.reconcile(&["Arcade".to_string()], &[]);
        layout.items.push(HubItem {
            kind_raw: "zapscript".to_string(),
            name: "Random NES".to_string(),
            script: "**launch.random:NES".to_string(),
            icon: "Dice".to_string(),
            ..HubItem::default()
        });
        save_hub_layout(&path, &layout).expect("save");

        let reloaded = load_hub_layout(&path);
        assert_eq!(reloaded.known, layout.known);
        assert_eq!(reloaded.items, layout.items);
    }

    #[test]
    fn save_preserves_comments_and_is_a_noop_when_unchanged() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("frontend.toml");
        let mut layout = HubLayout::default();
        layout.reconcile(&["Arcade".to_string()], &[]);
        save_hub_layout(&path, &layout).expect("initial save");

        let mut file = std::fs::OpenOptions::new()
            .append(true)
            .open(&path)
            .expect("open for marker");
        file.write_all(b"\n# a user comment\n")
            .expect("append marker");
        drop(file);
        let before = std::fs::read_to_string(&path).expect("read before");

        save_hub_layout(&path, &layout).expect("no-op save");
        let after = std::fs::read_to_string(&path).expect("read after");
        assert_eq!(
            before, after,
            "unchanged save must not touch the file, comment included"
        );
    }

    #[test]
    fn save_preserves_other_config_sections() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("frontend.toml");
        std::fs::write(&path, "[core]\nendpoint = \"ws://example.com/api\"\n").expect("seed");

        let mut layout = HubLayout::default();
        layout.reconcile(&["Arcade".to_string()], &[]);
        save_hub_layout(&path, &layout).expect("save");

        let contents = std::fs::read_to_string(&path).expect("read");
        assert!(contents.contains("ws://example.com/api"));
    }
}
