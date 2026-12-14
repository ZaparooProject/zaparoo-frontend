// Zaparoo Frontend
// Copyright (c) 2026 Wizzo Pty Ltd and the Zaparoo Project contributors.
// SPDX-License-Identifier: LicenseRef-PolyForm-Noncommercial-1.0.0

//! The screensaver's runtime: gathers the art a run can use before the
//! idle timeout fires, picks the style when the saver arms (Random
//! included), steps it on a timer, and takes everything down again when
//! it disarms. The picture itself is `screensaver_scene`.
//!
//! Art stays in memory only: covers come from `MediaCache` (bounded LRU)
//! and system logos from the logo cache; the pool here is just the keys
//! to ask them for. A pool of played games is kept for a few minutes;
//! library games are picked anew by Core for each run.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use slint::ComponentHandle;
use zaparoo_app::screensaver::slideshow::{self, Action, Corner, Load, Slideshow};
use zaparoo_app::screensaver::{self as rules, Artwork, Bouncing, Games, Rng, Style};
use zaparoo_core::media_types::{
    MediaArtworkRandomItem, MediaArtworkRandomParams, MediaHistoryParams, MediaHistoryTopParams,
};

use crate::media_cache::MediaKey;
use crate::router::{lock, Ctx};
use crate::screensaver_scene::{self as scene, Art, Card, Face, Line, Scene, Slide, View};
use crate::App;

/// How long a gathered pool of played games is reused before it is asked
/// for again. A library pool is asked for anew each run.
const POOL_FRESH: Duration = Duration::from_mins(10);
/// Seconds before the timeout to start gathering art.
pub(crate) const PREFETCH_LEAD: u64 = 20;
/// Recently played games asked for.
const RECENTS: u32 = 100;
/// Top played games asked for, merged with the recent ones.
const TOP_PLAYED: u32 = 100;
/// Below this many played games, library games top the pool up.
const TOP_UP_BELOW: usize = 16;
/// Covers held by one run, at most, drawn at random from the pool.
const MAX_COVERS: usize = 48;
/// System logos one run draws from, at most.
const MAX_SYSTEMS: usize = 16;
/// Logos prepared on the spot at arm time when the prefetch missed them.
const PREPARE_NOW: usize = 4;
/// The longest step a late timer tick advances by.
const MAX_STEP: f32 = 0.25;
/// Slideshow pictures loaded ahead of the timeout, so the run opens on
/// one even when the first has none of the chosen artwork.
const PREFETCH_SLIDES: usize = 2;
/// How often the slideshow checks on its next picture.
const SLIDE_TICK: Duration = Duration::from_millis(500);

#[derive(Clone)]
struct Recent {
    system: String,
    name: String,
    key: MediaKey,
}

#[derive(Clone, Default)]
struct Pool {
    /// Played games, or library games in Library mode.
    recents: Vec<Recent>,
    /// Library games when there were few played games.
    extra: Vec<Recent>,
    /// The ids of a library pool's games, left out of the next one.
    ids: Vec<i64>,
    games: Games,
    /// The idle cycle it was gathered for (see `CYCLE`).
    cycle: u64,
    /// The cover size the keys were made for; a scene change asks again.
    px: u32,
}

static POOL: Mutex<Option<(Instant, Pool)>> = Mutex::new(None);

/// Counts prefetches. Each idle countdown gathers for its own cycle, so a
/// slow answer from an earlier one never replaces a later one's art, and
/// a library pool is only drawn from in the cycle that asked for it.
static CYCLE: AtomicU64 = AtomicU64::new(0);

/// A game the slideshow may show, with the picture asked for.
#[derive(Clone)]
struct Candidate {
    system: String,
    name: String,
    key: MediaKey,
    /// Other types to try, in order, when Core has none of the one asked
    /// for (a played game under Mixed).
    rest: Vec<&'static str>,
}

/// The slideshow's opening candidates, gathered ahead of the timeout for
/// the choices and screen size they were made for.
struct SlidePool {
    cycle: u64,
    games: Games,
    artwork: Artwork,
    size: (u32, u32),
    items: Vec<(i64, Candidate)>,
}

