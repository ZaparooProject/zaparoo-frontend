// Zaparoo Frontend
// Copyright (c) 2026 Wizzo Pty Ltd and the Zaparoo Project contributors.
// SPDX-License-Identifier: LicenseRef-PolyForm-Noncommercial-1.0.0

//! Draws moving art row by row: what each row holds is worked out front to
//! back, so no hidden pixel is drawn, then every row is put together in the
//! cache and written out once. Knows nothing of Slint or the output it draws
//! for.

use super::pixels::{
    ahead, blend, columns, copy, gather, mix1, over, pack, put, put16, scale, spread, store, turn,
    MASK,
};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use zaparoo_app::showcase::{Layout, Pose, Rect};

/// The widest picture drawn, in pixels of the upright screen.
pub(crate) const WIDEST: usize = 2048;

/// Rows painted together on a turned screen: one cache line each way.
pub(crate) const TURNED_ROWS: i32 = 16;

// ------------------------------------------------------------------ pictures

/// An opaque picture at the size it is drawn.
#[derive(Clone, Default, Debug)]
pub(crate) struct Cover {
    pub w: usize,
    pub h: usize,
    pub px: Vec<u16>,
}

/// What one row of a shape holds: whole pixels, reflected ones, and the
/// partly covered ones at its edges.
#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub(crate) struct Runs {
    pub solid: (i32, i32),
    pub refl: (i32, i32),
    pub soft: [(i32, i32); 2],
}

/// A cover already turned: colors, edge coverage, and what each row holds.
#[derive(Clone, Default, Debug)]
pub(crate) struct Sprite {
    pub w: usize,
    pub h: usize,
    pub px: Vec<u16>,
    pub alpha: Vec<u8>,
    pub rows: Vec<Runs>,
}

/// A picture with transparency at one or two sizes, premultiplied
/// `0xAABBGGRR` with a clear border.
#[derive(Clone, Default, Debug)]
pub(crate) struct Logo {
    pub w: usize,
    pub h: usize,
    /// A name in the bitmap face, which only reads upright and at its size.
    pub whole: bool,
    pub levels: Vec<LogoLevel>,
}
#[derive(Clone, Default, Debug)]
pub(crate) struct LogoLevel {
    pub w: usize,
    pub h: usize,
    pub px: Vec<u32>,
}

/// A finished piece of text, holding only the pixels that have something:
/// premultiplied `565 << 16 | coverage of 32`.
#[derive(Clone, Default, Debug)]
pub(crate) struct Words {
    pub h: i32,
    /// Where each row starts in `runs`, and one past the last.
    first: Vec<u32>,
    /// Left edge, start in `px`, length.
    runs: Vec<(i32, u32, u32)>,
    px: Vec<u32>,
}

impl Words {
    /// From premultiplied RGBA, `w` pixels to a row.
    pub fn new(rgba: &[[u8; 4]], w: usize) -> Self {
        let h = rgba.len().checked_div(w).unwrap_or(0);
        let mut out = Self {
            h: h as i32,
            first: Vec::with_capacity(h + 1),
            runs: Vec::new(),
            px: Vec::new(),
        };
        for row in rgba.chunks_exact(w.max(1)) {
            out.first.push(out.runs.len() as u32);
            let mut x = 0;
            while x < w {
                if row[x][3] < 5 {
                    x += 1;
                    continue;
                }
                // At most twelve clear pixels inside a run.
                let (from, mut last) = (x, x);
                while x < w && x - last < 12 {
                    if row[x][3] >= 5 {
                        last = x;
                    }
                    x += 1;
                }
                let run = &row[from..=last];
                out.runs
                    .push((from as i32, out.px.len() as u32, run.len() as u32));
                out.px.extend(run.iter().map(|[r, g, b, a]| {
                    let a = (u32::from(*a) * 32 + 127) / 255;
                    let c = u32::from(r >> 3) << 11 | u32::from(g >> 2) << 5 | u32::from(b >> 3);
                    if a == 0 {
                        0
                    } else {
                        c << 16 | a
                    }
                }));
            }
        }
        out.first.push(out.runs.len() as u32);
        out
    }

    pub fn bytes(&self) -> usize {
        self.px.len() * 4 + self.runs.len() * 12 + self.first.len() * 4
    }

    fn draw(&self, at: (i32, i32), y: i32, clip: (i32, i32), row: &mut [u16]) {
        let j = y - at.1;
        if j < 0 || j >= self.h {
            return;
        }
        let (a, b) = (self.first[j as usize], self.first[j as usize + 1]);
        for &(x, from, n) in &self.runs[a as usize..b as usize] {
            let x = x + at.0;
            let (lo, hi) = (x.max(clip.0), (x + n as i32).min(clip.1));
            if lo >= hi {
                continue;
            }
            let from = from as usize + (lo - x) as usize;
            for (d, p) in row[lo as usize..hi as usize]
                .iter_mut()
                .zip(&self.px[from..])
            {
                if *p != 0 {
                    *d = over(*d, spread((p >> 16) as u16), p & 63);
                }
            }
        }
    }
}

// --------------------------------------------------------------- perspective

