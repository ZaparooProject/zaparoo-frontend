//! Game Info lifecycle, focus and image selection. Core metadata stays
//! transient.
//!
//! The panel is laid out as the Zaparoo App's details modal is: the art,
//! the actions, the description, then the facts. Focus moves over
//! what acts (`zaparoo_app::game_details::Stop`) and A does what the focused
//! item does: view the art full screen, play the game, open the manual, or
//! search by a tag.

use crate::game_info_data::InfoRow;
use crate::games::GameRow;
use crate::media_cache::{DecodedImage, MediaKey};
use crate::router::{lock, Ctx};
use crate::{App, GameInfoView};
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};
use zaparoo_app::game_details::{self as rules, Stop};
use zaparoo_core::input_actions::actions;

/// The open panel, put away while another screen stands in front of the one
/// it was opened on.
#[derive(Debug)]
struct Held {
    screen: crate::Screen,
    entry: GameRow,
    /// Core's answer and the kind of image on show, so the way back lays
    /// the panel out in the same turn as the screen behind it, with nothing
    /// to wait for.
    meta: Option<Landed>,
    image: Option<String>,
    /// The Options menu Details was opened from, with its rows, so Back
    /// from Game Info after the round trip still brings it back. Options
    /// on a result in between builds a menu of its own.
    menu: Option<crate::router::HeldReturn>,
    opened: Opened,
}

/// Where Back from a tag search returns: the screen Game Info was opened
/// on, as it was, with Game Info open again on the same row.
#[derive(Debug)]
pub struct Drill {
    held: Held,
    games: crate::games::GamesModel,
    search: zaparoo_core::persist::SearchState,
    row: String,
}

/// Where focus lands when the panel is laid out again.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Refocus {
    /// The table row of this kind.
    Row(String),
    Edit,
}

/// The game the open panel shows, for an edit of it.
#[derive(Debug, Clone)]
pub(crate) struct Subject {
    /// The open it belongs to (`is_open_as`).
    pub ticket: u64,
    pub entry: GameRow,
    pub system: String,
    /// The path Core keeps the game under: a folder's disc, not the folder.
    pub path: String,
    pub meta: zaparoo_core::media_types::MediaMeta,
}

/// What the panel was opened for, beyond the game it shows.
#[derive(Debug, Clone, Default)]
pub struct Opened {
    /// Opened to choose a game (a row of Similar games), so the panel
    /// offers Play, focused.
    pub play: bool,
    /// What the game shares with the one it was found for.
    pub shared: Option<zaparoo_app::suggestions::Shared>,
}

/// The metadata the open panel was laid out from, and the key it was
/// asked for under. Process memory only, for the one panel.
type Landed = (MediaKey, zaparoo_core::media_types::MediaMeta);

#[derive(Debug, Default)]
pub struct GameInfoModel {
    ticket: u64,
    images: Vec<MediaKey>,
    selected: usize,
    /// The panel's painted art box as it last reported it; kept across
    /// opens so the next one asks for fitted art straight away.
    fit: zaparoo_app::covers::Fit,
    /// The game's manual, read in the panel's place.
    pub manual: crate::manual::ManualModel,
    /// The pages that edit the game, in the panel's place.
    pub edit: crate::game_edit::Model,
    entry: Option<GameRow>,
    opened: Opened,
    system: String,
    rows: Vec<InfoRow>,
    stops: Vec<Stop>,
    focus: usize,
    /// The row whose values the values page lists, and the one focused.
    values: Option<usize>,
    value_index: usize,
    /// The image the full-screen viewer shows.
    viewer: Option<MediaKey>,
    /// What the next layout puts focus back on.
    refocus: Option<Refocus>,
    /// The kind of image the same layout shows.
    reselect: Option<String>,
    landed: Option<Landed>,
    drill: Option<Drill>,
    /// The panel while one of the game's details is typed or picked.
    away: Option<Held>,
}

impl GameInfoModel {
    fn reset(&mut self) -> u64 {
        self.ticket = self.ticket.wrapping_add(1);
        self.images.clear();
        self.selected = 0;
        self.rows.clear();
        self.stops.clear();
        self.focus = 0;
        self.values = None;
        self.value_index = 0;
        self.viewer = None;
        self.landed = None;
        self.edit = crate::game_edit::Model::default();
        self.ticket
    }

    /// The kind of the image on show.
    fn image_kind(&self) -> Option<String> {
        self.images.get(self.selected)?.image_type.clone()
    }

    /// The open in flight; a reply for another is dropped.
    #[cfg(all(test, feature = "mister"))]
    pub(crate) fn ticket(&self) -> u64 {
        self.ticket
    }