static SLIDES: Mutex<Option<SlidePool>> = Mutex::new(None);

struct Run {
    timer: slint::Timer,
    heavy: bool,
}

thread_local! {
    static RUN: RefCell<Option<Run>> = const { RefCell::new(None) };
    static LAST: Cell<Option<Style>> = const { Cell::new(None) };
    static LAST_SEABED: Cell<Option<rules::aquarium::Seabed>> = const { Cell::new(None) };
}

fn pool() -> std::sync::MutexGuard<'static, Option<(Instant, Pool)>> {
    POOL.lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn slides() -> std::sync::MutexGuard<'static, Option<SlidePool>> {
    SLIDES
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// The wall clock as (hour, minute), local time where the zone is known.
pub(crate) fn local_time() -> (u8, u8) {
    let now = time::OffsetDateTime::now_local().unwrap_or_else(|_| time::OffsetDateTime::now_utc());
    (now.hour(), now.minute())
}

/// The ids of systems that have games, in the catalog's order.
fn systems_with_games(ctx: &Ctx) -> Vec<String> {
    lock(&ctx.shared)
        .systems
        .iter()
        .filter(|s| s.media_count.unwrap_or(0) > 0)
        .map(|s| s.id.clone())
        .collect()
}

fn logo_bounds(view: View) -> zaparoo_app::logo_cache::Bounds {
    let h = view.face_px();
    zaparoo_app::logo_cache::Bounds::new(h * 2, h)
}

/// A cover sized for the largest box the saver paints one in, a Cover
/// wall tile, at Core's tier for that size.
fn cover_key(ctx: &Ctx, px: u32, system: &str, path: &str, relative: &str) -> MediaKey {
    let side = i32::try_from(px).unwrap_or(i32::MAX);
    MediaKey {
        media_id: None,
        system: system.to_string(),
        path: path.to_string(),
        max_size: zaparoo_app::sizing::snap_cover_tier(f64::from(px)) as u32,
        fit: zaparoo_app::covers::Fit::new(side, side),
        folder: false,
        image_type: None,
        prefer: ctx.media.artwork_for(system, relative),
    }
}

/// The screen size a slide is fitted to.
fn slide_size(view: View) -> (u32, u32) {
    (
        view.width.round().max(1.0) as u32,
        view.height.round().max(1.0) as u32,
    )
}

/// A slideshow picture of one `kind`, fitted to the screen at Core's
/// tier for its longer side. A capture smaller than the screen is
/// enlarged with sharp pixels.
fn slide_key(size: (u32, u32), system: &str, path: &str, kind: &str) -> MediaKey {
    let side = |v: u32| i32::try_from(v).unwrap_or(i32::MAX);
    MediaKey {
        media_id: None,
        system: system.to_string(),
        path: path.to_string(),
        max_size: zaparoo_app::sizing::snap_cover_tier(f64::from(size.0.max(size.1))) as u32,
        fit: zaparoo_app::covers::Fit::new(side(size.0), side(size.1)).crisp(),
        folder: false,
        image_type: Some(kind.to_string()),
        prefer: None,
    }
}

/// A library game as a slide: one of the chosen types it has, at random.
fn library_candidate(
    size: (u32, u32),
    artwork: Artwork,
    item: &MediaArtworkRandomItem,
    rng: &mut Rng,
) -> Candidate {
    let wanted = artwork.image_types();
    let has: Vec<&str> = item
        .image_types
        .iter()
        .map(String::as_str)
        .filter(|kind| wanted.contains(kind))
        .collect();
    let kind = if has.is_empty() {
        wanted[0]
    } else {
        has[rng.below(has.len())]
    };
    Candidate {
        system: item.system.id.clone(),
        name: item.name.clone(),
        key: slide_key(size, &item.system.id, &item.path, kind),
        rest: Vec::new(),
    }
}

/// A played game as a slide with its identity: the chosen type, or for
/// Mixed its types in a random order, each tried when the one before is
/// missing. A game with none of them is skipped when it comes up.
fn played_candidate(
    size: (u32, u32),
    artwork: Artwork,
    recent: &Recent,
    rng: &mut Rng,
) -> (i64, Candidate) {
    let mut types = artwork.image_types().to_vec();
    rng.shuffle(&mut types);
    let first = types.remove(0);
    let candidate = Candidate {
        system: recent.system.clone(),
        name: recent.name.clone(),
        key: slide_key(size, &recent.system, &recent.key.path, first),
        rest: types,
    };
    (played_id(recent), candidate)
}

