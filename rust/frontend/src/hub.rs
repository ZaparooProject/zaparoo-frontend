// Zaparoo Frontend
// Copyright (c) 2026 Wizzo Pty Ltd and the Zaparoo Project contributors.
// SPDX-License-Identifier: LicenseRef-PolyForm-Noncommercial-1.0.0
//
// The Hub driver: owns the persisted `[[hub.items]]` layout
// (`zaparoo_core::hub_layout`), resolves it into tiles through
// `zaparoo_app::hub`, drives the cursor through `zaparoo_app::paged_grid`,
// runs Move sessions, and projects the current page into the `HubView`
// global.

use std::path::PathBuf;

use slint::{ComponentHandle, SharedString};
use zaparoo_app::hub::{self as rules, Entry, Kind, LayoutItem, Live, Resolver, Saved};
use zaparoo_app::options_menu::{self as menu, Tile};
use zaparoo_app::paged_grid::Grid;
use zaparoo_core::hub_layout::{load_hub_layout, save_hub_layout, HubLayout};
use zaparoo_core::media_types::{MediaHistoryLatestEntry, MediaMeta, MediaMetaParams};

use crate::navigation::EntryMode;

use crate::media_cache::{MediaCache, MediaKey};
use crate::router::{lock, Ctx, Shared};
use crate::{App, GridCell, HubInput, HubView};
use zaparoo_core::input_actions::actions;

/// Cover key prefix for a media cover the cache already holds; the rest
/// is `system`, `path` and the artwork choice (empty for none), each
/// separated by `\u{1f}`.
const MEDIA_PREFIX: &str = "media:";
/// Cover key for a user's own Hub icon (`custom/hub/<id>.png`); the
/// payload is the id the file was matched by.
const CUSTOM_PREFIX: &str = "custom:";
const LOADING_KEY: &str = "icons/Loading";
/// Cover decode tier for Hub tiles: a fixed 256 px raster.
const HUB_COVER_TIER: u32 = 256;

/// What the open Options menu acts on besides the tile itself. Captured
/// when the menu opens, so a Resume refresh or a layout change while it
/// is open cannot point an action at something else.
#[derive(Debug, Clone, Default)]
pub enum MenuTarget {
    /// The tile alone: its layout actions.
    #[default]
    Tile,
    /// The game a tile stands for, or a script known only by its text.
    Game {
        row: Box<crate::games::GameRow>,
        system: String,
    },
    System(zaparoo_app::systems::SystemRow),
    /// A pinned deck, by its id.
    Deck(String),
}

/// A game tile's menu waiting on Core for the game's current state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct GameRequest {
    seq: u64,
    hub_index: i32,
    tile: Tile,
    system: String,
    path: String,
    name: String,
}

/// What Core history says about the resumable game.
#[derive(Debug, Clone, Default)]
pub struct Resume {
    pub requested: bool,
    pub loading: bool,
    pub entry: Option<MediaHistoryLatestEntry>,
}

#[derive(Debug)]
#[allow(
    clippy::struct_excessive_bools,
    reason = "one flag per Hub state the view binds"
)]
pub struct HubModel {
    pub layout: HubLayout,
    pub layout_path: PathBuf,
    /// `frontend.toml` did not load, so the layout stays in memory: a save
    /// would write this session's layout over the file the user has to fix.
    pub read_only: bool,
    pub grid: Grid,
    pub entries: Vec<Entry>,
    /// Focus paints once the user has driven it or the restore has run.
    pub focus_armed: bool,
    pub restore_done: bool,
    pub move_snapshot: Option<HubLayout>,
    pub move_origin: Option<usize>,
    pub move_start_flat: usize,
    pub move_armed_total_pages: usize,
    pub resume: Resume,
    pub categories_loaded: bool,
    pub internet_available: bool,
    /// Layout position the open Options menu targets.
    pub menu_hub_index: i32,
    pub menu_target: MenuTarget,
    /// Bumped by every Hub input, so a game's state that Core answers
    /// after the user moved on opens no menu.
    menu_seq: u64,
    /// The layout was persisted since the last rebuild, so the
    /// cold-boot cover manifest needs rebuilding too.
    pub layout_dirty: bool,
    /// The page turn in flight (`page_motion`).
    pub page: crate::page_motion::PageMotion,
    /// One serialized disk writer, with only the latest pending snapshot.
    layout_save: Option<tokio::sync::watch::Sender<HubLayout>>,
    /// The running pass that keeps pinned tiles on Core's current rows.
    pub(crate) refresh: crate::scoped_task::ScopedTask,
}

impl HubModel {
    pub fn new(layout_path: PathBuf) -> Self {
        Self {
            layout: load_hub_layout(&layout_path),
            layout_path,
            read_only: false,
            grid: Grid::new(5, 2),
            entries: Vec::new(),
            layout_dirty: false,
            page: crate::page_motion::PageMotion::default(),
            layout_save: None,
            refresh: crate::scoped_task::ScopedTask::default(),
            focus_armed: false,
            restore_done: false,
            move_snapshot: None,
            move_origin: None,
            move_start_flat: 0,
            move_armed_total_pages: 0,
            resume: Resume::default(),
            categories_loaded: false,
            internet_available: false,
            menu_hub_index: -1,
            menu_target: MenuTarget::Tile,
            menu_seq: 0,
        }
    }

    pub fn move_armed(&self) -> bool {
        self.move_snapshot.is_some()
    }

    fn items(&self) -> Vec<LayoutItem> {
        self.layout
            .visible()
            .map(|item| LayoutItem {
                kind: item.kind_raw.clone(),
                id: item.id.clone(),
                path: item.path.clone(),
                relative: item.relative.clone(),
                script: item.script.clone(),
                name: item.name.clone(),
                icon: item.icon.clone(),
                system: item.system.clone(),
                query: item.query.clone(),
                systems: item.systems.clone(),
                tags: item.tags.clone(),
                live: item.live,
            })
            .collect()
    }

    fn item_count(&self) -> usize {
        self.layout.visible().count()
    }

    fn current(&self) -> Option<&Entry> {
        self.entries.get(self.grid.current_index())
    }

    /// `resumeKnownUnavailable`: Core history confirmed nothing to resume.
    fn resume_known_unavailable(&self, connected: bool) -> bool {
        self.resume.requested && !self.resume.loading && self.resume.entry.is_none() && connected
    }

    /// Serialize disk writes away from the UI thread. A watch channel bounds
    /// pending work to one snapshot and prevents an older catalog save from
    /// overwriting a newer user edit. No shared UI lock is held during I/O.
    pub(crate) fn save(&mut self, handle: &tokio::runtime::Handle) {
        self.layout_dirty = true;
        if self.read_only {
            return;
        }
        if let Some(writer) = &self.layout_save {
            writer.send_replace(self.layout.clone());
            return;
        }
        let (writer, mut pending) = tokio::sync::watch::channel(self.layout.clone());
        self.layout_save = Some(writer);
        let path = self.layout_path.clone();
        handle.spawn(async move {
            loop {
                let layout = pending.borrow_and_update().clone();
                let path = path.clone();
                match tokio::task::spawn_blocking(move || save_hub_layout(&path, &layout)).await {
                    Ok(Ok(())) => {}
                    Ok(Err(error)) => tracing::warn!("could not save hub layout: {error}"),
                    Err(error) => tracing::warn!("hub layout writer failed: {error}"),
                }
                if pending.changed().await.is_err() {
                    return;
                }
            }
        });
    }
}

/// Name and art lookups over the shared catalog and the media cache.
struct SharedResolver<'a> {
    shared: &'a Shared,
    media: &'a MediaCache,
}

impl Resolver for SharedResolver<'_> {
    fn system_name(&self, id: &str) -> String {
        crate::systems::display_name(self.shared, id)
    }

    fn system_cover_key(&self, id: &str) -> String {
        let region = crate::systems::region(self.shared);
        format!(
            "systems/{}",
            zaparoo_app::systems::logo_artwork_stem(id, region)
        )
    }

    /// A user icon wins over the bundled glyph for any key the Hub
    /// resolves art by: a category, an action, or a custom item's own
    /// `icon` (`docs/customization.md`).
    fn hub_override(&self, id: &str) -> Option<String> {
        crate::customization::has_hub_override(id).then(|| format!("{CUSTOM_PREFIX}{id}"))
    }

    /// A pinned deck from the session's deck list; its cover is fetched
    /// like a game's, under a deck art key.
    fn deck(&self, id: &str) -> zaparoo_app::hub::DeckLookup {
        use zaparoo_app::hub::DeckLookup;
        let Some(list) = self.shared.decks.list.as_ref() else {
            return DeckLookup::Unknown;
        };
        let Some(deck) = list
            .iter()
            .find(|deck| deck.deck_id.eq_ignore_ascii_case(id))
        else {
            return DeckLookup::Missing;
        };
        let cover_key = if deck.has_image {
            self.cover_key_for(MediaKey::deck_art(
                &deck.deck_id,
                None,
                deck.updated_at,
                HUB_COVER_TIER,
                self.media.hub_fit(),
            ))
        } else {
            String::new()
        };
        DeckLookup::Found {
            name: deck.name.clone(),
            cover_key,
        }
    }

    fn media_cover_key(&self, system: &str, path: &str, relative: &str) -> String {
        self.cover_key_for(hub_media_key(
            self.media,
            system,
            path,
            self.media.artwork_for(system, relative),
        ))
    }
}

impl SharedResolver<'_> {
    /// The cover key for art the cache fetches, asked for now: the media
    /// key once it is settled, the loading glyph until then.
    fn cover_key_for(&self, key: MediaKey) -> String {
        let encoded = encode_media_key(&key);
        // A cover Core has none for resolves like a present one: it is
        // settled rather than loading, and the tile shows a stand-in.
        let settled = self.media.get(&key).is_some() || self.media.is_negative(&key);
        // A cover kept on screen through a rescan is asked for again here;
        // a current one is not.
        self.media.enqueue(key);
        if settled {
            encoded
        } else {
            LOADING_KEY.to_string()
        }
    }
}

/// Whether a resolved media cover key has art in memory. The Resume
/// tile keeps its glyph while its art loads or when there is none.
fn media_key_cached(media: &MediaCache, key: &str) -> bool {
    decode_media_key(media, key).is_none_or(|key| media.is_cached(&key))
}

/// A Hub game tile's cover key, at the Hub's tier and box.
fn hub_media_key(media: &MediaCache, system: &str, path: &str, prefer: Option<String>) -> MediaKey {
    MediaKey {
        media_id: None,
        system: system.to_string(),
        path: path.to_string(),
        max_size: HUB_COVER_TIER,
        fit: media.hub_fit(),
        folder: false,
        image_type: None,
        prefer,
    }
}

/// The tile's cover key as the string the Hub entry holds: system, path
/// and artwork choice, so the key can be rebuilt exactly.
fn encode_media_key(key: &MediaKey) -> String {
    format!(
        "{MEDIA_PREFIX}{}\u{1f}{}\u{1f}{}",
        key.system,
        key.path,
        key.prefer.as_deref().unwrap_or_default()
    )
}

