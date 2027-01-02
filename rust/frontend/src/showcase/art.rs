// Zaparoo Frontend
// Copyright (c) 2026 Wizzo Pty Ltd and the Zaparoo Project contributors.
// SPDX-License-Identifier: LicenseRef-PolyForm-Noncommercial-1.0.0

//! Pictures made ready for the painter, in whole-number arithmetic: this
//! runs beside a view that is moving. The same resizer shrinks every cover
//! the frontend shows (`resize_rgba`).

use super::pixels::{across, down, factors, pack565, row565, DITHER};
use super::raster::{Cover, Logo, LogoLevel, Persp, Runs, Sprite};
use zaparoo_app::showcase::{Layout, Pose};

/// A picture as `0xAABBGGRR`, colors already multiplied by alpha.
#[derive(Clone, Default, Debug)]
pub(crate) struct Picture {
    pub w: usize,
    pub h: usize,
    pub px: Vec<u32>,
}

impl Picture {
    /// From rows of plain (not premultiplied) RGBA bytes.
    pub fn from_rgba(bytes: &[u8], w: usize, h: usize) -> Self {
        let px = bytes
            .chunks_exact(4)
            .take(w * h)
            .map(|p| {
                let a = u32::from(p[3]);
                if a == 255 {
                    return u32::from_le_bytes([p[0], p[1], p[2], 255]);
                }
                let m = |c: u8| (u32::from(c) * a * 257 + 32768) >> 16;
                a << 24 | m(p[2]) << 16 | m(p[1]) << 8 | m(p[0])
            })
            .collect::<Vec<_>>();
        if px.len() == w * h {
            Self { w, h, px }
        } else {
            Self::default()
        }
    }

    pub fn is_empty(&self) -> bool {
        self.w == 0 || self.h == 0
    }

    /// Whether enough of it is see-through to be a shape of its own, and
    /// not a cover with a soft or rounded edge.
    pub fn is_cut_out(&self) -> bool {
        let clear = self.px.iter().filter(|p| **p >> 24 < 128).count();
        clear * 50 > self.px.len()
    }

    /// A plain card with an edge, for art that is not there.
    pub fn card(w: usize, h: usize, fill: [u8; 3], edge: [u8; 3]) -> Self {
        let (w, h) = (w.max(2), h.max(2));
        let c = |c: [u8; 3]| u32::from_le_bytes([c[0], c[1], c[2], 255]);
        let line = w.min(h) / 60 + 1;
        let px = (0..w * h)
            .map(|i| {
                let (x, y) = (i % w, i / w);
                let near = x.min(w - 1 - x).min(y).min(h - 1 - y);
                c(if near < line { edge } else { fill })
            })
            .collect();
        Self { w, h, px }
    }

    /// `other` laid over the middle of this one.
    pub fn overlay(&mut self, other: &Self) {
        let (ox, oy) = (
            self.w.saturating_sub(other.w) / 2,
            self.h.saturating_sub(other.h) / 2,
        );
        for y in 0..other.h.min(self.h) {
            for x in 0..other.w.min(self.w) {
                let s = other.px[y * other.w + x];
                let d = &mut self.px[(y + oy) * self.w + x + ox];
                let k = 255 - (s >> 24);
                let part = |shift: u32| {
                    let c = (((*d >> shift) & 255) * k + 127) / 255 + ((s >> shift) & 255);
                    c.min(255) << shift
                };
                *d = part(0) | part(8) | part(16) | part(24);
            }
        }
    }
}

/// The size a `w` by `h` picture takes inside a box, never less than two
/// pixels a side.
pub(crate) fn fit(w: usize, h: usize, bw: f32, bh: f32) -> (usize, usize) {
    let k = (bw / w.max(1) as f32).min(bh / h.max(1) as f32);
    (
        ((w as f32 * k).round() as usize).max(2),
        ((h as f32 * k).round() as usize).max(2),
    )
}