/// A played game's identity for the slideshow, which never sends it to
/// Core: its system and path, hashed.
fn played_id(recent: &Recent) -> i64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::hash::DefaultHasher::new();
    recent.system.hash(&mut hasher);
    recent.key.path.hash(&mut hasher);
    i64::from_ne_bytes(hasher.finish().to_ne_bytes())
}

/// The saved choices that shape a run.
#[derive(Clone, Copy)]
struct Chosen {
    style: Style,
    bouncing: Bouncing,
    games: Games,
    artwork: Artwork,
}

fn chosen(ctx: &Ctx) -> Chosen {
    let shared = lock(&ctx.shared);
    let s = &shared.persist.settings;
    Chosen {
        style: Style::parse(&s.screensaver_style),
        bouncing: Bouncing::parse(&s.screensaver_bouncing),
        games: Games::parse(&s.screensaver_games),
        artwork: Artwork::parse(&s.screensaver_artwork),
    }
}

/// Whether a run of `style` can draw covers or system logos. Random can
/// resolve to any style, so it does.
fn uses_art(style: Style, bouncing: Bouncing) -> bool {
    style != Style::Aquarium && (style != Style::Bouncing || bouncing == Bouncing::RecentGame)
}

/// Whether a run of `style` can be the slideshow.
fn uses_slides(style: Style) -> bool {
    matches!(style, Style::Slideshow | Style::Random)
}

/// Whether a run of `style` draws covers from the pool.
fn uses_covers(style: Style, bouncing: Bouncing) -> bool {
    style != Style::Slideshow && rules::uses_game_art(style, bouncing)
}

/// Start gathering art for the next run: system logos in color, the
/// covers of library games picked at random by Core (or of recently and
/// most played games), and the slideshow's first pictures. Called ahead of
/// the timeout so a run starts with its art in memory; a fresh pool of
/// played games is only asked for its covers again.
pub(crate) fn prefetch(ctx: &Ctx, app: &App) {
    let choice = chosen(ctx);
    if !uses_art(choice.style, choice.bouncing) {
        return;
    }
    let view = View::of(app);
    let bounds = logo_bounds(view);
    let prefs = crate::systems::LogoPrefs::of(&lock(&ctx.shared));
    let ids = systems_with_games(ctx);
    ctx.logos.request(
        ids.iter()
            .filter_map(|id| prefs.color_key(ctx, id, bounds))
            .collect::<Vec<_>>(),
    );
    if !rules::uses_game_art(choice.style, choice.bouncing) {
        return;
    }
    let cycle = CYCLE.fetch_add(1, Ordering::Relaxed) + 1;
    let px = view.cover_px();
    let covers = uses_covers(choice.style, choice.bouncing);
    let slides = uses_slides(choice.style);
    let size = slide_size(view);
    if choice.games == Games::Played {
        let fresh = pool()
            .as_ref()
            .filter(|(at, p)| at.elapsed() < POOL_FRESH && p.px == px && p.games == Games::Played)
            .map(|(_, p)| p.clone());
        if let Some(pool) = fresh {
            if covers {
                enqueue(ctx, &pool);
            }
            if slides {
                played_slides(ctx, view, size, cycle, choice.artwork, &pool);
            }
            return;
        }
    }
    if slides && choice.games == Games::Library {
        // Asked for on its own, so a slow cover query cannot hold it past
        // the timeout.
        let ctx = ctx.clone();
        let handle = ctx.handle.clone();
        handle.spawn(async move {
            let client = ctx.store.client();
            library_slides(&ctx, &client, view, size, cycle, choice.artwork).await;
        });
    }
    if choice.games == Games::Library && !covers {
        return;
    }
    let previous: Vec<i64> = pool()
        .as_ref()
        .filter(|(_, p)| p.games == Games::Library)
        .map(|(_, p)| p.ids.clone())
        .unwrap_or_default();
    let ctx = ctx.clone();
    let handle = ctx.handle.clone();
    handle.spawn(async move {
        let client = ctx.store.client();
        let pool_now = match choice.games {
            Games::Played => played_pool(&ctx, &client, px, cycle).await,
            Games::Library => library_pool(&ctx, &client, px, cycle, previous).await,
        };
        let Some(pool_now) = pool_now else { return };
        if CYCLE.load(Ordering::Relaxed) != cycle {
            return;
        }
        if covers {
            enqueue(&ctx, &pool_now);
        }
        if slides && choice.games == Games::Played {
            played_slides(&ctx, view, size, cycle, choice.artwork, &pool_now);
        }
        *pool() = Some((Instant::now(), pool_now));
    });
}