fn decode_media_key(media: &MediaCache, key: &str) -> Option<MediaKey> {
    let rest = key.strip_prefix(MEDIA_PREFIX)?;
    let (system, rest) = rest.split_once('\u{1f}')?;
    let (path, prefer) = rest.rsplit_once('\u{1f}').unwrap_or((rest, ""));
    Some(hub_media_key(
        media,
        system,
        path,
        (!prefer.is_empty()).then(|| prefer.to_string()),
    ))
}

/// Re-resolve the entries from the layout and the live state, then paint.
pub fn rebuild(ctx: &Ctx, app: &App) {
    resolve_entries(ctx, app);
    render(ctx, app);
}

/// Rebuild after tiles came or went (the kiosk lock): the focus stays on
/// the tile it was on rather than on whatever moved into its cell.
pub(crate) fn rebuild_keeping_focus(ctx: &Ctx, app: &App) {
    let focused = {
        let shared = lock(&ctx.shared);
        let hub = &shared.hub;
        hub.current()
            .filter(|_| !hub.move_armed())
            .map_or(-1, |entry| entry.hub_index)
    };
    resolve_entries(ctx, app);
    let moved = {
        let mut shared = lock(&ctx.shared);
        let hub = &mut shared.hub;
        let current = hub.grid.current_index();
        // A tile that went leaves the focus where it was, unless that is
        // now padding past the last tile.
        let target = match rules::flat_index_for_hub_index(&hub.entries, focused) {
            Some(flat) => (flat != current).then_some(flat),
            None => rules::focus_in_range(&hub.entries, current),
        };
        if let Some(flat) = target {
            hub.grid.set_current_index_immediate(flat);
        }
        target.is_some()
    };
    if moved {
        commit_current(ctx);
    }
    render(ctx, app);
}

fn resolve_entries(ctx: &Ctx, app: &App) {
    // One refresh per layout change, not per mutation: every writer
    // goes through `save`, and every writer ends in a rebuild.
    if std::mem::take(&mut lock(&ctx.shared).hub.layout_dirty) {
        crate::hub_covers::refresh_hub_entries(ctx);
    } else {
        crate::hub_covers::ensure_hub_entries(ctx);
    }
    // The page size below is the grid's, so its shape has to match the
    // scene before the entries are padded to it.
    geometry_for(ctx, app);
    {
        let mut shared = lock(&ctx.shared);
        let connected = !app.global::<crate::Status>().get_is_error()
            && app.global::<crate::Shell>().get_boot_complete();
        let shared_ref = &*shared;
        let hub = &shared_ref.hub;
        let resume_name = hub
            .resume
            .entry
            .as_ref()
            .map(|e| e.media_name.clone())
            .unwrap_or_default();
        let resume_cover = hub
            .resume
            .entry
            .as_ref()
            .filter(|e| !e.system_id.is_empty() && !e.media_path.is_empty())
            .map(|e| {
                SharedResolver {
                    shared: shared_ref,
                    media: &ctx.media,
                }
                .media_cover_key(&e.system_id, &e.media_path, "")
            })
            .filter(|key| key != LOADING_KEY && media_key_cached(&ctx.media, key))
            .unwrap_or_default();
        let live = Live {
            categories_loaded: hub.categories_loaded,
            confirmed_categories: &shared_ref.all_categories,
            resume_enabled: hub.resume.requested,
            resume_name: &resume_name,
            resume_cover_key: &resume_cover,
            resume_known_unavailable: hub.resume_known_unavailable(connected),
            // Only when the private `zaparoo-update` module is built in
            // and the device has an updater tool: otherwise the tile is a
            // structural absence rather than a dead row.
            update_enabled: crate::update::available(),
            internet_available: hub.internet_available,
            kiosk: crate::kiosk::of(&shared_ref.kiosk),
            deck: crate::deck_filter::scope(shared_ref),
        };
        let page_size = hub.grid.page_size();
        let min_pages = if hub.move_armed() {
            hub.move_armed_total_pages
        } else {
            0
        };
        let entries = rules::entries(
            &hub.items(),
            hub.layout.is_unseeded(),
            &live,
            &SharedResolver {
                shared: shared_ref,
                media: &ctx.media,
            },
            page_size,
            min_pages,
        );
        let hub = &mut shared.hub;
        hub.grid.set_item_count(entries.len());
        hub.grid
            .set_empty_flags(entries.iter().map(Entry::is_empty).collect());
        hub.grid.skip_empty_cells = !hub.move_armed();
        hub.entries = entries;
    }
}

/// The logo for a `systems/{stem}` cover key, in the user's logo style.
pub(crate) fn logo_key(
    ctx: &Ctx,
    stem: &str,
    style: &str,
    bounds: zaparoo_app::logo_cache::Bounds,
) -> Option<crate::system_logos::Key> {
    let id = zaparoo_app::systems::logo_system_id(stem);
    ctx.logos.key(id, stem, style == "color", bounds)
}

fn cell_for(
    ctx: &Ctx,
    shared: &Shared,
    entry: &Entry,
    logo_style: &str,
    bounds: zaparoo_app::logo_cache::Bounds,
    art_size: u32,
) -> GridCell {
    let mut cell = GridCell {
        label_key: SharedString::from(entry.label_key.as_str()),
        name: SharedString::from(entry.name.as_str()),
        custom_name: SharedString::from(entry.custom_name.as_str()),
        hidden: false,
        disabled: entry.disabled,
        is_empty: entry.is_empty(),
        ..Default::default()
    };
    if entry.is_empty() {
        return cell;
    }
    let mut key = entry.cover_key.as_str();
    // Prepared overrides retain their colors. Until then, keep built-in art.
    if let Some(id) = key.strip_prefix(CUSTOM_PREFIX) {
        if let Some(image) = crate::customization::hub_image(id, art_size) {
            cell.cover = image;
            cell.has_cover = true;
            return cell;
        }
        key = &entry.fallback_cover_key;
    }
    if let Some(path) = key.strip_prefix(zaparoo_app::customization::PATH_ICON_PREFIX) {
        if let crate::customization::Art::Ready(image) =
            crate::customization::path_image(path, art_size)
        {
            cell.cover = image;
            cell.has_cover = true;
            return cell;
        }
        key = &entry.fallback_cover_key;
    }
    if let Some(stem) = key.strip_prefix("systems/") {
        cell.wordmark = true;
        if let Some(key) = logo_key(ctx, stem, logo_style, bounds) {
            if let Some(pair) = ctx.logos.get(&key) {
                (cell.cover, cell.cover_focus) = pair.images();
                cell.has_cover = true;
                cell.has_cover_focus = true;
                // Prepared for the box it is painted in.
                cell.cover_exact = true;
            } else {
                cell.wordmark = ctx.logos.is_negative(&key);
            }
        }
    } else if key.starts_with(MEDIA_PREFIX) {
        if let Some(media_key) = decode_media_key(&ctx.media, key) {
            cell.fetched = true;
            if let Some(decoded) = ctx.media.get(&media_key) {
                cell.cover = slint::Image::from_rgba8(decoded.buffer);
                cell.has_cover = true;
            } else if ctx.media.is_negative(&media_key) {
                without_art(shared, entry, &media_key.system, art_size, &mut cell);
            }
        }
    } else if key != LOADING_KEY && !key.is_empty() {
        cell.glyph_key = SharedString::from(key);
    }
    cell
}

/// A tile whose art Core confirmed it has none of: the user's image for a
/// pinned game, blank while that is prepared, or an icon at full size, as
/// every Hub tile's is.
fn without_art(shared: &Shared, entry: &Entry, system: &str, art_size: u32, cell: &mut GridCell) {
    use crate::stand_in::Filled;
    if entry.kind != Some(Kind::ZapScript) {
        cell.glyph_key = SharedString::from(entry.fallback_cover_key.as_str());
        return;
    }
    match crate::stand_in::resolve_plain(shared, system, art_size) {
        Filled::Image(image) => {
            cell.cover = image;
            cell.has_cover = true;
        }
        Filled::Icon(icon) => cell.glyph_key = icon.glyph().into(),
        Filled::Logo(()) | Filled::Pending => {}
    }
}

/// Whether the Hub page on screen still waits on any of its game art, for
/// `zaparoo_app::cover_landing`.
#[cfg(feature = "mister")]
pub fn page_covers_waiting(ctx: &Ctx, app: &App) -> bool {
    if app.global::<crate::Shell>().get_active_screen() != crate::Screen::Hub {
        return false;
    }
    let shared = lock(&ctx.shared);
    let hub = &shared.hub;
    let page_size = hub.grid.page_size();
    hub.entries
        .iter()
        .skip(hub.grid.current_page() * page_size)
        .take(page_size)
        .any(|entry| {
            let Some(key) = decode_media_key(&ctx.media, &entry.cover_key) else {
                return false;
            };
            ctx.media.get(&key).is_none() && !ctx.media.is_negative(&key)
        })
}

/// For a tile that shows game art: whether that art is still missing.
/// A cover Core has none for counts as settled. `None` for other tiles.
fn cover_outstanding(ctx: &Ctx, entry: &Entry, cell: &GridCell) -> Option<bool> {
    if entry.is_empty() {
        return None;
    }
    let key = entry.cover_key.as_str();
    if key == LOADING_KEY {
        return Some(true);
    }
    let negative = ctx.media.is_negative(&decode_media_key(&ctx.media, key)?);
    Some(!cell.has_cover && !negative)
}

/// The Hub's geometry for the current scene, with the model's own grid
/// shape kept in step. The shape is the fixed per-tier table (7x3, or
/// 4x2 on the low tiers), so a viewport change can move it: navigation
/// and paging read the model's grid, which has to agree with the rows
/// the view draws or Down lands on the wrong tile.
fn geometry_for(ctx: &Ctx, app: &App) -> rules::Geometry {
    let scene = crate::router::output_scene(app);
    let inputs = scene.inputs();
    let derived = zaparoo_app::sizing::derive(&inputs);
    let geometry = rules::geometry(&inputs, &derived);
    let (art_width, art_height) = zaparoo_app::sizing::tile_art_box(
        &inputs,
        geometry.fit.cell_width,
        geometry.fit.cell_height,
        zaparoo_app::sizing::TileArt {
            compact_padding: true,
            caption: false,
        },
    );
    ctx.media
        .set_hub_fit(zaparoo_app::covers::Fit::new(art_width, art_height));
    let mut shared = lock(&ctx.shared);
    let columns = usize::try_from(geometry.columns).unwrap_or(1);
    let rows = usize::try_from(geometry.rows).unwrap_or(1);
    if shared.hub.grid.columns() != columns || shared.hub.grid.rows() != rows {
        shared.hub.grid.set_shape(columns, rows);
    }
    geometry
}

/// What a Hub tile gives its art: it runs to the focus ring's inner edge.
const TILE_ART: zaparoo_app::sizing::TileArt = zaparoo_app::sizing::TileArt {
    compact_padding: true,
    caption: false,
};