/// Per screen column, each run on to a multiple of four.
#[derive(Default, Debug)]
pub(crate) struct Cols {
    pub n: usize,
    /// Byte offset into a picture row.
    pub u: Vec<i32>,
    pub step: Vec<i32>,
    pub off: Vec<i32>,
    /// The same for the reflection, which runs the other way.
    pub rstep: Vec<i32>,
    pub roff: Vec<i32>,
}

/// An upright picture turned about its vertical axis. The columns are worked
/// out once a frame; rows then only add and look up.
#[derive(Debug)]
pub(crate) struct Persp<'a> {
    tex: &'a Cover,
    pub x0: i32,
    pub y0: i32,
    pub cols: Cols,
    top: Vec<f32>,
    floor: Vec<f32>,
    pub rows: Vec<Runs>,
}

/// Columns whose edge is at or above row `y`. Edges only slope one way, so
/// they are always at one end.
fn upto(v: &[i32], y: i32) -> (i32, i32) {
    let n = v.len();
    if v[0] <= y {
        (0, v.partition_point(|t| *t <= y) as i32)
    } else if v[n - 1] <= y {
        (v.partition_point(|t| *t > y) as i32, n as i32)
    } else {
        (0, 0)
    }
}

/// `a` without `b`, which shares one end with it.
fn less(a: (i32, i32), b: (i32, i32)) -> (i32, i32) {
    if b.1 <= b.0 {
        a
    } else if a.0 == b.0 {
        (b.1, a.1)
    } else {
        (a.0, b.0)
    }
}

/// `floor` and `ceil` are library calls on the `MiSTer`; these are not.
fn down(v: f32) -> i32 {
    v as i32 - i32::from((v as i32) as f32 > v)
}
fn up(v: f32) -> i32 {
    v as i32 + i32::from(((v as i32) as f32) < v)
}

impl<'a> Persp<'a> {
    /// `levels` is the picture at falling widths, each at full height.
    #[allow(
        clippy::too_many_lines,
        reason = "one projection, each line of which needs those before it"
    )]
    pub fn new(levels: &'a [Cover], p: &Pose, l: &Layout) -> Option<Self> {
        let focal = l.focal;
        let (c, s) = (p.th.cos(), p.th.sin());
        let (a, b) = l.edges(p);
        let x0 = a.round().max(0.0) as i32;
        let x1 = (b.round() as i32).min(l.space.width);
        if x1 <= x0 {
            return None;
        }
        let mut lev = 0;
        while lev + 1 < levels.len() && levels[lev + 1].w as f32 >= (b - a) * 0.95 {
            lev += 1;
        }
        let tex = &levels[lev];
        let n = (x1 - x0) as usize;
        let room = || Vec::with_capacity(n + 8);
        let mut cols = Cols {
            n,
            u: room(),
            step: room(),
            off: room(),
            rstep: room(),
            roff: room(),
        };
        let (mut top, mut floor) = (Vec::with_capacity(n), Vec::with_capacity(n));
        let fixed = |v: f32| (v * 65536.0) as i32;
        for x in x0..x1 {
            let sx = ((x as f32 + 0.5).clamp(a + 0.01, b - 0.01) - p.cx) / focal;
            let u = (sx * (focal + p.z) - p.xc) / (c - sx * s);
            let k = focal / (focal + p.z + u * s);
            let hh = p.h * k;
            let fl = l.floor + (k - 1.0) * l.drop;
            let tp = fl - hh;
            let st = tex.h as f32 / hh;
            let ui = ((u / p.w + 0.5) * tex.w as f32).clamp(0.0, tex.w as f32 - 1.0) as i32;
            cols.u.push(ui * 2);
            cols.step.push(fixed(st));
            cols.off.push(fixed((0.5 - tp) * st));
            cols.rstep.push(-fixed(st));
            cols.roff.push(fixed((hh + fl - 0.5) * st));
            top.push(tp);
            floor.push(fl);
        }
        for v in [
            &mut cols.u,
            &mut cols.step,
            &mut cols.off,
            &mut cols.rstep,
            &mut cols.roff,
        ] {
            v.resize((n + 7) & !3, 0);
        }
        let tf: Vec<i32> = top.iter().map(|t| down(*t)).collect();
        let tc: Vec<i32> = top.iter().map(|t| up(*t)).collect();
        let ff: Vec<i32> = floor.iter().map(|t| down(*t)).collect();
        let fc: Vec<i32> = floor.iter().map(|t| up(*t)).collect();
        let ends = |v: &[i32]| {
            v.iter()
                .fold((i32::MAX, 0), |m, t| (m.0.min(*t), m.1.max(*t)))
        };
        let y0 = ends(&tf).0.max(0);
        let end = l.floor as i32 + l.reflection;
        let all = (x0, x1);
        let ts = ends(&tc);
        let bs = ends(&ff);
        let mut rows = Vec::with_capacity((end - y0).max(0) as usize);
        for y in y0..end {
            let mut r = Runs::default();
            if y >= ts.1 && y < bs.0 {
                r.solid = all;
            } else if y > bs.1 {
                r.refl = all;
            } else {
                let on = |q: (i32, i32)| {
                    if q.1 > q.0 {
                        (q.0 + x0, q.1 + x0)
                    } else {
                        (0, 0)
                    }
                };
                if y >= bs.0 {
                    let below = upto(&ff, y);
                    r.solid = on(less((0, n as i32), below));
                    r.refl = on(below);
                    // Columns whose floor is part way down this row.
                    r.soft[1] = on(less(below, upto(&fc, y)));
                } else {
                    let full = upto(&tc, y);
                    r.solid = on(full);
                    r.soft[0] = on(less(upto(&tf, y), full));
                }
            }
            rows.push(r);
        }
        Some(Self {
            tex,
            x0,
            y0,
            cols,
            top,
            floor,
            rows,
        })
    }

    /// The picture pixel column `i` shows on row `y`.
    #[inline(always)]
    fn at(&self, i: usize, y: i32) -> u16 {
        let v = (y * self.cols.step[i] + self.cols.off[i]) >> 16;
        let v = v.clamp(0, self.tex.h as i32 - 1) as usize;
        self.tex.px[v * self.tex.w + self.cols.u[i] as usize / 2]
    }

    fn look(&self, y: i32, a: i32, dst: &mut [u16], mirrored: bool) {
        let i = (a - self.x0) as usize;
        let (step, off) = if mirrored {
            (&self.cols.rstep, &self.cols.roff)
        } else {
            (&self.cols.step, &self.cols.off)
        };
        let t = self.tex;
        columns(
            dst,
            &t.px,
            t.w,
            t.h,
            y,
            &step[i..],
            &off[i..],
            &self.cols.u[i..],
        );
    }

    /// How much of pixel `x` on row `y` the picture covers.
    pub fn coverage(&self, x: i32, y: i32) -> f32 {
        let i = (x - self.x0) as usize;
        (self.floor[i].min(y as f32 + 1.0) - self.top[i].max(y as f32)).clamp(0.0, 1.0)
    }
}

