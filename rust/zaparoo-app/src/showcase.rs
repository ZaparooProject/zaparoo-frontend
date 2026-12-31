// Zaparoo Frontend
// Copyright (c) 2026 Wizzo Pty Ltd and the Zaparoo Project contributors.
// SPDX-License-Identifier: LicenseRef-PolyForm-Noncommercial-1.0.0

//! The three art-led ways to browse games: Row, Cover flow and Wheel.
//! Where everything stands on a screen of any shape, how the picture moves
//! between games, and which games' art to prepare first. Positions are
//! physical pixels of the upright screen; the frontend draws them.

#![allow(
    clippy::many_single_char_names,
    reason = "projection math reads best in the names the formulas use"
)]

/// One of the art-led layouts.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum View {
    /// Covers side by side, the selected one larger, in the middle.
    Row,
    /// Covers turned away on both sides of the selected one, with
    /// reflections.
    Flow,
    /// The games' logos on the edge of a circle, beside a screenshot.
    Wheel,
}

impl View {
    /// The view a games layout setting names; `None` for the grid and the
    /// lists.
    pub fn from_setting(value: &str) -> Option<Self> {
        match value {
            "row" => Some(Self::Row),
            "cover-flow" => Some(Self::Flow),
            "wheel" => Some(Self::Wheel),
            _ => None,
        }
    }

    /// Whether Up and Down step one game (and Left and Right a page). The
    /// other views run sideways.
    pub fn vertical(self) -> bool {
        self == Self::Wheel
    }
}

/// A rectangle, right and bottom edges excluded.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rect {
    pub x0: i32,
    pub y0: i32,
    pub x1: i32,
    pub y1: i32,
}

impl Rect {
    pub const fn new(x0: i32, y0: i32, x1: i32, y1: i32) -> Self {
        Self { x0, y0, x1, y1 }
    }
    pub const fn width(self) -> i32 {
        self.x1 - self.x0
    }
    pub const fn height(self) -> i32 {
        self.y1 - self.y0
    }
    pub const fn is_empty(self) -> bool {
        self.x0 >= self.x1 || self.y0 >= self.y1
    }
    /// The part both cover; empty when they do not meet.
    #[must_use]
    pub fn meet(self, other: Self) -> Self {
        let r = Self::new(
            self.x0.max(other.x0),
            self.y0.max(other.y0),
            self.x1.min(other.x1),
            self.y1.min(other.y1),
        );
        if r.is_empty() {
            Self::default()
        } else {
            r
        }
    }
    pub const fn contains(self, x: i32, y: i32) -> bool {
        x >= self.x0 && x < self.x1 && y >= self.y0 && y < self.y1
    }
}

/// What a layout is worked out from.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Space {
    pub view: View,
    /// The whole upright picture.
    pub width: i32,
    pub height: i32,
    /// The part the view owns, between the header and the help bar.
    pub band: Rect,
    /// The scene inside the picture, clear of an analog set's overscan:
    /// left and right edges.
    pub safe: (i32, i32),
    /// Font sizes of the title and of the line under it.
    pub title: i32,
    pub meta: i32,
    /// Bitmap fonts and single-pixel lines: the 240-line outputs.
    pub pixel: bool,
}

/// Where the caption's two lines go: left edge, top, width, and whether
/// they are centered. `indent` is how much further right they start, and
/// how much shorter they are, beside the wheel's small cover.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CaptionBox {
    pub area: Rect,
    pub indent: i32,
    pub centered: bool,
}

/// Everything about one screen that does not move.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Layout {
    pub space: Space,
    pub caption: CaptionBox,
    /// The parts that change while the view moves, and, for the wheel,
    /// the parts that change with the selection.
    pub moving: Rect,
    pub panel: Rect,
    /// Border and focus ring thickness.
    pub ring: i32,

    // Row, and the cover box of Cover flow.
    pub cover: (f32, f32),
    pub gap: f32,
    pub middle: f32,

    // Cover flow.
    pub focal: f32,
    pub floor: f32,
    pub drop: f32,
    pub reflection: i32,
    pub side: f32,
    pub past: f32,
    pub back: f32,
    /// How far apart covers already turned away sit, on screen.
    pub step: f32,

    // Wheel.
    pub hub: (f32, f32),
    pub radius: f32,
    pub nudge: f32,
    pub logo: (f32, f32),
    pub shot: Rect,
    pub frame: i32,
    pub small: (f32, f32),
    pub small_left: f32,
    pub small_bottom: i32,
}