/// For each output pixel the first source pixel and `n` weights that add up
/// to 256.
struct Taps {
    n: usize,
    from: Vec<u32>,
    w: Vec<u8>,
}

impl Taps {
    /// `even` rounds the number of weights up, for loops that take two at
    /// once, unless the source has no more pixels to give.
    fn new(src: usize, dst: usize, even: bool) -> Self {
        let k = src as f32 / dst as f32;
        let r = k.max(1.0);
        let n = (2.0 * r).floor() as usize + 1;
        let n = n + usize::from(even && n % 2 == 1);
        let n = n.min(src);
        let (mut from, mut w) = (Vec::with_capacity(dst), Vec::with_capacity(dst * n));
        let mut raw = vec![0f32; n];
        for i in 0..dst {
            let mid = (i as f32 + 0.5) * k - 0.5;
            let a = ((mid - r).floor() as i32 + 1).clamp(0, (src - n) as i32);
            from.push(a as u32);
            let mut sum = 1e-6;
            for (j, v) in raw.iter_mut().enumerate() {
                *v = (1.0 - (a as f32 + j as f32 - mid).abs() / r).max(0.0);
                sum += *v;
            }
            let (mut left, mut big) = (256i32, 0);
            let at = w.len();
            let mut run = 0.0;
            for (j, v) in raw.iter().enumerate() {
                run += v / sum * 256.0;
                let q = if n > 32 {
                    // So many small weights would drift, each rounded alone.
                    (run + 0.5) as i32 - (256 - left)
                } else {
                    (v / sum * 256.0 + 0.5) as i32
                };
                let q = q.clamp(0, 255);
                left -= q;
                w.push(q as u8);
                if raw[j] > raw[big] {
                    big = j;
                }
            }
            // Whatever rounding left over goes where it shows least. A
            // weight of the whole 256 does not fit a byte: 255 and 1.
            let v = i32::from(w[at + big]) + left;
            w[at + big] = v.clamp(0, 255) as u8;
            if v > 255 && n > 1 {
                w[at + if big == 0 { 1 } else { big - 1 }] += (v - 255) as u8;
            }
        }
        Self { n, from, w }
    }
}

/// Scales to `w` by `h`, handing over each finished row in order.
pub(crate) fn scaled(src: &Picture, w: usize, h: usize, mut row: impl FnMut(usize, &[u32])) {
    if src.is_empty() || w == 0 || h == 0 {
        return;
    }
    if src.w == 1 || src.h == 1 {
        // A lone pixel would need a weight of 256, which does not fit a byte.
        let (across, down) = (1 + usize::from(src.w == 1), 1 + usize::from(src.h == 1));
        let line = src.px.iter().flat_map(|p| std::iter::repeat_n(*p, across));
        let line: Vec<u32> = line.collect();
        let twice = Picture {
            w: src.w * across,
            h: src.h * down,
            px: line.repeat(down),
        };
        return scaled_rows(&twice, w, h, &mut row);
    }
    scaled_rows(src, w, h, &mut row);
}

fn scaled_rows(src: &Picture, w: usize, h: usize, row: &mut impl FnMut(usize, &[u32])) {
    let (tx, ty) = (Taps::new(src.w, w, true), Taps::new(src.h, h, false));
    let wide: Vec<u64> =
        tx.w.chunks_exact(2)
            .map(|p| (u64::from(p[0]) * 0x0101_0101) | ((u64::from(p[1]) * 0x0101_0101) << 32))
            .collect();
    let mut mid = vec![0u32; src.w];
    let mut out = vec![0u32; w];
    for y in 0..h {
        let weights = &ty.w[y * ty.n..][..ty.n];
        down(
            &src.px[ty.from[y] as usize * src.w..],
            src.w,
            weights,
            &mut mid,
        );
        across(&mid, &mut out, &tx.from, &tx.w, &wide, tx.n);
        row(y, &out);
    }
}