    fn cycle(&mut self, delta: i32) -> bool {
        let next = (self.selected as i64 + i64::from(delta))
            .clamp(0, self.images.len().saturating_sub(1) as i64) as usize;
        let changed = self.selected != next;
        self.selected = next;
        changed
    }

    fn focused(&self) -> Option<Stop> {
        self.stops.get(self.focus).copied()
    }

    fn stop_index(&self, stop: Stop) -> i32 {
        self.stops
            .iter()
            .position(|s| *s == stop)
            .and_then(|i| i32::try_from(i).ok())
            .unwrap_or(-1)
    }
}

/// Whether a tag search opened from Game Info is on screen, so its tags go
/// to Core as written, the way a Hub tile's do.
pub(crate) fn drilled(shared: &crate::router::Shared) -> bool {
    shared.game_info.drill.is_some()
}

/// A new search replaces the one Game Info opened; Back from it is the
/// Search screen's own again.
pub(crate) fn forget_drill(shared: &mut crate::router::Shared) {
    shared.game_info.drill = None;
}

/// The panel's art box: covers are resized to it before they are shown.
pub fn bind(ctx: &std::sync::Arc<Ctx>, app: &App) {
    let ctx = ctx.clone();
    let weak = app.as_weak();
    app.global::<GameInfoView>()
        .on_art_box(move |width, height| {
            // A turn later: the view reports its box while it is being
            // laid out, which can be inside a driver's own call.
            let ctx = ctx.clone();
            let weak = weak.clone();
            slint::Timer::single_shot(std::time::Duration::ZERO, move || {
                let Some(app) = weak.upgrade() else { return };
                let fit = zaparoo_app::covers::Fit::new(width, height).crisp();
                {
                    let mut shared = lock(&ctx.shared);
                    let model = &mut shared.game_info;
                    if model.fit == fit {
                        return;
                    }
                    model.fit = fit;
                    for key in &mut model.images {
                        key.fit = fit;
                    }
                }
                if app.global::<GameInfoView>().get_modal_open() {
                    show_image(&ctx, &app);
                }
            });
        });
}

/// Game Info opens whole: the panel waits, off screen, for Core's metadata,
/// so it never shows its title alone and then grows. Opened from Options,
/// the menu stays up with its row held until then; Back there calls the
/// read off. A wait that outlasts the delay says so in the header.
pub fn open(ctx: &Ctx, app: &App, entry: &GameRow) {
    open_as(ctx, app, entry, Opened::default());
}

/// Game Info opened for `opened`, as `open` is.
pub fn open_as(ctx: &Ctx, app: &App, entry: &GameRow, opened: Opened) {
    let Some((ticket, fit, system)) = prepare(ctx, app, entry, opened) else {
        return;
    };
    let hold = crate::router::hold_menu_for(|ctx| {
        lock(&ctx.shared).game_info.reset();
    })
    .then(|| crate::press_feedback::keep_held(app));
    let wait = crate::cue::begin(ctx, app, crate::AppCue::LoadingDetails, "", "");

    let folder = entry.entry_type == zaparoo_app::media_list::EntryType::Directory;
    let params = meta_params(entry, &system);
    // A multi-disc folder follows the disc it launches, as the list does.
    let key = MediaKey {
        media_id: entry.media_id,
        prefer: ctx.media.artwork_for(&system, &entry.relative_path),
        system,
        path: entry.path.clone(),
        max_size: crate::sizing::detail_cover_source_size(crate::router::output_scene(app)),
        fit,
        folder,
        image_type: None,
    };
    let ctx = ctx.clone();
    let weak = app.as_weak();
    ctx.handle.clone().spawn(async move {
        let result = ctx.store.client().media_meta(params.with_launcher()).await;
        let _ = weak.upgrade_in_event_loop(move |app| {
            crate::cue::end(&ctx, &app, wait);
            if lock(&ctx.shared).game_info.ticket != ticket {
                return;
            }
            if let Some(hold) = hold {
                crate::press_feedback::release(&app, hold);
                crate::router::end_held_wait(&app);
            }
            let view = app.global::<GameInfoView>();
            // Everything below lands before the frame that shows the panel.
            view.set_modal_open(true);
            match result {
                Ok(result) => landed(&ctx, &app, &key, &result.media),
                Err(error) => {
                    tracing::warn!(path = %key.path, "game info fetch failed: {}", error.message);
                    failed(&ctx, &app);
                }
            }
        });
    });
}

/// What `media.meta` is asked for the details of `entry`.
pub(crate) fn meta_params(
    entry: &GameRow,
    system: &str,
) -> zaparoo_core::media_types::MediaMetaParams {
    use zaparoo_core::media_types::MediaMetaParams;
    let folder = entry.entry_type == zaparoo_app::media_list::EntryType::Directory;
    match entry.media_id.filter(|_| folder) {
        Some(disc) => MediaMetaParams::for_folder_disc(disc, system, entry.path.clone()),
        None => MediaMetaParams::for_media(system, entry.path.clone()),
    }
}

