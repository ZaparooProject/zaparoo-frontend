// Zaparoo Frontend
// Copyright (c) 2026 Wizzo Pty Ltd and the Zaparoo Project contributors.
// SPDX-License-Identifier: LicenseRef-PolyForm-Noncommercial-1.0.0

//! Art made to measure for a view: a worker turns decoded covers, logos and
//! titles into exactly what the painter copies, the most wanted first, and
//! the drawing side keeps them in memory up to a cap. The drawing side never
//! waits for the worker.

use super::art::{self, Picture};
use super::raster::{Cover, Logo, Runs, Sprite, Words};
use super::sheet::{Sheet, Type};
use slint::{Rgba8Pixel, SharedPixelBuffer};
use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use zaparoo_app::info_line::InfoLine;
use zaparoo_app::showcase::{Layout, View, REST_DIM, ROW_ZOOM, SIDE_DIM};

/// New art comes up from dark over this long.
const RISE_MS: f64 = 130.0;
/// How many games past the last one on screen have their art ready.
pub(crate) const SPARE: usize = 5;
/// How many finished titles past that are kept.
const TITLES_KEPT: usize = 40;

/// Where a piece of art comes from.
#[derive(Clone, Debug)]
pub(crate) enum Source {
    /// On its way.
    Waiting,
    /// Decoded, under an id that changes with the picture.
    Image(u64, SharedPixelBuffer<Rgba8Pixel>),
    /// There is none: the name stands in.
    Missing,
}

/// One game as the driver knows it now.
#[derive(Clone, Debug)]
pub(crate) struct Entry {
    pub index: usize,
    /// Tells games apart when a list changes under the same positions.
    pub id: u64,
    pub info: InfoLine,
    /// A glyph key drawn above the name where there is no cover, or empty.
    pub icon: &'static str,
    pub cover: Source,
    pub shot: Source,
    pub logo: Source,
}

impl Entry {
    /// The wheel has no screenshot to show, so the cover takes its place.
    fn is_mounted(&self) -> bool {
        matches!(self.shot, Source::Missing) && !matches!(self.cover, Source::Missing)
    }
    /// The wheel shows the small cover beside the title, or will.
    fn has_small(&self) -> bool {
        !matches!(self.shot, Source::Missing) && !matches!(self.cover, Source::Missing)
    }
}

#[derive(Debug)]
pub(crate) enum Art {
    Row {
        rest: Cover,
        focus: Cover,
    },
    Flow {
        flat: [Cover; 2],
        left: (Sprite, i32, i32),
        right: (Sprite, i32, i32),
    },
    Small(Cover),
    Shot(Cover),
    Logo(Logo),
    Caption(Words),
}

