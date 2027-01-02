// Zaparoo Frontend
// Copyright (c) 2026 Wizzo Pty Ltd and the Zaparoo Project contributors.
// SPDX-License-Identifier: LicenseRef-PolyForm-Noncommercial-1.0.0

//! Row, Cover flow and Wheel: the game lists as moving art.
//!
//! A tilted cover or a turned logo costs Slint's software renderer far more
//! than a refresh has, so these views draw themselves. The view owns a band
//! of the screen between the header and the help bar. On the `MiSTer` the
//! presenter copies Slint's frame around that band and the painter here
//! writes the band straight into the page about to be shown, on both cores,
//! over what Slint has there: the background, and the fast-scroll rail.
//!
//! While something is drawn over the view (a menu, a dialog) the band is
//! painted once into a picture Slint shows instead, and so it is on every
//! other output, where the picture is renewed as the view moves.
//!
//! The rules (geometry, motion, what to prepare) are in
//! `zaparoo_app::showcase`; `games.rs` says what is in the list.

#![allow(
    clippy::many_single_char_names,
    reason = "pixel and projection math reads best in the names the formulas use"
)]
#![allow(
    clippy::inline_always,
    reason = "the per-pixel steps have to land inside the loops that call them"
)]

pub(crate) mod art;
mod pixels;
mod raster;
mod sheet;
mod shelf;
mod view;

pub(crate) use shelf::{Entry, Source};
/// How many games past the ones on screen have their art kept ready.
pub(crate) const SPARE: usize = shelf::SPARE;

use crate::{App, BrowseShowcase, Motion as MotionTokens, PageBar, Shell, Showcase, Theme};
use raster::{Ground, Helper, Page, Scene, Turn, TURNED_ROWS, WIDEST};
use shelf::{Part, Shelf, Style};
use slint::{ComponentHandle, Rgba8Pixel, SharedPixelBuffer};
use std::cell::RefCell;
use std::time::{Duration, Instant};
use zaparoo_app::showcase::{Layout, Motion, Rect, Space, View};

/// The most the finished art takes on the `MiSTer`, beside the cover cache.
pub(crate) const CACHE_BYTES: usize = 24 * 1024 * 1024;

/// How often the picture under a menu follows art that lands meanwhile.
#[cfg(feature = "mister")]
const STILL_EVERY: Duration = Duration::from_millis(100);

/// Whether the presenter draws the view itself.
const PRESENTED: bool = cfg!(feature = "mister");

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mode {
    /// No view on screen.
    Off,
    /// The presenter draws it.
    Live,
    /// Slint shows a picture of it.
    Pictured,
}

/// Where the list stands, as the driver reports it.
#[derive(Debug)]
pub(crate) struct Feed {
    /// Tells lists apart: another one is not slid to.
    pub list: u64,
    pub at: usize,
    pub total: usize,
    /// The pace of a held key, 0 for one press.
    pub step_ms: u32,
    /// The games around `at`.
    pub entries: Vec<Entry>,
}

/// A screen the view is shown on: the frontend's own, or its CRT copy.
struct Head {
    app: slint::Weak<App>,
    shelf: Shelf,
    style: Option<Style>,
    accent: Option<u16>,
    motion: Motion,
    list: u64,
    total: usize,
    mode: Mode,
    turn: Turn,
    /// Pixels painted for each window pixel: under 1 on outputs wider than
    /// the painter goes.
    fine: f32,
    /// What Slint has behind the view, upright, at the window's size.
    ground: Vec<u16>,
    grounded: bool,
    /// The fast-scroll rail, which Slint draws in front.
    over: Vec<Rect>,
    /// What each of the presenter's two pages has yet to catch up on.
    owed: [Vec<Rect>; 2],
    fresh: bool,
    /// The part of the page to give back to Slint after the view left it.
    left: Option<Rect>,
    /// The title on screen, to tell when another lands.
    said: usize,
    panel_was: bool,
    last: Option<Duration>,
    now: f64,
    pictured: Option<Instant>,
    /// The painter's own page, for a presenter whose pages are not RGB565.
    page: Vec<u16>,
}

#[derive(Default)]
struct State {
    heads: Vec<Head>,
    helper: Option<Helper>,
    helped: bool,
    timer: Option<slint::Timer>,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::default();
}

/// None while the state is already in use.
fn with<R>(f: impl FnOnce(&mut State) -> R) -> Option<R> {
    STATE.with(|s| s.try_borrow_mut().ok().map(|mut s| f(&mut s)))
}

fn with_head<R>(head: usize, f: impl FnOnce(&mut Head) -> R) -> Option<R> {
    with(|s| s.heads.get_mut(head).map(f)).flatten()
}