/// Clears the panel for `entry`. `None` when the entry cannot be looked
/// up, in which case the panel is already open with nothing to show.
fn prepare(
    ctx: &Ctx,
    app: &App,
    entry: &GameRow,
    opened: Opened,
) -> Option<(u64, zaparoo_app::covers::Fit, String)> {
    let (ticket, fit, system) = {
        let mut shared = lock(&ctx.shared);
        let system = if entry.system_id.is_empty() {
            shared.games.system_id.clone()
        } else {
            entry.system_id.clone()
        };
        let model = &mut shared.game_info;
        let ticket = model.reset();
        model.entry = Some(entry.clone());
        model.opened = opened;
        model.system.clone_from(&system);
        (ticket, model.fit, system)
    };
    let view = app.global::<GameInfoView>();
    publish_reason(ctx, app);
    view.set_modal_name(entry.name.trim().into());
    view.set_modal_system(system.clone().into());
    view.set_modal_path(entry.path.clone().into());
    view.set_modal_description(SharedString::default());
    view.set_scroll_snap(true);
    view.set_info_rows(ModelRc::new(VecModel::from(Vec::<crate::InfoRow>::new())));
    view.set_media_missing(false);
    view.set_failed(false);
    view.set_scroll_position(0.0);
    view.set_image_count(0);
    view.set_image_index(0);
    view.set_modal_has_cover(false);
    view.set_modal_cover(slint::Image::default());
    publish_focus(ctx, app);
    close_viewer_view(app);
    view.set_values_open(false);
    crate::manual::clear(ctx, app);
    crate::game_edit::closed(app);
    view.set_loading(false);
    let valid = !system.trim().is_empty() && !entry.path.trim().is_empty();
    if !valid {
        view.set_modal_open(true);
        seat_play_only(ctx, app);
        return None;
    }
    Some((ticket, fit, system))
}

/// Core's metadata arrived: lay the panel out and seat focus.
fn landed(ctx: &Ctx, app: &App, key: &MediaKey, meta: &zaparoo_core::media_types::MediaMeta) {
    let view = app.global::<GameInfoView>();
    if !meta.title.name.trim().is_empty() {
        view.set_modal_name(meta.title.name.trim().into());
    }
    let description = crate::game_info_data::description(meta);
    view.set_modal_description(description.as_str().into());
    view.set_media_missing(meta.is_missing);
    let details = crate::game_info_data::details(meta);
    let rows = crate::game_info_data::info_rows(meta, &details, &key.path);
    publish_documents(ctx, app, key, meta);
    let has_manual = lock(&ctx.shared).game_info.manual.has_documents();
    let images: Vec<MediaKey> = {
        let preferred = ctx.media.effective_image_type(key.prefer.as_deref());
        let fit = lock(&ctx.shared).game_info.fit;
        zaparoo_app::media_list::detail_image_order(
            &crate::game_info_data::image_types(meta),
            &preferred,
        )
        .into_iter()
        .map(|kind| MediaKey {
            image_type: Some(kind),
            prefer: None,
            fit,
            ..key.clone()
        })
        .collect()
    };
    let searchable: Vec<bool> = rows.iter().map(InfoRow::searchable).collect();
    let (play, edit) = {
        let shared = lock(&ctx.shared);
        (
            offers_play(&shared.game_info),
            zaparoo_app::kiosk::allows_row(
                crate::kiosk::now(&shared),
                zaparoo_app::game_edit::EDIT_ROW,
            ),
        )
    };
    let shown: Vec<Stop> = [
        (Stop::Image, !images.is_empty()),
        (Stop::Play, play),
        (Stop::Manual, has_manual),
        (Stop::Edit, edit),
        (Stop::Description, !description.is_empty()),
    ]
    .into_iter()
    .filter_map(|(stop, shown)| shown.then_some(stop))
    .collect();
    let stops = rules::stops(&shown, &searchable);
    let view_rows: Vec<crate::InfoRow> = rows
        .iter()
        .enumerate()
        .map(|(index, row)| crate::InfoRow {
            kind: if row.header {
                crate::RowKind::Header
            } else {
                crate::RowKind::Field
            },
            key: row.kind.as_str().into(),
            value: crate::game_info_data::joined(app, row).into(),
            stop: stops
                .iter()
                .position(|stop| *stop == Stop::Row(index))
                .and_then(|i| i32::try_from(i).ok())
                .unwrap_or(-1),
        })
        .collect();
    view.set_info_rows(ModelRc::new(VecModel::from(view_rows)));
    {
        let mut shared = lock(&ctx.shared);
        let model = &mut shared.game_info;
        // Back from a tag search lands on the row it searched from, and
        // from an edit on Edit; a panel opened to choose a game opens on
        // Play.
        let refocus = model.refocus.take();
        model.focus = refocus
            .and_then(|refocus| {
                stops.iter().position(|stop| match (&refocus, stop) {
                    (Refocus::Row(kind), Stop::Row(row)) => {
                        rows.get(*row).is_some_and(|r| r.kind == *kind)
                    }
                    (Refocus::Edit, stop) => *stop == Stop::Edit,
                    (Refocus::Row(_), _) => false,
                })
            })
            .or_else(|| stops.iter().position(|stop| *stop == Stop::Play))
            .unwrap_or(0);
        model.rows = rows;
        model.stops = stops;
        model.selected = model
            .reselect
            .take()
            .and_then(|kind| {
                images
                    .iter()
                    .position(|key| key.image_type.as_ref() == Some(&kind))
            })
            .unwrap_or(0);
        model.images = images;
        model.landed = Some((key.clone(), meta.clone()));
    }
    publish_focus(ctx, app);
    show_image(ctx, app);
}