/// The covers of recently and most played games, topped up with library
/// games when there are few.
async fn played_pool(
    ctx: &Ctx,
    client: &zaparoo_core::client::Client,
    px: u32,
    cycle: u64,
) -> Option<Pool> {
    let mut recents = Vec::new();
    let mut played_ids = Vec::new();
    if let Ok(history) = client
        .media_history(MediaHistoryParams {
            limit: Some(RECENTS),
            cursor: None,
            systems: Vec::new(),
            distinct_media: Some(true),
        })
        .await
    {
        for e in history.entries {
            if e.media_path.is_empty() {
                continue;
            }
            played_ids.extend(e.media_id);
            recents.push(Recent {
                key: cover_key(
                    ctx,
                    px,
                    &e.system_id,
                    &e.media_path,
                    e.relative_path.as_deref().unwrap_or_default(),
                ),
                system: e.system_id,
                name: e.media_name,
            });
        }
    }
    if let Ok(top) = client
        .media_history_top(MediaHistoryTopParams {
            limit: Some(TOP_PLAYED),
            systems: Vec::new(),
        })
        .await
    {
        for e in top.entries {
            if e.media_path.is_empty() || recents.iter().any(|r| r.key.path == e.media_path) {
                continue;
            }
            played_ids.extend(e.media_id);
            recents.push(Recent {
                key: cover_key(
                    ctx,
                    px,
                    &e.system_id,
                    &e.media_path,
                    e.relative_path.as_deref().unwrap_or_default(),
                ),
                system: e.system_id,
                name: e.media_name,
            });
        }
    }
    let extra = if recents.len() < TOP_UP_BELOW {
        played_ids.truncate(slideshow::RECENT_CAP);
        let want = TOP_UP_BELOW - recents.len();
        random_covers(ctx, client, px, want, played_ids)
            .await
            .into_iter()
            .map(|(_, r)| r)
            .collect()
    } else {
        Vec::new()
    };
    Some(Pool {
        recents,
        extra,
        ids: Vec::new(),
        games: Games::Played,
        cycle,
        px,
    })
}

/// Library games picked at random by Core, leaving out the last pool's
/// `previous` games so each run differs. A library too small for that
/// starts over.
async fn library_pool(
    ctx: &Ctx,
    client: &zaparoo_core::client::Client,
    px: u32,
    cycle: u64,
    previous: Vec<i64>,
) -> Option<Pool> {
    let mut items = random_covers(ctx, client, px, MAX_COVERS, previous.clone()).await;
    if items.is_empty() && !previous.is_empty() {
        items = random_covers(ctx, client, px, MAX_COVERS, Vec::new()).await;
    }
    if items.is_empty() {
        return None;
    }
    let (ids, recents) = items.into_iter().unzip();
    Some(Pool {
        recents,
        extra: Vec::new(),
        ids,
        games: Games::Library,
        cycle,
        px,
    })
}