/// Gives the views their screens: the frontend's own first, then the CRT
/// copy if there is one.
pub(crate) fn start(app: &App, mirror: Option<&App>) {
    let heads = std::iter::once(app)
        .chain(mirror)
        .map(|app| {
            app.global::<Showcase>().on_woke(kick);
            Head::new(app.as_weak())
        })
        .collect();
    with(|s| {
        *s = State {
            heads,
            ..State::default()
        };
    });
}

fn on_news() {
    if !PRESENTED {
        let _ = slint::invoke_from_event_loop(kick);
    }
}

/// Keeps the pictures moving where no presenter does.
fn kick() {
    if PRESENTED {
        return;
    }
    with(|s| {
        if s.timer.is_none() {
            let timer = slint::Timer::default();
            timer.start(slint::TimerMode::Repeated, Duration::from_millis(16), tick);
            s.timer = Some(timer);
        }
    });
}

fn tick() {
    let started = clock();
    let done = with(|s| {
        let mut up = false;
        for head in &mut s.heads {
            up |= head.step(started);
        }
        // Dropped once nothing here is borrowed any more.
        if up {
            None
        } else {
            s.timer.take()
        }
    });
    drop(done);
}

fn clock() -> Duration {
    thread_local!(static SINCE: Instant = Instant::now());
    SINCE.with(Instant::elapsed)
}

/// The kind of view the game lists use, or None for a grid or list.
pub(crate) fn view(app: &App) -> Option<View> {
    match app.global::<Shell>().get_browse_showcase() {
        BrowseShowcase::None => None,
        BrowseShowcase::Row => Some(View::Row),
        BrowseShowcase::CoverFlow => Some(View::Flow),
        BrowseShowcase::Wheel => Some(View::Wheel),
    }
}

/// The view a `games_browse_layout` setting asks for.
pub(crate) fn token(setting: &str) -> BrowseShowcase {
    match View::from_setting(setting) {
        None => BrowseShowcase::None,
        Some(View::Row) => BrowseShowcase::Row,
        Some(View::Flow) => BrowseShowcase::CoverFlow,
        Some(View::Wheel) => BrowseShowcase::Wheel,
    }
}

/// How many games either side of the selection need their art.
pub(crate) fn reach() -> usize {
    with_head(0, |h| {
        h.style
            .as_ref()
            .map_or(4, |s| s.layout.reach().ceil() as usize)
    })
    .unwrap_or(4)
}

/// Which way the view goes to reach `at`: -1, 0 or 1.
pub(crate) fn direction(at: usize) -> i32 {
    with_head(0, |h| match (at as f64) - h.motion.pos() {
        d if d.abs() < 0.01 => 0,
        d => d.signum() as i32,
    })
    .unwrap_or(0)
}

/// Sets the game lists' layout from its setting.
pub(crate) fn set_games_layout(app: &App, setting: &str) {
    let shell = app.global::<Shell>();
    let view = token(setting);
    let list = view != BrowseShowcase::None || setting == "list-only";
    shell.set_browse_showcase(view);
    shell.set_browse_list_only(list);
    shell.set_browse_list_layout(list || setting == "list");
    if view == BrowseShowcase::None {
        clear();
    }
}

/// The list as it is now.
pub(crate) fn feed(feed: Feed) {
    with(|s| {
        let last = s.heads.len().saturating_sub(1);
        let mut entries = Some(feed.entries);
        for (i, h) in s.heads.iter_mut().enumerate() {
            let entries = if i == last {
                entries.take()
            } else {
                entries.clone()
            };
            h.feed(
                feed.list,
                feed.at,
                feed.total,
                feed.step_ms,
                entries.unwrap_or_default(),
            );
        }
    });
    kick();
}

/// Whether a view the presenter draws is between games.
pub(crate) fn moving() -> bool {
    with(|s| {
        s.heads
            .iter()
            .any(|h| h.mode == Mode::Live && !h.motion.at_rest())
    })
    .unwrap_or(false)
}

/// Frees the art, for when the views are switched off.
pub(crate) fn clear() {
    with(|s| {
        for h in &mut s.heads {
            h.shelf.clear();
            h.ground = Vec::new();
            h.grounded = false;
            h.page = Vec::new();
        }
        s.helper = None;
        s.helped = false;
    });
}