// --------------------------------------------------------------------- items

/// A logo turned and scaled about its middle.
#[derive(Debug)]
pub(crate) struct Affine<'a> {
    level: &'a LogoLevel,
    /// Where screen (0, 0) lands in the logo, and the step per pixel.
    u0: f32,
    v0: f32,
    ux: f32,
    vx: f32,
    uy: f32,
    vy: f32,
    alpha: u32,
}

#[derive(Debug)]
pub(crate) enum Kind<'a> {
    Copy(&'a Cover),
    Sprite(&'a Sprite),
    Persp(Persp<'a>),
    /// The picture, the byte offset each column shows, and the step down.
    Scale(&'a Cover, Vec<u32>, u32),
    Affine(Affine<'a>),
    Fill(u16),
    Shade(u32),
}

#[derive(Debug)]
pub(crate) struct Item<'a> {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    /// Brightness in thirty-seconds.
    pub dim: u32,
    pub kind: Kind<'a>,
}

impl<'a> Item<'a> {
    pub fn copy(c: &'a Cover, x: i32, y: i32, dim: u32) -> Self {
        Self {
            x,
            y,
            w: c.w as i32,
            h: c.h as i32,
            dim,
            kind: Kind::Copy(c),
        }
    }
    pub fn fill(x: i32, y: i32, w: i32, h: i32, c: u16) -> Self {
        Self {
            x,
            y,
            w,
            h,
            dim: 32,
            kind: Kind::Fill(c),
        }
    }
    /// Darkens what is behind it by `a` thirty-seconds.
    pub fn shade(x: i32, y: i32, w: i32, h: i32, a: u32) -> Self {
        Self {
            x,
            y,
            w,
            h,
            dim: 32,
            kind: Kind::Shade(a),
        }
    }
    pub fn sprite(s: &'a Sprite, x: i32, y: i32, dim: u32) -> Self {
        Self {
            x,
            y,
            w: s.w as i32,
            h: s.h as i32,
            dim,
            kind: Kind::Sprite(s),
        }
    }
    pub fn persp(p: Persp<'a>, dim: u32) -> Self {
        Self {
            x: 0,
            y: p.y0,
            w: 0,
            h: p.rows.len() as i32,
            dim,
            kind: Kind::Persp(p),
        }
    }
    pub fn scaled(c: &'a Cover, x: i32, y: i32, w: i32, h: i32, dim: u32) -> Self {
        let (w, h) = (w.max(1), h.max(1));
        let st = ((c.w as u32) << 16) / w as u32;
        let columns = (0..w as u32)
            .map(|i| ((i * st + st / 2) >> 16).min(c.w as u32 - 1) * 2)
            .collect();
        let down = ((c.h as u32) << 16) / h as u32;
        Self {
            x,
            y,
            w,
            h,
            dim,
            kind: Kind::Scale(c, columns, down),
        }
    }
    /// A logo `w` by `h` about (`cx`, `cy`), turned by `th`.
    pub fn logo(l: &'a Logo, cx: f32, cy: f32, w: f32, h: f32, th: f32, alpha: f32) -> Self {
        let mut k = 0;
        while k + 1 < l.levels.len() && l.levels[k + 1].h as f32 >= h * 0.95 {
            k += 1;
        }
        let level = &l.levels[k];
        let (c, s) = (th.cos(), th.sin());
        let (kx, ky) = (level.w as f32 / w, level.h as f32 / h);
        let ex = f32::midpoint((w * c).abs(), (h * s).abs());
        let ey = f32::midpoint((w * s).abs(), (h * c).abs());
        let (ux, uy, vx, vy) = (c * kx, s * kx, -s * ky, c * ky);
        let (x, y) = ((cx - ex).floor() as i32, (cy - ey).floor() as i32);
        Self {
            x,
            y,
            w: (cx + ex).ceil() as i32 - x,
            h: (cy + ey).ceil() as i32 - y,
            dim: 32,
            kind: Kind::Affine(Affine {
                level,
                u0: level.w as f32 / 2.0 + (0.5 - cx) * ux + (0.5 - cy) * uy - 0.5,
                v0: level.h as f32 / 2.0 + (0.5 - cx) * vx + (0.5 - cy) * vy - 0.5,
                ux,
                vx,
                uy,
                vy,
                alpha: (alpha.clamp(0.0, 1.0) * 32.0) as u32,
            }),
        }
    }

    pub fn runs(&self, y: i32) -> Runs {
        let all = (self.x, self.x + self.w);
        match &self.kind {
            Kind::Copy(_) | Kind::Scale(..) | Kind::Fill(_) => Runs {
                solid: all,
                ..Runs::default()
            },
            Kind::Shade(_) => Runs {
                soft: [all, (0, 0)],
                ..Runs::default()
            },
            Kind::Persp(p) => p.rows[(y - self.y) as usize],
            Kind::Sprite(s) => {
                let r = &s.rows[(y - self.y) as usize];
                let m = |q: (i32, i32)| {
                    if q.1 > q.0 {
                        (q.0 + self.x, q.1 + self.x)
                    } else {
                        (0, 0)
                    }
                };
                Runs {
                    solid: m(r.solid),
                    refl: m(r.refl),
                    soft: r.soft.map(m),
                }
            }
            Kind::Affine(a) => Runs {
                soft: [a.stretch(self.x, self.w, y), (0, 0)],
                ..Runs::default()
            },
        }
    }

    fn solid(&self, y: i32, a: i32, dst: &mut [u16]) {
        let (n, j) = (dst.len(), (y - self.y) as usize);
        let i = (a - self.x) as usize;
        match &self.kind {
            Kind::Copy(c) => {
                ahead(&c.px, (j + 1) * c.w + i, n);
                copy(dst, &c.px[j * c.w + i..][..n]);
            }
            Kind::Sprite(s) => {
                ahead(&s.px, (j + 1) * s.w + i, n);
                copy(dst, &s.px[j * s.w + i..][..n]);
            }
            Kind::Fill(c) => dst.fill(*c),
            Kind::Persp(p) => p.look(y, a, dst, false),
            Kind::Scale(c, columns, st) => {
                let v = (((j as u32 * st + st / 2) >> 16) as usize).min(c.h - 1);
                gather(dst, &c.px[v * c.w..(v + 1) * c.w], &columns[i..]);
            }
            Kind::Shade(_) | Kind::Affine(_) => {}
        }
        scale(dst, self.dim);
    }

    /// `w` is how strongly the reflection shows on this row.
    fn refl(&self, y: i32, a: i32, dst: &mut [u16], w: u32, spare: &mut [u16]) {
        if w == 0 {
            return;
        }
        let row = &mut spare[..dst.len()];
        match &self.kind {
            Kind::Sprite(s) => {
                let at = (y - self.y) as usize * s.w + (a - self.x) as usize;
                let n = dst.len();
                ahead(&s.px, at + s.w, n);
                if self.dim < 32 {
                    copy(row, &s.px[at..at + n]);
                    scale(row, self.dim);
                    blend(dst, row, w);
                } else {
                    blend(dst, &s.px[at..at + n], w);
                }
            }
            Kind::Persp(p) => {
                p.look(y, a, row, true);
                scale(row, self.dim);
                blend(dst, row, w);
            }
            _ => {}
        }
    }

    fn soft(&self, y: i32, a: i32, dst: &mut [u16]) {
        match &self.kind {
            Kind::Shade(k) => scale(dst, 32 - k),
            Kind::Sprite(s) => {
                let at = (y - self.y) as usize * s.w + (a - self.x) as usize;
                for (i, d) in dst.iter_mut().enumerate() {
                    let c = mix1(0, s.px[at + i], self.dim);
                    *d = mix1(*d, c, u32::from(s.alpha[at + i]));
                }
            }
            Kind::Persp(p) => {
                for (i, d) in dst.iter_mut().enumerate() {
                    let x = a + i as i32;
                    let c = p.at((x - p.x0) as usize, y);
                    let c = pack(((spread(c) * self.dim) >> 5) & MASK);
                    *d = mix1(*d, c, (p.coverage(x, y) * 32.0) as u32);
                }
            }
            Kind::Affine(q) => q.draw(y, a, dst),
            _ => {}
        }
    }
}

impl Affine<'_> {
    /// The stretch of row `y` whose samples fall inside the logo.
    fn stretch(&self, x: i32, w: i32, y: i32) -> (i32, i32) {
        let (mut lo, mut hi) = (x as f32, (x + w) as f32);
        let mut clip = |o: f32, d: f32, n: f32| {
            if d.abs() < 1e-6 {
                if o < 0.0 || o >= n {
                    hi = lo;
                }
                return;
            }
            let (p, q) = (-o / d, (n - o) / d);
            lo = lo.max(p.min(q));
            hi = hi.min(p.max(q));
        };
        let fy = y as f32;
        clip(self.u0 + self.uy * fy, self.ux, self.level.w as f32 - 1.01);
        clip(self.v0 + self.vy * fy, self.vx, self.level.h as f32 - 1.01);
        // The last pixel before the end counts, wherever the end falls.
        let r = (lo.ceil() as i32, hi.ceil() as i32);
        if r.1 > r.0 {
            r
        } else {
            (0, 0)
        }
    }

    fn draw(&self, y: i32, a: i32, dst: &mut [u16]) {
        const LOW: u32 = 0x00ff_00ff;
        let fixed = |v: f32| (v * 65536.0) as i32;
        let (fy, fa) = (y as f32, a as f32);
        let mut u = fixed(self.u0 + self.uy * fy + self.ux * fa);
        let mut v = fixed(self.v0 + self.vy * fy + self.vx * fa);
        let (du, dv) = (fixed(self.ux), fixed(self.vx));
        let (lw, lh) = (self.level.w, self.level.h);
        for d in dst {
            let (ui, vi) = ((u >> 16) as usize, (v >> 16) as usize);
            // Rounding can put a sample just before the first pixel, which is
            // a huge number here: compared as it is, since adding to it wraps.
            if ui < lw - 1 && vi < lh - 1 {
                let t = &self.level.px[vi * lw + ui..];
                let (p, q, r, s) = (t[0], t[1], t[lw], t[lw + 1]);
                if (p | q | r | s) != 0 {
                    // Two channels at a time, four-bit weights.
                    let (x, z) = (((u >> 12) & 15) as u32, ((v >> 12) & 15) as u32);
                    let (wd, wc, wb) = (x * z, z * 16 - x * z, x * 16 - x * z);
                    let wa = 256 - wb - wc - wd;
                    let lo = |c: u32| c & LOW;
                    let hi = |c: u32| (c >> 8) & LOW;
                    let rb = ((lo(p) * wa + lo(q) * wb + lo(r) * wc + lo(s) * wd) >> 8) & LOW;
                    let ga = ((hi(p) * wa + hi(q) * wb + hi(r) * wc + hi(s) * wd) >> 8) & LOW;
                    let c565 = (rb & 0xf8) << 8 | (ga & 0xfc) << 3 | rb >> 19;
                    let al = ((ga >> 16) * 33) >> 8;
                    let c = ((spread(c565 as u16) * self.alpha) >> 5) & MASK;
                    *d = over(*d, c, (al * self.alpha) >> 5);
                }
            }
            u += du;
            v += dv;
        }
    }
}

// --------------------------------------------------------------- the painter

/// What the art stands on: a picture of the upright screen, or one color.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Ground<'a> {
    Picture(&'a [u16]),
    Plain(u16),
}

/// How the upright picture lies in the page it is painted into.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Turn {
    Upright,
    Clockwise,
    CounterClockwise,
}

/// The page painted into.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Page {
    pub ptr: *mut u16,
    /// Pixels from one page row to the next.
    pub stride: usize,
    pub turn: Turn,
}