/// Up to `want` random library games with a cover, by the cover ladder
/// the user's artwork preference leads, with their ids.
async fn random_covers(
    ctx: &Ctx,
    client: &zaparoo_core::client::Client,
    px: u32,
    want: usize,
    exclude_ids: Vec<i64>,
) -> Vec<(i64, Recent)> {
    let Ok(result) = client
        .media_artwork_random(MediaArtworkRandomParams {
            image_types: zaparoo_app::artwork_prefs::ladder(&ctx.media.preferred_image_type()),
            limit: Some(u32::try_from(want).unwrap_or(1)),
            exclude_ids,
            systems: Vec::new(),
        })
        .await
    else {
        return Vec::new();
    };
    result
        .items
        .into_iter()
        .filter(|item| !item.path.is_empty())
        .map(|item| {
            let recent = Recent {
                key: cover_key(ctx, px, &item.system.id, &item.path, ""),
                system: item.system.id,
                name: item.name,
            };
            (item.media_id, recent)
        })
        .collect()
}

/// Gather the slideshow's opening candidates from played games, and the
/// library games that topped them up.
fn played_slides(
    ctx: &Ctx,
    view: View,
    size: (u32, u32),
    cycle: u64,
    artwork: Artwork,
    pool: &Pool,
) {
    let mut rng = scene::rng_now();
    let mut items: Vec<(i64, Candidate)> = pool
        .recents
        .iter()
        .chain(&pool.extra)
        .map(|r| played_candidate(size, artwork, r, &mut rng))
        .collect();
    rng.shuffle(&mut items);
    keep_slides(ctx, view, size, cycle, Games::Played, artwork, items);
}

/// Gather the slideshow's opening candidates from the library.
async fn library_slides(
    ctx: &Ctx,
    client: &zaparoo_core::client::Client,
    view: View,
    size: (u32, u32),
    cycle: u64,
    artwork: Artwork,
) {
    let Ok(result) = client
        .media_artwork_random(MediaArtworkRandomParams {
            image_types: artwork
                .image_types()
                .iter()
                .map(ToString::to_string)
                .collect(),
            limit: Some(slideshow::BATCH),
            exclude_ids: Vec::new(),
            systems: Vec::new(),
        })
        .await
    else {
        return;
    };
    let mut rng = scene::rng_now();
    let items = result
        .items
        .iter()
        .filter(|item| !item.path.is_empty())
        .map(|item| {
            (
                item.media_id,
                library_candidate(size, artwork, item, &mut rng),
            )
        })
        .collect();
    keep_slides(ctx, view, size, cycle, Games::Library, artwork, items);
}

/// Hold the opening candidates and start loading the first pictures and
/// their system logos, unless a later idle cycle has begun.
fn keep_slides(
    ctx: &Ctx,
    view: View,
    size: (u32, u32),
    cycle: u64,
    games: Games,
    artwork: Artwork,
    items: Vec<(i64, Candidate)>,
) {
    if CYCLE.load(Ordering::Relaxed) != cycle {
        return;
    }
    for (_, candidate) in items.iter().take(PREFETCH_SLIDES) {
        ctx.media.enqueue(candidate.key.clone());
        request_logo(ctx, view, &candidate.system);
    }
    *slides() = Some(SlidePool {
        cycle,
        games,
        artwork,
        size,
        items,
    });
}

/// Ask for `system`'s color logo, if it is not ready.
fn request_logo(ctx: &Ctx, view: View, system: &str) {
    let prefs = crate::systems::LogoPrefs::of(&lock(&ctx.shared));
    if let Some(key) = prefs.color_key(ctx, system, logo_bounds(view)) {
        if ctx.logos.get(&key).is_none() {
            ctx.logos.request([key]);
        }
    }
}

/// `system`'s color logo when it is ready; empty (no logo in the
/// caption) when not.
fn ready_logo(ctx: &Ctx, view: View, system: &str) -> slint::Image {
    let prefs = crate::systems::LogoPrefs::of(&lock(&ctx.shared));
    prefs
        .color_key(ctx, system, logo_bounds(view))
        .and_then(|key| ctx.logos.get(&key))
        .map(|ready| ready.images().0)
        .unwrap_or_default()
}

/// Ask for a random `MAX_COVERS` of the pool's covers, so each run
/// draws a different handful from a long play history.
fn enqueue(ctx: &Ctx, pool: &Pool) {
    let mut keys: Vec<&MediaKey> = pool
        .recents
        .iter()
        .chain(&pool.extra)
        .map(|r| &r.key)
        .collect();
    scene::rng_now().shuffle(&mut keys);
    for key in keys.into_iter().take(MAX_COVERS) {
        ctx.media.enqueue(key.clone());
    }
}