/// Where the selected game is in the scene: x, y, width and height, for a
/// menu to point at.
pub(crate) fn anchor() -> Option<[f32; 4]> {
    with_head(0, |h| {
        let app = h.app.upgrade()?;
        let l = &h.style.as_ref()?.layout;
        let at = h.motion.target();
        let wide = match h.shelf.cover(at) {
            Some(shelf::Art::Row { rest, .. }) => Some(rest.w as f32),
            Some(shelf::Art::Flow { flat, .. }) => Some(flat[0].w as f32),
            _ => None,
        };
        let r = l.anchor(wide);
        let f = Frame::of(&app);
        let k = f.scale * h.fine;
        Some([
            (r.x0 as f32 / k) - f.x / f.scale,
            (r.y0 as f32 / k) - f.y / f.scale,
            r.width() as f32 / k,
            r.height() as f32 / k,
        ])
    })
    .flatten()
}

/// The game at a point of the window, in window pixels over its scale.
pub(crate) fn hit(x: f32, y: f32) -> Option<usize> {
    with_head(0, |h| {
        let app = h.app.upgrade()?;
        let s = h.style.as_ref()?;
        let k = Frame::of(&app).scale * h.fine;
        view::hit(
            &s.layout,
            h.motion.pos(),
            h.motion.shown(),
            h.total,
            &h.shelf,
            x * k,
            y * k,
        )
    })
    .flatten()
}

/// The window in physical pixels, upright, and the scene centered in it.
#[derive(Clone, Copy, Debug)]
struct Frame {
    width: f32,
    height: f32,
    x: f32,
    y: f32,
    scale: f32,
}

impl Frame {
    fn of(app: &App) -> Self {
        let window = app.window().size();
        let scale = app.window().scale_factor();
        let sizing = app.global::<crate::Sizing>();
        let (w, h) = (window.width as f32, window.height as f32);
        let half = |outer: f32, inner: f32| ((outer - inner * scale) / 2.0).round().max(0.0);
        Self {
            width: w,
            height: h,
            x: half(w, sizing.get_screen_width()),
            y: half(h, sizing.get_screen_height()),
            scale,
        }
    }
}

fn rgb(c: slint::Color) -> [u8; 3] {
    [c.red(), c.green(), c.blue()]
}

fn pack([r, g, b]: [u8; 3]) -> u16 {
    u16::from(r >> 3) << 11 | u16::from(g >> 2) << 5 | u16::from(b >> 3)
}

fn unpack(c: u16) -> [u8; 3] {
    let (r, g, b) = (c >> 11, (c >> 5) & 63, c & 31);
    [
        (r << 3 | r >> 2) as u8,
        (g << 2 | g >> 4) as u8,
        (b << 3 | b >> 2) as u8,
    ]
}

fn turn_of(app: &App) -> Turn {
    match app.global::<Shell>().get_orientation() {
        crate::Orientation::Horizontal => Turn::Upright,
        crate::Orientation::Cw => Turn::Clockwise,
        crate::Orientation::Ccw => Turn::CounterClockwise,
    }
}

/// An upright rectangle as it lies in the page.
fn to_page(r: Rect, turn: Turn, w: i32, h: i32) -> Rect {
    match turn {
        Turn::Upright => r,
        Turn::Clockwise => Rect::new(h - r.y1, r.x0, h - r.y0, r.x1),
        Turn::CounterClockwise => Rect::new(r.y0, w - r.x1, r.y1, w - r.x0),
    }
}

/// The other way round.
#[cfg(any(test, feature = "mister"))]
fn from_page(r: Rect, turn: Turn, w: i32, h: i32) -> Rect {
    match turn {
        Turn::Upright => r,
        Turn::Clockwise => Rect::new(r.y0, h - r.x1, r.y1, h - r.x0),
        Turn::CounterClockwise => Rect::new(w - r.y1, r.x0, w - r.y0, r.x1),
    }
}

