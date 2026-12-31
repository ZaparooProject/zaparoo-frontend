// Zaparoo Frontend
// Copyright (c) 2026 Wizzo Pty Ltd and the Zaparoo Project contributors.
// SPDX-License-Identifier: LicenseRef-PolyForm-Noncommercial-1.0.0

//! What the painter draws for where a view stands now.

use super::raster::{Item, Persp};
use super::shelf::{Art, Part, Shelf};
use zaparoo_app::showcase::{ease, Layout, View, ROW_ZOOM, SIDE_DIM, WHEEL_REACH};

/// How far around the row the shadow and the focus ring go.
fn ring_gap(l: &Layout) -> i32 {
    if l.ring > 2 {
        3
    } else {
        1
    }
}

/// The games on screen, the middle one last.
fn near(pos: f64, far: f32, total: usize) -> Vec<(usize, f32)> {
    if total == 0 {
        return Vec::new();
    }
    let far = f64::from(far);
    let a = (pos - far).ceil().max(0.0) as usize;
    let b = ((pos + far).floor().max(0.0) as usize).min(total - 1);
    let mut v: Vec<(usize, f32)> = (a..=b).map(|i| (i, (i as f64 - pos) as f32)).collect();
    v.sort_by(|a, b| b.1.abs().total_cmp(&a.1.abs()));
    v
}

/// The items of one frame, back to front. `accent` is the focus ring's
/// color, or None without one.
pub(crate) fn items<'a>(
    l: &Layout,
    pos: f64,
    shown: usize,
    panel: f32,
    total: usize,
    shelf: &'a Shelf,
    accent: Option<u16>,
) -> Vec<Item<'a>> {
    match l.space.view {
        View::Row => row(l, pos, total, shelf, accent),
        View::Flow => flow(l, pos, total, shelf),
        View::Wheel => wheel(l, pos, shown, panel, total, shelf),
    }
}

/// Where each cover of the row is: middle and width, by game.
pub(crate) fn row_places(
    l: &Layout,
    pos: f64,
    total: usize,
    shelf: &Shelf,
) -> Vec<(usize, f32, f32)> {
    if total == 0 {
        return Vec::new();
    }
    let i0 = (pos.floor().max(0.0) as usize).min(total - 1);
    let i1 = (i0 + 1).min(total - 1);
    let t = (pos - i0 as f64) as f32;
    // Middles measured from the first cover left of the middle.
    let mid = |i: usize| -> f32 {
        let half = f32::midpoint(shelf.wide(i0), shelf.wide(i));
        match i.cmp(&i0) {
            std::cmp::Ordering::Greater => {
                half + l.gap + (i0 + 1..i).map(|j| shelf.wide(j) + l.gap).sum::<f32>()
            }
            std::cmp::Ordering::Less => {
                -(half + l.gap + (i + 1..i0).map(|j| shelf.wide(j) + l.gap).sum::<f32>())
            }
            std::cmp::Ordering::Equal => 0.0,
        }
    };
    let m = mid(i1) * t;
    let sw = l.space.width as f32;
    // The narrowest covers there can be decide how many to look at.
    let far = l.reach().max(3.0) * 1.6;
    near(pos, far, total)
        .into_iter()
        .map(|(i, _)| (i, l.center() + mid(i) - m, shelf.wide(i)))
        .filter(|(_, x, w)| x + w >= 0.0 && x - w <= sw)
        .collect()
}

fn row<'a>(
    l: &Layout,
    pos: f64,
    total: usize,
    shelf: &'a Shelf,
    accent: Option<u16>,
) -> Vec<Item<'a>> {
    let mut v = Vec::new();
    for (i, x, wide) in row_places(l, pos, total, shelf) {
        let Some(Art::Row { rest, focus }) = shelf.cover(i) else {
            continue;
        };
        let f = (1.0 - (i as f64 - pos).abs() as f32).max(0.0);
        let k = 1.0 + (ROW_ZOOM - 1.0) * f;
        let easing = (wide - rest.w as f32).abs() > 0.4;
        let (w, h) = (
            (wide * k).round() as i32,
            (rest.h as f32 * k).round() as i32,
        );
        let x = (x - w as f32 / 2.0).round() as i32;
        let y = (l.middle - h as f32 / 2.0).round() as i32;
        let up = shelf.rise(i, Part::Cover);
        v.push(Item::shade(x + l.ring + 1, y + l.ring + 3, w, h, 14));
        v.push(if f <= 0.0 && !easing {
            Item::copy(rest, x, y, up)
        } else if f >= 1.0 && !easing {
            Item::copy(focus, x, y, up)
        } else {
            Item::scaled(focus, x, y, w, h, (23 + (9.0 * f) as u32) * up / 32)
        });
        let Some(accent) = accent.filter(|_| f > 0.5) else {
            continue;
        };
        let (q, g) = (l.ring, l.ring + ring_gap(l));
        let (x, y, w, h) = (x - g, y - g, w + 2 * g, h + 2 * g);
        for (x, y, w, h) in [
            (x, y, w, q),
            (x, y + h - q, w, q),
            (x, y + q, q, h - 2 * q),
            (x + w - q, y + q, q, h - 2 * q),
        ] {
            v.push(Item::fill(x, y, w, h, accent));
        }
    }
    v
}