/// The slideshow's start: the candidates left after the first picture,
/// and the game that picture is of.
struct SlideStart {
    queue: Vec<(i64, Candidate)>,
    on_screen: Option<i64>,
}

/// The first decoded picture of the opening candidates made for these
/// choices, and the rest.
fn take_slides(ctx: &Ctx, view: View, choice: Chosen) -> (Option<Slide>, SlideStart) {
    let size = slide_size(view);
    let cycle = CYCLE.load(Ordering::Relaxed);
    let held = slides().take().filter(|p| {
        p.cycle == cycle && p.games == choice.games && p.artwork == choice.artwork && p.size == size
    });
    let mut first = None;
    let mut on_screen = None;
    let mut queue = Vec::new();
    for (id, candidate) in held.map(|p| p.items).unwrap_or_default() {
        if first.is_none() {
            if let Some(decoded) = ctx.media.get(&candidate.key) {
                first = Some(Slide {
                    image: slint::Image::from_rgba8(decoded.buffer),
                    logo: ready_logo(ctx, view, &candidate.system),
                    title: candidate.name,
                });
                on_screen = Some(id);
                continue;
            }
        }
        if !ctx.media.is_negative(&candidate.key) || !candidate.rest.is_empty() {
            queue.push((id, candidate));
        }
    }
    (first, SlideStart { queue, on_screen })
}

/// What is in memory right now, ready to draw.
fn gather(ctx: &Ctx, view: View, choice: Chosen) -> (Art, Option<SlideStart>) {
    // A library pool is the current cycle's or none: an older one's games
    // would repeat the last run.
    let cycle = CYCLE.load(Ordering::Relaxed);
    let pool = pool()
        .as_ref()
        .filter(|(_, p)| {
            p.games == choice.games
                && (p.games == Games::Played || p.cycle == cycle)
                && uses_covers(choice.style, choice.bouncing)
        })
        .map(|(_, p)| p.clone())
        .unwrap_or_default();
    let bounds = logo_bounds(view);
    let prefs = crate::systems::LogoPrefs::of(&lock(&ctx.shared));
    let mut prepared_now = 0;
    let mut logo = |id: &str, prepare: bool| {
        let key = prefs.color_key(ctx, id, bounds)?;
        if let Some(ready) = ctx.logos.get(&key) {
            return Some(ready.images().0);
        }
        if prepare && prepared_now < PREPARE_NOW {
            prepared_now += 1;
            return ctx.logos.prepare_now(key).map(|p| p.images().0);
        }
        ctx.logos.request([key]);
        None
    };

    let mut rng = scene::rng_now();
    let mut ids = systems_with_games(ctx);
    rng.shuffle(&mut ids);
    let systems: Vec<Face> = ids
        .iter()
        .filter_map(|id| logo(id, true).map(Face::of))
        .take(MAX_SYSTEMS)
        .collect();

    let cover = |key: &MediaKey| {
        ctx.media
            .get(key)
            .map(|d| Face::of(slint::Image::from_rgba8(d.buffer)))
    };
    let mut covers = Vec::new();
    let mut cards = Vec::new();
    let mut lines = Vec::new();
    let mut played = pool.recents.clone();
    rng.shuffle(&mut played);
    for recent in &played {
        lines.push(Line {
            logo: logo(&recent.system, false).unwrap_or_default(),
            title: recent.name.clone(),
        });
        if covers.len() < MAX_COVERS {
            if let Some(face) = cover(&recent.key) {
                cards.push(Card {
                    cover: face.image.clone(),
                });
                covers.push(face);
            }
        }
    }
    for extra in &pool.extra {
        if covers.len() >= MAX_COVERS {
            break;
        }
        if let Some(face) = cover(&extra.key) {
            covers.push(face);
        }
    }
    rng.shuffle(&mut cards);
    let (slide, start) = if uses_slides(choice.style) {
        let (slide, start) = take_slides(ctx, view, choice);
        (slide, Some(start))
    } else {
        (None, None)
    };
    let art = Art {
        systems,
        covers,
        cards,
        lines,
        slide,
        clock: crate::clock_is_set(),
    };
    (art, start)
}