/// The focused tile's system logo at the art box of the grown tile: the
/// larger copy the view paints for the focused tile where it draws the
/// focus zoom by size. Only ever the one tile.
fn focus_art_key(
    ctx: &Ctx,
    app: &App,
    hub: &HubModel,
    logo_style: &str,
    geometry: &rules::Geometry,
) -> Option<crate::system_logos::Key> {
    let zoom = crate::system_logos::focus_zoom(app)?;
    let stem = hub.current()?.cover_key.strip_prefix("systems/")?;
    let bounds = crate::system_logos::tile_bounds(
        app,
        geometry.fit.cell_width,
        geometry.fit.cell_height,
        zoom,
        TILE_ART,
    );
    logo_key(ctx, stem, logo_style, bounds)
}

/// The bounds a tile's system logo is prepared to. Where logos are painted
/// one pixel for one, the whole pixels of the tile's art box, so a logo is
/// never fitted; elsewhere the bucketed cell the renderer fits it from.
fn logo_bounds(app: &App, geometry: &rules::Geometry) -> zaparoo_app::logo_cache::Bounds {
    if crate::system_logos::exact_art(app) {
        crate::system_logos::tile_bounds(
            app,
            geometry.fit.cell_width,
            geometry.fit.cell_height,
            1.0,
            TILE_ART,
        )
    } else {
        zaparoo_app::logo_cache::Bounds::new(
            geometry.fit.cell_width.max(1) as u32,
            geometry.fit.cell_height.max(1) as u32,
        )
    }
}

/// The focused tile's larger copy, once it is prepared. Until then the
/// tile paints its resting copy at that copy's own size.
fn push_focus_art(
    ctx: &Ctx,
    view: &HubView<'_>,
    key: Option<crate::system_logos::Key>,
    selected_local: i32,
) {
    match key.and_then(|key| ctx.logos.get(&key)) {
        Some(pair) if selected_local >= 0 => {
            let (rest, focus) = pair.images();
            view.set_focus_art(focus);
            view.set_focus_art_muted(rest);
            view.set_focus_art_local(selected_local);
        }
        _ => view.set_focus_art_local(-1),
    }
}

fn request_logos(
    ctx: &Ctx,
    hub: &HubModel,
    logo_style: &str,
    bounds: zaparoo_app::logo_cache::Bounds,
    focus: Option<crate::system_logos::Key>,
) {
    let page_size = hub.grid.page_size();
    let start = hub.grid.current_page() * page_size;
    let key = |entry: &Entry| {
        entry
            .cover_key
            .strip_prefix("systems/")
            .and_then(|stem| logo_key(ctx, stem, logo_style, bounds))
    };
    let visible = hub
        .entries
        .iter()
        .skip(start)
        .take(page_size)
        .filter_map(key)
        .chain(focus);
    let neighbors = [
        start.saturating_add(page_size),
        start.saturating_sub(page_size),
    ]
    .into_iter()
    .flat_map(|first| hub.entries.iter().skip(first).take(page_size))
    .filter_map(key);
    ctx.logos.request_window(visible, neighbors);
}

fn page_cells(
    ctx: &Ctx,
    shared: &Shared,
    logo_style: &str,
    bounds: zaparoo_app::logo_cache::Bounds,
    geometry: &rules::Geometry,
) -> Vec<GridCell> {
    let art_size = zaparoo_app::customization::artwork_size(
        geometry.fit.cell_width as f32,
        geometry.fit.cell_height as f32,
    );
    let hub = &shared.hub;
    let page_size = hub.grid.page_size();
    hub.entries
        .iter()
        .skip(hub.grid.current_page() * page_size)
        .take(page_size)
        .map(|entry| GridCell {
            badge: badge_of(ctx, entry),
            ..cell_for(ctx, shared, entry, logo_style, bounds, art_size)
        })
        .collect()
}

/// Publishes the page's cells and fades in the covers that just landed on
/// them.
fn publish_page(
    app: &App,
    geometry: &rules::Geometry,
    cells: Vec<GridCell>,
    selected: Option<usize>,
) {
    let view = app.global::<HubView>();
    let landed =
        crate::view_model::publish_hub_cells(&view.get_cells(), cells, |rows| view.set_cells(rows));
    let grid = crate::cover_fade::Grid {
        fit: &geometry.fit,
        insets: &geometry.insets,
        top: geometry.grid_y,
        columns: geometry.columns,
    };
    crate::cover_fade::request(app, &[crate::Screen::Hub], &grid, &landed, selected);
}

fn grid_geometry_changed(view: &HubView<'_>, geometry: &rules::Geometry) -> bool {
    view.get_columns() != geometry.columns
        || view.get_rows() != geometry.rows
        || (view.get_grid_height() - geometry.grid_height as f32).abs() > f32::EPSILON
        || (view.get_cell_width() - geometry.fit.cell_width as f32).abs() > f32::EPSILON
}

/// Push the current page, the cursor, the caption and the geometry.
pub fn render(ctx: &Ctx, app: &App) {
    let geometry = geometry_for(ctx, app);
    let view = app.global::<HubView>();
    if grid_geometry_changed(&view, &geometry) && lock(&ctx.shared).hub.page.sliding {
        interrupt_page(ctx, app);
        return;
    }
    let shared = lock(&ctx.shared);
    crate::page_bar::publish_hub(app, &shared);
    let hub = &shared.hub;
    let logo_style = shared.persist.settings.system_logo_style.as_str();
    let page_size = hub.grid.page_size();
    let page = hub.grid.current_page();
    let start = page * page_size;
    let bounds = logo_bounds(app, &geometry);
    let focus_art = focus_art_key(ctx, app, hub, logo_style, &geometry);
    if app.global::<crate::Shell>().get_active_screen() == crate::Screen::Hub {
        request_logos(ctx, hub, logo_style, bounds, focus_art);
    } else {
        crate::system_logos::defer_refresh(ctx, app);
    }
    let cells = page_cells(ctx, &shared, logo_style, bounds, &geometry);
    if crate::perf::enabled() {
        let (mut covers, mut outstanding) = (0, 0);
        for (entry, cell) in hub.entries.iter().skip(start).zip(&cells) {
            if let Some(missing) = cover_outstanding(ctx, entry, cell) {
                covers += 1;
                outstanding += usize::from(missing);
            }
        }
        // Until Core has answered, the page is the persisted layout without its live tiles.
        let settled = hub.categories_loaded && !hub.resume.loading;
        crate::perf::hub_rendered(settled, cells.len(), covers, outstanding);
    }
    let strip_sliding = hub.page.sliding && !view.get_cached_transition();
    if strip_sliding {
        crate::view_model::publish_hub_cells(&view.get_next_cells(), cells, |rows| {
            view.set_next_cells(rows);
        });
    } else {
        publish_page(
            app,
            &geometry,
            cells,
            hub.grid.current_index().checked_sub(start),
        );
        view.set_next_cells(slint::ModelRc::default());
    }
    let selected_local = if strip_sliding {
        -1
    } else {
        i32::try_from(hub.grid.current_index() - start).unwrap_or(0)
    };
    view.set_selected_local(selected_local);
    push_focus_art(ctx, &view, focus_art, selected_local);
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
    view.set_total_pages(i32::try_from(hub.grid.total_page_count()).unwrap_or(1));
    view.set_has_pages_above(hub.grid.has_pages_above());
    view.set_has_pages_below(hub.grid.has_pages_below());
    view.set_focus_ready(hub.focus_armed || hub.restore_done);
    view.set_move_armed(hub.move_armed());
    view.set_held_local(if hub.move_armed() && !strip_sliding {
        i32::try_from(hub.grid.current_index() - start).unwrap_or(-1)
    } else {
        -1
    });
    view.set_loaded(hub.categories_loaded);
    // Under the kiosk lock Core scopes the catalog to the active profile,
    // so an empty one is the profile's allowance (or a refetch after the
    // lock changed), not a media database to update from Settings.
    let kiosk_off = crate::kiosk::of(&shared.kiosk).lock == zaparoo_app::kiosk::Lock::Off;
    view.set_catalog_empty(kiosk_off && shared.all_categories.is_empty());
    publish_label(&view, hub.current());
    view.set_label_badge(hub.current().map_or(0, |entry| badge_of(ctx, entry)));
}

/// What waits in the place a tile opens: Settings holds what its pages do.
fn badge_of(ctx: &Ctx, entry: &Entry) -> i32 {
    match entry.label_key.as_str() {
        "action:settings" | "setting:pageDeviceSetup" => crate::device_setup::badge(ctx),
        _ => 0,
    }
}

/// The focused tile's caption under the grid, and whether it has Options.
fn publish_label(view: &HubView, current: Option<&Entry>) {
    let error = !view.get_hub_error().is_empty();
    match current {
        Some(entry) if !entry.is_empty() => {
            view.set_label_key(SharedString::from(entry.label_key.as_str()));
            view.set_label_name(SharedString::from(entry.name.as_str()));
            view.set_label_custom(SharedString::from(entry.custom_name.as_str()));
            view.set_label_reason(if entry.disabled {
                entry.reason.into()
            } else {
                crate::DisabledReason::None
            });
            let is_category = entry.kind == Some(Kind::Category);
            view.set_focused_is_category(is_category);
            view.set_label_visible(!is_category || !error);
            view.set_options_available(entry.hub_index >= 0 && !(is_category && error));
        }
        _ => {
            view.set_label_key(SharedString::default());
            view.set_label_name(SharedString::default());
            view.set_label_custom(SharedString::default());
            view.set_label_reason(crate::DisabledReason::None);
            view.set_focused_is_category(false);
            view.set_label_visible(true);
            view.set_options_available(false);
        }
    }
}

/// Thumbnail identities on the restored page, before the first frame. Layout
/// indices include folders/actions, so never treat the manifest as page order.
pub(crate) fn visible_cover_targets(ctx: &Ctx) -> (Vec<(String, String)>, bool) {
    let shared = lock(&ctx.shared);
    let hub = &shared.hub;
    let mut targets = Vec::new();
    let mut resume = false;
    for entry in hub
        .entries
        .iter()
        .skip(hub.grid.current_page() * hub.grid.page_size())
        .take(hub.grid.page_size())
    {
        if entry.cover_key.starts_with(CUSTOM_PREFIX)
            || entry
                .cover_key
                .starts_with(zaparoo_app::customization::PATH_ICON_PREFIX)
        {
            continue;
        }
        if entry.kind == Some(Kind::Action) && entry.id == "resume" {
            resume = true;
        }
        if entry.kind != Some(Kind::ZapScript) {
            continue;
        }
        if let Ok(index) = usize::try_from(entry.hub_index) {
            if let Some(item) = hub.layout.visible().nth(index) {
                if !item.system.is_empty() && !item.path.is_empty() {
                    targets.push((item.system.clone(), item.path.clone()));
                }
            }
        }
    }
    (targets, resume)
}

/// Covers landed or were found missing: repaint once if any tile shows
/// one of those games. A missing cover counts, so the tile settles.
pub fn covers_landed(ctx: &Ctx, app: &App, keys: &[MediaKey]) {
    let relevant = {
        let shared = lock(&ctx.shared);
        let hub = &shared.hub;
        keys.iter().any(|key| {
            let resume_match = hub
                .resume
                .entry
                .as_ref()
                .is_some_and(|e| e.system_id == key.system && e.media_path == key.path);
            resume_match
                || hub.layout.visible().any(|item| {
                    item.kind_raw == "zapscript"
                        && item.system == key.system
                        && item.path == key.path
                })
        })
    };
    if relevant {
        rebuild(ctx, app);
    }
}