/// How much larger the selected cover of the row is.
pub const ROW_ZOOM: f32 = 1.1;
/// How bright covers turned away are.
pub const SIDE_DIM: f32 = 0.68;
/// The row's covers that are not selected.
pub const REST_DIM: f32 = 0.72;
/// The angle between two logos on the wheel.
pub const WHEEL_ANGLE: f32 = 0.118;
/// How far from the middle, in games, a logo still shows.
pub const WHEEL_REACH: f32 = 2.3;
const TURN: f32 = 1.12;

/// The caption's height for its two font sizes.
pub fn caption_height(title: i32, meta: i32) -> i32 {
    line_height(title) + (meta / 3).max(2) + line_height(meta)
}

/// Room for one line of text at `size`, with its descenders.
pub fn line_height(size: i32) -> i32 {
    size + (size * 3 / 8).max(1)
}

impl Layout {
    pub fn new(space: Space) -> Self {
        let mut l = Self {
            space,
            caption: CaptionBox::default(),
            moving: space.band,
            panel: Rect::default(),
            ring: (space.width.min(space.height) / 130).clamp(2, 10),
            cover: (0.0, 0.0),
            gap: 0.0,
            middle: 0.0,
            focal: 1.0,
            floor: 0.0,
            drop: 0.0,
            reflection: 1,
            side: 0.0,
            past: 0.0,
            back: 0.0,
            step: 1.0,
            hub: (0.0, 0.0),
            radius: 1.0,
            nudge: 0.0,
            logo: (1.0, 1.0),
            shot: Rect::default(),
            frame: 2,
            small: (1.0, 1.0),
            small_left: 0.0,
            small_bottom: 0,
        };
        match space.view {
            View::Row => l.row(),
            View::Flow => l.flow(),
            View::Wheel => l.wheel(),
        }
        l
    }

    fn margin(&self) -> i32 {
        (self.space.width / 34).max(6)
    }

    /// The caption centered under the art, from `top`.
    fn center_caption(&mut self, top: i32) {
        let s = self.space;
        let height = caption_height(s.title, s.meta);
        let top = top.min(s.band.y1 - height);
        let m = self.margin();
        self.caption = CaptionBox {
            area: Rect::new(s.safe.0 + m, top, s.safe.1 - m, top + height),
            indent: 0,
            centered: true,
        };
    }

    fn row(&mut self) {
        let s = self.space;
        let (w, band) = ((s.safe.1 - s.safe.0) as f32, s.band);
        let text = caption_height(s.title, s.meta);
        let lead = (band.height() as f32 * 0.07).max(5.0);
        // The border and shadow around the enlarged cover.
        let edge = (3 * self.ring + 2) as f32;
        let art = (band.height() - text) as f32 - lead - 2.0 * edge;
        let h = (art / ROW_ZOOM * 0.94).min(w * 0.70).max(8.0);
        self.cover = ((h * 1.4).min(w * 0.667 / ROW_ZOOM).max(8.0), h);
        self.gap = (w * 0.029).max(8.0);
        let shown = h * ROW_ZOOM + 2.0 * edge;
        let group = shown + lead + text as f32;
        let top = band.y0 as f32 + ((band.height() as f32 - group) / 2.0).max(0.0);
        self.middle = top + shown / 2.0;
        self.center_caption((top + shown + lead) as i32);
        self.moving = Rect::new(
            band.x0,
            (self.middle - shown / 2.0).floor() as i32,
            band.x1,
            (self.middle + shown / 2.0).ceil() as i32,
        )
        .meet(band);
    }

    fn flow(&mut self) {
        let s = self.space;
        let (w, band) = ((s.safe.1 - s.safe.0) as f32, s.band);
        let tall = band.height() as f32;
        let text = caption_height(s.title, s.meta) as f32;
        // Covers nearer than the middle one do not exist, so the middle one
        // is the tallest thing on screen.
        let h = (tall - text - tall * 0.2).min(w * 0.61).max(8.0);
        self.cover = ((h * 1.26).min(w * 0.574), h);
        self.focal = h * 3.8;
        self.reflection = ((h * 0.42) as i32).max(4);
        self.drop = h * 0.15;
        self.side = h.min(w * 0.363);
        self.past = self.side * 0.298;
        self.back = h * 0.72;
        self.step = self.past * self.focal / (self.focal + self.back);
        let lead = h * 0.20;
        let group = h + lead + text;
        let top = band.y0 as f32 + ((tall - group) / 2.0).max(2.0) * 0.5;
        self.floor = (top + h).round();
        self.center_caption((self.floor + lead) as i32);
        self.moving = Rect::new(
            band.x0,
            top.floor() as i32,
            band.x1,
            self.floor as i32 + self.reflection,
        )
        .meet(band);
    }