/// Everything the picture on screen depends on besides the list.
fn style_of(app: &App, view: View, turn: Turn) -> (Style, f32) {
    let f = Frame::of(app);
    let sizing = app.global::<crate::Sizing>();
    let layout = app.global::<crate::Layout>();
    let bar = app.global::<PageBar>();
    // Outputs wider than the painter goes get a smaller picture.
    let most = if PRESENTED { WIDEST as f32 } else { 1920.0 };
    let fine = (most / f.width).min(1.0);
    let k = f.scale * fine;
    let px = |v: f32| (v * k).round() as i32;
    let (width, height) = ((f.width * fine) as i32, (f.height * fine) as i32);
    let (left, top) = ((f.x * fine).round() as i32, (f.y * fine).round() as i32);
    let (sw, sh) = (sizing.get_screen_width(), sizing.get_screen_height());
    let chips = if bar.invoke_shown(bar.get_games_chips()) {
        sizing.get_menu_row_block()
    } else {
        0.0
    };
    let y0 = sizing.get_header_bottom()
        + layout.get_top_margin()
        + layout.get_strip_height()
        + chips
        + (layout.get_card_top_margin() / 3.0).round();
    // Where the footer carries the page cue, the view ends above it, as a
    // list's card does.
    let y1 = if layout.get_page_cue_in_footer() {
        sh - sizing.get_help_bar_height() - layout.get_card_bottom_margin()
            + sizing.get_help_bar_band()
    } else {
        sh - sizing.get_help_bar_height()
    };
    let (mut y0, mut y1) = (top + px(y0), (top + px(y1)).min(height));
    match (PRESENTED, turn) {
        (false, _) | (_, Turn::Upright) => {}
        // Whole blocks of sixteen, lined up with the page's cache lines.
        (_, Turn::Clockwise) => {
            y1 = height - (height - y1 + TURNED_ROWS - 1) / TURNED_ROWS * TURNED_ROWS;
            y0 = y1 - (y1 - y0).max(0) / TURNED_ROWS * TURNED_ROWS;
        }
        (_, Turn::CounterClockwise) => {
            y0 = (y0 + TURNED_ROWS - 1) / TURNED_ROWS * TURNED_ROWS;
            y1 = y0 + (y1 - y0).max(0) / TURNED_ROWS * TURNED_ROWS;
        }
    }
    let pixel = sizing.get_crt() || sizing.get_bitmap_fonts();
    let (title, meta) = if sizing.get_crt() && !sizing.get_tier_240() {
        // 480i's lines are half as high: the small strike is too fine there.
        (16, 16)
    } else if pixel {
        (16, 8)
    } else {
        let short = sw.min(sh) * k;
        (
            (short * 0.052).round() as i32,
            (short * 0.032).round() as i32,
        )
    };
    let theme = app.global::<Theme>();
    let ink = rgb(theme.get_text_primary());
    let style = Style {
        layout: Layout::new(Space {
            view,
            width,
            height,
            band: Rect::new(0, y0, width, y1.max(y0)),
            safe: (left, left + px(sw)),
            title: title.max(8),
            meta: meta.max(8),
            pixel,
        }),
        text: sheet::Type {
            title: title.max(8),
            meta: meta.max(8),
            ink,
            dim: rgb(theme.get_text_label()),
            crt: sizing.get_crt(),
            bitmap: sizing.get_bitmap_fonts(),
            theme_crt: theme.get_crt(),
            scene: (sw * k, sh * k),
            swap_axes: sizing.get_swap_axes(),
            language: LANGUAGE.with(|l| l.borrow().clone()),
        },
        card: rgb(theme.get_surface_card()),
        edge: rgb(theme.get_border_mid()),
        card_ink: ink,
    };
    (style, fine)
}

thread_local! {
    static LANGUAGE: RefCell<String> = const { RefCell::new(String::new()) };
}

/// The language setting, for the titles.
pub(crate) fn set_language(setting: &str) {
    LANGUAGE.with(|l| *l.borrow_mut() = setting.to_string());
}

impl Head {
    fn new(app: slint::Weak<App>) -> Self {
        Self {
            app,
            shelf: Shelf::new(on_news),
            style: None,
            accent: None,
            motion: Motion::new(0),
            list: 0,
            total: 0,
            mode: Mode::Off,
            turn: Turn::Upright,
            fine: 1.0,
            ground: Vec::new(),
            grounded: false,
            over: Vec::new(),
            owed: [Vec::new(), Vec::new()],
            fresh: false,
            left: None,
            said: 0,
            panel_was: false,
            last: None,
            now: 0.0,
            pictured: None,
            page: Vec::new(),
        }
    }

    fn feed(&mut self, list: u64, at: usize, total: usize, step_ms: u32, entries: Vec<Entry>) {
        let animate = self
            .app
            .upgrade()
            .is_some_and(|app| app.global::<MotionTokens>().get_enabled());
        let another = list != self.list;
        if another {
            self.list = list;
            self.shelf.clear();
        }
        // The same game at another place: it was moved, or the list changed
        // around it. It stays where it stands.
        let kept =
            self.motion.target() != at && self.shelf.is_same(self.motion.target(), &entries, at);
        if another || kept || self.mode == Mode::Off {
            if another || self.motion.target() != at {
                self.motion.seat(at);
                self.owe_all();
            }
        } else {
            self.motion.go(at, step_ms, animate);
        }
        if self.total != total {
            self.total = total;
            self.owe_all();
        }
        self.shelf.calm(!animate);
        self.shelf.feed(entries);
    }