/// Reconcile new categories without reseating the user's live focus. Only
/// the first catalog restores focus from disk.
pub fn on_catalog_ready(ctx: &Ctx, app: &App) {
    let (ids, migrate_hidden, was_loaded, focused) = {
        let shared = lock(&ctx.shared);
        (
            shared.all_categories.clone(),
            shared.hidden_categories.clone(),
            shared.hub.categories_loaded,
            shared.hub.current().cloned(),
        )
    };
    {
        let mut shared = lock(&ctx.shared);
        let hub = &mut shared.hub;
        hub.categories_loaded = true;
        if hub.layout.reconcile(&ids, &migrate_hidden) {
            hub.save(&ctx.handle);
        }
    }
    rebuild(ctx, app);
    if was_loaded {
        if let Some(focused) = focused {
            let mut shared = lock(&ctx.shared);
            let hub = &mut shared.hub;
            if let Some(index) = hub.entries.iter().position(|entry| {
                entry.kind == focused.kind
                    && entry.id == focused.id
                    && entry.path == focused.path
                    && entry.script == focused.script
                    && entry.system == focused.system
            }) {
                hub.grid.set_current_index_immediate(index);
            }
        }
        render(ctx, app);
    } else {
        restore(ctx, app);
    }
}

/// Seat focus from persisted state after a categories reset. Nothing
/// cascades into the Systems screen: it projects its rows on entry.
pub fn restore(ctx: &Ctx, app: &App) {
    interrupt_page(ctx, app);
    {
        let mut shared = lock(&ctx.shared);
        let connected = app.global::<crate::Shell>().get_boot_complete();
        let ids = shared.all_categories.clone();
        let persisted = shared.persist.hub.clone();
        let hub = &mut shared.hub;
        hub.restore_done = true;
        let resume_visible = !hub.resume_known_unavailable(connected);
        // Update is a structural absence, so an empty catalog always
        // lands on Settings.
        let fallback = "settings";
        let saved = Saved {
            category: &persisted.category,
            selected_row: persisted.selected_row,
            selected_action: &persisted.selected_action,
            selected_item: &persisted.selected_item,
        };
        let index = rules::restore_index(&hub.entries, &saved, &ids, resume_visible, fallback);
        let index = rules::focus_in_range(&hub.entries, index).unwrap_or(index);
        hub.grid.set_current_index_immediate(index);
    }
    render(ctx, app);
}

/// Persist the focused entry (`_commitCurrent`).
fn commit_current(ctx: &Ctx) {
    let commit = {
        let shared = lock(&ctx.shared);
        shared.hub.current().and_then(rules::commit)
    };
    let Some(commit) = commit else {
        return;
    };
    {
        let mut shared = lock(&ctx.shared);
        let hub_state = &mut shared.persist.hub;
        hub_state.selected_item = commit.selected_item;
        hub_state.selected_row = commit.selected_row;
        if let Some(category) = commit.category {
            hub_state.category = category;
        }
        if let Some(action) = commit.selected_action {
            hub_state.selected_action = action;
        }
    }
    crate::router::save_persist(&ctx.shared);
}

/// A removed last tile takes the layout's trailing gap with it, so focus
/// moves to the tile before it instead of resting on padding.
fn keep_focus_in_range(ctx: &Ctx, app: &App) {
    let moved = {
        let mut shared = lock(&ctx.shared);
        let hub = &mut shared.hub;
        let target = rules::focus_in_range(&hub.entries, hub.grid.current_index());
        if let Some(index) = target {
            hub.grid.set_current_index_immediate(index);
        }
        target.is_some()
    };
    if moved {
        render(ctx, app);
        commit_current(ctx);
    }
}

fn set_index(ctx: &Ctx, app: &App, index: usize) {
    lock(&ctx.shared)
        .hub
        .grid
        .set_current_index_immediate(index);
    render(ctx, app);
}

/// The Hub's grid on the shared page turn.
pub(crate) struct HubScreen;

impl crate::page_motion::PagedScreen for HubScreen {
    type View<'a> = HubView<'a>;
    const LIVE_STRIP_ON_HDMI: bool = false;
    fn view(app: &App) -> HubView<'_> {
        app.global::<HubView>()
    }
    fn motion(shared: &mut Shared) -> &mut crate::page_motion::PageMotion {
        &mut shared.hub.page
    }
    fn render(ctx: &Ctx, app: &App) {
        render(ctx, app);
    }
    fn on_screen(app: &App) -> bool {
        app.global::<crate::Shell>().get_active_screen() == crate::Screen::Hub
    }
    fn list_layout(_app: &App) -> bool {
        false
    }
}

/// A new command commits the logical destination before acting on it, never
/// queues another page behind an old animation. Its completion ticket expires.
pub(crate) fn interrupt_page(ctx: &Ctx, app: &App) -> bool {
    crate::page_motion::interrupt::<HubScreen>(ctx, app)
}

fn show_page(ctx: &Ctx, app: &App, from_page: usize, animate: bool) {
    let (page, direction, local) = {
        let shared = lock(&ctx.shared);
        let grid = &shared.hub.grid;
        (
            grid.current_page(),
            grid.page_direction().offset(),
            grid.current_index() % grid.page_size(),
        )
    };
    if page == from_page {
        render(ctx, app);
        return;
    }
    crate::page_motion::turn::<HubScreen>(ctx, app, direction, local, animate);
}

pub fn handle_action(ctx: &Ctx, app: &App, action: &str) {
    let interrupted = interrupt_page(ctx, app);
    let from_page = lock(&ctx.shared).hub.grid.current_page();
    let move_armed = {
        let mut shared = lock(&ctx.shared);
        shared.hub.focus_armed = true;
        shared.hub.menu_seq += 1;
        shared.hub.move_armed()
    };
    if move_armed {
        handle_move_action(ctx, app, action, !interrupted);
        return;
    }
    let moved = {
        let mut shared = lock(&ctx.shared);
        let grid = &mut shared.hub.grid;
        match action {
            actions::LEFT => Some(grid.move_selection(-1, 0)),
            actions::RIGHT => Some(grid.move_selection(1, 0)),
            actions::DOWN => Some(grid.move_selection(0, 1)),
            actions::UP => Some(grid.move_selection(0, -1)),
            actions::PAGE_PREV => Some(grid.page_by(-1)),
            actions::PAGE_NEXT => Some(grid.page_by(1)),
            _ => None,
        }
    };
    if let Some(moved) = moved {
        if moved {
            commit_current(ctx);
        }
        show_page(ctx, app, from_page, !interrupted);
        return;
    }
    match action {
        actions::ACCEPT => activate_current(ctx, app),
        actions::CONTEXT_MENU => open_context_menu(ctx, app),
        // Above 240p the page actions are the chip row; at 240p the
        // Menu list.
        actions::PAGE_MENU if !crate::page_bar::enter(ctx, app) => open_page_menu(ctx, app),
        // Cancel is a deliberate no-op on the Hub root; Quit lives in
        // the Menu, behind More on the chip row.
        _ => {}
    }
}

fn activate_current(ctx: &Ctx, app: &App) {
    if lock(&ctx.shared).hub.current().is_none_or(Entry::is_empty) {
        return;
    }
    commit_current(ctx);
    // The router has already held the accepting tile through its push.
    emit_activate(ctx, app);
}

/// A pinned Settings tile: the music player, or its Settings page, with
/// Back returning to the Hub either way.
fn open_setting_tile(ctx: &Ctx, app: &App, id: &str) {
    if !zaparoo_app::kiosk::shows_setting_tile(crate::kiosk::now(&lock(&ctx.shared))) {
        return;
    }
    if id == zaparoo_app::settings::MUSIC_PAGE {
        crate::music::enter(ctx, app);
    } else if let Ok(page) = crate::SettingsPage::try_from(id) {
        crate::settings::enter_page_from_hub(ctx, app, page);
    }
}

/// A Hub tile for one of the lists Core keeps from play: Recents, Top
/// played or Recommended.
fn enter_play_list(ctx: &Ctx, app: &App, id: &str) {
    match id {
        "recents" => crate::games::enter_recents(ctx, app, EntryMode::Fresh),
        "topplayed" => crate::games::enter_top_played(ctx, app, EntryMode::Fresh),
        _ => crate::games::enter_recommended(ctx, app, EntryMode::Fresh),
    }
}

/// Profiles opens without the admin gate: switching is free. Locked,
/// Settings is closed and the profile picker stands in for its Profiles page.
fn switch_profile(ctx: &Ctx, app: &App) {
    let kiosk = crate::kiosk::now(&lock(&ctx.shared));
    if kiosk.locked() {
        if zaparoo_app::kiosk::shows_action(kiosk, "switchprofile") {
            crate::profile_picker::enter_from_hub(ctx, app);
        }
    } else {
        crate::settings::enter_page_from_hub(ctx, app, crate::SettingsPage::Profiles);
    }
}

fn emit_activate(ctx: &Ctx, app: &App) {
    let entry = {
        let shared = lock(&ctx.shared);
        shared.hub.current().cloned()
    };
    let Some(entry) = entry else {
        return;
    };
    let error = !app.global::<HubView>().get_hub_error().is_empty();
    match entry.kind {
        Some(Kind::Category) => {
            if entry.disabled {
                return;
            }
            if error {
                crate::router::retry_catalog(ctx);
                return;
            }
            crate::systems::enter(ctx, app, &entry.id, EntryMode::Fresh, true);
        }
        Some(Kind::Action) => {
            if entry.disabled {
                return;
            }
            match entry.id.as_str() {
                "resume" => {
                    let candidates = lock(&ctx.shared)
                        .hub
                        .resume
                        .entry
                        .as_ref()
                        .map(|e| {
                            zaparoo_app::hub::launch_candidates(
                                e.relative_path.as_deref().unwrap_or_default(),
                                "",
                                &e.media_path,
                            )
                        })
                        .unwrap_or_default();
                    crate::router::launch_first(ctx, app, candidates, &entry.name);
                }
                // A built-in list. Group by: System stops at the systems
                // that hold its games; None goes straight to the list.
                "favorites" | "liked" | "playlater" | "disliked" => {
                    let list = list_for_action(&entry.id);
                    crate::router::enter_list(ctx, app, list, EntryMode::Fresh);
                }
                "decks" => crate::decks::enter(ctx, app, EntryMode::Fresh),
                "recents" | "topplayed" | "recommended" => enter_play_list(ctx, app, &entry.id),
                "search" => crate::search::enter(ctx, app, EntryMode::Fresh),
                "music" => crate::music::enter(ctx, app),
                "switchprofile" => switch_profile(ctx, app),
                "settings" => crate::settings::enter(ctx, app, EntryMode::Fresh),
                "update" if crate::kiosk::allows(ctx, zaparoo_app::kiosk::Area::Update) => {
                    crate::update::enter(app);
                }
                _ => {}
            }
        }
        Some(Kind::System) => {
            let system = lock(&ctx.shared)
                .systems
                .iter()
                .find(|s| s.id == entry.id)
                .cloned();
            match system {
                Some(system) if !system.zap_script.is_empty() => {
                    crate::router::launch(ctx, app, system.zap_script.clone(), &system.name);
                }
                Some(system) => crate::games::enter_from_hub(ctx, app, &system),
                None => {}
            }
        }
        Some(Kind::Folder) if entry.live => {
            crate::games::enter_live_folder_from_hub(ctx, app, &entry.path);
        }
        Some(Kind::Folder) => {
            crate::games::enter_folder_from_hub(ctx, app, &entry.system, &entry.path);
        }
        Some(Kind::ZapScript) => {
            let candidates =
                zaparoo_app::hub::launch_candidates(&entry.relative, &entry.script, &entry.path);
            crate::router::launch_first(ctx, app, candidates, &entry.name);
        }
        Some(Kind::Collection) => {
            if !entry.disabled {
                crate::decks::open_deck(ctx, app, &entry.id, true);
            }
        }
        Some(Kind::Setting) => open_setting_tile(ctx, app, &entry.id),
        Some(Kind::Search) => {
            crate::search::enter_saved(
                ctx,
                app,
                &entry.query,
                &entry.systems,
                &entry.tags,
                &entry.path,
            );
        }
        _ => {}
    }
}