impl Art {
    fn bytes(&self) -> usize {
        let c = |c: &Cover| c.px.len() * 2;
        let s = |s: &(Sprite, i32, i32)| s.0.px.len() * 3 + s.0.rows.len() * size_of::<Runs>();
        match self {
            Self::Row { rest, focus } => c(rest) + c(focus),
            Self::Flow { flat, left, right } => c(&flat[0]) + c(&flat[1]) + s(left) + s(right),
            Self::Small(p) | Self::Shot(p) => c(p),
            Self::Logo(l) => l.levels.iter().map(|l| l.px.len() * 4).sum(),
            Self::Caption(w) => w.bytes(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Part {
    Cover,
    Shot,
    Logo,
    Caption,
}
const PARTS: usize = 4;

/// Everything the worker needs besides the game.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Style {
    pub layout: Layout,
    pub text: Type,
    pub card: [u8; 3],
    pub edge: [u8; 3],
    pub card_ink: [u8; 3],
}

#[derive(Debug)]
struct Job {
    index: usize,
    id: u64,
    part: Part,
    stamp: u64,
    source: Source,
    info: InfoLine,
    icon: &'static str,
    /// The source is a cover in a screenshot's place.
    mounted: bool,
    /// The wheel's small cover stands beside the title.
    small: bool,
}

#[derive(Debug)]
struct Done {
    gen: u32,
    index: usize,
    id: u64,
    part: Part,
    stamp: u64,
    art: Arc<Art>,
}

#[derive(Default, Debug)]
struct Desk {
    gen: u32,
    style: Option<Arc<Style>>,
    queue: VecDeque<Job>,
    /// What the worker is making.
    current: Option<(usize, Part, u64)>,
    done: Vec<Done>,
    quit: bool,
}

#[derive(Debug, Default)]
struct Shared {
    desk: Mutex<Desk>,
    bell: Condvar,
}

impl Shared {
    fn desk(&self) -> MutexGuard<'_, Desk> {
        self.desk.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

#[derive(Debug)]
struct Got {
    stamp: u64,
    art: Arc<Art>,
    born: f64,
}

#[derive(Debug, Default)]
struct Slot {
    id: u64,
    parts: [Option<Got>; PARTS],
    /// The room the row leaves for the cover, easing to its real width. The
    /// cover itself is never squeezed into it: that looks like a card turning.
    wide: Option<f32>,
}

/// The drawing side's half.
#[derive(Debug)]
pub(crate) struct Shelf {
    shared: Arc<Shared>,
    style: Option<Arc<Style>>,
    gen: u32,
    slots: HashMap<usize, Slot>,
    entries: HashMap<usize, Entry>,
    blank: Option<Art>,
    bytes: usize,
    now: f64,
    /// Something changed what should be made next.
    dirty: bool,
    last: (usize, i32),
    /// How far from the selection art had to go to stay under the cap: from
    /// there on nothing is made until the selection moves.
    full_at: usize,
    /// Motion is reduced: art is simply there.
    calm: bool,
}

impl Drop for Shelf {
    fn drop(&mut self) {
        self.shared.desk().quit = true;
        self.shared.bell.notify_one();
    }
}

fn hash(value: &impl std::hash::Hash) -> u64 {
    use std::hash::Hasher;
    let mut h = std::collections::hash_map::DefaultHasher::new();
    value.hash(&mut h);
    h.finish()
}

/// The most finished art kept: about 24 MB on a 960 by 540 screen, and never
/// more than that on the `MiSTer`.
fn cap(l: &Layout) -> usize {
    let want = (l.space.width * l.space.height) as usize * 48;
    if cfg!(feature = "mister") {
        want.clamp(4 << 20, super::CACHE_BYTES)
    } else {
        want.max(8 << 20)
    }
}

impl Shelf {
    /// `wake` runs on the worker's thread whenever something is finished.
    pub fn new(wake: fn()) -> Self {
        let shared = Arc::new(Shared::default());
        let mine = shared.clone();
        let spawned = std::thread::Builder::new()
            .name("showcase-art".into())
            .spawn(move || {
                crate::cpu::spare_time();
                worker(&mine, wake);
            });
        if let Err(error) = spawned {
            tracing::warn!(%error, "showcase worker did not start");
        }
        Self {
            shared,
            style: None,
            gen: 0,
            slots: HashMap::new(),
            entries: HashMap::new(),
            blank: None,
            bytes: 0,
            now: 0.0,
            dirty: true,
            last: (usize::MAX, 0),
            full_at: usize::MAX,
            calm: false,
        }
    }

    /// Dresses everything for a new screen, view or theme. What was made for
    /// the old one goes.
    pub fn restyle(&mut self, style: Style) {
        if self.style.as_deref() == Some(&style) {
            return;
        }
        let style = Arc::new(style);
        self.blank = blank(&style);
        self.style = Some(style.clone());
        self.empty();
        let mut desk = self.shared.desk();
        desk.style = Some(style);
    }

    fn empty(&mut self) {
        self.gen += 1;
        self.slots.clear();
        self.bytes = 0;
        self.dirty = true;
        self.full_at = usize::MAX;
        let mut desk = self.shared.desk();
        desk.gen = self.gen;
        desk.queue.clear();
        desk.done.clear();
        // What the worker is still making will be dropped, so it does not
        // stand for the same piece in the new style.
        desk.current = None;
    }

    /// Frees everything, for when no view shows.
    pub fn clear(&mut self) {
        if !self.slots.is_empty() || !self.entries.is_empty() {
            self.entries.clear();
            self.empty();
        }
    }

    /// Whether the game that was at `was` is the one now fed at `at`.
    pub fn is_same(&self, was: usize, fed: &[Entry], at: usize) -> bool {
        let id = |e: &Entry| e.id;
        let now = fed.iter().find(|e| e.index == at).map(id);
        now.is_some() && self.entries.get(&was).map(id) == now
    }

    /// The games around the selection as they are now. One that moved takes
    /// its art along.
    pub fn feed(&mut self, entries: Vec<Entry>) {
        self.entries.clear();
        let mut loose = Vec::new();
        for e in &entries {
            if self.slots.get(&e.index).is_some_and(|slot| slot.id != e.id) {
                loose.extend(self.slots.remove(&e.index));
            }
        }
        for e in entries {
            if !loose.is_empty() && !self.slots.contains_key(&e.index) {
                if let Some(i) = loose.iter().position(|slot| slot.id == e.id) {
                    self.slots.insert(e.index, loose.swap_remove(i));
                }
            }
            self.entries.insert(e.index, e);
        }
        for slot in loose {
            self.bytes -= slot
                .parts
                .iter()
                .flatten()
                .map(|g| g.art.bytes())
                .sum::<usize>();
        }
        self.dirty = true;
    }

    /// Whether art appears at once instead of coming up from dark.
    pub fn calm(&mut self, calm: bool) {
        self.calm = calm;
    }

    fn view(&self) -> Option<View> {
        self.style.as_ref().map(|s| s.layout.space.view)
    }

    /// Takes in what is finished and says what to make next. True when art
    /// near `at` was swapped for other art, which does not come up from dark
    /// again and so has to be painted anew. If the worker has the desk, the
    /// next refresh will do.
    pub fn sync(&mut self, now: f64, at: usize, dir: i32) -> bool {
        self.now = now;
        let Some(style) = self.style.clone() else {
            return false;
        };
        let shared = self.shared.clone();
        let Ok(mut desk) = shared.desk.try_lock() else {
            return false;
        };
        let (mut news, mut swapped) = (false, false);
        let reach = style.layout.reach().ceil() as usize;
        for d in desk.done.drain(..) {
            if d.gen != self.gen {
                continue;
            }
            if self.entries.get(&d.index).is_none_or(|e| e.id != d.id) {
                // The list changed while this was made: ask again.
                self.dirty = true;
                continue;
            }
            let slot = self.slots.entry(d.index).or_default();
            slot.id = d.id;
            self.bytes += d.art.bytes();
            let part = &mut slot.parts[d.part as usize];
            // A better picture of the same game does not start dark again.
            let born = match part {
                Some(old) => old.born,
                None if self.calm => now - RISE_MS,
                None => now,
            };
            if let Some(old) = part.replace(Got {
                stamp: d.stamp,
                art: d.art,
                born,
            }) {
                self.bytes -= old.art.bytes();
                swapped |= d.index.abs_diff(at) <= reach + 1;
            }
            news = true;
        }
        if news || self.dirty || self.last != (at, dir) {
            if self.last.0 != at {
                self.full_at = usize::MAX;
            }
            self.last = (at, dir);
            self.dirty = false;
            self.evict(at, &style.layout);
            desk.queue = self.wanted(at, dir, reach, desk.current);
            if !desk.queue.is_empty() {
                shared.bell.notify_one();
            }
        }
        swapped
    }

    fn evict(&mut self, at: usize, l: &Layout) {
        let most = cap(l);
        while self.bytes > most {
            let Some(far) = self
                .slots
                .keys()
                .copied()
                .max_by_key(|i| i.abs_diff(at))
                .filter(|i| i.abs_diff(at) > 1)
            else {
                return;
            };
            self.full_at = self.full_at.min(far.abs_diff(at));
            if let Some(slot) = self.slots.remove(&far) {
                self.bytes -= slot
                    .parts
                    .iter()
                    .flatten()
                    .map(|g| g.art.bytes())
                    .sum::<usize>();
            }
        }
        self.slots.retain(|i, slot| {
            let keep = i.abs_diff(at) <= TITLES_KEPT || slot.parts[..3].iter().any(Option::is_some);
            if !keep {
                self.bytes -= slot
                    .parts
                    .iter()
                    .flatten()
                    .map(|g| g.art.bytes())
                    .sum::<usize>();
            }
            keep
        });
    }

    /// The jobs left, most wanted first.
    fn wanted(
        &self,
        at: usize,
        dir: i32,
        reach: usize,
        current: Option<(usize, Part, u64)>,
    ) -> VecDeque<Job> {
        /// Enough to keep the worker going between two refreshes.
        const QUEUE: usize = 6;
        let Some(view) = self.view() else {
            return VecDeque::new();
        };
        let mut out = VecDeque::with_capacity(QUEUE);
        let mut ask = |i: usize, part: Part| {
            if out.len() >= QUEUE || i.abs_diff(at) >= self.full_at {
                return;
            }
            let Some(e) = self.entries.get(&i) else {
                return;
            };
            let wheel = view == View::Wheel;
            let mounted = part == Part::Shot && e.is_mounted();
            let source = match part {
                // Shown large instead.
                Part::Cover if wheel && !e.has_small() => &Source::Missing,
                Part::Cover => &e.cover,
                Part::Shot if mounted => &e.cover,
                Part::Shot => &e.shot,
                Part::Logo => &e.logo,
                Part::Caption => &Source::Missing,
            };
            let stamp = match source {
                Source::Waiting => return,
                Source::Image(id, _) => *id,
                Source::Missing if part == Part::Caption => hash(&(&e.info, e.has_small())),
                Source::Missing => hash(&(&e.info.name, e.icon)),
            };
            let have = self
                .slots
                .get(&i)
                .and_then(|s| s.parts[part as usize].as_ref())
                .is_some_and(|g| g.stamp == stamp);
            if have || current == Some((i, part, stamp)) {
                return;
            }
            out.push_back(Job {
                index: i,
                id: e.id,
                part,
                stamp,
                source: source.clone(),
                info: e.info.clone(),
                icon: e.icon,
                mounted,
                small: e.has_small(),
            });
        };
        let order = zaparoo_app::showcase::order(at, dir, reach, SPARE, usize::MAX);
        // The titles about to be read, then the art, nearest first.
        for i in order.iter().take(3) {
            ask(*i, Part::Caption);
        }
        for i in &order {
            if view == View::Wheel {
                ask(*i, Part::Logo);
                if i.abs_diff(at) <= 3 {
                    ask(*i, Part::Shot);
                    ask(*i, Part::Cover);
                }
            } else {
                ask(*i, Part::Cover);
            }
            if i.abs_diff(at) <= 4 {
                ask(*i, Part::Caption);
            }
        }
        for i in &order {
            ask(*i, Part::Caption);
        }
        out
    }

    fn got(&self, i: usize, part: Part) -> Option<&Got> {
        self.slots.get(&i)?.parts[part as usize].as_ref()
    }

    /// A game's art, or the plain card that stands in for it.
    pub fn cover(&self, i: usize) -> Option<&Art> {
        self.got(i, Part::Cover)
            .map(|g| &*g.art)
            .or(self.blank.as_ref())
    }
    /// Whether the wheel's title leaves room for the small cover.
    pub fn has_small(&self, i: usize) -> bool {
        self.entries.get(&i).is_none_or(Entry::has_small)
    }
    pub fn shot(&self, i: usize) -> Option<&Cover> {
        match &*self.got(i, Part::Shot)?.art {
            Art::Shot(c) => Some(c),
            _ => None,
        }
    }
    pub fn logo(&self, i: usize) -> Option<&Logo> {
        match &*self.got(i, Part::Logo)?.art {
            Art::Logo(l) => Some(l),
            _ => None,
        }
    }
    pub fn caption(&self, i: usize) -> Option<&Words> {
        match &*self.got(i, Part::Caption)?.art {
            Art::Caption(w) => Some(w),
            _ => None,
        }
    }

    /// Brightness of art on its way up after landing, in thirty-seconds.
    pub fn rise(&self, i: usize, part: Part) -> u32 {
        self.got(i, part).map_or(32, |g| {
            let k = ((self.now - g.born) / RISE_MS).clamp(0.0, 1.0);
            8 + (24.0 * k) as u32
        })
    }

    /// The room the row leaves for a cover now.
    pub fn wide(&self, i: usize) -> f32 {
        self.slots
            .get(&i)
            .and_then(|s| s.wide)
            .unwrap_or_else(|| self.real_wide(i))
    }
    /// The width a row cover is drawn at.
    pub fn real_wide(&self, i: usize) -> f32 {
        match self.cover(i) {
            Some(Art::Row { rest, .. }) => rest.w as f32,
            _ => self.style.as_ref().map_or(8.0, |s| s.layout.cover.1 * 0.72),
        }
    }

    /// Eases the room covers have to their real width. True while anything near `at` is
    /// still coming up.
    pub fn stir(&mut self, at: f64, reach: f32, ms: f32) -> bool {
        let row = self.view() == Some(View::Row);
        let standin = match &self.blank {
            Some(Art::Row { rest, .. }) => rest.w as f32,
            _ => 0.0,
        };
        let mut stir = false;
        for (i, slot) in &mut self.slots {
            let near = (*i as f64 - at).abs() <= f64::from(reach) + 1.0;
            if near {
                stir |= slot.parts[..3]
                    .iter()
                    .flatten()
                    .any(|g| self.now - g.born <= RISE_MS + 20.0);
            }
            if !row {
                continue;
            }
            let Some(Art::Row { rest, .. }) = slot.parts[0].as_ref().map(|g| &*g.art) else {
                continue;
            };
            let to = rest.w as f32;
            let from = slot.wide.unwrap_or(standin);
            if !near || self.calm || (from - to).abs() < 0.5 {
                stir |= near && slot.wide.is_some_and(|w| (w - to).abs() > f32::EPSILON);
                slot.wide = Some(to);
            } else {
                slot.wide = Some(from + (to - from) * (1.0 - 0.75f32.powf(ms / 16.667)));
                stir = true;
            }
        }
        stir
    }

    /// Nothing is being made and nothing is waiting to be.
    #[cfg(any(feature = "snapshot", test))]
    #[allow(
        dead_code,
        reason = "the snapshot tool compiles these files itself and calls its own copy"
    )]
    pub fn idle(&self) -> bool {
        let desk = self.shared.desk();
        desk.queue.is_empty() && desk.current.is_none() && desk.done.is_empty()
    }
}

/// What stands in for art still on its way.
fn blank(style: &Style) -> Option<Art> {
    let l = &style.layout;
    let h = l.cover.1.max(8.0);
    let card = Picture::card((h * 0.72) as usize, h as usize, style.card, style.edge);
    match l.space.view {
        View::Wheel => None,
        _ => Some(shape(&card, l)),
    }
}

/// A cover cut for the view.
fn shape(src: &Picture, l: &Layout) -> Art {
    match l.space.view {
        View::Row => {
            let (w, h) = art::fit(src.w, src.h, l.cover.0, l.cover.1);
            let big = |v: usize| (v as f32 * ROW_ZOOM).round() as usize;
            Art::Row {
                rest: art::cover(src, w, h, REST_DIM),
                focus: art::cover(src, big(w), big(h), 1.0),
            }
        }
        View::Flow => {
            let (w, h) = art::fit(src.w, src.h, l.cover.0, l.cover.1);
            let side = |d: f32| art::tilt(src, &l.pose(d, w as f32, h as f32), SIDE_DIM, l);
            Art::Flow {
                flat: [
                    art::cover(src, w, h, 1.0),
                    art::cover(src, (w / 2).max(1), h, 1.0),
                ],
                left: side(-1.0),
                right: side(1.0),
            }
        }
        View::Wheel => {
            let (w, h) = art::fit(src.w, src.h, l.small.0, l.small.1);
            Art::Small(art::cover(src, w, h, 1.0))
        }
    }
}

fn make(sheet: &mut Option<Sheet>, style: &Style, job: &Job) -> Option<Art> {
    let l = &style.layout;
    let picture = |b: &SharedPixelBuffer<Rgba8Pixel>| {
        Picture::from_rgba(b.as_bytes(), b.width() as usize, b.height() as usize)
    };
    // A card with the game's name on it.
    let mut named = |w: f32, h: f32| {
        let mut card = Picture::card(w as usize, h as usize, style.card, style.edge);
        if let Some(sheet) = sheet.as_mut() {
            let (w, h) = (card.w * 5 / 6, card.h * 5 / 6);
            card.overlay(&sheet.plate(
                &style.text,
                (&job.info.name, job.icon),
                w,
                h,
                style.card_ink,
                false,
            ));
        }
        card
    };
    // An icon or other cut-out art is set into a card of its own, so it
    // reads as one of the covers. Made here, off the drawing thread: the
    // view draws the result like any opaque cover.
    let on_card = |b: &SharedPixelBuffer<Rgba8Pixel>| {
        let p = picture(b);
        if !p.is_cut_out() {
            return None;
        }
        let p = art::trimmed(p);
        let margin = p.w.max(p.h) / 7;
        let mut card = Picture::card(p.w + 2 * margin, p.h + 2 * margin, style.card, style.edge);
        card.overlay(&p);
        Some(card)
    };
    let over_card = |b: &SharedPixelBuffer<Rgba8Pixel>| {
        // Art with see-through parts stands on the card's color.
        let p = picture(b);
        if p.px.iter().all(|p| p >> 24 == 255) {
            return p;
        }
        let mut card = Picture::card(p.w, p.h, style.card, style.card);
        card.overlay(&p);
        card
    };
    Some(match job.part {
        Part::Cover => {
            let src = match &job.source {
                Source::Image(_, b) => on_card(b).unwrap_or_else(|| over_card(b)),
                _ if l.space.view == View::Wheel => return Some(Art::Small(Cover::default())),
                _ => named(l.cover.1 * 0.72, l.cover.1),
            };
            if src.is_empty() {
                return None;
            }
            shape(&src, l)
        }
        Part::Shot => {
            let (w, h) = (
                l.shot.width().max(2) as usize,
                l.shot.height().max(2) as usize,
            );
            match &job.source {
                Source::Image(_, b) if job.mounted => Art::Shot(art::mounted(&over_card(b), w, h)),
                Source::Image(_, b) => Art::Shot(art::filling(&over_card(b), w, h)),
                _ => Art::Shot(art::cover(&named(w as f32, h as f32), w, h, 1.0)),
            }
        }
        Part::Logo => {
            let (w, h) = l.logo;
            let (drawn, whole) = if let Source::Image(_, b) = &job.source {
                (picture(b), false)
            } else {
                let name = (job.info.name.as_str(), "");
                // Two full lines of text would touch the next name's.
                let (w, h) = (w as usize, (h * 0.8) as usize);
                let sheet = sheet.as_mut()?;
                (
                    sheet.plate(&style.text, name, w, h, style.text.ink, true),
                    style.text.crt || style.text.bitmap,
                )
            };
            Art::Logo(Logo {
                whole,
                ..art::logo(&art::trimmed(drawn), w, h)
            })
        }
        Part::Caption => {
            let area = l.caption.area;
            Art::Caption(sheet.as_mut()?.caption(
                &style.text,
                &job.info,
                area.width() - if job.small { l.caption.indent } else { 0 },
                area.height(),
                l.caption.centered,
            ))
        }
    })
}

fn worker(shared: &Shared, wake: fn()) {
    let mut sheet = match Sheet::new() {
        Ok(sheet) => Some(sheet),
        Err(error) => {
            tracing::warn!(%error, "showcase titles are not available");
            None
        }
    };
    loop {
        let (job, gen, style) = {
            let mut desk = shared.desk();
            loop {
                if desk.quit {
                    return;
                }
                if let (Some(style), Some(job)) = (desk.style.clone(), desk.queue.pop_front()) {
                    desk.current = Some((job.index, job.part, job.stamp));
                    break (job, desk.gen, style);
                }
                desk = shared
                    .bell
                    .wait(desk)
                    .unwrap_or_else(PoisonError::into_inner);
            }
        };
        let art = make(&mut sheet, &style, &job);
        let mut desk = shared.desk();
        desk.current = None;
        if desk.gen != gen {
            continue;
        }
        // Something that cannot be made is not asked for again and again.
        let art = art.unwrap_or_else(|| match job.part {
            Part::Caption => Art::Caption(Words::default()),
            _ => Art::Small(Cover::default()),
        });
        desk.done.push(Done {
            gen,
            index: job.index,
            id: job.id,
            part: job.part,
            stamp: job.stamp,
            art: Arc::new(art),
        });
        drop(desk);
        wake();
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use zaparoo_app::showcase::{Rect, Space};

    pub fn style(view: View, width: i32, height: i32) -> Style {
        Style {
            layout: Layout::new(Space {
                view,
                width,
                height,
                band: Rect::new(0, height / 6, width, height * 15 / 16),
                safe: (0, width),
                title: height / 19,
                meta: height / 32,
                pixel: false,
            }),
            text: Type {
                title: height / 19,
                meta: height / 32,
                ink: [255; 3],
                dim: [128; 3],
                crt: false,
                bitmap: false,
                theme_crt: false,
                scene: (width as f32, height as f32),
                swap_axes: false,
                language: String::new(),
            },
            card: [20; 3],
            edge: [40; 3],
            card_ink: [200; 3],
        }
    }

    /// Lets the worker finish, or gives up: true once nothing is left to do.
    fn finish(shelf: &mut Shelf, at: usize, now: f64) -> bool {
        for _ in 0..2000 {
            shelf.sync(now, at, 0);
            if shelf.idle() {
                shelf.sync(now, at, 0);
                if shelf.idle() {
                    return true;
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        false
    }

    fn row(id: u64) -> Vec<Entry> {
        (0..60)
            .map(|index| Entry {
                index,
                id: index as u64,
                ..entry(
                    Source::Image(id, SharedPixelBuffer::new(8, 8)),
                    Source::Missing,
                )
            })
            .collect()
    }

    #[test]
    fn the_worker_rests_when_the_art_does_not_fit() {
        // Far more than the cap holds, on the `MiSTer` and elsewhere.
        let style = style(View::Row, 1920, 1080);
        let most = cap(&style.layout);
        let mut shelf = Shelf::new(|| {});
        shelf.restyle(style);
        shelf.feed(row(1));
        shelf.bytes = most - (4 << 20);
        let before = shelf.bytes;
        assert!(finish(&mut shelf, 30, 0.0), "still making art");
        assert!(shelf.bytes <= most && shelf.bytes > before);
        assert!(shelf.full_at > 1 && shelf.full_at < usize::MAX);
        // Another selection may need what this one had no room for.
        shelf.bytes = 0;
        shelf.sync(0.0, 31, 1);
        assert_eq!(shelf.full_at, usize::MAX);
    }

    #[test]
    fn other_art_for_the_same_game_is_painted_at_once() {
        let mut shelf = Shelf::new(|| {});
        shelf.restyle(style(View::Flow, 352, 240));
        shelf.feed(row(1));
        assert!(finish(&mut shelf, 30, 0.0));
        shelf.feed(row(2));
        let mut swapped = false;
        for _ in 0..2000 {
            swapped |= shelf.sync(1e6, 30, 0);
            if swapped {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(swapped, "new art went unnoticed");
        // It does not come up from dark a second time.
        assert_eq!(shelf.rise(30, Part::Cover), 32);
    }

    #[test]
    fn a_row_cover_lands_in_its_own_shape_while_the_others_make_room() {
        let style = style(View::Row, 1280, 960);
        let layout = style.layout;
        let mut shelf = Shelf::new(|| {});
        shelf.restyle(style);
        shelf.feed(row(1));
        assert!(finish(&mut shelf, 30, 0.0));
        let places = |shelf: &Shelf| {
            let all = super::super::view::row_places(&layout, 30.0, 60, shelf);
            let at = |i: usize| all.iter().find(|p| p.0 == i).map(|p| (p.1, p.2));
            at(30).zip(at(31))
        };
        for i in [30, 31] {
            let real = shelf.real_wide(i);
            assert!(shelf
                .slots
                .get_mut(&i)
                .map(|s| s.wide = Some(real))
                .is_some());
        }
        let settled = places(&shelf);
        for i in [30, 31] {
            let half = shelf.real_wide(i) / 2.0;
            assert!(shelf
                .slots
                .get_mut(&i)
                .map(|s| s.wide = Some(half))
                .is_some());
        }
        let landing = places(&shelf);
        let (Some((mid, next)), Some((mid0, next0))) = (settled, landing) else {
            unreachable!("both covers are on screen");
        };
        assert_eq!((mid0.1, next0.1), (mid.1, next.1), "drawn at full width");
        assert!(next0.0 < next.0, "its neighbor is still moving over");
    }

    #[test]
    fn a_new_style_asks_again_for_what_is_being_made() {
        let mut shelf = Shelf::new(|| {});
        shelf.restyle(style(View::Row, 352, 240));
        shelf.shared.desk().current = Some((0, Part::Caption, 1));
        shelf.restyle(style(View::Row, 960, 540));
        assert!(shelf.shared.desk().current.is_none());
    }

    fn entry(cover: Source, shot: Source) -> Entry {
        Entry {
            index: 0,
            id: 0,
            info: InfoLine::default(),
            icon: "",
            cover,
            shot,
            logo: Source::Missing,
        }
    }

    #[test]
    fn the_wheel_shows_a_cover_once() {
        let art = || Source::Image(1, SharedPixelBuffer::new(1, 1));
        let shown = |cover, shot| {
            let e = entry(cover, shot);
            (e.is_mounted(), e.has_small())
        };
        assert_eq!(shown(art(), art()), (false, true));
        assert_eq!(shown(art(), Source::Missing), (true, false));
        assert_eq!(shown(Source::Waiting, Source::Missing), (true, false));
        assert_eq!(shown(art(), Source::Waiting), (false, true));
        assert_eq!(shown(Source::Missing, art()), (false, false));
        assert_eq!(shown(Source::Missing, Source::Missing), (false, false));
    }
}