/// Core's answer for the open panel, without asking Core.
#[cfg(all(test, feature = "mister"))]
pub(crate) fn land_for_test(ctx: &Ctx, app: &App, meta: &zaparoo_core::media_types::MediaMeta) {
    let key = {
        let shared = lock(&ctx.shared);
        let model = &shared.game_info;
        let Some(entry) = model.entry.clone() else {
            return;
        };
        MediaKey {
            media_id: entry.media_id,
            system: model.system.clone(),
            path: entry.path,
            max_size: 256,
            fit: model.fit,
            folder: entry.entry_type == zaparoo_app::media_list::EntryType::Directory,
            image_type: None,
            prefer: None,
        }
    };
    // As Core's answer does: a menu held for the panel goes with it.
    crate::press_feedback::cancel(app);
    crate::router::end_held_wait(app);
    app.global::<GameInfoView>().set_modal_open(true);
    landed(ctx, app, &key, meta);
}

/// Core could not describe the game: say so, and still offer Play when
/// the panel was opened to choose it.
fn failed(ctx: &Ctx, app: &App) {
    app.global::<GameInfoView>().set_failed(true);
    seat_play_only(ctx, app);
}

/// Lands a `media.meta` failure as Core's error does, for a test.
#[cfg(all(test, feature = "mister"))]
pub(crate) fn fail_for_test(ctx: &Ctx, app: &App) {
    crate::press_feedback::cancel(app);
    crate::router::end_held_wait(app);
    app.global::<GameInfoView>().set_modal_open(true);
    failed(ctx, app);
}

/// Whether the panel offers Play: opened to choose a game Core can launch.
fn offers_play(model: &GameInfoModel) -> bool {
    model.opened.play
        && model
            .entry
            .as_ref()
            .is_some_and(|entry| entry.launch_text().is_some())
}

/// No metadata to lay out: Play, when the panel offers it, is still the
/// one stop, so a game chosen to play can be played.
fn seat_play_only(ctx: &Ctx, app: &App) {
    {
        let mut shared = lock(&ctx.shared);
        let model = &mut shared.game_info;
        if offers_play(model) {
            model.stops = vec![Stop::Play];
            model.focus = 0;
        }
    }
    publish_focus(ctx, app);
}

/// The stops and the focused one, for the view to ring.
fn publish_focus(ctx: &Ctx, app: &App) {
    let (focus, image, play, manual, edit, description) = {
        let shared = lock(&ctx.shared);
        let model = &shared.game_info;
        (
            if model.stops.is_empty() {
                -1
            } else {
                i32::try_from(model.focus).unwrap_or(0)
            },
            model.stop_index(Stop::Image),
            model.stop_index(Stop::Play),
            model.stop_index(Stop::Manual),
            model.stop_index(Stop::Edit),
            model.stop_index(Stop::Description),
        )
    };
    let view = app.global::<GameInfoView>();
    view.set_image_stop(image);
    view.set_play_stop(play);
    view.set_manual_stop(manual);
    view.set_edit_stop(edit);
    view.set_description_stop(description);
    view.set_focus(focus);
}

/// Why the game was offered, for the line under the art: the interest a
/// recommendation came from, or what a similar game shares.
fn publish_reason(ctx: &Ctx, app: &App) {
    let (pick, shared) = {
        let shared = lock(&ctx.shared);
        let model = &shared.game_info;
        (
            model.entry.as_ref().and_then(|entry| entry.pick.clone()),
            model.opened.shared,
        )
    };
    let view = app.global::<GameInfoView>();
    view.set_pick(pick.as_ref().map_or(crate::PickSignal::None, |pick| {
        crate::state_types::pick_signal(pick.signal)
    }));
    view.set_seed(pick.map(|pick| pick.seed).unwrap_or_default().into());
    view.set_shared_key(
        shared
            .map_or("", zaparoo_app::suggestions::Shared::key)
            .into(),
    );
}