/// Plain RGBA scaled to `w` by `h`: what every cover the frontend shows is
/// shrunk with. Transparent pixels do not bleed their color into the edges.
pub(crate) fn resize_rgba(rgba: &[u8], sw: u32, sh: u32, w: u32, h: u32) -> Vec<u8> {
    let src = Picture::from_rgba(rgba, sw as usize, sh as usize);
    let mut out = Vec::with_capacity((w * h * 4) as usize);
    scaled(&src, w as usize, h as usize, |_, row| {
        for p in row {
            let [r, g, b, a] = p.to_le_bytes();
            if a == 255 || a == 0 {
                out.extend_from_slice(&[r, g, b, a]);
            } else {
                let k = u32::from(a);
                let un = |c: u8| ((u32::from(c) * 255 + k / 2) / k).min(255) as u8;
                out.extend_from_slice(&[un(r), un(g), un(b), a]);
            }
        }
    });
    out
}

/// An opaque cover at `w` by `h`.
pub(crate) fn cover(src: &Picture, w: usize, h: usize, dim: f32) -> Cover {
    let mut px = vec![0u16; w * h];
    scaled(src, w, h, |y, row| {
        row565(row, &mut px[y * w..][..w], y, dim);
    });
    Cover { w, h, px }
}

/// Hands over the rows of `src` scaled to fill `w` by `h`, cut at the sides
/// that stick out.
fn filled(src: &Picture, w: usize, h: usize, mut row: impl FnMut(usize, &[u32])) {
    let k = (w as f32 / src.w.max(1) as f32).max(h as f32 / src.h.max(1) as f32);
    let (bw, bh) = (
        ((src.w as f32 * k).ceil() as usize).max(w),
        ((src.h as f32 * k).ceil() as usize).max(h),
    );
    let (ox, oy) = ((bw - w) / 2, (bh - h) / 2);
    scaled(src, bw, bh, |y, line| {
        if y >= oy && y < oy + h {
            row(y - oy, &line[ox..ox + w]);
        }
    });
}

/// A cover that fills `w` by `h`, cut at the sides that stick out.
pub(crate) fn filling(src: &Picture, w: usize, h: usize) -> Cover {
    let mut px = vec![0u16; w * h];
    filled(src, w, h, |y, row| {
        row565(row, &mut px[y * w..][..w], y, 1.0);
    });
    Cover { w, h, px }
}

/// The whole cover in the middle of `w` by `h`, over a dark blur of itself.
pub(crate) fn mounted(src: &Picture, w: usize, h: usize) -> Cover {
    /// How many times smaller the picture gets on the way: the blur.
    const COARSE: usize = 32;
    let (cw, ch) = ((w / COARSE).max(2), (h / COARSE).max(2));
    let mut coarse = Picture {
        w: cw,
        h: ch,
        px: Vec::with_capacity(cw * ch),
    };
    filled(src, cw, ch, |_, row| coarse.px.extend_from_slice(row));
    let mut px = vec![0u16; w * h];
    scaled(&coarse, w, h, |y, row| {
        row565(row, &mut px[y * w..][..w], y, 0.4);
    });
    let (fw, fh) = fit(src.w, src.h, w as f32, h as f32);
    let (fw, fh) = (fw.min(w), fh.min(h));
    let (ox, oy) = ((w - fw) / 2, (h - fh) / 2);
    scaled(src, fw, fh, |y, row| {
        row565(row, &mut px[(y + oy) * w + ox..][..fw], y + oy, 1.0);
    });
    Cover { w, h, px }
}