// ---------- Move session ----------

fn begin_move(ctx: &Ctx, app: &App, hub_index: i32) {
    {
        let mut shared = lock(&ctx.shared);
        // Filtered by a deck, a place that looks empty may be a hidden
        // tile's, so there is no telling where a tile would land.
        let filtered = crate::deck_filter::active(&shared).is_some();
        let hub = &mut shared.hub;
        if hub_index < 0 || hub.move_armed() || filtered {
            return;
        }
        let Some(current) = hub.current() else {
            return;
        };
        if current.hub_index != hub_index {
            return;
        }
        let Ok(origin) = usize::try_from(hub_index) else {
            return;
        };
        if origin >= hub.item_count() {
            return;
        }
        hub.move_snapshot = Some(hub.layout.clone());
        hub.move_origin = Some(origin);
        hub.move_start_flat = hub.grid.current_index();
        hub.move_armed_total_pages =
            rules::move_armed_total_pages(hub.item_count(), hub.grid.page_size());
    }
    rebuild(ctx, app);
}

/// View > Add item arms Move on what it just placed.
fn arm_move_for_hub_index(ctx: &Ctx, app: &App, hub_index: i32) {
    let flat = {
        let shared = lock(&ctx.shared);
        rules::flat_index_for_hub_index(&shared.hub.entries, hub_index)
    };
    let Some(flat) = flat else {
        return;
    };
    set_index(ctx, app, flat);
    commit_current(ctx);
    begin_move(ctx, app, hub_index);
}

fn clear_move_state(hub: &mut HubModel) {
    hub.move_snapshot = None;
    hub.move_origin = None;
    hub.move_start_flat = 0;
    hub.move_armed_total_pages = 0;
}

fn accept_move(ctx: &Ctx, app: &App) {
    {
        let mut shared = lock(&ctx.shared);
        let hub = &mut shared.hub;
        if hub.move_snapshot.take().is_none() {
            return;
        }
        hub.layout.trim_trailing_blanks();
        hub.save(&ctx.handle);
        clear_move_state(hub);
    }
    crate::router::forget_menu_return(ctx);
    rebuild(ctx, app);
}

fn cancel_move(ctx: &Ctx, app: &App) {
    {
        let mut shared = lock(&ctx.shared);
        let hub = &mut shared.hub;
        let Some(snapshot) = hub.move_snapshot.take() else {
            return;
        };
        hub.layout = snapshot;
        let start = hub.move_start_flat;
        clear_move_state(hub);
        hub.grid.set_current_index_immediate(start);
    }
    rebuild(ctx, app);
    commit_current(ctx);
    crate::router::return_to_menu(ctx, app, zaparoo_app::options_menu::Opens::Move);
}

/// Rebuild from the session snapshot with the held tile at `to`.
fn move_held_to(hub: &mut HubModel, to: usize) -> bool {
    let (Some(snapshot), Some(origin)) = (hub.move_snapshot.clone(), hub.move_origin) else {
        return false;
    };
    hub.layout.reseat_held_item(&snapshot, origin, to)
}

fn same_item(a: &Entry, b: &Entry) -> bool {
    a.kind == b.kind
        && a.id == b.id
        && a.path == b.path
        && a.script == b.script
        && a.system == b.system
        && a.query == b.query
        && a.systems == b.systems
        && a.tags == b.tags
}

fn move_step(ctx: &Ctx, app: &App, d_col: i32, d_row: i32, page_delta: i32, animate: bool) {
    let (from_page, before) = {
        let shared = lock(&ctx.shared);
        let hub = &shared.hub;
        let page = hub.grid.current_page();
        let size = hub.grid.page_size();
        (
            page,
            hub.entries
                .iter()
                .skip(page * size)
                .take(size)
                .cloned()
                .collect::<Vec<_>>(),
        )
    };
    let moved = {
        let mut shared = lock(&ctx.shared);
        let hub = &mut shared.hub;
        let from = hub.grid.current_index();
        if hub.current().is_none_or(|e| e.hub_index < 0) {
            return;
        }
        // A held tile wraps at the grid's edges the way the cursor does.
        let stepped = if page_delta != 0 {
            hub.grid.page_by(page_delta)
        } else {
            hub.grid.move_selection(d_col, d_row)
        };
        if !stepped {
            return;
        }
        let to =
            rules::real_index_for_flat(&hub.entries, hub.grid.current_index(), hub.item_count());
        match to {
            Some(to) if move_held_to(hub, to) => true,
            _ => {
                hub.grid.set_current_index_immediate(from);
                false
            }
        }
    };
    if moved {
        resolve_entries(ctx, app);
        let origins = {
            let shared = lock(&ctx.shared);
            let hub = &shared.hub;
            let size = hub.grid.page_size();
            hub.entries
                .iter()
                .skip(hub.grid.current_page() * size)
                .take(size)
                .enumerate()
                .map(|(i, entry)| {
                    if hub.grid.current_page() != from_page || entry.is_empty() {
                        return i as i32;
                    }
                    let mut matches = before
                        .iter()
                        .enumerate()
                        .filter(|(_, old)| same_item(old, entry));
                    match (matches.next(), matches.next()) {
                        (Some((origin, _)), None) => origin as i32,
                        _ => i as i32,
                    }
                })
                .collect::<Vec<_>>()
        };
        let view = app.global::<HubView>();
        view.set_move_origins(slint::ModelRc::new(slint::VecModel::from(origins)));
        view.set_move_pulse(view.get_move_pulse().wrapping_add(1));
        commit_current(ctx);
        show_page(ctx, app, from_page, animate);
    } else {
        render(ctx, app);
    }
}

fn handle_move_action(ctx: &Ctx, app: &App, action: &str, animate: bool) {
    match action {
        actions::LEFT => move_step(ctx, app, -1, 0, 0, animate),
        actions::RIGHT => move_step(ctx, app, 1, 0, 0, animate),
        actions::DOWN => move_step(ctx, app, 0, 1, 0, animate),
        actions::UP => move_step(ctx, app, 0, -1, 0, animate),
        actions::PAGE_PREV => move_step(ctx, app, 0, 0, -1, animate),
        actions::PAGE_NEXT => move_step(ctx, app, 0, 0, 1, animate),
        actions::ACCEPT => accept_move(ctx, app),
        actions::CANCEL => cancel_move(ctx, app),
        _ => {}
    }
}

// ---------- Menus ----------

/// Options on the focused tile. A tile that stands for a game or a system
/// shows that item's own menu with the tile's layout actions added; one
/// that cannot be resolved keeps the layout actions alone.
fn open_context_menu(ctx: &Ctx, app: &App) {
    enum Plan {
        Show(menu::Menu, MenuTarget),
        Ask(GameRequest),
    }
    let error = !app.global::<HubView>().get_hub_error().is_empty();
    let plan = {
        let mut shared = lock(&ctx.shared);
        let Some(entry) = shared.hub.current().cloned() else {
            return;
        };
        let Some(kind) = entry.kind else {
            return;
        };
        if kind == Kind::Empty || entry.hub_index < 0 {
            return;
        }
        if kind == Kind::Category && error {
            return;
        }
        let item = usize::try_from(entry.hub_index)
            .ok()
            .and_then(|index| shared.hub.layout.visible().nth(index).cloned());
        shared.hub.menu_seq += 1;
        let seq = shared.hub.menu_seq;
        let ask = |tile, system: &str, path: &str, name: &str| {
            Plan::Ask(GameRequest {
                seq,
                hub_index: entry.hub_index,
                tile,
                system: system.to_string(),
                path: path.to_string(),
                name: name.to_string(),
            })
        };
        let plan = match kind {
            Kind::Category => {
                let maintainable = crate::router::has_indexable(&shared, &entry.id)
                    && !crate::router::media_busy(app);
                Plan::Show(menu::category(maintainable), MenuTarget::Tile)
            }
            Kind::Action => match shared.hub.resume.entry.as_ref() {
                Some(resume)
                    if entry.id == "resume"
                        && !resume.system_id.is_empty()
                        && !resume.media_path.is_empty() =>
                {
                    ask(
                        Tile::Resume,
                        &resume.system_id,
                        &resume.media_path,
                        &resume.media_name,
                    )
                }
                _ => Plan::Show(menu::built_in(), MenuTarget::Tile),
            },
            Kind::System => match crate::systems::row_for(&shared, &entry.id) {
                Some(row) => Plan::Show(
                    menu::system(&crate::systems::menu_input(app, &shared, &row, false, true)),
                    MenuTarget::System(row),
                ),
                None => Plan::Show(menu::unresolved_shortcut(), MenuTarget::Tile),
            },
            // A folder's visibility is reported only by its parent's
            // listing, which a tile does not record.
            Kind::Folder => Plan::Show(menu::unresolved_shortcut(), MenuTarget::Tile),
            Kind::ZapScript => match item {
                // A game pinned from a list stores where the game is; a
                // hand-written script stores only its text.
                Some(item) if !item.system.is_empty() && !item.path.is_empty() => {
                    ask(Tile::Pinned, &item.system, &item.path, &entry.name)
                }
                _ => {
                    let has_script = !entry.script.trim().is_empty();
                    Plan::Show(
                        menu::shortcut(has_script, shared.has_nfc),
                        MenuTarget::Game {
                            row: Box::new(crate::games::GameRow::from_script(
                                &entry.name,
                                &entry.script,
                            )),
                            system: String::new(),
                        },
                    )
                }
            },
            Kind::Search | Kind::Setting => {
                Plan::Show(menu::shortcut(false, false), MenuTarget::Tile)
            }
            Kind::Collection => Plan::Show(
                crate::decks::menu(&shared, &entry.id, true),
                MenuTarget::Deck(entry.id.clone()),
            ),
            Kind::Empty => return,
        };
        shared.hub.menu_hub_index = entry.hub_index;
        plan
    };
    match plan {
        Plan::Show(menu, target) => present_menu(ctx, app, menu, target),
        Plan::Ask(request) => ask_game(ctx, app, request),
    }
}