/// The game's documents, from its properties: the action row offers them.
fn publish_documents(
    ctx: &Ctx,
    app: &App,
    key: &MediaKey,
    meta: &zaparoo_core::media_types::MediaMeta,
) {
    let documents = zaparoo_app::manual::documents(
        meta.properties
            .keys()
            .chain(meta.title.properties.keys())
            .map(String::as_str),
    );
    let source = crate::manual::Source {
        media_id: key.media_id,
        system: key.system.clone(),
        path: key.path.clone(),
    };
    crate::manual::set_documents(ctx, app, source, documents);
}

pub fn close(ctx: &Ctx, app: &App) {
    lock(&ctx.shared).game_info.reset();
    crate::manual::clear(ctx, app);
    crate::game_edit::closed(app);
    let view = app.global::<GameInfoView>();
    view.set_modal_open(false);
    view.set_loading(false);
    view.set_modal_cover(slint::Image::default());
    view.set_modal_has_cover(false);
    view.set_info_rows(ModelRc::new(VecModel::from(Vec::<crate::InfoRow>::new())));
    view.set_modal_description(SharedString::default());
    view.set_values_open(false);
    close_viewer_view(app);
}

fn show_image(ctx: &Ctx, app: &App) {
    let (index, count, key) = {
        let shared = lock(&ctx.shared);
        let model = &shared.game_info;
        (
            model.selected,
            model.images.len(),
            model.images.get(model.selected).cloned(),
        )
    };
    let view = app.global::<GameInfoView>();
    view.set_image_count(i32::try_from(count).unwrap_or(i32::MAX));
    view.set_image_index(i32::try_from(index).unwrap_or(0));
    view.set_image_kind(
        key.as_ref()
            .and_then(|key| key.image_type.as_deref())
            .unwrap_or_default()
            .into(),
    );
    view.set_modal_has_cover(false);
    view.set_modal_cover(slint::Image::default());
    // An image Core already said it does not have is never fetched again,
    // so nothing would arrive to end the wait.
    view.set_modal_cover_absent(key.as_ref().is_some_and(|key| ctx.media.is_negative(key)));
    if let Some(key) = key {
        if let Some(decoded) = ctx.media.get(&key) {
            cover_landed(ctx, app, &key, &decoded);
        }
        // A cached image may be from before an edit or a scrape; one that
        // is current is not asked for again.
        ctx.media.enqueue(key);
    }
    if view.get_viewer_open() {
        show_viewer(ctx, app);
    }
}

/// Core answered that it has no image for `key`: stop waiting for it.
pub fn cover_absent(ctx: &Ctx, app: &App, key: &MediaKey) {
    let (panel, viewer) = {
        let shared = lock(&ctx.shared);
        let model = &shared.game_info;
        (
            model.images.get(model.selected) == Some(key),
            model.viewer.as_ref() == Some(key),
        )
    };
    let view = app.global::<GameInfoView>();
    if view.get_modal_open() && panel {
        view.set_modal_cover_absent(true);
    }
    if view.get_viewer_open() && viewer {
        view.set_viewer_absent(true);
    }
}

pub fn cover_landed(ctx: &Ctx, app: &App, key: &MediaKey, decoded: &DecodedImage) {
    let (panel, viewer) = {
        let shared = lock(&ctx.shared);
        let model = &shared.game_info;
        (
            model.images.get(model.selected) == Some(key),
            model.viewer.as_ref() == Some(key),
        )
    };
    let view = app.global::<GameInfoView>();
    if view.get_modal_open() && panel {
        view.set_modal_cover(slint::Image::from_rgba8(decoded.buffer.clone()));
        view.set_modal_has_cover(true);
    }
    if view.get_viewer_open() && viewer {
        view.set_viewer_image(slint::Image::from_rgba8(decoded.buffer.clone()));
        view.set_viewer_has_image(true);
    }
}