    fn wheel(&mut self) {
        let s = self.space;
        let (w, band) = ((s.safe.1 - s.safe.0) as f32, s.band);
        let left = s.safe.0 as f32;
        let text = caption_height(s.title, s.meta);
        let m = self.margin();
        self.frame = (self.ring).max(2);
        let q = self.frame;
        let upright = band.height() > band.width();
        let lead = (text / 8).max(3);
        let (panel, strip, shot_w);
        if upright {
            let most = (w - 2.0 * m as f32 - 2.0 * q as f32)
                .min((band.height() as f32 * 0.56 - (text + 2 * q + 3 * lead) as f32) * 4.0 / 3.0);
            shot_w = most.max(8.0);
            let below = band.y0 + (shot_w * 0.75) as i32 + 2 * q + text + 4 * lead;
            panel = Rect::new(band.x0, band.y0, band.x1, below);
            strip = Rect::new(band.x0, below, band.x1, band.y1);
            self.logo = (w * 0.62, strip.height() as f32 * 0.235);
            self.radius = strip.height() as f32 * 1.7;
            self.hub = (left + w * 0.5, (strip.y0 + strip.y1) as f32 / 2.0);
        } else {
            let split = (left + w * 0.6375) as i32;
            let most = (split as f32 - left - 2.0 * m as f32 - 2.0 * q as f32)
                .min((band.height() - text - 2 * q - 2 * lead) as f32 * 4.0 / 3.0);
            shot_w = most.max(8.0);
            panel = Rect::new(band.x0, band.y0, split, band.y1);
            strip = Rect::new(split, band.y0, band.x1, band.y1);
            self.logo = (
                (s.safe.1 - split) as f32 * 0.78,
                band.height() as f32 * 0.22,
            );
            self.radius = band.height() as f32 * 1.81;
            self.nudge = w * 0.019;
            self.hub = (
                split as f32 + (s.safe.1 - split) as f32 * 0.485,
                (band.y0 + band.y1) as f32 / 2.0,
            );
        }
        let shot_h = (shot_w * 0.75) as i32;
        let group = shot_h + 2 * q + lead + text;
        let room = panel.height() - group;
        let top = panel.y0 + q + (room / 2).max(0);
        let inner = (panel.x1.min(s.safe.1) - s.safe.0) as f32;
        let x = (left + (inner - shot_w) * 0.45) as i32;
        self.shot = Rect::new(x, top, x + shot_w as i32, top + shot_h);
        self.small = (shot_h as f32 * 0.62, shot_h as f32 * 0.56);
        self.small_left = left + m as f32;
        let text_top = top + shot_h + q + lead;
        self.small_bottom = (text_top + text).min(panel.y1);
        let text_left = (self.small_left + self.small.0) as i32 + m / 2 + q;
        self.caption = CaptionBox {
            area: Rect::new(
                x - q,
                text_top,
                (panel.x1.min(s.safe.1)) - m / 2,
                text_top + text,
            ),
            indent: text_left - (x - q),
            centered: false,
        };
        self.panel = panel;
        self.moving = strip;
    }