/// A cover turned to `pose` with its reflection, `dim` included, and where
/// its top left corner goes.
pub(crate) fn tilt(src: &Picture, pose: &Pose, dim: f32, l: &Layout) -> (Sprite, i32, i32) {
    const LOW: u32 = 0x00ff_00ff;
    // Positions come out in source pixels: only the size is looked at.
    let size = [Cover {
        w: src.w,
        h: src.h,
        px: Vec::new(),
    }];
    // Worked out as if the screen went on past its edges, so a cover that
    // starts beyond one is whole when it comes in.
    let mut wide = *l;
    let past = (pose.w + pose.xc.abs()) as i32;
    wide.space.width += 2 * past;
    let far = Pose {
        cx: pose.cx + past as f32,
        ..*pose
    };
    let Some(p) = Persp::new(&size, &far, &wide) else {
        return (Sprite::default(), 0, 0);
    };
    let (n, h) = (p.cols.n, p.rows.len());
    // Across first: every screen column averages the source columns it spans.
    let mut mid = vec![0u32; n * src.h];
    let spans: Vec<(usize, usize, u32)> = (0..n)
        .map(|i| {
            let a = p.cols.u[i] as usize / 2;
            let b = if i + 1 < n {
                p.cols.u[i + 1] as usize / 2
            } else {
                a + 1
            };
            let b = b.clamp(a + 1, src.w);
            (a, b, 65536 / (b - a) as u32)
        })
        .collect();
    for (row, out) in src.px.chunks_exact(src.w).zip(mid.chunks_exact_mut(n)) {
        for (o, &(a, b, k)) in out.iter_mut().zip(&spans) {
            let (mut rb, mut g) = (0, 0);
            for p in &row[a..b] {
                rb += p & LOW;
                g += (p >> 8) & 255;
            }
            *o =
                (((rb & 0xffff) * k) >> 16) | ((g * k) >> 16) << 8 | (((rb >> 16) * k) >> 16) << 16;
        }
    }
    let mut out = Sprite {
        w: n,
        h,
        px: vec![0; n * h],
        alpha: vec![32; n * h],
        rows: Vec::with_capacity(h),
    };
    let k = factors(dim);
    let top = (src.h as i32 - 1) << 16;
    for (j, r) in p.rows.iter().enumerate() {
        let y = p.y0 + j as i32;
        let d = DITHER[y as usize & 3];
        let shift = |q: (i32, i32)| {
            if q.1 > q.0 {
                (q.0 - p.x0, q.1 - p.x0)
            } else {
                (0, 0)
            }
        };
        let r = Runs {
            solid: shift(r.solid),
            refl: shift(r.refl),
            soft: r.soft.map(shift),
        };
        let line = &mut out.px[j * n..][..n];
        let mut fill = |q: (i32, i32), step: &[i32], off: &[i32]| {
            for i in q.0 as usize..q.1 as usize {
                let v = (y * step[i] + off[i] - 0x8000).clamp(0, top);
                let (vi, f) = ((v >> 16) as usize, (v as u32 >> 8) & 255);
                let a = mid[vi * n + i];
                let b = mid[(vi + 1).min(src.h - 1) * n + i];
                let lo = (((a & LOW) * (256 - f) + (b & LOW) * f) >> 8) & LOW;
                let g = (((a >> 8) & 255) * (256 - f) + ((b >> 8) & 255) * f) & 0xff00;
                line[i] = pack565(lo | g, k, d[i & 3]);
            }
        };
        fill(r.refl, &p.cols.rstep, &p.cols.roff);
        fill(r.solid, &p.cols.step, &p.cols.off);
        for q in r.soft {
            fill(q, &p.cols.step, &p.cols.off);
        }
        for q in r.soft {
            for i in q.0..q.1 {
                out.alpha[j * n + i as usize] = (p.coverage(p.x0 + i, y) * 32.0) as u8;
            }
        }
        out.rows.push(r);
    }
    let x = p.x0 - past;
    (out, x, p.y0)
}