fn flow<'a>(l: &Layout, pos: f64, total: usize, shelf: &'a Shelf) -> Vec<Item<'a>> {
    let mut v = Vec::new();
    for (i, d) in near(pos, l.reach(), total) {
        let Some(Art::Flow { flat, left, right }) = shelf.cover(i) else {
            continue;
        };
        let up = shelf.rise(i, Part::Cover);
        if d.abs() >= 1.0 {
            let past = ((d.abs() - 1.0) * l.step).round() as i32;
            let ((sprite, x, y), dir) = if d < 0.0 { (left, -1) } else { (right, 1) };
            v.push(Item::sprite(sprite, x + dir * past, *y, up));
            continue;
        }
        let pose = l.pose(d, flat[0].w as f32, flat[0].h as f32);
        if let Some(p) = Persp::new(flat, &pose, l) {
            let bright = 1.0 - (1.0 - SIDE_DIM) * ease(d.abs());
            v.push(Item::persp(p, (up as f32 * bright) as u32));
        }
    }
    v
}

fn wheel<'a>(
    l: &Layout,
    pos: f64,
    shown: usize,
    panel: f32,
    total: usize,
    shelf: &'a Shelf,
) -> Vec<Item<'a>> {
    let mut v = Vec::new();
    let q = l.frame;
    let (sx, sy) = (l.shot.x0, l.shot.y0);
    let (sw, sh) = (l.shot.width(), l.shot.height());
    v.push(Item::shade(sx - q, sy - q, sw + 2 * q, sh + 2 * q, 19));
    if let Some(shot) = shelf.shot(shown) {
        v.push(Item::copy(shot, sx, sy, shelf.rise(shown, Part::Shot)));
    }
    if let Some(Art::Small(small)) = shelf.cover(shown) {
        if small.w > 0 {
            let (bw, bh) = (small.w as i32, small.h as i32);
            // Slides in from beyond the edge once its game is the one shown.
            let away = -1.5 * bw as f32;
            let x = (away + (l.small_left - away) * panel).round() as i32;
            let y = l.small_bottom - bh;
            v.push(Item::shade(x + q + 1, y + q + 2, bw, bh, 16));
            v.push(Item::copy(small, x, y, shelf.rise(shown, Part::Cover)));
        }
    }
    let strip = l.moving;
    for (i, d) in near(pos, WHEEL_REACH, total) {
        let Some(logo) = shelf.logo(i) else {
            continue;
        };
        let spoke = l.spoke(d);
        let alpha = spoke.alpha * shelf.rise(i, Part::Logo) as f32 / 32.0;
        let mut item = if logo.whole {
            // Its border included, so one of its pixels is one on screen.
            let (w, h) = ((logo.w + 2) as f32, (logo.h + 2) as f32);
            let whole = |middle: f32, size: f32| (middle - size / 2.0).round() + size / 2.0;
            Item::logo(logo, whole(spoke.x, w), whole(spoke.y, h), w, h, 0.0, alpha)
        } else {
            let (w, h) = (logo.w as f32, logo.h as f32);
            let z = (l.logo.0 / w).min(l.logo.1 / h) * spoke.scale;
            Item::logo(logo, spoke.x, spoke.y, w * z, h * z, spoke.angle, alpha)
        };
        // Kept to the part of the screen the wheel redraws.
        let (y0, y1) = (item.y.max(strip.y0), (item.y + item.h).min(strip.y1));
        if y1 > y0 {
            (item.y, item.h) = (y0, y1 - y0);
            v.push(item);
        }
    }
    v
}

/// The game drawn at a point, if any.
pub(crate) fn hit(
    l: &Layout,
    pos: f64,
    shown: usize,
    total: usize,
    shelf: &Shelf,
    x: f32,
    y: f32,
) -> Option<usize> {
    match l.space.view {
        View::Row => {
            let h = l.cover.1 * ROW_ZOOM / 2.0;
            let half = l.gap / 2.0;
            row_places(l, pos, total, shelf)
                .into_iter()
                .filter(|_| (y - l.middle).abs() <= h)
                .find(|(_, cx, w)| (x - cx).abs() <= w / 2.0 + half)
                .map(|v| v.0)
        }
        View::Flow => {
            if y < l.floor - l.cover.1 || y > l.floor {
                return None;
            }
            // Nearest the middle first: those stand in front.
            near(pos, l.reach(), total)
                .into_iter()
                .rev()
                .find(|&(i, d)| {
                    let w = match shelf.cover(i) {
                        Some(Art::Flow { flat, .. }) => flat[0].w as f32,
                        _ => l.cover.1 * 0.72,
                    };
                    let cx = l.center()
                        + d.signum() * (d.abs().min(1.0) * w * 0.6)
                        + d.signum() * (d.abs() - 1.0).max(0.0) * l.step;
                    let half = if d.abs() < 0.5 { w / 2.0 } else { w / 4.0 };
                    (x - cx).abs() <= half.max(l.step / 2.0)
                })
                .map(|v| v.0)
        }
        View::Wheel => {
            if l.panel.contains(x as i32, y as i32) {
                return (shown < total).then_some(shown);
            }
            near(pos, WHEEL_REACH, total)
                .into_iter()
                .rev()
                .find(|&(_, d)| {
                    let s = l.spoke(d);
                    (x - s.x).abs() <= l.logo.0 * s.scale / 2.0
                        && (y - s.y).abs() <= l.logo.1 * s.scale / 2.0
                })
                .map(|v| v.0)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_middle_game_is_drawn_last() {
        let v = near(5.2, 2.0, 100);
        assert_eq!(v.first().map(|v| v.0), Some(7));
        assert_eq!(v.last().map(|v| v.0), Some(5));
        assert!(near(0.0, 3.0, 0).is_empty());
        assert_eq!(near(0.0, 3.0, 2).len(), 2);
    }
}