/// Anchor the menu on the focused tile and show it.
fn present_menu(ctx: &Ctx, app: &App, menu: menu::Menu, target: MenuTarget) {
    let mut menu = menu.with_tile_edits();
    {
        let mut shared = lock(&ctx.shared);
        shared.hub.menu_target = target;
        if crate::deck_filter::active(&shared).is_some() {
            menu.root.retain(|row| row.id != "hub_move");
            menu.tile.retain(|row| row.id != "hub_move");
        }
    }
    crate::router::set_context_anchor(app, &context_anchor(ctx, app));
    crate::router::present_hub_context_menu(ctx, app, menu);
    crate::router::refresh_readers(ctx, app);
}

/// The focused tile's rect, where the menu sits.
pub(crate) fn context_anchor(ctx: &Ctx, app: &App) -> crate::router::ContextAnchor {
    let inputs = crate::router::output_scene(app).inputs();
    let derived = zaparoo_app::sizing::derive(&inputs);
    let geometry = rules::geometry(&inputs, &derived);
    let (row, column) = {
        let shared = lock(&ctx.shared);
        (
            shared.hub.grid.current_row(),
            shared.hub.grid.current_column(),
        )
    };
    let rect = zaparoo_app::paged_grid::cell_rect(
        &geometry.fit,
        &geometry.insets,
        i32::try_from(row).unwrap_or(0),
        i32::try_from(column).unwrap_or(0),
    );
    crate::router::ContextAnchor {
        x: rect.x as f32,
        y: (geometry.grid_y + rect.y) as f32,
        w: rect.width as f32,
        h: rect.height as f32,
        radius: derived.radius_md as f32,
        zoomed: true,
    }
}

/// A tile only records where its game is. Ask Core what the game's state
/// is now, then open the menu; the header says so if that takes a while.
fn ask_game(ctx: &Ctx, app: &App, request: GameRequest) {
    let client = ctx.store.client();
    let ctx2 = ctx.clone();
    let weak = app.as_weak();
    let wait = crate::cue::begin(ctx, app, crate::AppCue::LoadingList, "", "");
    let params = MediaMetaParams::for_media(request.system.clone(), request.path.clone());
    let versions_params = crate::title_versions::media_params(None, &request.system, &request.path);
    ctx.handle.spawn(async move {
        // The game's versions are counted beside its state, so the menu
        // opens once, complete.
        let (meta, versions) = tokio::join!(
            client.media_meta(params),
            crate::title_versions::count(&client, versions_params),
        );
        let meta = meta.ok().map(|result| result.media);
        let _ = weak.upgrade_in_event_loop(move |app| {
            crate::cue::end(&ctx2, &app, wait);
            game_answered(&ctx2, &app, &request, meta.as_ref(), versions);
        });
    });
}

/// The request the Hub is waiting on, for a test to answer or outrun.
#[cfg(all(test, feature = "mister"))]
pub(crate) fn pending_game_request(ctx: &Ctx, tile: Tile, system: &str, path: &str) -> GameRequest {
    let shared = lock(&ctx.shared);
    GameRequest {
        seq: shared.hub.menu_seq,
        hub_index: shared.hub.menu_hub_index,
        tile,
        system: system.to_string(),
        path: path.to_string(),
        name: String::new(),
    }
}

/// Core said what it knows about a tile's game and how many versions it
/// has: open the game's menu, or the tile's own when Core no longer has
/// the game.
pub(crate) fn game_answered(
    ctx: &Ctx,
    app: &App,
    request: &GameRequest,
    meta: Option<&MediaMeta>,
    versions: Option<u32>,
) {
    let (menu, target) = {
        let shared = lock(&ctx.shared);
        let hub = &shared.hub;
        let shell = app.global::<crate::Shell>();
        // The answer is for the tile the user asked about, still focused,
        // on a Hub nothing else has taken over since.
        if hub.menu_seq != request.seq
            || hub.move_armed()
            || shell.get_active_screen() != crate::Screen::Hub
            || shell.get_transitioning()
            || app.global::<crate::Overlays>().get_context_open()
            || hub
                .current()
                .is_none_or(|entry| entry.hub_index != request.hub_index)
        {
            return;
        }
        let found = meta.filter(|meta| !meta.is_missing && !meta.path.is_empty());
        match found {
            Some(meta) => {
                let mut row =
                    crate::games::GameRow::from_meta(&request.system, &request.name, meta);
                row.version_count = versions;
                let input = crate::games::game_input(
                    app,
                    &shared,
                    crate::games::GamesMode::Favorites,
                    &row,
                    &request.system,
                    Some(request.tile),
                );
                (
                    menu::game(&input),
                    MenuTarget::Game {
                        row: Box::new(row),
                        system: request.system.clone(),
                    },
                )
            }
            None if request.tile == Tile::Resume => (menu::built_in(), MenuTarget::Tile),
            None => (menu::unresolved_shortcut(), MenuTarget::Tile),
        }
    };
    crate::sounds::opening(ctx, app, || present_menu(ctx, app, menu, target));
}

/// A strip button on a tile game's Options menu. The tile draws none of
/// the flags; the menu's own copy of the game keeps them for the next
/// toggle.
pub(crate) fn strip_toggle(ctx: &Ctx, app: &App, flag: zaparoo_app::user_flags::Flag) {
    let target = lock(&ctx.shared).hub.menu_target.clone();
    let MenuTarget::Game { row, system } = target else {
        return;
    };
    let path = row.path.clone();
    crate::games::change_flag(ctx, app, &row, &system, flag, move |ctx, _app, flags| {
        if let MenuTarget::Game { row, .. } = &mut lock(&ctx.shared).hub.menu_target {
            if row.path == path {
                row.flags = flags;
            }
        }
    });
}

/// A page Core has to be asked for, opened from a tile's game.
pub fn begin_context_page(ctx: &Ctx, app: &App, id: &str) -> bool {
    let target = lock(&ctx.shared).hub.menu_target.clone();
    let MenuTarget::Game { row, system } = target else {
        return false;
    };
    crate::games::begin_game_page(ctx, app, id, &row, &system)
}

/// Options menu accept for a Hub-owned menu.
pub fn context_accept(ctx: &Ctx, app: &App, id: &str) {
    let (hub_index, category, target) = {
        let shared = lock(&ctx.shared);
        let hub = &shared.hub;
        let category = rules::flat_index_for_hub_index(&hub.entries, hub.menu_hub_index)
            .and_then(|flat| hub.entries.get(flat))
            .filter(|e| e.kind == Some(Kind::Category))
            .map(|e| e.id.clone());
        (hub.menu_hub_index, category, hub.menu_target.clone())
    };
    match id {
        "hub_move" => begin_move(ctx, app, hub_index),
        "hub_rename" => crate::rename::open(ctx, app, hub_index),
        "hub_icon" => open_icon_picker(ctx, app, hub_index),
        "hub_remove" => {
            if let Ok(index) = usize::try_from(hub_index) {
                let removed = {
                    let mut shared = lock(&ctx.shared);
                    let hub = &mut shared.hub;
                    let removed = hub.layout.remove_visible_item(index);
                    if removed {
                        hub.save(&ctx.handle);
                    }
                    removed
                };
                if removed {
                    rebuild(ctx, app);
                    keep_focus_in_range(ctx, app);
                }
            }
        }
        "index_category" => {
            if let Some(category) = category {
                crate::router::index_category(ctx, app, &category);
            }
        }
        "scrape_category" => {
            if let Some(category) = category {
                crate::router::scrape_category(ctx, app, &category);
            }
        }
        _ => match target {
            MenuTarget::Game { row, system } => match id {
                "toggle_hidden" => {
                    crate::games::toggle_hidden_detached(ctx, app, &row, &system, |_, _, _| {});
                }
                "add_to_hub" => crate::games::add_to_hub(
                    ctx,
                    app,
                    crate::games::GamesMode::Favorites,
                    &row,
                    &system,
                ),
                _ => crate::games::game_action(ctx, app, id, &row, &system),
            },
            MenuTarget::System(row) => {
                crate::systems::system_action(ctx, app, id, &row);
                if id == "toggle_hide_system" {
                    rebuild(ctx, app);
                }
            }
            MenuTarget::Deck(deck_id) => {
                crate::decks::context_accept(ctx, app, id, &deck_id, crate::Screen::Hub);
            }
            MenuTarget::Tile => {}
        },
    }
}

// ---------- Tile edits ----------

/// What the rename screen and the icon picker know about the tile they act
/// on.
#[derive(Debug, Clone)]
pub(crate) struct EditTarget {
    pub target: zaparoo_core::persist::HubTarget,
    /// The tile's own `name`; empty when it has none.
    pub custom_name: String,
    /// What the tile is called without one.
    pub default_name: String,
    /// The tile's kind has a name to fall back to.
    pub has_default: bool,
    pub icon: String,
}

/// The tile at visible layout position `hub_index`, if it is one that can
/// be named and drawn.
pub(crate) fn edit_target(ctx: &Ctx, app: &App, hub_index: i32) -> Option<EditTarget> {
    let (entry, item) = {
        let shared = lock(&ctx.shared);
        let hub = &shared.hub;
        let flat = rules::flat_index_for_hub_index(&hub.entries, hub_index)?;
        let entry = hub
            .entries
            .get(flat)
            .filter(|entry| !entry.is_empty())?
            .clone();
        let index = usize::try_from(hub_index).ok()?;
        let item = hub.items().into_iter().nth(index)?;
        (entry, item)
    };
    let identity = rules::commit(&entry)?.selected_item;
    let default_name = if entry.label_key.is_empty() {
        let shared = lock(&ctx.shared);
        let resolver = SharedResolver {
            shared: &shared,
            media: &ctx.media,
        };
        rules::default_name(&resolver, &item)
    } else {
        // A built-in tile's own word, in the language on screen.
        Some(
            app.global::<crate::Labels>()
                .invoke_hub(
                    SharedString::from(entry.label_key.as_str()),
                    SharedString::new(),
                )
                .to_string(),
        )
    };
    Some(EditTarget {
        target: crate::rename::target(hub_index, &identity),
        custom_name: item.name.trim().to_string(),
        has_default: default_name.is_some(),
        default_name: default_name.unwrap_or_default(),
        icon: item.icon,
    })
}

/// The persisted target, only while the same tile is still where it was.
pub(crate) fn edit_target_matching(
    ctx: &Ctx,
    app: &App,
    target: &zaparoo_core::persist::HubTarget,
) -> Option<EditTarget> {
    let hub_index = i32::try_from(target.hub_index).ok()?;
    edit_target(ctx, app, hub_index).filter(|tile| tile.target.identity == target.identity)
}