    fn band(&self) -> Rect {
        self.style
            .as_ref()
            .map_or(Rect::default(), |s| s.layout.space.band)
    }

    fn owe(&mut self, r: Rect) {
        let r = r.meet(self.band());
        if r.is_empty() {
            return;
        }
        for owed in &mut self.owed {
            if !owed.contains(&r) {
                owed.push(r);
            }
        }
        self.fresh = true;
    }

    fn owe_all(&mut self) {
        let band = self.band();
        for owed in &mut self.owed {
            owed.clear();
        }
        self.owe(band);
    }

    /// What the frontend is showing asks for.
    fn wanted(&self, app: &App) -> (Mode, Option<View>) {
        let shell = app.global::<Shell>();
        let showcase = app.global::<Showcase>();
        let view = view(app);
        let screen = shell.get_active_screen();
        let on = view.is_some()
            && showcase.get_ready()
            && self.total > 0
            && crate::state_types::is_game_list(screen)
            && !shell.get_boot_curtain()
            && !shell.get_dormant()
            && !shell.get_saver_armed()
            && !app.global::<crate::Overlays>().get_crt_calibration_open();
        let mode = if !on {
            Mode::Off
        } else if PRESENTED && !app.invoke_has_modal() {
            Mode::Live
        } else {
            Mode::Pictured
        };
        (mode, view)
    }

    /// One refresh: moves the view on and works out what has to be painted.
    /// True while there is a view.
    fn step(&mut self, clock: Duration) -> bool {
        let Some(app) = self.app.upgrade() else {
            return false;
        };
        let ms = self
            .last
            .map_or(0.0, |last| {
                clock.saturating_sub(last).as_secs_f32() * 1000.0
            })
            .min(50.0);
        self.last = Some(clock);
        let (mode, view) = self.wanted(&app);
        let was = self.mode;
        if mode != was {
            if was == Mode::Live {
                self.left = self.page_band();
            }
            self.mode = mode;
            if mode == Mode::Live {
                self.left = None;
                self.owe_all();
            }
            if was == Mode::Pictured {
                let showcase = app.global::<Showcase>();
                showcase.set_pictured(false);
                showcase.set_picture(slint::Image::default());
                self.pictured = None;
            }
        }
        let (Some(view), true) = (view, mode != Mode::Off) else {
            return false;
        };
        let turn = turn_of(&app);
        let (style, fine) = style_of(&app, view, turn);
        if self.style.as_ref() != Some(&style) || self.turn != turn {
            // The old band may not cover the new one.
            if was == Mode::Live {
                self.left = self.page_band();
            }
            let size = style.layout.space;
            let old = self
                .style
                .as_ref()
                .map(|s| (s.layout.space.width, s.layout.space.height));
            if old != Some((size.width, size.height)) || self.turn != turn {
                self.grounded = false;
            }
            self.turn = turn;
            self.fine = fine;
            self.shelf.restyle(style.clone());
            self.style = Some(style);
            self.owe_all();
        }
        let accent = (!app.global::<PageBar>().get_focused())
            .then(|| pack(rgb(app.global::<Theme>().get_accent())));
        if accent != self.accent {
            self.accent = accent;
            self.owe_all();
        }
        self.rail(&app);
        self.now += f64::from(ms);
        self.advance(ms);
        if mode == Mode::Pictured {
            self.picture(&app);
        }
        true
    }

    fn advance(&mut self, ms: f32) {
        let Some(l) = self.style.as_ref().map(|s| s.layout) else {
            return;
        };
        let moved = self.motion.advance(ms);
        let (target, dir) = (self.motion.target(), self.motion.direction());
        let swapped = self.shelf.sync(self.now, target, dir);
        let stir = self.shelf.stir(self.motion.pos(), l.reach(), ms);
        if moved.covers || stir || swapped {
            self.owe(l.moving);
        }
        let shown = self.motion.shown();
        let panel = moved.panel
            || moved.shown
            || swapped
            || self.shelf.rise(shown, Part::Shot) < 32
            || self.shelf.rise(shown, Part::Cover) < 32;
        if panel || self.panel_was {
            self.owe(l.panel);
        }
        self.panel_was = panel;
        let said = self
            .shelf
            .caption(shown)
            .map_or(0, |w| std::ptr::from_ref(w) as usize)
            .wrapping_add(usize::from(self.shelf.has_small(shown)));
        if said != self.said {
            self.said = said;
            self.owe(l.caption.area);
        }
    }