/// One frame of a view.
#[derive(Debug)]
pub(crate) struct Scene<'a> {
    pub layout: &'a Layout,
    /// Back to front.
    pub items: Vec<Item<'a>>,
    pub ground: Ground<'a>,
    /// Finished text and where it goes.
    pub words: Vec<(&'a Words, i32, i32)>,
    /// What to paint: parts of the band that do not overlap. On a turned
    /// page the band's height is a whole number of `TURNED_ROWS`.
    pub band: Rect,
    pub regions: Vec<Rect>,
    /// Parts of the ground that stay in front of everything.
    pub over: Vec<Rect>,
}

#[derive(Clone, Copy, PartialEq)]
enum Class {
    Solid,
    Refl,
    Soft,
}
#[derive(Clone, Copy)]
struct Piece {
    item: u16,
    class: Class,
    a: i32,
    b: i32,
}

/// Stretches of a row in order, never touching.
#[derive(Default)]
struct Spans(Vec<(i32, i32)>);

impl Spans {
    /// The parts of `a..b` not in here.
    fn visible(&self, mut a: i32, b: i32, mut f: impl FnMut(i32, i32)) {
        for &(p, q) in &self.0 {
            if q <= a {
                continue;
            }
            if p >= b {
                break;
            }
            if p > a {
                f(a, p);
            }
            a = q;
        }
        if a < b {
            f(a, b);
        }
    }
    fn add(&mut self, a: i32, b: i32) {
        if b <= a {
            return;
        }
        let i = self.0.partition_point(|s| s.1 < a);
        let j = self.0.partition_point(|s| s.0 <= b);
        if i == j {
            self.0.insert(i, (a, b));
        } else {
            self.0[i] = (a.min(self.0[i].0), b.max(self.0[j - 1].1));
            self.0.drain(i + 1..j);
        }
    }
}