/// Where a library batch lands: `None` until it does, then Core's answer
/// (`None` inside when the request failed).
type Inbox = Arc<Mutex<Option<Option<Vec<(i64, Candidate)>>>>>;

/// One slideshow run: its sequence, the batches it asks Core for, and
/// played games to deal from in Played mode.
struct SlideRun {
    ctx: Ctx,
    view: View,
    size: (u32, u32),
    games: Games,
    artwork: Artwork,
    show: Slideshow<Candidate>,
    /// Where a library batch lands. Each run has its own, so a batch that
    /// returns after the run ended has nowhere to go.
    inbox: Inbox,
    /// Played mode: the played games, dealt out in a shuffled order.
    played: Vec<Recent>,
    dealt: usize,
    rng: Rng,
}

impl SlideRun {
    fn new(ctx: &Ctx, view: View, choice: Chosen, start: SlideStart) -> Self {
        let played = if choice.games == Games::Played {
            pool()
                .as_ref()
                .filter(|(_, p)| p.games == Games::Played)
                .map(|(_, p)| p.recents.iter().chain(&p.extra).cloned().collect())
                .unwrap_or_default()
        } else {
            Vec::new()
        };
        let mut show = Slideshow::new(start.queue, start.on_screen, Corner::Right);
        show.slide_up();
        let mut rng = scene::rng_now();
        let mut played = played;
        rng.shuffle(&mut played);
        Self {
            ctx: ctx.clone(),
            view,
            size: slide_size(view),
            games: choice.games,
            artwork: choice.artwork,
            show,
            inbox: Arc::new(Mutex::new(None)),
            played,
            dealt: 0,
            rng,
        }
    }

    fn step(&mut self, app: &App, dt: f32) {
        let landed = self
            .inbox
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take();
        if let Some(batch) = landed {
            self.show.batch(batch);
        }
        let media = &self.ctx.media;
        let actions = self.show.step(dt, |c| {
            if media.get(&c.key).is_some() {
                return Load::Ready;
            }
            if !media.is_negative(&c.key) {
                return Load::Pending;
            }
            if c.rest.is_empty() {
                return Load::Missing;
            }
            // Core has none of this type: ask for the game's next one.
            c.key.image_type = Some(c.rest.remove(0).to_string());
            media.enqueue(c.key.clone());
            Load::Pending
        });
        for action in actions {
            match action {
                Action::Load(c) => {
                    self.ctx.media.enqueue(c.key);
                    request_logo(&self.ctx, self.view, &c.system);
                }
                Action::Show(c, corner) => {
                    if let Some(decoded) = self.ctx.media.get(&c.key) {
                        let slide = Slide {
                            image: slint::Image::from_rgba8(decoded.buffer),
                            logo: ready_logo(&self.ctx, self.view, &c.system),
                            title: c.name,
                        };
                        scene::show_slide(app, &slide, corner);
                    }
                }
                Action::Fetch(ids) => self.fetch(ids),
            }
        }
    }

    /// The next batch: library games from Core, or the next played games
    /// in the shuffled deal, shuffled again each time round.
    fn fetch(&mut self, ids: Vec<i64>) {
        if self.games == Games::Played {
            let mut batch = Vec::new();
            for _ in 0..(slideshow::BATCH as usize).min(self.played.len()) {
                if self.dealt == self.played.len() {
                    self.rng.shuffle(&mut self.played);
                    self.dealt = 0;
                }
                let recent = &self.played[self.dealt];
                self.dealt += 1;
                batch.push(played_candidate(
                    self.size,
                    self.artwork,
                    recent,
                    &mut self.rng,
                ));
            }
            self.show.batch(Some(batch));
            return;
        }
        let ctx = self.ctx.clone();
        let inbox = self.inbox.clone();
        let (size, artwork) = (self.size, self.artwork);
        self.ctx.handle.spawn(async move {
            let result = ctx
                .store
                .client()
                .media_artwork_random(MediaArtworkRandomParams {
                    image_types: artwork
                        .image_types()
                        .iter()
                        .map(ToString::to_string)
                        .collect(),
                    limit: Some(slideshow::BATCH),
                    exclude_ids: ids,
                    systems: Vec::new(),
                })
                .await;
            let mut rng = scene::rng_now();
            let batch = result.ok().map(|r| {
                r.items
                    .iter()
                    .filter(|item| !item.path.is_empty())
                    .map(|item| {
                        (
                            item.media_id,
                            library_candidate(size, artwork, item, &mut rng),
                        )
                    })
                    .collect()
            });
            *inbox
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(batch);
        });
    }
}