    /// Finds the rail: Slint draws it into the ground, in front of the art.
    fn rail(&mut self, app: &App) {
        let showcase = app.global::<Showcase>();
        let mut over = Vec::new();
        if showcase.get_rail_shown() {
            let k = Frame::of(app).scale * self.fine;
            let mut add = |x: f32, y: f32, w: f32, h: f32| {
                let r = Rect::new(
                    (x * k).floor() as i32,
                    (y * k).floor() as i32,
                    ((x + w) * k).ceil() as i32,
                    ((y + h) * k).ceil() as i32,
                );
                if !r.is_empty() {
                    over.push(r);
                }
            };
            add(
                showcase.get_rail_x(),
                showcase.get_rail_y(),
                showcase.get_rail_width(),
                showcase.get_rail_height(),
            );
            add(
                showcase.get_bubble_x(),
                showcase.get_bubble_y(),
                showcase.get_bubble_width(),
                showcase.get_bubble_height(),
            );
        }
        if over != self.over {
            for r in std::mem::replace(&mut self.over, over.clone())
                .into_iter()
                .chain(over)
            {
                self.owe(r);
            }
        }
    }

    fn page_band(&self) -> Option<Rect> {
        let s = self.style.as_ref()?.layout.space;
        Some(to_page(s.band, self.turn, s.width, s.height))
    }

    fn scene<'a>(&'a self, l: &'a Layout, ground: Ground<'a>, regions: Vec<Rect>) -> Scene<'a> {
        let shown = self.motion.shown();
        let area = l.caption.area;
        Scene {
            layout: l,
            items: view::items(
                l,
                self.motion.pos(),
                shown,
                self.motion.panel(),
                self.total,
                &self.shelf,
                self.accent,
            ),
            words: self
                .shelf
                .caption(shown)
                .map(|w| {
                    let beside = self.shelf.has_small(shown);
                    let x = area.x0 + if beside { l.caption.indent } else { 0 };
                    (w, x, area.y0)
                })
                .into_iter()
                .collect(),
            band: l.space.band,
            regions,
            ground,
            over: match ground {
                Ground::Picture(_) => self.over.clone(),
                Ground::Plain(_) => Vec::new(),
            },
        }
    }

    /// Paints the band once into a picture for Slint to show.
    fn picture(&mut self, app: &App) {
        #[cfg(feature = "mister")]
        if self.pictured.is_some_and(|at| at.elapsed() < STILL_EVERY) {
            return;
        }
        if !self.fresh && self.pictured.is_some() {
            return;
        }
        let Some(l) = self.style.as_ref().map(|s| s.layout) else {
            return;
        };
        let band = l.space.band;
        if band.is_empty() {
            return;
        }
        self.fresh = false;
        let (w, h) = (l.space.width as usize, band.height() as usize);
        let paint = |ground: Ground<'_>| {
            let mut page = vec![0u16; w * band.y1 as usize];
            let to = Page {
                ptr: page.as_mut_ptr(),
                stride: w,
                turn: Turn::Upright,
            };
            self.scene(&l, ground, vec![band]).paint(to, None, || {});
            page.drain(..w * band.y0 as usize);
            page
        };
        let mut out = SharedPixelBuffer::<Rgba8Pixel>::new(w as u32, h as u32);
        let to = out.make_mut_slice();
        // Over a menu's dimming the picture has to be cheap, so where the
        // background is at hand it is part of it.
        let whole = PRESENTED && self.grounded && self.over.is_empty();
        if whole {
            let page = paint(Ground::Picture(&self.ground));
            for (to, c) in to.iter_mut().zip(page) {
                let [r, g, b] = unpack(c);
                *to = Rgba8Pixel::new(r, g, b, 255);
            }
        } else {
            // Over black and over white: the difference is what shows
            // through.
            let black = paint(Ground::Plain(0));
            let white = paint(Ground::Plain(0xffff));
            for ((to, k), w) in to.iter_mut().zip(black).zip(white) {
                let ([r, g, b], [_, wg, _]) = (unpack(k), unpack(w));
                let a = 255 - wg.saturating_sub(g);
                *to = Rgba8Pixel::new(r.min(a), g.min(a), b.min(a), a);
            }
        }
        let image = if whole {
            slint::Image::from_rgba8(out)
        } else {
            slint::Image::from_rgba8_premultiplied(out)
        };
        let k = 1.0 / (Frame::of(app).scale * self.fine);
        let showcase = app.global::<Showcase>();
        showcase.set_x(0.0);
        showcase.set_y(band.y0 as f32 * k);
        showcase.set_width(w as f32 * k);
        showcase.set_height(h as f32 * k);
        showcase.set_picture(image);
        showcase.set_pictured(true);
        self.pictured = Some(Instant::now());
    }
}