    /// Where the selected game's art sits, for a menu to point at.
    pub fn anchor(&self, cover_width: Option<f32>) -> Rect {
        match self.space.view {
            View::Row => {
                let cx = (self.space.safe.0 + self.space.safe.1) as f32 / 2.0;
                let (w, h) = (
                    cover_width.unwrap_or(self.cover.1 * 0.72) * ROW_ZOOM,
                    self.cover.1 * ROW_ZOOM,
                );
                Rect::new(
                    (cx - w / 2.0) as i32,
                    (self.middle - h / 2.0) as i32,
                    (cx + w / 2.0) as i32,
                    (self.middle + h / 2.0) as i32,
                )
            }
            View::Flow => {
                let cx = (self.space.safe.0 + self.space.safe.1) as f32 / 2.0;
                let w = cover_width.unwrap_or(self.cover.1 * 0.72);
                Rect::new(
                    (cx - w / 2.0) as i32,
                    (self.floor - self.cover.1) as i32,
                    (cx + w / 2.0) as i32,
                    self.floor as i32,
                )
            }
            View::Wheel => {
                let (w, h) = self.logo;
                let x = self.hub.0 - self.nudge;
                Rect::new(
                    (x - w / 2.0) as i32,
                    (self.hub.1 - h / 2.0) as i32,
                    (x + w / 2.0) as i32,
                    (self.hub.1 + h / 2.0) as i32,
                )
            }
        }
        .meet(self.space.band)
    }

    pub fn center(&self) -> f32 {
        (self.space.safe.0 + self.space.safe.1) as f32 / 2.0
    }

    /// How many games away from the middle can be on screen.
    pub fn reach(&self) -> f32 {
        let half = self.space.width as f32 / 2.0;
        match self.space.view {
            // Upright boxes are the narrowest covers there are.
            View::Row => half / (self.cover.1 * 0.62 + self.gap) + 0.5,
            View::Flow => 1.0 + (half - self.side * 0.7).max(0.0) / self.step.max(1.0),
            View::Wheel => WHEEL_REACH,
        }
    }

    /// The pose of the cover `d` games from the middle.
    pub fn pose(&self, d: f32, w: f32, h: f32) -> Pose {
        let e = ease(d.abs());
        let s = if d < 0.0 { -1.0 } else { 1.0 };
        let past = (d.abs() - 1.0).max(0.0);
        Pose {
            cx: self.center(),
            w,
            h,
            xc: s * (e * self.side + past * self.past),
            z: e * self.back,
            th: -s * e * TURN,
        }
    }

    /// The left and right edge of a posed cover on screen.
    pub fn edges(&self, p: &Pose) -> (f32, f32) {
        let (c, s) = (p.th.cos(), p.th.sin());
        let edge = |u: f32| p.cx + (p.xc + u * c) * self.focal / (self.focal + p.z + u * s);
        (edge(-p.w / 2.0), edge(p.w / 2.0))
    }

    /// The logo `d` games from the middle: middle x and y, scale against
    /// the middle one, angle and opacity.
    pub fn spoke(&self, d: f32) -> Spoke {
        let f = (1.0 - d.abs()).max(0.0);
        let a = d * WHEEL_ANGLE;
        Spoke {
            x: self.hub.0 + self.radius * (1.0 - a.cos()) - self.nudge * f,
            y: self.hub.1 + self.radius * a.sin(),
            scale: 0.58 + 0.42 * f,
            angle: -a * 0.9,
            alpha: (1.0 - d.abs() * 0.25)
                .min((WHEEL_REACH - d.abs()) * 3.0)
                .clamp(0.0, 1.0),
        }
    }

    /// How strongly a reflection shows on row `y`, in thirty-seconds.
    pub fn mirror(&self, y: i32) -> u32 {
        let r = (y as f32 + 0.5 - self.floor) / self.reflection as f32;
        if r >= 1.0 {
            return 0;
        }
        let k = 1.0 - r.max(0.0);
        (0.38 * k * k * 32.0 + 0.5) as u32
    }
}

/// How far a turning cover is through its turn: 0 facing, 1 turned away.
pub fn ease(d: f32) -> f32 {
    let a = d.clamp(0.0, 1.0);
    a * a * (3.0 - 2.0 * a)
}

/// A cover turned about its upright axis, in screen pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pose {
    pub cx: f32,
    pub w: f32,
    pub h: f32,
    pub xc: f32,
    pub z: f32,
    pub th: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spoke {
    pub x: f32,
    pub y: f32,
    pub scale: f32,
    pub angle: f32,
    pub alpha: f32,
}

// ------------------------------------------------------------------- motion

/// A single press takes this long to arrive.
pub const STEP_MS: f32 = 190.0;
/// The wheel's screenshot panel settles over this once the game changes.
pub const PANEL_MS: f32 = 215.0;
/// A jump lands from at most this many games away.
const JUMP: f64 = 4.0;
/// How soon a held scroll slows as it catches its target up.
const CATCH_MS: f64 = 55.0;