/// A logo no larger than the box, and a half-size copy.
pub(crate) fn logo(src: &Picture, bw: f32, bh: f32) -> Logo {
    let (fw, fh) = fit(src.w, src.h, bw, bh);
    let (w0, h0) = if fw < src.w { (fw, fh) } else { (src.w, src.h) };
    let (mut w, mut h) = (w0, h0);
    let mut levels = Vec::new();
    while levels.is_empty() || (levels.len() < 2 && w >= 16 && h >= 6) {
        let (lw, lh) = (w + 2, h + 2);
        let mut l = LogoLevel {
            w: lw,
            h: lh,
            px: vec![0; lw * lh],
        };
        scaled(src, w, h, |y, row| {
            l.px[(y + 1) * lw + 1..][..w].copy_from_slice(row);
        });
        levels.push(l);
        w /= 2;
        h /= 2;
    }
    Logo {
        w: w0,
        h: h0,
        whole: false,
        levels,
    }
}

/// The part of a picture that is not clear, for logos with wide margins.
pub(crate) fn trimmed(src: Picture) -> Picture {
    let seen = |p: &u32| p >> 24 > 8;
    let rows: Vec<bool> = src
        .px
        .chunks_exact(src.w.max(1))
        .map(|r| r.iter().any(seen))
        .collect();
    let (Some(y0), Some(y1)) = (rows.iter().position(|r| *r), rows.iter().rposition(|r| *r)) else {
        return src;
    };
    let mut x0 = src.w;
    let mut x1 = 0;
    for row in src.px.chunks_exact(src.w).take(y1 + 1).skip(y0) {
        if let Some(x) = row.iter().position(seen) {
            x0 = x0.min(x);
        }
        if let Some(x) = row.iter().rposition(seen) {
            x1 = x1.max(x + 1);
        }
    }
    if x0 == 0 && x1 == src.w && y0 == 0 && y1 + 1 == src.h {
        return src;
    }
    let px = src
        .px
        .chunks_exact(src.w)
        .take(y1 + 1)
        .skip(y0)
        .flat_map(|r| r[x0..x1].iter().copied())
        .collect();
    Picture {
        w: x1 - x0,
        h: y1 + 1 - y0,
        px,
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::expect_used, reason = "tests should fail fast")]
    use super::*;

    fn photo(w: u32, h: u32, clear: bool) -> image::RgbaImage {
        image::RgbaImage::from_fn(w, h, |x, y| {
            let wave = |k: f32| {
                ((x as f32 / k).sin() * (y as f32 / (k * 1.3)).cos() * 110.0 + 128.0) as u8
            };
            let a = if clear && (x / 9 + y / 7) % 3 == 0 {
                0
            } else {
                255
            };
            image::Rgba([wave(7.0), wave(13.0), wave(23.0), a])
        })
    }

    /// Mean and largest difference per channel, over opaque pixels.
    fn compare(a: &[u8], b: &[u8]) -> (f64, u8) {
        assert_eq!(a.len(), b.len());
        let d = a
            .iter()
            .zip(b)
            .map(|(a, b)| a.abs_diff(*b))
            .collect::<Vec<_>>();
        (
            d.iter().map(|d| f64::from(*d)).sum::<f64>() / d.len() as f64,
            d.iter().copied().max().unwrap_or(0),
        )
    }

    #[test]
    fn a_shrunk_cover_matches_the_image_crate() {
        let src = photo(227, 320, false);
        for (w, h) in [(167, 236), (90, 127), (48, 68), (226, 319), (1, 1)] {
            let ours = resize_rgba(src.as_raw(), 227, 320, w, h);
            let theirs = image::imageops::resize(&src, w, h, image::imageops::FilterType::Triangle);
            let (mean, most) = compare(&ours, theirs.as_raw());
            assert!(mean < 1.0 && most <= 4, "{w}x{h}: mean {mean}, most {most}");
        }
    }

    #[test]
    fn only_art_with_a_shape_of_its_own_is_cut_out() {
        let of = |clear: fn(usize, usize) -> bool| {
            let px = (0..100 * 100)
                .flat_map(|i| [200, 200, 200, if clear(i % 100, i / 100) { 0 } else { 255 }])
                .collect::<Vec<u8>>();
            Picture::from_rgba(&px, 100, 100).is_cut_out()
        };
        let round = |x: usize, y: usize| x.abs_diff(50).pow(2) + y.abs_diff(50).pow(2) > 2500;
        assert!(of(round), "a round icon");
        assert!(!of(|_, _| false), "a cover");
        let notch = |x: usize, y: usize| x.min(99 - x) + y.min(99 - y) < 4;
        assert!(!of(notch), "a cover with soft corners");
    }

    #[test]
    fn a_mounted_cover_is_whole_and_in_the_middle_of_a_darker_blur() {
        let src = Picture::from_rgba(&vec![255; 4 * 60 * 90], 60, 90);
        let out = mounted(&src, 400, 300);
        assert_eq!((out.w, out.h, out.px.len()), (400, 300, 400 * 300));
        // Two thirds as wide as it is tall.
        for y in [0, 150, 299] {
            let row = &out.px[y * 400..][..400];
            assert!(row[101..299].iter().all(|p| *p > 0xf000), "row {y}");
            assert!(row[..99].iter().chain(&row[301..]).all(|p| *p < 0x8000));
        }
    }

    #[test]
    fn clear_pixels_do_not_color_the_edges() {
        let mut src = image::RgbaImage::from_pixel(64, 64, image::Rgba([255, 0, 255, 0]));
        for (x, _, p) in src.enumerate_pixels_mut() {
            if x < 31 {
                *p = image::Rgba([10, 200, 30, 255]);
            }
        }
        let out = resize_rgba(src.as_raw(), 64, 64, 20, 20);
        for p in out.chunks_exact(4).filter(|p| p[3] > 40) {
            assert!(p[0] < 20 && p[1] > 180 && p[2] < 45, "{p:?}");
        }
    }

    #[test]
    fn tiny_covers_keep_every_column_and_stay_opaque() {
        let red = |lit: usize| {
            let px: Vec<u8> = (0..300)
                .flat_map(|i| [if i % 3 == lit { 255 } else { 0 }, 0, 0, 255])
                .collect();
            resize_rgba(&px, 3, 100, 1, 33)[0]
        };
        assert!(red(2) > 0);
        assert_eq!(red(0), red(2));
        for (w, h) in [(1, 100), (100, 1), (1, 1)] {
            let out = resize_rgba(&vec![255; (w * h * 4) as usize], w, h, 60, 60);
            assert!(out.iter().all(|c| *c == 255), "{w}x{h}");
        }
    }

    #[test]
    fn weights_always_add_up() {
        for (src, dst) in [
            (1, 1),
            (2, 5),
            (3, 2),
            (227, 90),
            (320, 320),
            (500, 7),
            (227, 1),
            (320, 1),
            (4000, 3),
            (7, 500),
        ] {
            for even in [false, true] {
                let t = Taps::new(src, dst, even);
                for (i, w) in t.w.chunks_exact(t.n).enumerate() {
                    let sum: u32 = w.iter().map(|w| u32::from(*w)).sum();
                    assert!(sum == 256 || t.n == 1 && sum == 255, "{src}->{dst}: {sum}");
                    assert!(t.from[i] as usize + t.n <= src);
                }
            }
        }
    }

    #[test]
    fn margins_come_off_a_logo() {
        let mut p = Picture {
            w: 10,
            h: 8,
            px: vec![0; 80],
        };
        p.px[3 * 10 + 4] = 0xffff_ffff;
        p.px[5 * 10 + 6] = 0xffff_ffff;
        let t = trimmed(p);
        assert_eq!((t.w, t.h), (3, 3));
        assert_eq!(t.px[0], 0xffff_ffff);
    }
}