/// What a presenter needs. Every rectangle is in its page's own pixels.
#[cfg(feature = "mister")]
pub(crate) mod presenter {
    use super::{
        from_page, pack, to_page, with, with_head, Duration, Ground, Helper, Mode, Page, Rect, Turn,
    };
    use zaparoo_app::showcase::apart;

    /// A pixel of Slint's frame.
    pub(crate) trait Pixel: Copy {
        fn packed(self) -> u16;
    }
    impl Pixel for slint::platform::software_renderer::Rgb565Pixel {
        fn packed(self) -> u16 {
            self.0
        }
    }
    impl Pixel for slint::platform::software_renderer::PremultipliedRgbaColor {
        fn packed(self) -> u16 {
            pack([self.red, self.green, self.blue])
        }
    }

    /// An RGB565 pixel as `0x00RRGGBB`.
    pub(crate) fn xrgb(px: u16) -> u32 {
        let [r, g, b] = super::unpack(px);
        u32::from(r) << 16 | u32::from(g) << 8 | u32::from(b)
    }

    /// Moves the view of a head on. Once a turn of the frame loop, before
    /// Slint draws.
    pub(crate) fn turn(head: usize, clock: Duration) {
        with_head(head, |h| h.step(clock));
    }

    /// Whether there is something to show that Slint knows nothing about.
    pub(crate) fn pending(head: usize) -> bool {
        with_head(head, |h| {
            h.left.is_some() || (h.mode == Mode::Live && h.fresh && h.grounded)
        })
        .unwrap_or(false)
    }

    /// The view is moving and has nothing of Slint's in front of it, so it
    /// can go on without what Slint has yet to draw.
    pub(crate) fn alone() -> bool {
        with_head(0, |h| {
            h.mode == Mode::Live && h.grounded && h.over.is_empty() && !h.motion.at_rest()
        })
        .unwrap_or(false)
    }

    /// The part of the page the view paints, if there is one.
    pub(crate) fn band(head: usize) -> Option<Rect> {
        with_head(head, |h| {
            (h.mode == Mode::Live && h.grounded)
                .then(|| h.page_band())
                .flatten()
        })
        .flatten()
    }

    /// The part of the page the view no longer paints. Slint's frame goes
    /// back there.
    pub(crate) fn returned(head: usize) -> Option<Rect> {
        with_head(head, |h| h.left.take()).flatten()
    }

    /// Whether the presenter has to hand over its whole frame: the view has
    /// no background yet.
    pub(crate) fn wants_ground(head: usize) -> bool {
        with_head(head, |h| h.mode == Mode::Live && !h.grounded).unwrap_or(false)
    }

    /// Takes in what Slint has just drawn behind the view.
    pub(crate) fn absorb<T: Pixel>(head: usize, frame: &[T], stride: usize, drawn: &[Rect]) {
        with_head(head, |h| {
            if h.mode != Mode::Live {
                // Kept only while it is kept up to date.
                h.grounded &= h.mode == Mode::Pictured;
                return;
            }
            let Some(space) = h.style.as_ref().map(|s| s.layout.space) else {
                return;
            };
            let (w, height) = (space.width, space.height);
            let turn = h.turn;
            let band = to_page(space.band, turn, w, height);
            let size = (w * height).max(0) as usize;
            if frame.len() < size || band.is_empty() {
                return;
            }
            let whole = [band];
            let drawn = if h.grounded { drawn } else { &whole };
            if h.ground.len() != size {
                h.ground = vec![0; size];
            }
            for r in drawn {
                let r = r.meet(band);
                if r.is_empty() {
                    continue;
                }
                h.owe(from_page(r, turn, w, height));
                let (w, height) = (w as usize, height as usize);
                let (x0, x1) = (r.x0 as usize, r.x1 as usize);
                for y in r.y0 as usize..r.y1 as usize {
                    let from = &frame[y * stride + x0..y * stride + x1];
                    match turn {
                        Turn::Upright => {
                            let to = &mut h.ground[y * w + x0..y * w + x1];
                            for (to, from) in to.iter_mut().zip(from) {
                                *to = from.packed();
                            }
                        }
                        Turn::Clockwise => {
                            for (i, from) in from.iter().enumerate() {
                                h.ground[(height - 1 - x0 - i) * w + y] = from.packed();
                            }
                        }
                        Turn::CounterClockwise => {
                            for (i, from) in from.iter().enumerate() {
                                h.ground[(x0 + i) * w + (w - 1 - y)] = from.packed();
                            }
                        }
                    }
                }
            }
            h.grounded = true;
        });
    }