/// Write one field of the target tile, if it is still the same tile.
fn edit_tile(
    ctx: &Ctx,
    app: &App,
    target: &zaparoo_core::persist::HubTarget,
    edit: impl FnOnce(&mut HubLayout, usize) -> bool,
) {
    if edit_target_matching(ctx, app, target).is_none() {
        tracing::warn!("hub tile edit dropped: the tile moved");
        return;
    }
    let Ok(index) = usize::try_from(target.hub_index) else {
        return;
    };
    let mut shared = lock(&ctx.shared);
    let hub = &mut shared.hub;
    if edit(&mut hub.layout, index) {
        hub.save(&ctx.handle);
    }
}

pub(crate) fn set_tile_name(
    ctx: &Ctx,
    app: &App,
    target: &zaparoo_core::persist::HubTarget,
    name: &str,
) {
    edit_tile(ctx, app, target, |layout, index| {
        layout.set_visible_name(index, name)
    });
}

pub(crate) fn set_tile_icon(
    ctx: &Ctx,
    app: &App,
    target: &zaparoo_core::persist::HubTarget,
    icon: &str,
) {
    edit_tile(ctx, app, target, |layout, index| {
        layout.set_visible_icon(index, icon)
    });
}

/// Back on the Hub with focus on the tile an edit acted on.
pub(crate) fn return_to_tile(ctx: &Ctx, app: &App, target: &zaparoo_core::persist::HubTarget) {
    resolve_entries(ctx, app);
    {
        let mut shared = lock(&ctx.shared);
        let hub = &mut shared.hub;
        let flat = i32::try_from(target.hub_index)
            .ok()
            .and_then(|hub_index| rules::flat_index_for_hub_index(&hub.entries, hub_index));
        if let Some(flat) = flat {
            hub.grid.set_current_index_immediate(flat);
            hub.focus_armed = true;
        }
    }
    commit_current(ctx);
    crate::router::return_to_hub(ctx, app);
}

/// Change icon… opens the image browser on every build: the built-in icons
/// and system logos, the disk where the build reads one, and an embedding
/// host's own picker where it provides one.
fn open_icon_picker(ctx: &Ctx, app: &App, hub_index: i32) {
    let Some(tile) = edit_target(ctx, app, hub_index) else {
        return;
    };
    crate::file_browser::open_hub_icon(ctx, app, tile.target, &tile.icon);
}

/// Change icon… on the focused tile, for an embedding host's own trigger.
#[cfg(feature = "hosted")]
pub(crate) fn change_focused_icon(ctx: &Ctx, app: &App) {
    if crate::kiosk::now(&lock(&ctx.shared)).locked() {
        return;
    }
    let hub_index = lock(&ctx.shared)
        .hub
        .current()
        .map_or(-1, |entry| entry.hub_index);
    if hub_index >= 0 && app.global::<crate::Shell>().get_active_screen() == crate::Screen::Hub {
        open_icon_picker(ctx, app, hub_index);
    }
}

/// The Menu list, where the chip row is not on screen.
fn open_page_menu(ctx: &Ctx, app: &App) {
    let rows = {
        let shared = lock(&ctx.shared);
        // The deck the Hub is filtered by leads while there is one.
        crate::deck_filter::active(&shared)
            .map(|_| crate::deck_filter::menu_row(&shared))
            .into_iter()
            .chain(
                zaparoo_app::kiosk::hub_page_menu(crate::kiosk::now(&shared))
                    .into_iter()
                    .map(crate::router::menu_row),
            )
            .collect()
    };
    crate::router::present_hub_page_menu(ctx, app, rows);
}

/// A Menu list row, or the Add item chip.
pub fn page_menu_accept(ctx: &Ctx, app: &App, id: &str) {
    // A row a stale list still held when the device locked does nothing.
    if !zaparoo_app::kiosk::allows_row(crate::kiosk::now(&lock(&ctx.shared)), id) {
        return;
    }
    match id {
        zaparoo_app::kiosk::UNLOCK_ROW => crate::pin::unlock_device(ctx, app),
        zaparoo_app::kiosk::LOCK_ROW => crate::kiosk::lock_now(ctx, app),
        "hub_search" => crate::search::enter(ctx, app, EntryMode::Fresh),
        "hub_deck_filter" => crate::deck_filter::open_menu(ctx, app),
        "hub_filter_clear" => crate::deck_filter::clear(ctx, app),
        "hub_add" => open_add_picker(ctx, app),
        "hub_reset" => {
            let ids = lock(&ctx.shared).all_categories.clone();
            {
                let mut shared = lock(&ctx.shared);
                let hub = &mut shared.hub;
                hub.layout.reset(&ids);
                hub.save(&ctx.handle);
            }
            rebuild(ctx, app);
        }
        "hub_settings" => crate::settings::enter(ctx, app, EntryMode::Fresh),
        "hub_quit" => crate::router::open_quit_confirm(app),
        _ => {}
    }
}

pub(crate) fn open_add_picker(ctx: &Ctx, app: &App) {
    let entries = {
        let shared = lock(&ctx.shared);
        let hub = &shared.hub;
        let mut available: Vec<(String, String)> = hub
            .layout
            .available_known()
            .into_iter()
            .filter_map(|key| {
                key.split_once(':')
                    .map(|(k, i)| (k.to_string(), i.to_string()))
            })
            .collect();
        // Every Settings root tile not already pinned.
        available.extend(
            crate::settings::root_pages(ctx)
                .into_iter()
                .filter(|page| hub.layout.setting_position(page.id).is_none())
                .map(|page| ("setting".to_string(), page.id.to_string())),
        );
        let live = Live {
            categories_loaded: hub.categories_loaded,
            confirmed_categories: &shared.all_categories,
            update_enabled: crate::update::available(),
            kiosk: crate::kiosk::of(&shared.kiosk),
            ..Live::default()
        };
        rules::add_entries(
            &available,
            &live,
            &SharedResolver {
                shared: &shared,
                media: &ctx.media,
            },
        )
    };
    let rows: Vec<crate::MenuEntry> = entries
        .iter()
        .map(|e| crate::MenuEntry {
            role: crate::MenuRole::default(),
            detail_key: SharedString::default(),
            id: SharedString::from(e.id.as_str()),
            label: SharedString::default(),
            // The picker shows the same words the tile will; the view
            // maps the key.
            label_key: SharedString::from(e.label_key.as_str()),
            enabled: true,
            reason_key: SharedString::default(),
            detail: SharedString::default(),
        })
        .collect();
    crate::router::present_hub_add_picker(ctx, app, rows);
}

/// Whether the tile a browse screen's "Add to Hub" would create for this
/// target is already on the Hub, so its menu offers "Remove from Hub".
pub fn has_target(
    shared: &Shared,
    kind: &str,
    id: &str,
    path: &str,
    relative: &str,
    script: &str,
    system: &str,
) -> bool {
    shared
        .hub
        .layout
        .target_position(kind, id, path, relative, script, system)
        .is_some()
}

/// "Add to Hub" / "Remove from Hub" from a browse screen, for a system,
/// folder or `ZapScript` shortcut. A target not on the Hub takes the first
/// gap, or the end when there is none; one already there is removed the
/// way the Hub's own Remove does it, leaving a gap. Either way the header
/// line confirms it, since the Hub itself is not on screen.
#[allow(
    clippy::too_many_arguments,
    reason = "one argument per HubItem column, mirroring the core API"
)]
pub fn toggle_target(
    ctx: &Ctx,
    app: &App,
    kind: &str,
    id: &str,
    path: &str,
    relative: &str,
    script: &str,
    name: &str,
    icon: &str,
    system: &str,
) {
    let cue = {
        let mut shared = lock(&ctx.shared);
        let hub = &mut shared.hub;
        let found = hub
            .layout
            .target_position(kind, id, path, relative, script, system);
        let cue = match found {
            Some(index) => hub
                .layout
                .remove_visible_item(index)
                .then_some(crate::AppCue::RemovedFromHub),
            None => hub
                .layout
                .add_target_item(kind, id, path, relative, script, name, icon, system)
                .then_some(crate::AppCue::AddedToHub),
        };
        if cue.is_some() {
            hub.save(&ctx.handle);
        }
        cue
    };
    if let Some(cue) = cue {
        rebuild(ctx, app);
        crate::cue::flash(ctx, app, cue, zaparoo_app::wait_cue::CONFIRM_MS);
    } else {
        tracing::warn!("hub update did nothing for {kind} {name}{id}");
        crate::router::report_action_error(ctx, app, "add_to_hub", name);
    }
}

/// Whether this search already has a tile on the Hub, so the results' View
/// menu offers "Remove from Hub".
pub fn has_search(
    shared: &Shared,
    query: &str,
    systems: &[String],
    tags: &[String],
    path: &str,
) -> bool {
    shared
        .hub
        .layout
        .search_position(query, systems, tags, path)
        .is_some()
}

/// "Save to Hub" / "Remove from Hub" from the Search results, for the
/// search on screen: the same gap-or-end placement, removal and header
/// confirmation as `toggle_target`.
pub fn toggle_search(
    ctx: &Ctx,
    app: &App,
    query: &str,
    systems: &[String],
    tags: &[String],
    path: &str,
    name: &str,
) {
    let cue = {
        let mut shared = lock(&ctx.shared);
        let hub = &mut shared.hub;
        let cue = match hub.layout.search_position(query, systems, tags, path) {
            Some(index) => hub
                .layout
                .remove_visible_item(index)
                .then_some(crate::AppCue::RemovedFromHub),
            None => hub
                .layout
                .add_search_item(query, systems, tags, path, name)
                .then_some(crate::AppCue::SavedToHub),
        };
        if cue.is_some() {
            hub.save(&ctx.handle);
        }
        cue
    };
    if let Some(cue) = cue {
        rebuild(ctx, app);
        crate::cue::flash(ctx, app, cue, zaparoo_app::wait_cue::CONFIRM_MS);
    } else {
        tracing::warn!("hub update did nothing for search {name}");
        crate::router::report_action_error(ctx, app, "save_to_hub", name);
    }
}

/// The layout position an Add item lands on: the focused cell.
fn add_target(shared: &Shared) -> usize {
    rules::real_index_for_flat(
        &shared.hub.entries,
        shared.hub.grid.current_index(),
        shared.hub.item_count(),
    )
    .unwrap_or(usize::MAX)
}

/// Whether Settings page `id` has a tile on the Hub, so its Options offer
/// "Remove from Hub".
pub fn has_setting(shared: &Shared, id: &str) -> bool {
    shared.hub.layout.setting_position(id).is_some()
}

/// "Add to Hub" / "Remove from Hub" on a Settings root tile: the same
/// gap-or-end placement, removal and header confirmation as
/// `toggle_target`.
pub fn toggle_setting(ctx: &Ctx, app: &App, id: &str) {
    let cue = {
        let mut shared = lock(&ctx.shared);
        let hub = &mut shared.hub;
        let cue = match hub.layout.setting_position(id) {
            Some(index) => hub
                .layout
                .remove_visible_item(index)
                .then_some(crate::AppCue::RemovedFromHub),
            None => hub
                .layout
                .add_setting_item(id, None)
                .then_some(crate::AppCue::AddedToHub),
        };
        if cue.is_some() {
            hub.save(&ctx.handle);
        }
        cue
    };
    if let Some(cue) = cue {
        rebuild(ctx, app);
        crate::cue::flash(ctx, app, cue, zaparoo_app::wait_cue::CONFIRM_MS);
    } else {
        tracing::warn!("hub update did nothing for setting {id}");
        crate::router::report_action_error(ctx, app, "add_to_hub", "");
    }
}

