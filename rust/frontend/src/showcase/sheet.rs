// Zaparoo Frontend
// Copyright (c) 2026 Wizzo Pty Ltd and the Zaparoo Project contributors.
// SPDX-License-Identifier: LicenseRef-PolyForm-Noncommercial-1.0.0

//! The views' text, drawn by Slint on the worker's own thread: Slint keeps
//! one context per thread, so the worker has a window of its own that is
//! never shown. Every script, translation and glyph the frontend has comes
//! out as it does on screen, and no text is laid out on the event loop while
//! covers move.

use super::art::Picture;
use super::raster::Words;
use crate::{GlyphSource, Motion, ShowcaseSheet, Sizing, Theme};
use slint::platform::software_renderer::{
    MinimalSoftwareWindow, PremultipliedRgbaColor, RepaintBufferType,
};
use slint::platform::{Platform, WindowAdapter};
use slint::{ComponentHandle, Global};
use std::rc::Rc;
use zaparoo_app::info_line::InfoLine;
use zaparoo_app::showcase::line_height;

/// What the text looks like: everything the sheet cannot ask the window on
/// screen for.
#[derive(Clone, Debug, PartialEq)]
#[allow(
    clippy::struct_excessive_bools,
    reason = "four separate facts about the output, not one state"
)]
pub(crate) struct Type {
    pub title: i32,
    pub meta: i32,
    pub ink: [u8; 3],
    pub dim: [u8; 3],
    pub crt: bool,
    pub bitmap: bool,
    pub theme_crt: bool,
    pub scene: (f32, f32),
    pub swap_axes: bool,
    pub language: String,
}

struct SheetPlatform {
    window: Rc<MinimalSoftwareWindow>,
    started: std::time::Instant,
}

impl Platform for SheetPlatform {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, slint::PlatformError> {
        Ok(self.window.clone())
    }
    fn duration_since_start(&self) -> std::time::Duration {
        self.started.elapsed()
    }
}

pub(crate) struct Sheet {
    window: Rc<MinimalSoftwareWindow>,
    ui: ShowcaseSheet,
    set: Option<Type>,
    buffer: Vec<PremultipliedRgbaColor>,
}

fn color([r, g, b]: [u8; 3]) -> slint::Color {
    slint::Color::from_rgb_u8(r, g, b)
}

/// The largest text a name fits a box in, on however many lines that takes,
/// by the average width of a letter and with room for lines that wrap early.
fn plate_size(name: &str, w: usize, h: usize) -> i32 {
    let (w, h) = (w as f32, h as f32);
    let letters = name.chars().count().max(1) as f32;
    let word = name.split_whitespace().map(|word| word.chars().count());
    let word = word.max().unwrap_or(1).max(1) as f32;
    let most = (w / (word * 0.62)).min(w / 7.0);
    let size = (1..=6)
        .map(|lines| lines as f32)
        .map(|n| (h / (n * 1.4)).min(n * w * 0.85 / (letters * 0.56)))
        .fold(0.0, f32::max);
    size.min(most).clamp(10.0, 64.0) as i32
}

/// The same for the bitmap face, which only comes out whole at two sizes:
/// the larger one if no word has to break and the lines fit the box.
fn bitmap_plate_size(name: &str, w: usize, h: usize) -> i32 {
    let across = w / 12;
    let (mut lines, mut line) = (1, 0);
    for word in name.split_whitespace() {
        let letters = word.chars().count();
        if letters > across {
            return 8;
        }
        if line > 0 && line + 1 + letters > across {
            lines += 1;
            line = letters;
        } else {
            line += letters + usize::from(line > 0);
        }
    }
    if lines * 16 > h {
        8
    } else {
        16
    }
}

impl Sheet {
    /// The calling thread's sheet. Only for a thread with no Slint of its
    /// own yet.
    pub fn new() -> Result<Self, slint::PlatformError> {
        let window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
        let platform = SheetPlatform {
            window: window.clone(),
            started: std::time::Instant::now(),
        };
        slint::platform::set_platform(Box::new(platform))
            .map_err(|e| slint::PlatformError::Other(format!("text sheet: {e:?}")))?;
        let ui = ShowcaseSheet::new()?;
        crate::fonts::register_embedded_fonts();
        GlyphSource::get(&ui).on_raster(|key, px, tint, pixel_grid| {
            crate::glyphs::render(key.as_str(), px.round().max(0.0) as u32, tint, pixel_grid)
                .unwrap_or_default()
        });
        ui.show()?;
        Ok(Self {
            window,
            ui,
            set: None,
            buffer: Vec::new(),
        })
    }