/// The focused image, full screen: asked for at the viewer's size, through
/// the same bounded cover cache.
fn show_viewer(ctx: &Ctx, app: &App) {
    let key = {
        let mut shared = lock(&ctx.shared);
        let (width, height, room) = shared.game_info.manual.page_box();
        let model = &mut shared.game_info;
        let room = if model.images.len() > 1 { 2 * room } else { 0 };
        let (width, height) = (width.saturating_sub(room), height.saturating_sub(room));
        let key = model.images.get(model.selected).map(|key| MediaKey {
            max_size: width.max(height).clamp(1, crate::sizing::VIEWER_MAX_SIZE),
            fit: zaparoo_app::covers::Fit::new(
                i32::try_from(width).unwrap_or(0),
                i32::try_from(height).unwrap_or(0),
            ),
            ..key.clone()
        });
        model.viewer.clone_from(&key);
        key
    };
    let view = app.global::<GameInfoView>();
    view.set_viewer_has_image(false);
    view.set_viewer_image(slint::Image::default());
    view.set_viewer_absent(key.as_ref().is_some_and(|key| ctx.media.is_negative(key)));
    if let Some(key) = key {
        if let Some(decoded) = ctx.media.get(&key) {
            cover_landed(ctx, app, &key, &decoded);
        }
        ctx.media.enqueue(key);
    }
}

/// The viewer's box changed size: ask again at the new one.
pub(crate) fn viewer_box_changed(ctx: &Ctx, app: &App) {
    if app.global::<GameInfoView>().get_viewer_open() {
        show_viewer(ctx, app);
    }
}

fn close_viewer_view(app: &App) {
    let view = app.global::<GameInfoView>();
    view.set_viewer_open(false);
    view.set_viewer_has_image(false);
    view.set_viewer_absent(false);
    view.set_viewer_image(slint::Image::default());
}

fn viewer_action(ctx: &Ctx, app: &App, action: &str) {
    match action {
        actions::CANCEL => {
            lock(&ctx.shared).game_info.viewer = None;
            close_viewer_view(app);
        }
        actions::LEFT | actions::RIGHT | actions::PAGE_PREV | actions::PAGE_NEXT => {
            let delta = if action == actions::LEFT || action == actions::PAGE_PREV {
                -1
            } else {
                1
            };
            if lock(&ctx.shared).game_info.cycle(delta) {
                show_image(ctx, app);
            }
        }
        _ => {}
    }
}

/// The values page: the row's values, one per line, for A to search by.
fn open_values(ctx: &Ctx, app: &App, row: usize) {
    let (kind, names) = {
        let mut shared = lock(&ctx.shared);
        let model = &mut shared.game_info;
        let Some(info) = model.rows.get(row) else {
            return;
        };
        let typed = info.kind == "tags";
        let names: Vec<SharedString> = info
            .values
            .iter()
            .map(|value| crate::game_info_data::value_text(app, value, typed).into())
            .collect();
        let kind = info.kind.clone();
        model.values = Some(row);
        model.value_index = 0;
        (kind, names)
    };
    let view = app.global::<GameInfoView>();
    view.set_values_kind(kind.into());
    view.set_values(ModelRc::new(VecModel::from(names)));
    view.set_values_index(0);
    view.set_scroll_position(0.0);
    view.set_values_open(true);
}

fn values_action(ctx: &Ctx, app: &App, action: &str) {
    let view = app.global::<GameInfoView>();
    match action {
        actions::CANCEL => {
            lock(&ctx.shared).game_info.values = None;
            view.set_values_open(false);
            // Back on the row that opened the page, scrolled to it.
            refocus(app);
        }
        actions::UP | actions::DOWN => {
            let index = {
                let mut shared = lock(&ctx.shared);
                let model = &mut shared.game_info;
                let count = model
                    .values
                    .and_then(|row| model.rows.get(row))
                    .map_or(0, |row| row.values.len());
                let delta = if action == actions::UP { -1 } else { 1 };
                model.value_index = rules::step(model.value_index, delta, count);
                model.value_index
            };
            view.set_values_index(i32::try_from(index).unwrap_or(0));
        }
        actions::ACCEPT => {
            let pick = {
                let shared = lock(&ctx.shared);
                let model = &shared.game_info;
                model
                    .values
                    .and_then(|row| model.rows.get(row))
                    .and_then(|row| {
                        row.values
                            .get(model.value_index)
                            .map(|value| (row.kind.clone(), value.search.clone()))
                    })
            };
            if let Some((kind, search)) = pick {
                drill(ctx, app, &kind, &search);
            }
        }
        _ => {}
    }
}

/// A on the focused item.
fn accept(ctx: &Ctx, app: &App) {
    let (focused, row) = {
        let shared = lock(&ctx.shared);
        let model = &shared.game_info;
        let focused = model.focused();
        let row = match focused {
            Some(Stop::Row(index)) => model.rows.get(index).cloned().map(|row| (index, row)),
            _ => None,
        };
        (focused, row)
    };
    match focused {
        Some(Stop::Image) => {
            app.global::<GameInfoView>().set_viewer_open(true);
            show_viewer(ctx, app);
        }
        Some(Stop::Play) => play(ctx, app),
        Some(Stop::Manual) => crate::manual::open(ctx, app),
        Some(Stop::Edit) => crate::game_edit::open(ctx, app, None),
        Some(Stop::Row(_)) => {
            let Some((index, row)) = row else { return };
            match row.values.as_slice() {
                [one] => drill(ctx, app, &row.kind, &one.search),
                [] => {}
                _ => open_values(ctx, app, index),
            }
        }
        Some(Stop::Description) | None => {}
    }
}