/// One row, on cache lines.
#[repr(align(32))]
struct Line([u16; WIDEST]);

struct Scratch {
    cover: Spans,
    opaque: Spans,
    pieces: Vec<Piece>,
    /// What the last row was made of, to skip working it out again.
    was: Vec<(u16, Runs)>,
    runs: Vec<(u16, Runs)>,
    x: (i32, i32),
    spare: Box<Line>,
    lines: Vec<Line>,
}

impl Scratch {
    fn new(lines: usize) -> Self {
        Self {
            cover: Spans::default(),
            opaque: Spans::default(),
            pieces: Vec::new(),
            was: Vec::new(),
            runs: Vec::new(),
            x: (0, 0),
            spare: Box::new(Line([0; WIDEST])),
            lines: (0..lines).map(|_| Line([0; WIDEST])).collect(),
        }
    }
}

thread_local! {
    static SCRATCH: std::cell::RefCell<Option<Scratch>> = const { std::cell::RefCell::new(None) };
}

struct PagePtr(Page);
// SAFETY: rows are handed out one chunk at a time by an atomic counter. The
// one chunk two threads can both write gets the same pixels from each, by
// atomic writes or by the vector unit's, and no reference to the page exists.
unsafe impl Sync for PagePtr {}

/// Upright rows handed out at a time.
const CHUNK: usize = 12;
const CHUNKS: usize = 256;