/// How a held key steps: slower than a list, so every cover can be seen,
/// and never by a page.
pub const HOLD_STEP_MS: u64 = 115;
/// The same for a held page.
pub const HOLD_PAGE_MS: u64 = 220;

/// Where the view is between games.
#[derive(Clone, Debug)]
pub struct Motion {
    pos: f64,
    from: f64,
    target: usize,
    /// How much of a press's travel is done, 0 to 1.
    t: f32,
    /// The speed a held key asks for, in games per millisecond.
    speed: Option<f64>,
    shown: usize,
    panel: f32,
}

/// What a refresh changed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Moved {
    /// The covers or logos moved.
    pub covers: bool,
    /// The wheel's panel changed, or is still settling.
    pub panel: bool,
    /// Another game took the middle.
    pub shown: bool,
}

impl Moved {
    pub fn any(self) -> bool {
        self.covers || self.panel || self.shown
    }
}

impl Motion {
    pub fn new(at: usize) -> Self {
        Self {
            pos: at as f64,
            from: at as f64,
            target: at,
            t: 1.0,
            speed: None,
            shown: at,
            panel: PANEL_MS,
        }
    }

    pub fn pos(&self) -> f64 {
        self.pos
    }
    pub fn target(&self) -> usize {
        self.target
    }
    /// The game nearest the middle: the one the caption and the wheel's
    /// panel are about.
    pub fn shown(&self) -> usize {
        self.shown
    }
    /// How far the wheel's panel is through settling, 0 to 1.
    pub fn panel(&self) -> f32 {
        let k = 1.0 - (self.panel / PANEL_MS).min(1.0);
        1.0 - k * k * k
    }
    /// -1, 0 or 1: which way it is going.
    pub fn direction(&self) -> i32 {
        let d = self.target as f64 - self.pos;
        if d.abs() < 1e-6 {
            0
        } else if d > 0.0 {
            1
        } else {
            -1
        }
    }
    pub fn at_rest(&self) -> bool {
        self.direction() == 0 && self.panel >= PANEL_MS
    }

    /// Goes to `target`. `step_ms` is the pace of a held key, 0 for one
    /// press; `animate` off arrives at once.
    pub fn go(&mut self, target: usize, step_ms: u32, animate: bool) {
        if !animate {
            if target != self.target {
                *self = Self::new(target);
                // The next refresh still reports the change.
                self.shown = usize::MAX;
            }
            return;
        }
        if target == self.target {
            return;
        }
        let to = target as f64;
        self.target = target;
        // A long way is a cut to near the end, then a slide.
        self.pos = self.pos.clamp(to - JUMP, to + JUMP);
        self.from = self.pos;
        self.t = 0.0;
        self.speed = (step_ms > 0).then(|| 1.08 / f64::from(step_ms));
    }

    /// Stands at `at` with nothing moving: a new list.
    pub fn seat(&mut self, at: usize) {
        *self = Self::new(at);
    }

    /// Moves on by `ms`.
    pub fn advance(&mut self, ms: f32) -> Moved {
        let before = self.pos;
        let to = self.target as f64;
        if let Some(speed) = self.speed {
            let left = to - self.pos;
            let most = speed * f64::from(ms);
            let step = (left.abs() * f64::from(ms) / CATCH_MS).min(most);
            if left.abs() < 0.004 {
                self.pos = to;
                self.speed = None;
                self.t = 1.0;
            } else {
                self.pos += step.min(left.abs()) * left.signum();
            }
        } else if self.t < 1.0 {
            self.t = (self.t + ms / STEP_MS).min(1.0);
            self.pos = if self.t >= 1.0 {
                to
            } else {
                let k = f64::from(1.0 - self.t);
                self.from + (to - self.from) * (1.0 - k * k * k)
            };
        }
        let near = self.pos.round().max(0.0) as usize;
        let mut moved = Moved {
            covers: (self.pos - before).abs() > f64::EPSILON,
            ..Moved::default()
        };
        if near != self.shown {
            let first = self.shown == usize::MAX;
            self.shown = near;
            self.panel = if first { PANEL_MS } else { 0.0 };
            moved.shown = true;
            moved.panel = true;
            moved.covers |= first;
        } else if self.panel < PANEL_MS {
            self.panel += ms;
            moved.panel = true;
        }
        moved
    }
}