/// Play on the panel: it closes and the game launches. Back afterwards is
/// the screen's own: the menu it was chosen from is done with.
fn play(ctx: &Ctx, app: &App) {
    let entry = lock(&ctx.shared).game_info.entry.clone();
    let Some((entry, text)) = entry.and_then(|entry| {
        let text = entry.launch_text()?;
        Some((entry, text))
    }) else {
        return;
    };
    close(ctx, app);
    crate::router::forget_menu_return(ctx);
    crate::router::launch(ctx, app, text, &entry.name);
}

/// Search the game's system for one of its tags, as the app's tag links
/// do. Back from the results comes back here.
fn drill(ctx: &Ctx, app: &App, kind: &str, search: &str) {
    let Some(held) = hold(ctx, app) else { return };
    let system = {
        let mut shared = lock(&ctx.shared);
        shared.game_info.drill = Some(Drill {
            held,
            games: shared.games.clone(),
            search: shared.persist.search.clone(),
            row: kind.to_string(),
        });
        shared.game_info.system.clone()
    };
    close(ctx, app);
    crate::search::enter_tag(ctx, app, &system, search);
}

/// The open panel, as `reopen` needs it. The caller closes it.
fn hold(ctx: &Ctx, app: &App) -> Option<Held> {
    let screen = app.global::<crate::Shell>().get_active_screen();
    let mut shared = lock(&ctx.shared);
    let model = &mut shared.game_info;
    let entry = model.entry.clone()?;
    let meta = model.landed.take();
    let image = model.image_kind();
    let opened = model.opened.clone();
    Some(Held {
        screen,
        entry,
        meta,
        image,
        menu: crate::router::take_menu_return(&mut shared),
        opened,
    })
}

/// The screen the panel was opened on and the panel over it, in this one
/// turn.
fn reopen(ctx: &Ctx, app: &App, held: Held, refocus: Refocus) {
    crate::router::restore_menu_return(&mut lock(&ctx.shared), held.menu);
    if held.screen == crate::Screen::Hub {
        crate::router::return_to_hub(ctx, app);
    } else {
        crate::router::transition_to_screen(app, held.screen, -1);
        crate::games::render(ctx, app);
    }
    let Some((key, meta)) = held.meta else {
        lock(&ctx.shared).game_info.refocus = Some(refocus);
        open_as(ctx, app, &held.entry, held.opened);
        return;
    };
    if prepare(ctx, app, &held.entry, held.opened).is_some() {
        {
            let mut shared = lock(&ctx.shared);
            shared.game_info.refocus = Some(refocus);
            shared.game_info.reselect = held.image;
        }
        app.global::<GameInfoView>().set_modal_open(true);
        landed(ctx, app, &key, &meta);
    }
}

/// Back from a tag search Game Info opened: the screen it was opened on,
/// as it was, and Game Info on the same row. False when no such search is
/// on screen.
pub(crate) fn return_from_drill(ctx: &Ctx, app: &App) -> bool {
    let drill = lock(&ctx.shared).game_info.drill.take();
    let Some(drill) = drill else {
        return false;
    };
    {
        let mut shared = lock(&ctx.shared);
        shared.games.fill_task.cancel();
        shared.games = drill.games;
        shared.persist.search = drill.search;
        shared.persist.active_screen = drill.held.screen.token().to_string();
    }
    crate::router::save_persist(&ctx.shared);
    reopen(ctx, app, drill.held, Refocus::Row(drill.row));
    true
}

/// The panel makes way for a screen that types or picks one of the game's
/// details; `come_back` opens it again. The saved screen stays the one
/// behind the panel, which is where a relaunch in between returns.
pub(crate) fn go_away(ctx: &Ctx, app: &App) {
    let held = hold(ctx, app);
    lock(&ctx.shared).game_info.away = held;
    close(ctx, app);
}

/// The panel again, on Edit, over the screen it was opened on.
pub(crate) fn come_back(ctx: &Ctx, app: &App) {
    let held = lock(&ctx.shared).game_info.away.take();
    if let Some(held) = held {
        reopen(ctx, app, held, Refocus::Edit);
    } else {
        crate::router::return_to_hub(ctx, app);
    }
}

/// An edit page closed: the panel under it, scrolled to its focus.
pub(crate) fn refocus(app: &App) {
    let view = app.global::<GameInfoView>();
    view.set_scroll_position(0.0);
    let focus = view.get_focus();
    view.set_focus(-1);
    view.set_focus(focus);
}