/// Add picker accept: place the item, then hand it to the user to carry.
pub fn add_picked(ctx: &Ctx, app: &App, id: &str) {
    if id == rules::CUSTOM_FOLDER_ENTRY {
        let target = add_target(&lock(&ctx.shared));
        let target = u32::try_from(target).unwrap_or(u32::MAX);
        crate::file_browser::open_hub_folder(ctx, app, target);
        return;
    }
    let Some((kind, item_id)) = id.split_once(':') else {
        return;
    };
    let added = {
        let mut shared = lock(&ctx.shared);
        let target = add_target(&shared);
        let hub = &mut shared.hub;
        let added = if kind == "setting" {
            hub.layout.add_setting_item(item_id, Some(target))
        } else {
            hub.layout.add_item(kind, item_id, target)
        };
        if added {
            hub.save(&ctx.handle);
        }
        added.then(|| {
            hub.layout
                .visible()
                .position(|item| item.kind_raw == kind && item.id == item_id)
        })
    };
    let Some(Some(hub_index)) = added else {
        return;
    };
    rebuild(ctx, app);
    arm_move_for_hub_index(ctx, app, i32::try_from(hub_index).unwrap_or(-1));
}

/// Browse…'s folder pick: a live folder tile on layout position `target`
/// (where the focus was when Add item opened), handed to the user to carry
/// as an Add item tile is. A folder already pinned live gets focus instead
/// of a second tile.
pub(crate) fn add_live_folder(ctx: &Ctx, app: &App, target: u32, path: &str) {
    let position = {
        let mut shared = lock(&ctx.shared);
        let hub = &mut shared.hub;
        let target = usize::try_from(target).unwrap_or(usize::MAX);
        let added = hub.layout.add_live_folder(path, Some(target));
        if added {
            hub.save(&ctx.handle);
        }
        hub.layout.live_folder_position(path).map(|at| (at, added))
    };
    if position.is_none() {
        tracing::warn!("hub update did nothing for live folder {path}");
    }
    land_picked(ctx, app, position, &rules::folder_name_for_path(path));
}

/// Browse…'s file pick: a `zapscript` tile launching Core's `script` for
/// `path`, named `name`, placed and handed over as `add_live_folder` does
/// a folder. A file already on the Hub gets focus instead.
pub(crate) fn add_picked_file(
    ctx: &Ctx,
    app: &App,
    target: u32,
    path: &str,
    script: &str,
    name: &str,
) {
    let position = {
        let mut shared = lock(&ctx.shared);
        let hub = &mut shared.hub;
        let target = usize::try_from(target).unwrap_or(usize::MAX);
        let added = hub.layout.add_picked_file(path, script, name, target);
        if added {
            hub.save(&ctx.handle);
        }
        hub.layout
            .target_position("zapscript", "", path, "", script, "")
            .map(|at| (at, added))
    };
    if position.is_none() {
        tracing::warn!("hub update did nothing for picked file {path}");
    }
    land_picked(ctx, app, position, name);
}

/// Show a Browse… pick on the Hub: a new tile armed for Move, a tile that
/// was already there focused, or the error naming `name`.
fn land_picked(ctx: &Ctx, app: &App, position: Option<(usize, bool)>, name: &str) {
    rebuild(ctx, app);
    match position {
        Some((at, true)) => arm_move_for_hub_index(ctx, app, i32::try_from(at).unwrap_or(-1)),
        Some((at, false)) => {
            let flat = {
                let shared = lock(&ctx.shared);
                rules::flat_index_for_hub_index(
                    &shared.hub.entries,
                    i32::try_from(at).unwrap_or(-1),
                )
            };
            if let Some(flat) = flat {
                set_index(ctx, app, flat);
                commit_current(ctx);
            }
        }
        None => crate::router::report_action_error(ctx, app, "add_to_hub", name),
    }
}

/// Whether a live folder tile for `path` is on the Hub, so a live browse's
/// menu offers "Remove from Hub".
pub fn has_live_folder(shared: &Shared, path: &str) -> bool {
    shared.hub.layout.live_folder_position(path).is_some()
}

/// "Add to Hub" / "Remove from Hub" on a folder inside a live browse: the
/// same gap-or-end placement, removal and header confirmation as
/// `toggle_target`.
pub fn toggle_live_folder(ctx: &Ctx, app: &App, path: &str) {
    let cue = {
        let mut shared = lock(&ctx.shared);
        let hub = &mut shared.hub;
        let cue = match hub.layout.live_folder_position(path) {
            Some(index) => hub
                .layout
                .remove_visible_item(index)
                .then_some(crate::AppCue::RemovedFromHub),
            None => hub
                .layout
                .add_live_folder(path, None)
                .then_some(crate::AppCue::AddedToHub),
        };
        if cue.is_some() {
            hub.save(&ctx.handle);
        }
        cue
    };
    if let Some(cue) = cue {
        rebuild(ctx, app);
        crate::cue::flash(ctx, app, cue, zaparoo_app::wait_cue::CONFIRM_MS);
    } else {
        tracing::warn!("hub update did nothing for live folder {path}");
        crate::router::report_action_error(
            ctx,
            app,
            "add_to_hub",
            rules::folder_name_for_path(path).as_str(),
        );
    }
}

// ---------- Pointer ----------

fn pointer_select(ctx: &Ctx, app: &App, local: i32) -> bool {
    if crate::press_feedback::pending(app) {
        return false;
    }
    {
        let mut shared = lock(&ctx.shared);
        let hub = &mut shared.hub;
        if hub.page.sliding {
            return false;
        }
        hub.focus_armed = true;
        let Ok(local) = usize::try_from(local) else {
            return false;
        };
        let index = hub.grid.current_page() * hub.grid.page_size() + local;
        if index >= hub.entries.len() {
            return false;
        }
        if hub.grid.skip_empty_cells && hub.grid.is_empty_at(index) {
            return false;
        }
        hub.grid.set_current_index_immediate(index);
    }
    commit_current(ctx);
    render(ctx, app);
    true
}

/// Wire the Hub's pointer callbacks.
pub fn bind_input(ctx: &std::sync::Arc<Ctx>, app: &App) {
    let input = app.global::<HubInput>();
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
                    if lock(&ctx.shared).hub.move_armed() {
                        accept_move(&ctx, &app);
                    } else {
                        crate::router::handle_action(&ctx, &app, actions::ACCEPT);
                    }
                }
            }
        });
    }
    {
        let ctx = ctx.clone();
        let weak = app.as_weak();
        input.on_cell_right_clicked(move |local| {
            if let Some(app) = weak.upgrade() {
                if pointer_select(&ctx, &app, local) && !lock(&ctx.shared).hub.move_armed() {
                    crate::sounds::opening(&ctx, &app, || open_context_menu(&ctx, &app));
                }
            }
        });
    }
    input.on_wheel(page_handler(ctx.clone(), app.as_weak()));
    input.on_page_requested(page_handler(ctx.clone(), app.as_weak()));
}

/// Page cue and mouse wheel: a page turn, or a held tile carried a page.
fn page_handler(ctx: std::sync::Arc<Ctx>, weak: slint::Weak<App>) -> impl Fn(i32) {
    move |delta: i32| {
        let Some(app) = weak.upgrade() else {
            return;
        };
        if delta != 0 && app.global::<crate::Shell>().get_active_screen() == crate::Screen::Hub {
            crate::router::handle_action(
                &ctx,
                &app,
                if delta < 0 {
                    actions::PAGE_PREV
                } else {
                    actions::PAGE_NEXT
                },
            );
        }
    }
}

/// Resume state from Core history (`media.history.latest`).
pub fn set_resume(ctx: &Ctx, app: &App, resume: Resume) {
    lock(&ctx.shared).hub.resume = resume;
    rebuild(ctx, app);
    // A cold start on the Hub waits for this before it shows: the Resume
    // tile is part of the restored screen. A restore still filling another
    // screen is a pending route, and its own commit ends it.
    finish_start(ctx, app);
}

/// Lift the curtain of a cold start on the Hub once all it shows is in.
pub(crate) fn finish_start(ctx: &Ctx, app: &App) {
    if start_settled(ctx)
        && crate::router::restoring(app)
        && !app.global::<crate::Shell>().get_transitioning()
    {
        crate::router::finish_restore(app);
    }
}

/// Core has answered what there is to resume, or that there is nothing,
/// and what a deck the Hub is filtered by holds.
pub(crate) fn start_settled(ctx: &Ctx) -> bool {
    let shared = lock(&ctx.shared);
    shared.hub.resume.requested
        && !shared.hub.resume.loading
        && crate::deck_filter::settled(&shared)
}

pub fn set_internet(ctx: &Ctx, app: &App, available: bool) {
    let changed = {
        let mut shared = lock(&ctx.shared);
        let changed = shared.hub.internet_available != available;
        shared.hub.internet_available = available;
        changed
    };
    if changed {
        rebuild(ctx, app);
    }
}

/// The built-in list a Hub action opens.
fn list_for_action(id: &str) -> zaparoo_app::user_flags::Flag {
    use zaparoo_app::user_flags::Flag;
    match id {
        "liked" => Flag::Like,
        "playlater" => Flag::PlayLater,
        "disliked" => Flag::Dislike,
        _ => Flag::Favorite,
    }
}

/// The focused tile's game, when it is a pinned game.
pub(crate) fn focused_game(shared: &Shared) -> Option<crate::game_picker::PickedGame> {
    let entry = shared.hub.current()?;
    if entry.kind != Some(Kind::ZapScript) || entry.script.trim().is_empty() {
        return None;
    }
    Some(crate::game_picker::PickedGame {
        name: if entry.custom_name.is_empty() {
            entry.name.clone()
        } else {
            entry.custom_name.clone()
        },
        system: entry.system.clone(),
        path: entry.path.clone(),
        zapscript: entry.script.clone(),
    })
}

#[cfg(test)]
#[allow(clippy::expect_used, reason = "tests fail fast on persistence errors")]
mod tests {
    use super::*;

    #[tokio::test]
    async fn background_layout_writer_saves_latest_snapshot_in_order() {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("clock")
            .as_nanos();
        let dir =
            std::env::temp_dir().join(format!("zaparoo-hub-save-{}-{stamp}", std::process::id()));
        std::fs::create_dir(&dir).expect("isolated directory");
        let path = dir.join("hub.toml");
        let mut hub = HubModel::new(path.clone());
        for category in ["Console", "Arcade", "Computer"] {
            hub.layout.reset(&[category.into()]);
            hub.save(&tokio::runtime::Handle::current());
        }
        let expected = hub.layout.clone();
        tokio::time::timeout(std::time::Duration::from_secs(5), async {
            while load_hub_layout(&path) != expected {
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("latest layout saved");
        drop(hub);
        std::fs::remove_dir_all(&dir).expect("cleanup");
    }
}