    fn dress(&mut self, t: &Type) {
        if self.set.as_ref() == Some(t) {
            return;
        }
        if self.set.as_ref().is_none_or(|s| s.language != t.language) {
            crate::apply_language(&t.language);
        }
        let theme = Theme::get(&self.ui);
        theme.set_crt(t.theme_crt);
        theme.set_bitmap_fonts(t.bitmap);
        Motion::get(&self.ui).set_zoom_by_size(true);
        let sizing = Sizing::get(&self.ui);
        sizing.set_crt(t.crt);
        sizing.set_bitmap_fonts(t.bitmap);
        sizing.set_swap_axes(t.swap_axes);
        sizing.set_screen_width(t.scene.0);
        sizing.set_screen_height(t.scene.1);
        self.ui.set_title_height(line_height(t.title) as f32);
        self.ui.set_meta_size(t.meta as f32);
        self.ui.set_meta_height(line_height(t.meta) as f32);
        self.set = Some(t.clone());
    }

    fn draw(&mut self, w: u32, h: u32) -> &[PremultipliedRgbaColor] {
        self.window.set_size(slint::PhysicalSize::new(w, h));
        self.buffer.clear();
        self.buffer
            .resize((w * h) as usize, PremultipliedRgbaColor::default());
        slint::platform::update_timers_and_animations();
        self.window.request_redraw();
        let buffer = &mut self.buffer;
        self.window.draw_if_needed(|renderer| {
            renderer.render(buffer, w as usize);
        });
        &self.buffer
    }

    /// The two lines about a game.
    pub fn caption(&mut self, t: &Type, line: &InfoLine, w: i32, h: i32, centered: bool) -> Words {
        self.dress(t);
        self.ui.set_info(crate::state_types::info_data(line));
        self.ui.set_plate(false);
        self.ui.set_centered(centered);
        self.ui.set_title_size(t.title as f32);
        self.ui.set_meta_top((h - line_height(t.meta)) as f32);
        self.ui.set_ink(color(t.ink));
        self.ui.set_dim_ink(color(t.dim));
        let w = w.max(1) as u32;
        let px: Vec<[u8; 4]> = self
            .draw(w, h.max(1) as u32)
            .iter()
            .map(|p| [p.red, p.green, p.blue, p.alpha])
            .collect();
        Words::new(&px, w as usize)
    }

    /// A name, wrapped in the middle of a clear box, under its icon if it
    /// has one. `listed` is a name among others, which the bitmap face
    /// shows at the details line's size: a short name at the larger one would
    /// outsize the one selected.
    pub fn plate(
        &mut self,
        t: &Type,
        (name, icon): (&str, &str),
        w: usize,
        h: usize,
        ink: [u8; 3],
        listed: bool,
    ) -> Picture {
        self.dress(t);
        self.ui.set_info(crate::state_types::info_data(&InfoLine {
            name: name.to_string(),
            ..InfoLine::default()
        }));
        self.ui.set_plate(true);
        self.ui.set_glyph(icon.into());
        // An icon leaves the name the lower part of the box.
        let left = if icon.is_empty() { h } else { h * 3 / 5 };
        let bitmap = t.crt || t.bitmap;
        let size = if bitmap && listed {
            t.meta
        } else if bitmap {
            bitmap_plate_size(name, w, left).max(t.meta)
        } else {
            plate_size(name, w, left)
        };
        self.ui.set_title_size(size as f32);
        self.ui.set_ink(color(ink));
        let px = self
            .draw(w.max(1) as u32, h.max(1) as u32)
            .iter()
            .map(|p| u32::from_le_bytes([p.red, p.green, p.blue, p.alpha]))
            .collect();
        Picture {
            w: w.max(1),
            h: h.max(1),
            px,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::bitmap_plate_size;

    #[test]
    fn the_bitmap_face_goes_small_before_it_breaks_a_word() {
        // Eight large letters across, two lines of them.
        assert_eq!(bitmap_plate_size("ToeJam & Earl", 100, 40), 16);
        assert_eq!(bitmap_plate_size("Vectorman", 100, 40), 8);
        assert_eq!(bitmap_plate_size("Sonic The Hedgehog", 100, 40), 8);
        assert_eq!(bitmap_plate_size("Homebrew", 100, 12), 8);
    }
}