    /// Paints what page `slot` has not caught up on. `show` puts the page on
    /// screen and runs exactly once.
    ///
    /// # Safety
    /// `ptr` must be valid for writes over the band, `stride` pixels a row,
    /// and nothing else may use that part of it meanwhile.
    pub(crate) unsafe fn paint(
        head: usize,
        slot: usize,
        ptr: *mut u16,
        stride: usize,
        show: impl FnOnce(),
    ) {
        let mut show = Some(show);
        with(|s| {
            if !s.helped {
                s.helped = true;
                s.helper = Helper::new(crate::cpu::helper);
            }
            let helper = s.helper.as_ref();
            let Some(h) = s.heads.get_mut(head) else {
                return;
            };
            h.fresh = false;
            let regions = apart(std::mem::take(&mut h.owed[slot]));
            let Some(layout) = h.style.as_ref().map(|s| s.layout) else {
                return;
            };
            if regions.is_empty() || h.ground.is_empty() {
                return;
            }
            let page = Page {
                ptr,
                stride,
                turn: h.turn,
            };
            // Half the rows of a small screen are not worth a second core.
            let small = layout.space.width * layout.space.height < 200_000;
            let scene = h.scene(&layout, Ground::Picture(&h.ground), regions);
            scene.paint(page, helper.filter(|_| !small), || {
                if let Some(show) = show.take() {
                    show();
                }
            });
        });
        if let Some(show) = show {
            show();
        }
    }

    /// Paints into a page of the view's own and hands it to `take`, with
    /// what changed in it: for a presenter whose pages are not RGB565.
    pub(crate) fn paint_own(head: usize, take: impl FnOnce(&[u16], usize, Rect)) {
        let Some((mut page, stride, changed)) = with_head(head, |h| {
            let s = h.style.as_ref()?.layout.space;
            let turned = h.turn != Turn::Upright;
            let stride = if turned { s.height } else { s.width } as usize;
            let mut page = std::mem::take(&mut h.page);
            let size = (s.width * s.height) as usize;
            if page.len() != size {
                page = vec![0; size];
                h.owe_all();
            }
            // One page is all there is.
            h.owed[1].clear();
            let changed = h.owed[0]
                .iter()
                .map(|r| to_page(*r, h.turn, s.width, s.height))
                .reduce(|a, b| {
                    Rect::new(
                        a.x0.min(b.x0),
                        a.y0.min(b.y0),
                        a.x1.max(b.x1),
                        a.y1.max(b.y1),
                    )
                });
            Some((page, stride, changed.unwrap_or_default()))
        })
        .flatten() else {
            return;
        };
        // SAFETY: the page is this function's own and as large as the frame.
        unsafe { paint(head, 0, page.as_mut_ptr(), stride, || {}) };
        // Turned blocks are painted whole.
        let changed = if changed.is_empty() {
            changed
        } else {
            band(head).map_or(changed, |b| {
                Rect::new(
                    (changed.x0 & !15).max(b.x0),
                    (changed.y0 & !7).max(b.y0),
                    ((changed.x1 + 15) & !15).min(b.x1),
                    ((changed.y1 + 7) & !7).min(b.y1),
                )
            })
        };
        take(&page, stride, changed);
        with_head(head, |h| h.page = page);
    }
}

/// Every view is drawn and every piece of art in place, for the offline
/// screenshots.
#[cfg(feature = "snapshot")]
#[allow(
    dead_code,
    reason = "the snapshot tool compiles these files itself and calls its own copy"
)]
pub(crate) fn settle(limit: Duration) {
    let since = Instant::now();
    loop {
        let idle = with(|s| {
            s.heads.iter_mut().all(|h| {
                h.now += 1000.0;
                let up = h.step(clock());
                !up || h.shelf.idle()
            })
        });
        if idle.unwrap_or(true) || since.elapsed() > limit {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    with(|s| {
        for h in &mut s.heads {
            h.now += 1000.0;
            h.step(clock());
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn page_and_picture_agree_whichever_way_the_screen_is_turned() {
        let (w, h) = (540, 960);
        let r = Rect::new(10, 100, 200, 400);
        for turn in [Turn::Upright, Turn::Clockwise, Turn::CounterClockwise] {
            assert_eq!(from_page(to_page(r, turn, w, h), turn, w, h), r);
        }
        assert_eq!(
            to_page(r, Turn::Clockwise, w, h),
            Rect::new(560, 10, 860, 200)
        );
    }

    #[test]
    fn packing_keeps_the_ends() {
        assert_eq!(unpack(pack([255, 255, 255])), [255, 255, 255]);
        assert_eq!(unpack(pack([0, 0, 0])), [0, 0, 0]);
    }
}