impl Scene<'_> {
    fn stand(&self, y: i32, a: i32, b: i32, row: &mut [u16]) {
        let (a, b) = (a as usize, b as usize);
        match self.ground {
            Ground::Picture(px) => {
                let at = y as usize * self.layout.space.width as usize;
                copy(&mut row[a..b], &px[at + a..at + b]);
            }
            Ground::Plain(c) => row[a..b].fill(c),
        }
    }

    fn row(&self, y: i32, region: Rect, row: &mut [u16], s: &mut Scratch) {
        let clip = |q: (i32, i32)| (q.0.max(region.x0), q.1.min(region.x1));
        std::mem::swap(&mut s.was, &mut s.runs);
        s.runs.clear();
        for (n, i) in self.items.iter().enumerate().rev() {
            if y >= i.y && y < i.y + i.h {
                s.runs.push((n as u16, i.runs(y)));
            }
        }
        let same = s.x == (region.x0, region.x1) && s.runs == s.was;
        s.x = (region.x0, region.x1);
        if !same {
            s.cover.0.clear();
            s.opaque.0.clear();
            s.pieces.clear();
            for &(n, r) in &s.runs {
                let mut emit = |q: (i32, i32), class| {
                    let (a, b) = clip(q);
                    if a < b {
                        let pieces = &mut s.pieces;
                        s.cover.visible(a, b, |a, b| {
                            pieces.push(Piece {
                                item: n,
                                class,
                                a,
                                b,
                            });
                        });
                    }
                };
                emit(r.soft[0], Class::Soft);
                emit(r.soft[1], Class::Soft);
                emit(r.solid, Class::Solid);
                emit(r.refl, Class::Refl);
                for q in [r.solid, r.refl] {
                    let (a, b) = clip(q);
                    s.cover.add(a, b);
                }
            }
            for p in s.pieces.iter().filter(|p| p.class == Class::Solid) {
                s.opaque.add(p.a, p.b);
            }
        }
        s.opaque
            .visible(region.x0, region.x1, |a, b| self.stand(y, a, b, row));
        let mirror = self.layout.mirror(y);
        for p in s.pieces.iter().filter(|p| p.class != Class::Soft) {
            let d = &mut row[p.a as usize..p.b as usize];
            let item = &self.items[usize::from(p.item)];
            if p.class == Class::Solid {
                item.solid(y, p.a, d);
            } else {
                item.refl(y, p.a, d, mirror, &mut s.spare.0);
            }
        }
        for p in s.pieces.iter().rev().filter(|p| p.class == Class::Soft) {
            let d = &mut row[p.a as usize..p.b as usize];
            self.items[usize::from(p.item)].soft(y, p.a, d);
        }
        for (words, x, top) in &self.words {
            words.draw((*x, *top), y, (region.x0, region.x1), row);
        }
        for r in self.over.iter().filter(|r| y >= r.y0 && y < r.y1) {
            let (a, b) = clip((r.x0, r.x1));
            if a < b {
                self.stand(y, a, b, row);
            }
        }
    }

    /// Draws every region into `page`, with `helper` taking half the rows.
    ///
    /// `show` runs once every row is in place. The helper may then still be
    /// writing a chunk this thread has already drawn, the same pixels again.
    pub fn paint(&self, page: Page, helper: Option<&Helper>, show: impl FnOnce()) {
        let w = self.layout.space.width as usize;
        assert!(w <= WIDEST);
        if let Ground::Picture(px) = self.ground {
            assert!(px.len() >= w * self.band.y1.max(0) as usize);
        }
        for r in &self.regions {
            assert!(r.meet(self.band) == *r, "a region leaves the band");
        }
        let turned = page.turn != Turn::Upright;
        let height = self.band.height().max(0) as usize;
        let chunk = if turned {
            assert!(height.is_multiple_of(TURNED_ROWS as usize));
            TURNED_ROWS as usize
        } else {
            CHUNK.max(height.div_ceil(CHUNKS))
        };
        let count = height.div_ceil(chunk);
        assert!(count <= CHUNKS);
        let next = AtomicUsize::new(0);
        let drawn = [const { AtomicBool::new(false) }; CHUNKS];
        let page = PagePtr(page);
        let work = |again: bool| {
            let page = &page;
            SCRATCH.with(|cell| {
                let mut slot = cell.borrow_mut();
                let s = slot.get_or_insert_with(|| Scratch::new(TURNED_ROWS as usize));
                // The last frame's rows say nothing about this one's.
                s.x = (0, 0);
                s.runs.clear();
                let mut one = |i: usize| {
                    let y = self.band.y0 + (i * chunk) as i32;
                    if turned {
                        self.turned(y, &page.0, s);
                    } else {
                        self.straight(y, chunk as i32, &page.0, s);
                    }
                    drawn[i].store(true, Ordering::Release);
                };
                if again {
                    for (i, done) in drawn[..count].iter().enumerate() {
                        if !done.load(Ordering::Acquire) {
                            one(i);
                        }
                    }
                    return;
                }
                loop {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    if i >= count {
                        return;
                    }
                    one(i);
                }
            });
        };
        let Some(helper) = helper else {
            work(false);
            show();
            return;
        };
        helper.both(&|| work(false), || {
            // Most often the helper is about to finish its last chunk.
            let left = || drawn[..count].iter().any(|d| !d.load(Ordering::Acquire));
            let since = std::time::Instant::now();
            while left() && since.elapsed().as_micros() < 150 {
                std::hint::spin_loop();
            }
            if left() {
                // Something else has its core: draw that chunk here too.
                work(true);
            }
            show();
        });
    }

    fn straight(&self, y0: i32, rows: i32, page: &Page, s: &mut Scratch) {
        let mut line = std::mem::replace(&mut s.lines[0], Line([0; WIDEST]));
        for y in y0..(y0 + rows).min(self.band.y1) {
            for r in self.regions.iter().filter(|r| y >= r.y0 && y < r.y1) {
                self.row(y, *r, &mut line.0, s);
                let (a, b) = (r.x0 as usize, r.x1 as usize);
                // SAFETY: the region lies inside the page.
                unsafe {
                    store(page.ptr.add(y as usize * page.stride + a), &line.0[a..b]);
                };
            }
        }
        s.lines[0] = line;
    }

    /// Sixteen rows become sixteen columns, so each block of eight pixels
    /// along a row leaves as eight whole cache lines.
    fn turned(&self, y0: i32, page: &Page, s: &mut Scratch) {
        let y1 = y0 + TURNED_ROWS;
        let hit = self.regions.iter().filter(|r| r.y0 < y1 && r.y1 > y0);
        let Some((x0, x1)) = hit
            .map(|r| (r.x0, r.x1))
            .reduce(|a, b| (a.0.min(b.0), a.1.max(b.1)))
        else {
            return;
        };
        let (w, h) = (self.layout.space.width, self.layout.space.height);
        let (x0, x1) = (
            (x0 & !7).max(self.band.x0),
            ((x1 + 7) & !7).min(self.band.x1),
        );
        let whole = Rect::new(x0, y0, x1, y1);
        let mut lines = std::mem::take(&mut s.lines);
        for (i, line) in lines.iter_mut().enumerate() {
            self.row(y0 + i as i32, whole, &mut line.0, s);
        }
        // Clockwise, upright row y is page column `h - 1 - y` and x runs
        // down; the other way, column y and x runs up.
        let clockwise = page.turn == Turn::Clockwise;
        let col = if clockwise { h - y1 } else { y0 } as usize;
        let at = |x: i32| if clockwise { x } else { w - 1 - x } as usize * page.stride + col;
        let line = |j: usize| if clockwise { &lines[15 - j] } else { &lines[j] };
        let mut x = x0;
        let mut block = [0u16; 128];
        while x + 8 <= x1 {
            let from = x as usize;
            let rows: [&[u16; 8]; 16] =
                std::array::from_fn(|j| line(j).0[from..from + 8].first_chunk().unwrap_or(&[0; 8]));
            turn(&mut block, &rows);
            for k in 0..8 {
                // SAFETY: these sixteen columns are this chunk's, and `x + k`
                // is inside the band.
                unsafe { put16(page.ptr.add(at(x + k as i32)), &block[k * 16..]) };
            }
            x += 8;
        }
        while x < x1 {
            for j in 0..16 {
                // SAFETY: as above.
                unsafe { put(page.ptr.add(at(x) + j), line(j).0[x as usize]) };
            }
            x += 1;
        }
        s.lines = lines;
    }
}