/// The game on show, once Core has described it.
pub(crate) fn subject(shared: &crate::router::Shared) -> Option<Subject> {
    let model = &shared.game_info;
    let (_, meta) = model.landed.as_ref()?;
    let entry = model.entry.clone()?;
    let path = if meta.path.trim().is_empty() {
        entry.path.clone()
    } else {
        meta.path.clone()
    };
    Some(Subject {
        ticket: model.ticket,
        entry,
        system: model.system.clone(),
        path,
        meta: meta.clone(),
    })
}

/// Whether the panel `ticket` was read from is still the open one.
pub(crate) fn is_open_as(shared: &crate::router::Shared, ticket: u64) -> bool {
    shared.game_info.ticket == ticket
}

/// The game's details changed: lay the open panel out again from Core's
/// new answer, on the image it showed, or on `image` when that one is new.
pub(crate) fn relay(
    ctx: &Ctx,
    app: &App,
    meta: &zaparoo_core::media_types::MediaMeta,
    image: Option<String>,
) {
    let key = {
        let mut shared = lock(&ctx.shared);
        let model = &mut shared.game_info;
        let Some((key, _)) = model.landed.clone() else {
            return;
        };
        model.reselect = image.or_else(|| model.image_kind());
        model.refocus = Some(Refocus::Edit);
        if let Some(entry) = &mut model.entry {
            entry.name.clone_from(&meta.title.name);
        }
        key
    };
    landed(ctx, app, &key, meta);
}

pub fn handle_action(ctx: &Ctx, app: &App, action: &str) {
    if lock(&ctx.shared).game_info.manual.is_open() {
        crate::manual::handle_action(ctx, app, action);
        return;
    }
    if lock(&ctx.shared).game_info.edit.is_open() {
        crate::game_edit::handle_action(ctx, app, action);
        return;
    }
    let view = app.global::<GameInfoView>();
    // The panel scrolls to its focus at once while it opens; a move the
    // user makes glides.
    view.set_scroll_snap(false);
    if view.get_viewer_open() {
        viewer_action(ctx, app, action);
        return;
    }
    if view.get_values_open() {
        values_action(ctx, app, action);
        return;
    }
    match action {
        actions::CANCEL => {
            close(ctx, app);
            crate::router::return_to_menu(ctx, app, zaparoo_app::options_menu::Opens::Details);
        }
        actions::ACCEPT => accept(ctx, app),
        actions::LEFT | actions::RIGHT => {
            let delta = if action == actions::LEFT { -1 } else { 1 };
            let changed = lock(&ctx.shared).game_info.cycle(delta);
            if changed {
                show_image(ctx, app);
            }
        }
        actions::UP | actions::DOWN => {
            let down = action == actions::DOWN;
            if app.invoke_game_info_step_within(down) {
                return;
            }
            let moved = {
                let mut shared = lock(&ctx.shared);
                let model = &mut shared.game_info;
                let next = rules::step(model.focus, if down { 1 } else { -1 }, model.stops.len());
                let moved = next != model.focus;
                model.focus = next;
                moved
            };
            if moved {
                publish_focus(ctx, app);
            } else {
                // Nothing to move to that way: read on past the last stop.
                app.invoke_game_info_scroll(if down {
                    crate::ScrollAction::Down
                } else {
                    crate::ScrollAction::Up
                });
            }
        }
        actions::PAGE_PREV => app.invoke_game_info_scroll(crate::ScrollAction::PagePrev),
        actions::PAGE_NEXT => app.invoke_game_info_scroll(crate::ScrollAction::PageNext),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn close_and_reopen_retire_metadata_and_carousel_is_clamped() {
        let mut model = GameInfoModel::default();
        let first = model.reset();
        model.images = ["boxart", "screenshot"]
            .into_iter()
            .map(|kind| MediaKey {
                media_id: None,
                system: "SNES".into(),
                path: "same.sfc".into(),
                max_size: 256,
                fit: zaparoo_app::covers::Fit::SOURCE,
                folder: false,
                image_type: Some(kind.into()),
                prefer: None,
            })
            .collect();
        model.stops = vec![Stop::Image, Stop::Row(1)];
        model.focus = 1;
        assert_eq!(model.focused(), Some(Stop::Row(1)));
        assert_eq!(model.stop_index(Stop::Image), 0);
        assert_eq!(model.stop_index(Stop::Manual), -1);
        assert!(!model.cycle(-1));
        assert!(model.cycle(1));
        assert!(!model.cycle(1));
        assert!(model.cycle(-1));
        model.reset();
        let reopened = model.reset();
        assert_ne!(first, reopened);
        assert!(model.images.is_empty());
        assert!(model.stops.is_empty());
        assert_eq!(model.selected, 0);
    }
}