/// The idle timeout fired: pick the style and start it.
pub(crate) fn arm(ctx: &Ctx, app: &App) {
    let shell = app.global::<crate::Shell>();
    if shell.get_saver_armed() {
        return;
    }
    // A run whose flag was dropped without `disarm` still holds its timer.
    teardown(app);
    let choice = chosen(ctx);
    let view = View::of(app);
    let (art, start) = if uses_art(choice.style, choice.bouncing) {
        gather(ctx, view, choice)
    } else {
        let art = Art {
            clock: crate::clock_is_set(),
            ..Art::default()
        };
        (art, None)
    };
    let mut rng = scene::rng_now();
    let resolved = rules::resolve(
        choice.style,
        choice.bouncing,
        art.counts(),
        LAST.get(),
        &mut rng,
    );
    LAST.set(Some(resolved.style));
    let twelve = ctx.clock_twelve_hour.load(Ordering::Relaxed);
    let mut scene = Scene::new(
        app,
        resolved,
        art,
        view,
        rng.next_u64(),
        local_time(),
        twelve,
    );
    if let Some(seabed) = scene.prepare_aquarium(app, LAST_SEABED.get()) {
        LAST_SEABED.set(Some(seabed));
    }
    let heavy = scene.heavy();
    let interval = scene.interval();
    let scene = Rc::new(RefCell::new(scene));

    let weak = app.as_weak();
    let on_bounce = scene.clone();
    app.global::<crate::Saver>().on_bounced(move || {
        if let Some(app) = weak.upgrade() {
            on_bounce.borrow_mut().bounced(&app);
        }
    });

    let timer = slint::Timer::default();
    if let Some(start) = start.filter(|_| resolved.style == Style::Slideshow) {
        let mut run = SlideRun::new(ctx, view, choice, start);
        let weak = app.as_weak();
        let mut last = Instant::now();
        timer.start(slint::TimerMode::Repeated, SLIDE_TICK, move || {
            let Some(app) = weak.upgrade() else { return };
            let dt = last.elapsed().as_secs_f32();
            last = Instant::now();
            run.step(&app, dt);
        });
    } else if let Some(interval) = interval {
        let weak = app.as_weak();
        let mut last = Instant::now();
        timer.start(slint::TimerMode::Repeated, interval, move || {
            let Some(app) = weak.upgrade() else { return };
            let dt = last.elapsed().as_secs_f32().min(MAX_STEP);
            last = Instant::now();
            scene.borrow_mut().tick(&app, dt, local_time());
        });
    }
    if heavy {
        crate::drs::heavy_begin();
        crate::drs::set_picture(true);
    }
    tracing::debug!(style = resolved.style.token(), "screensaver armed");
    RUN.with(|run| *run.borrow_mut() = Some(Run { timer, heavy }));
    shell.set_saver_armed(true);
}

/// Take the screensaver down: stop its timer, leave the heavy phase it
/// entered, and drop every picture it held.
pub(crate) fn disarm(app: &App) {
    app.global::<crate::Shell>().set_saver_armed(false);
    teardown(app);
}

fn teardown(app: &App) {
    let run = RUN.with(|run| run.borrow_mut().take());
    if let Some(run) = run {
        run.timer.stop();
        if run.heavy {
            crate::drs::set_picture(false);
            crate::drs::heavy_end();
        }
        app.global::<crate::Saver>().on_bounced(|| {});
        scene::clear(app);
    }
}

/// Whether a run is live (its timer and models held).
#[cfg(all(test, feature = "mister"))]
pub(crate) fn running() -> bool {
    RUN.with(|run| run.borrow().is_some())
}