// ---------------------------------------------------------------- the helper

type Job = *const (dyn Fn() + Sync);

struct Shared {
    job: std::cell::UnsafeCell<Option<Job>>,
    ready: AtomicBool,
    done: AtomicBool,
    quit: AtomicBool,
}
// SAFETY: `job` is written before `ready` is raised and read after, and the
// closure behind it is `Sync` and outlives the read (see `Helper::both`).
unsafe impl Sync for Shared {}
// SAFETY: as above.
unsafe impl Send for Shared {}

/// One extra thread that runs the same closure as the caller.
pub(crate) struct Helper {
    shared: std::sync::Arc<Shared>,
    thread: std::thread::Thread,
}

impl std::fmt::Debug for Helper {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Helper")
    }
}

impl Drop for Helper {
    fn drop(&mut self) {
        self.shared.quit.store(true, Ordering::Release);
        self.thread.unpark();
    }
}

impl Helper {
    /// `settle` runs first on the new thread, to place it. None when the
    /// thread cannot start.
    #[cfg_attr(
        not(feature = "mister"),
        allow(dead_code, reason = "only the presenters split a frame")
    )]
    pub fn new(settle: fn()) -> Option<Self> {
        let shared = std::sync::Arc::new(Shared {
            job: std::cell::UnsafeCell::new(None),
            ready: AtomicBool::new(false),
            done: AtomicBool::new(true),
            quit: AtomicBool::new(false),
        });
        let mine = shared.clone();
        let handle = std::thread::Builder::new()
            .name("showcase".into())
            .spawn(move || {
                settle();
                loop {
                    while !mine.ready.swap(false, Ordering::Acquire) {
                        if mine.quit.load(Ordering::Acquire) {
                            return;
                        }
                        std::thread::park();
                    }
                    // SAFETY: written before `ready`, and not again until
                    // this thread raises `done`.
                    if let Some(job) = unsafe { *mine.job.get() } {
                        // A panic here must not leave the caller waiting; it
                        // draws whatever this thread did not.
                        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                            // SAFETY: the caller keeps the closure alive
                            // until `done`.
                            unsafe { (*job)() };
                        }));
                    }
                    mine.done.store(true, Ordering::Release);
                }
            })
            .ok()?;
        Some(Self {
            shared,
            thread: handle.thread().clone(),
        })
    }

    /// Runs `f` on both threads, then `after` here, then waits for the
    /// helper.
    fn both(&self, f: &(dyn Fn() + Sync), after: impl FnOnce()) {
        /// Waits even when `f` or `after` unwinds: the helper is using it.
        struct Wait<'a>(&'a Shared);
        impl Drop for Wait<'_> {
            fn drop(&mut self) {
                let mut spins = 0;
                while !self.0.done.load(Ordering::Acquire) {
                    spins += 1;
                    if spins < 2000 {
                        std::hint::spin_loop();
                    } else {
                        std::thread::yield_now();
                    }
                }
            }
        }
        self.shared.done.store(false, Ordering::Relaxed);
        // SAFETY: the helper is parked, so only this thread touches the job.
        // The lifetime is dropped from the type but kept by `Wait`.
        unsafe {
            *self.shared.job.get() = Some(std::mem::transmute::<&(dyn Fn() + Sync), Job>(f));
        }
        self.shared.ready.store(true, Ordering::Release);
        self.thread.unpark();
        let wait = Wait(&self.shared);
        f();
        after();
        drop(wait);
    }
}