// ----------------------------------------------------------- what to prepare

/// The games whose art to prepare, most wanted first: the middle one, then
/// what is coming while the view moves, then both sides alike. `reach` is
/// how many each side can show and `spare` how many more to have ready.
pub fn order(at: usize, dir: i32, reach: usize, spare: usize, total: usize) -> Vec<usize> {
    let mut out = Vec::with_capacity(2 * (reach + spare) + 1);
    let mut push = |i: i64| {
        if let Ok(i) = usize::try_from(i) {
            if i < total && !out.contains(&i) {
                out.push(i);
            }
        }
    };
    let at = at as i64;
    push(at);
    if dir != 0 {
        for k in 1..=(reach + spare / 2) as i64 {
            push(at + i64::from(dir) * k);
        }
    }
    for k in 1..=(reach + spare) as i64 {
        push(at + k);
        push(at - k);
    }
    out
}

/// The same ground with nothing covered twice.
pub fn apart(mut rects: Vec<Rect>) -> Vec<Rect> {
    rects.retain(|r| !r.is_empty());
    rects.sort_by_key(|r| -(i64::from(r.width()) * i64::from(r.height())));
    let mut out: Vec<Rect> = Vec::new();
    for r in rects {
        let mut left = vec![r];
        for k in out.clone() {
            left = left
                .into_iter()
                .flat_map(|r| {
                    if r.meet(k).is_empty() {
                        return vec![r];
                    }
                    let (y0, y1) = (r.y0.max(k.y0), r.y1.min(k.y1));
                    [
                        Rect { y1: k.y0, ..r },
                        Rect { y0: k.y1, ..r },
                        Rect {
                            y0,
                            y1,
                            x1: k.x0,
                            ..r
                        },
                        Rect {
                            y0,
                            y1,
                            x0: k.x1,
                            ..r
                        },
                    ]
                    .into_iter()
                    .filter(|r| !r.is_empty())
                    .collect()
                })
                .collect();
        }
        out.extend(left);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn space(view: View, w: i32, h: i32, band: (i32, i32), title: i32, meta: i32) -> Space {
        Space {
            view,
            width: w,
            height: h,
            band: Rect::new(0, band.0, w, band.1),
            safe: (0, w),
            title,
            meta,
            pixel: h.min(w) <= 240,
        }
    }

    fn spaces() -> Vec<Space> {
        let mut out = Vec::new();
        for view in [View::Row, View::Flow, View::Wheel] {
            for (w, h, band, title, meta) in [
                (960, 540, (92, 508), 28, 17),
                (540, 960, (112, 916), 28, 17),
                (352, 240, (28, 222), 16, 8),
                (240, 352, (28, 330), 16, 8),
                (1280, 720, (122, 676), 37, 23),
                (1280, 800, (120, 750), 38, 24),
                (1920, 1080, (184, 1016), 56, 34),
                (1080, 1920, (220, 1830), 56, 34),
            ] {
                out.push(space(view, w, h, band, title, meta));
            }
        }
        out
    }

    #[test]
    fn settings_name_the_views() {
        assert_eq!(View::from_setting("row"), Some(View::Row));
        assert_eq!(View::from_setting("cover-flow"), Some(View::Flow));
        assert_eq!(View::from_setting("wheel"), Some(View::Wheel));
        for other in ["grid", "list", "list-only", ""] {
            assert_eq!(View::from_setting(other), None);
        }
    }

    #[test]
    fn everything_fits_its_band_on_every_screen() {
        for s in spaces() {
            let l = Layout::new(s);
            let inside = |r: Rect, what: &str| {
                assert!(!r.is_empty(), "{what} is empty: {s:?}");
                assert_eq!(r.meet(s.band), r, "{what} {r:?} leaves the band: {s:?}");
            };
            inside(l.caption.area, "caption");
            inside(l.moving, "moving part");
            inside(l.anchor(None), "anchor");
            match s.view {
                View::Row => {
                    let shown = l.anchor(Some(l.cover.0));
                    inside(shown, "widest cover");
                    assert!(shown.y1 <= l.caption.area.y0, "cover over the title: {s:?}");
                    assert_eq!(shown.meet(l.moving), shown);
                }
                View::Flow => {
                    assert!(
                        l.floor as i32 <= l.caption.area.y0,
                        "cover over title: {s:?}"
                    );
                    assert!(l.cover.1 > s.band.height() as f32 * 0.2);
                }
                View::Wheel => {
                    inside(l.panel, "panel");
                    inside(l.shot, "screenshot");
                    assert!(l.panel.meet(l.moving).is_empty());
                    assert_eq!(l.shot.meet(l.panel), l.shot);
                    assert!(l.shot.y1 <= l.caption.area.y0);
                    assert!(l.small_bottom <= l.panel.y1);
                }
            }
        }
    }

    #[test]
    fn covers_that_turn_meet_where_the_turned_ones_sit() {
        let l = Layout::new(space(View::Flow, 960, 540, (92, 508), 28, 17));
        let near = l.pose(0.999_9, 200.0, 260.0);
        let far = l.pose(1.0, 200.0, 260.0);
        assert!((near.xc - far.xc).abs() < 0.1 && (near.th - far.th).abs() < 0.01);
        assert!(l.pose(0.0, 200.0, 260.0).th.abs() < f32::EPSILON);
        assert!(l.mirror(l.floor as i32) > l.mirror(l.floor as i32 + 20));
        assert_eq!(l.mirror(l.floor as i32 + l.reflection), 0);
    }

    #[test]
    fn a_press_arrives_and_stops() {
        let mut m = Motion::new(5);
        assert!(m.at_rest());
        m.go(6, 0, true);
        let mut refreshes = 0;
        let mut last = m.pos();
        while !m.at_rest() {
            m.advance(16.667);
            assert!(m.pos() >= last && m.pos() <= 6.0);
            last = m.pos();
            refreshes += 1;
            assert!(refreshes < 40);
        }
        assert_eq!(m.shown(), 6);
        assert!((m.pos() - 6.0).abs() < f64::EPSILON);
        assert!(!m.advance(16.667).any());
    }

    #[test]
    fn a_held_key_glides_at_an_even_speed() {
        let mut m = Motion::new(0);
        let mut target = 0;
        let mut speeds = Vec::new();
        for refresh in 0..240 {
            if refresh % 7 == 0 {
                target += 1;
                m.go(target, 117, true);
            }
            let before = m.pos();
            m.advance(16.667);
            if refresh > 60 {
                speeds.push(m.pos() - before);
            }
        }
        let (lo, hi) = speeds
            .iter()
            .fold((f64::MAX, 0.0f64), |(l, h), s| (l.min(*s), h.max(*s)));
        assert!(lo > 0.05 && hi / lo < 1.9, "uneven glide: {lo} to {hi}");
        assert!(target as f64 - m.pos() < 2.0);
    }

    #[test]
    fn a_long_jump_cuts_to_near_the_end() {
        let mut m = Motion::new(3);
        m.go(900, 0, true);
        assert!(m.pos() >= 896.0);
        m.go(0, 0, true);
        assert!(m.pos() <= 4.0);
    }

    #[test]
    fn without_animation_a_move_is_one_change() {
        let mut m = Motion::new(3);
        m.go(4, 0, false);
        assert!((m.pos() - 4.0).abs() < f64::EPSILON);
        let moved = m.advance(16.0);
        assert!(moved.covers && moved.shown);
        assert_eq!(m.shown(), 4);
        assert!(m.at_rest());
        assert!(!m.advance(16.0).any());
    }

    #[test]
    fn what_is_coming_is_prepared_first() {
        assert_eq!(order(10, 0, 2, 0, 100), vec![10, 11, 9, 12, 8]);
        assert_eq!(order(10, -1, 2, 2, 100)[..4], [10, 9, 8, 7]);
        assert_eq!(order(0, 0, 2, 0, 2), vec![0, 1]);
        let all = order(50, 1, 5, 4, 1000);
        assert_eq!(all.len(), 19);
    }

    #[test]
    fn overlapping_parts_are_drawn_once() {
        let rects = vec![Rect::new(0, 0, 100, 50), Rect::new(50, 25, 150, 75)];
        let out = apart(rects);
        let area: i32 = out.iter().map(|r| r.width() * r.height()).sum();
        assert_eq!(area, 100 * 50 + 100 * 50 - 50 * 25);
        for (i, a) in out.iter().enumerate() {
            for b in &out[i + 1..] {
                assert!(a.meet(*b).is_empty());
            }
        }
    }
}