#[cfg(test)]
mod tests {
    use super::super::art::{self, Picture};
    use super::Item;
    use zaparoo_app::showcase::View;

    /// A name in the bitmap face has ink up to its last column.
    #[test]
    fn an_upright_logo_keeps_its_last_column() {
        let ink = Picture {
            w: 9,
            h: 4,
            px: vec![u32::MAX; 36],
        };
        let logo = art::logo(&ink, 40.0, 20.0);
        // One pixel on screen for each of its own, border included.
        let item = Item::logo(&logo, 20.5, 13.0, 11.0, 6.0, 0.0, 1.0);
        let mut row = [0_u16; 40];
        let (a, b) = item.runs(12).soft[0];
        item.soft(12, a, &mut row[a as usize..b as usize]);
        let drawn: Vec<usize> = (0..40).filter(|x| row[*x] == 0xffff).collect();
        assert_eq!(drawn, (16..25).collect::<Vec<_>>());
    }

    /// Wherever a name stands on the wheel, its samples stay inside it.
    #[test]
    fn a_turning_logo_never_reads_outside_itself() {
        let l = super::super::shelf::tests::style(View::Wheel, 960, 540).layout;
        let width = l.space.width;
        let mut row = vec![0_u16; width as usize];
        // Each of these once had a sample round to just before the logo.
        for (w, h, d) in [
            (180, 64, 2.061_868_2),
            (217, 30, 1.555_072_8),
            (252, 47, 1.550_237_7),
            (103, 31, -1.237_115_3),
        ] {
            let ink = Picture {
                w,
                h,
                px: vec![u32::MAX; w * h],
            };
            let logo = art::logo(&ink, l.logo.0, l.logo.1);
            let (lw, lh) = (logo.w as f32, logo.h as f32);
            let fit = (l.logo.0 / lw).min(l.logo.1 / lh);
            for d in (-300..=300).map(|i| i as f32 / 100.0).chain([d]) {
                let spoke = l.spoke(d);
                let z = fit * spoke.scale;
                let item = Item::logo(&logo, spoke.x, spoke.y, lw * z, lh * z, spoke.angle, 1.0);
                for y in item.y..item.y + item.h {
                    let (a, b) = item.runs(y).soft[0];
                    let (a, b) = (a.clamp(0, width), b.clamp(0, width));
                    if a < b {
                        item.soft(y, a, &mut row[a as usize..b as usize]);
                    }
                }
            }
        }
    }
}
