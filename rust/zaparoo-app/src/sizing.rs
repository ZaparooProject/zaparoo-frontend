// Zaparoo Frontend
// Copyright (c) 2026 Wizzo Pty Ltd and the Zaparoo Project contributors.
// SPDX-License-Identifier: LicenseRef-PolyForm-Noncommercial-1.0.0
//
// Resolution-agnostic sizing: every sizing rule with a table or a loop in
// it. The one-line percentage helpers live in the view as pure functions on
// the `Sizing` global in `rust/frontend/ui/theme.slint` (`pct-h`, `pct-w`,
// `font-size`, `stroke`); everything here is what those helpers feed into.
// Derived values cross the boundary as plain properties, pushed into that
// same global by `rust/frontend/src/sizing.rs`.
//
// The legacy tables are pinned by `tests/fixtures/sizing_golden.txt`: 192
// cases captured from the retired Qt build and frozen as ground truth. The
// Nova-specific tier is pinned separately by `nova_1280x960_golden.txt`.
//
// The rounding helper matters. That fixture was produced by JavaScript,
// whose `Math.round` rounds half towards +infinity
// (`Math.round(-2.5) === -2`), while Rust's `f64::round` rounds half away
// from zero (`(-2.5f64).round() == -3.0`). Every rounding in this module
// goes through `js_round` so the two agree on the negative halves that
// `center()`-style arithmetic can produce.

/// JavaScript `Math.round`: half rounds towards positive infinity.
fn js_round(value: f64) -> f64 {
    (value + 0.5).floor()
}

/// Discrete logical-resolution tier. Shape and type hierarchy key off this
/// rather than off raw pixels, so a 240p CRT and a 240p digital scene get the
/// same silhouette.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tier {
    T240,
    T480,
    T540,
    T720,
    T960,
    T1080,
}

/// How far a focused grid tile grows, in percent, where it grows at all.
pub const FOCUS_ZOOM_PERCENT: f32 = 104.0;

/// The focus zoom for a scene, in percent; 100 is no growth. The 240p tier
/// has none: a tile there grows by a pixel or two, which reads as a jitter
/// and not as a zoom. `disabled` is the `zoom` name of the `ZAPAROO_MOTION`
/// test switch.
pub fn focus_zoom_percent(tier: Tier, disabled: bool) -> f32 {
    if disabled || tier == Tier::T240 {
        100.0
    } else {
        FOCUS_ZOOM_PERCENT
    }
}

impl Tier {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::T240 => "240",
            Self::T480 => "480",
            Self::T540 => "540",
            Self::T720 => "720",
            Self::T960 => "960",
            Self::T1080 => "1080",
        }
    }

    fn from_resolution_height(height: i32) -> Self {
        if height >= 900 {
            Self::T1080
        } else if height >= 660 {
            Self::T720
        } else if height >= 520 {
            Self::T540
        } else if height >= 400 {
            Self::T480
        } else {
            Self::T240
        }
    }

    /// True for every tier except 240. At 240p the radii are a deliberate
    /// one-pixel corner cut, and coverage antialiasing only softens the
    /// neighbouring pixels without adding shape information.
    fn corner_antialiasing(self) -> bool {
        self != Self::T240
    }

    fn radius_md(self) -> i32 {
        match self {
            Self::T1080 => 8,
            Self::T960 => 7,
            Self::T720 => 6,
            Self::T540 => 4,
            Self::T480 => 3,
            Self::T240 => 2,
        }
    }

    /// Six semantic text sizes per tier, largest first, so adjacent roles
    /// never collapse into each other at 240p/480p/540p.
    fn font_ladder(self) -> [i32; 6] {
        match self {
            Self::T1080 => [43, 35, 31, 28, 26, 24],
            Self::T960 => [38, 31, 28, 25, 23, 21],
            Self::T720 => [29, 23, 21, 19, 17, 16],
            Self::T540 => [24, 20, 18, 17, 15, 14],
            Self::T480 => [22, 18, 17, 16, 14, 13],
            Self::T240 => [14, 12, 11, 10, 9, 8],
        }
    }
}

/// Whether the frontend is presenting on a handheld. Changes page density,
/// never persisted Hub order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum InterfaceProfile {
    #[default]
    Standard,
    Handheld,
}

impl InterfaceProfile {
    /// Resolve the `interfaceProfile` setting. `handheld` pins the dense
    /// profile and `standard` pins the roomy one; `device` defers to the
    /// hardware, which is the only thing `device_is_handheld` answers.
    /// Any other value, an empty one included, resolves to standard.
    pub fn resolve(name: &str, device_is_handheld: bool) -> Self {
        match name {
            "handheld" => Self::Handheld,
            "device" if device_is_handheld => Self::Handheld,
            _ => Self::Standard,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Standard => "standard",
            Self::Handheld => "handheld",
        }
    }
}

/// How big a grid's tiles are, and so how many a page holds: one setting for
/// the Hub (Settings > Appearance, `hub_grid_shape`) and one for the system and
/// game grids (Settings > Browsing, `sized_grid_shape`). The choice is a page
/// shape per scene, never a tile dimension, so every size stays on whole pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TileSize {
    Small,
    #[default]
    Medium,
    Large,
}

impl TileSize {
    /// The `hub_tile_size` setting; anything unknown reads as medium.
    pub fn from_token(token: &str) -> Self {
        match token {
            "small" => Self::Small,
            "large" => Self::Large,
            _ => Self::Medium,
        }
    }

    pub fn token(self) -> &'static str {
        match self {
            Self::Small => "small",
            Self::Medium => "medium",
            Self::Large => "large",
        }
    }
}

/// A bottom margin from the layout tables, which reserves the help bar's
/// 6% of the height, less that share while the bar is hidden.
pub fn less_hidden_bar(inputs: &Inputs, derived: &Derived, margin: i32) -> i32 {
    margin - (inputs.pct_h(6.0) - derived.help_bar_band)
}

/// Everything the sizing rules read. `screen_width` and `screen_height` are
/// the *scene's* logical dimensions, so they already have the CRT safe-area
/// inset removed and the axes swapped in a rotated layout.
#[derive(Debug, Clone, Copy, PartialEq)]
#[allow(
    clippy::struct_excessive_bools,
    reason = "one independent flag per scene condition the rules read"
)]
pub struct Inputs {
    pub screen_width: f64,
    pub screen_height: f64,
    /// Rendering path, not a geometry tier: a CRT scene exposes the
    /// action-safe canvas after 5% has been trimmed from each edge.
    pub crt_native_path: bool,
    /// The user's room above and below a CRT scene, in 240-line pixels
    /// (`zaparoo_core::config::CrtMargins`), already taken off the scene.
    pub crt_margin_v: i32,
    /// The 6x8 bitmap face is in use, so type quantizes to 8 or 16 px.
    pub bitmap_type: bool,
    /// Rotated (TATE) layout: percentage helpers read the other axis.
    pub swap_percentage_axes: bool,
    pub interface_profile: InterfaceProfile,
    /// The help entries on screen do not fit one row, so the 240p help bar
    /// takes its two-row height. Measured by the view from the entries'
    /// width against the bar's safe width, never from the bar's height, so
    /// the answer cannot depend on what it changes. Larger tiers ignore it.
    pub help_bar_two_rows: bool,
    /// The Menu chip row is turned on (Settings > Appearance). Off, every
    /// tier lays out as 240p does for it: no band, and the Menu button
    /// opens the Menu list.
    pub menu_row: bool,
    /// The help bar is shown (Settings > Appearance). Off, it takes no
    /// height and every screen spends the room on content.
    pub help_bar: bool,
    /// The Hub tile size setting (Settings > Appearance).
    pub hub_tile_size: TileSize,
    /// The grid tile size setting (Settings > Browsing).
    pub grid_tile_size: TileSize,
}

impl Default for Inputs {
    /// Matches the defaults the golden fixture was captured against
    /// (`tests/fixtures/sizing_golden.txt`).
    fn default() -> Self {
        Self {
            screen_width: 640.0,
            screen_height: 480.0,
            crt_native_path: false,
            crt_margin_v: 0,
            bitmap_type: false,
            swap_percentage_axes: false,
            interface_profile: InterfaceProfile::Standard,
            help_bar_two_rows: false,
            menu_row: true,
            help_bar: true,
            hub_tile_size: TileSize::Medium,
            grid_tile_size: TileSize::Medium,
        }
    }
}

impl Inputs {
    /// Percentage of the height axis, in whole pixels.
    pub fn pct_h(&self, percent: f64) -> i32 {
        let axis = if self.swap_percentage_axes {
            self.screen_width
        } else {
            self.screen_height
        };
        js_round(axis * percent / 100.0) as i32
    }

    /// Percentage of the width axis, in whole pixels.
    pub fn pct_w(&self, percent: f64) -> i32 {
        let axis = if self.swap_percentage_axes {
            self.screen_height
        } else {
            self.screen_width
        };
        js_round(axis * percent / 100.0) as i32
    }

    /// Percentage of the shorter axis, for insets that have to measure
    /// the same on both of them. Deriving a card's sides from the width
    /// and its ends from the height puts 26px beside 14px on a 16:9
    /// screen, which reads as a mistake rather than as a margin. See
    /// `docs/style.md` -> "Square insets".
    pub fn pct_min(&self, percent: f64) -> i32 {
        self.pct_h(percent).min(self.pct_w(percent))
    }

    /// At least one physical pixel, so a hairline never rounds away.
    fn stroke(&self, percent: f64) -> i32 {
        self.pct_h(percent).max(1)
    }

    /// In TATE the scene dimensions are swapped, so read the original
    /// framebuffer's height axis rather than promoting a 720p portrait scene
    /// into the 1080 tier.
    pub fn effective_height(&self) -> i32 {
        let value = if self.swap_percentage_axes {
            self.screen_width
        } else {
            self.screen_height
        };
        value as i32
    }

    /// The framebuffer's resolution axis, recovered from a CRT scene's
    /// action-safe canvas. Keyed off the rendering path so a future 540p or
    /// 720p CRT mode is not demoted into a lower tier by the safe-area trim.
    /// The user's margin is put back first, or it could move the scene to
    /// another tier.
    pub fn resolution_height(&self) -> i32 {
        let effective = self.effective_height();
        if self.crt_native_path {
            // A 480-line scene is at least 384 tall and a 288-line one at most
            // 288; 480 lines draw each margin pixel twice.
            let unit = if effective >= 320 { 2 } else { 1 };
            let tuned = effective + 2 * unit * self.crt_margin_v;
            js_round(f64::from(tuned) / 0.9) as i32
        } else {
            effective
        }
    }

    pub fn tier(&self) -> Tier {
        if !self.crt_native_path {
            let (width, height) = if self.swap_percentage_axes {
                (self.screen_height, self.screen_width)
            } else {
                (self.screen_width, self.screen_height)
            };
            if (width - 1280.0).abs() <= 2.0 && (height - 960.0).abs() <= 2.0 {
                return Tier::T960;
            }
        }
        Tier::from_resolution_height(self.resolution_height())
    }

    /// 480i: a CRT scene above the 240p tier, set in the bitmap face. Its
    /// lines are half as high as 240p's, so it needs type twice as tall, which
    /// leaves it no more room for words than 240p has.
    pub fn interlaced_crt(&self) -> bool {
        self.crt_native_path && self.bitmap_type && self.tier() == Tier::T480
    }

    pub fn handheld(&self) -> bool {
        self.interface_profile == InterfaceProfile::Handheld
    }

    /// Minimum 8 px to stay legible at 240p. The bitmap face only has two
    /// usable sizes, so it snaps rather than scaling.
    pub fn font_size(&self, percent: f64) -> i32 {
        let size = self.pct_h(percent).max(8);
        if !self.bitmap_type {
            return size;
        }
        if size < 12 && !self.interlaced_crt() {
            8
        } else {
            16
        }
    }

    fn font_role(&self, role: usize, bitmap_percent: f64) -> i32 {
        if self.bitmap_type {
            self.font_size(bitmap_percent)
        } else {
            self.tier().font_ladder()[role]
        }
    }
}

/// A page's cell count.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GridShape {
    pub columns: i32,
    pub rows: i32,
}

impl GridShape {
    fn new(columns: i32, rows: i32) -> Self {
        Self { columns, rows }
    }

    /// Transposed in a rotated layout, so a page keeps its cell count.
    fn oriented(self, swap: bool) -> Self {
        if swap {
            Self::new(self.rows, self.columns)
        } else {
            self
        }
    }
}

/// Bounds the adaptive scorer works inside. Systems and games solve the same
/// viewport-fit problem, so the shared limits live in one place and each
/// surface overrides only what is materially different.
#[derive(Debug, Clone, Copy)]
struct GridConfig {
    min_cell_width: f64,
    min_cell_height: f64,
    preferred_page_size: f64,
    min_columns: i32,
    max_columns: i32,
    min_rows: i32,
    max_rows: i32,
    target_aspect: f64,
}

fn systems_grid_config(inputs: &Inputs) -> GridConfig {
    let crt = inputs.crt_native_path;
    GridConfig {
        min_cell_width: if crt { 72.0 } else { 160.0 },
        min_cell_height: if crt { 72.0 } else { 140.0 },
        preferred_page_size: if crt { 9.0 } else { 12.0 },
        min_columns: 2,
        max_columns: if crt { 3 } else { 5 },
        min_rows: 2,
        max_rows: if crt { 3 } else { 5 },
        // System logos are squarer than box art, so they target a slightly
        // wider cell while keeping the same preferred page size.
        target_aspect: 1.25,
    }
}

fn games_grid_config(inputs: &Inputs) -> GridConfig {
    let crt = inputs.crt_native_path;
    GridConfig {
        min_cell_width: if crt { 72.0 } else { 160.0 },
        // A 1080p MiSTer output renders through a 960x540 framebuffer. At that
        // logical height 31.5% resolves to 170 px, which preserves the normal
        // five-column two-row page instead of falling back to 2x2.
        min_cell_height: if crt {
            96.0
        } else {
            f64::from(inputs.pct_h(31.5))
        },
        preferred_page_size: if crt { 6.0 } else { 10.0 },
        min_columns: 2,
        max_columns: if crt { 3 } else { 5 },
        min_rows: 2,
        max_rows: if crt { 3 } else { 5 },
        target_aspect: if crt { 0.78 } else { 0.71 },
    }
}

/// Pick the (columns, rows) whose cell aspect best matches the target while
/// staying above the minimum readable cell size, with a small penalty for
/// straying from the preferred page size.
fn select_grid_shape(viewport_width: f64, viewport_height: f64, options: &GridConfig) -> GridShape {
    let safe_width = viewport_width.max(1.0);
    let safe_height = viewport_height.max(1.0);
    let mut best = GridShape::new(options.min_columns, options.min_rows);
    let mut best_score = f64::MAX;

    for columns in options.min_columns..=options.max_columns {
        let cell_width = safe_width / f64::from(columns);
        if cell_width < options.min_cell_width {
            continue;
        }
        for rows in options.min_rows..=options.max_rows {
            let cell_height = safe_height / f64::from(rows);
            if cell_height < options.min_cell_height {
                continue;
            }
            let aspect = cell_width / cell_height;
            let aspect_error = (aspect / options.target_aspect).ln().abs();
            let page_penalty =
                (f64::from(columns * rows) - options.preferred_page_size).abs() * 0.04;
            let score = aspect_error + page_penalty;
            if score < best_score {
                best_score = score;
                best = GridShape::new(columns, rows);
            }
        }
    }

    best
}

/// Which browse surface a grid shape is being resolved for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GridKind {
    Systems,
    Games,
}

impl GridKind {
    /// Parses the `"systems"` / `"games"` names a caller passes by string.
    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "systems" => Some(Self::Systems),
            "games" => Some(Self::Games),
            _ => None,
        }
    }
}

/// The scene matches a common framebuffer size, within a two-pixel tolerance.
/// Those sizes have hand-declared page geometry rather than a scored fit.
fn common_digital_scene(inputs: &Inputs) -> Option<Tier> {
    let (width, height) = if inputs.swap_percentage_axes {
        (inputs.screen_height, inputs.screen_width)
    } else {
        (inputs.screen_width, inputs.screen_height)
    };
    let close = |actual: f64, expected: f64| (actual - expected).abs() <= 2.0;
    let matches = |w: f64, h: f64| close(width, w) && close(height, h);

    if matches(320.0, 240.0) {
        Some(Tier::T240)
    } else if matches(640.0, 480.0) {
        Some(Tier::T480)
    } else if matches(960.0, 540.0) {
        Some(Tier::T540)
    } else if matches(1280.0, 720.0) || matches(1366.0, 768.0) {
        Some(Tier::T720)
    } else if matches(1280.0, 960.0) {
        Some(Tier::T960)
    } else if matches(1920.0, 1080.0) {
        Some(Tier::T1080)
    } else {
        None
    }
}

/// Hand-declared page geometry for CRT and for the common framebuffer sizes.
/// `None` means "no declared shape, run the adaptive scorer".
pub fn declared_grid_shape(inputs: &Inputs, kind: GridKind) -> Option<GridShape> {
    let swap = inputs.swap_percentage_axes;

    if inputs.crt_native_path {
        return Some(match kind {
            GridKind::Systems => GridShape::new(3, 3).oriented(swap),
            GridKind::Games => GridShape::new(3, 2).oriented(swap),
        });
    }

    let common = common_digital_scene(inputs)?;
    let shape = match (kind, common) {
        (GridKind::Systems, Tier::T240) => GridShape::new(2, 2),
        (GridKind::Systems, Tier::T480) => GridShape::new(3, 3),
        (GridKind::Systems, _) => GridShape::new(4, 3),
        (GridKind::Games, Tier::T240) => GridShape::new(3, 2),
        (GridKind::Games, Tier::T480) => GridShape::new(4, 2),
        (GridKind::Games, _) => GridShape::new(5, 2),
    };
    Some(shape.oriented(swap))
}

/// The page shape of a grid at the scene's tile size, given its medium page:
/// a fixed table per scene class for small and large, like the Hub's.
///
/// A games tile pays for its name band in height, so box art is bounded by
/// the rows: a third row would halve it, and only a single one makes it
/// bigger. The small size therefore adds columns, and as few as keep a
/// landscape box, which the column width bounds, readable. System tiles have
/// no band and their logos are wide, so they change on both axes.
///
/// A window taller than it is wide takes the rotated shapes, whether or not
/// the scene is a rotated one.
///
/// The medium page of an uncommon window is scored to fit it, and can already
/// hold as many tiles as the table's small page, or as few as its large one.
/// There the size steps away from medium instead, so it never goes the wrong
/// way.
fn sized_grid_shape(inputs: &Inputs, kind: GridKind, medium: GridShape) -> GridShape {
    let tier = inputs.tier();
    let portrait = inputs.screen_height > inputs.screen_width;
    let shape = ScreenShape::of(&Inputs {
        swap_percentage_axes: portrait,
        ..*inputs
    });
    let narrow = shape == ScreenShape::Narrow;
    // Every CRT mode declares one medium page whatever its tier.
    let low = inputs.crt_native_path || tier == Tier::T240;
    let [small, large] = match (kind, portrait) {
        (GridKind::Games, false) if low => [(5, 2), (3, 1)],
        (GridKind::Games, false) => match shape {
            _ if tier == Tier::T480 => [(5, 2), (3, 1)],
            ScreenShape::Narrow => [(6, 2), (3, 1)],
            ScreenShape::Wide | ScreenShape::Medium => [(7, 2), (4, 1)],
        },
        (GridKind::Games, true) if low => [(3, 3), (2, 2)],
        (GridKind::Games, true) => match shape {
            _ if tier == Tier::T480 => [(4, 4), (2, 2)],
            // An upright window's medium page is 3x3 already.
            ScreenShape::Wide if inputs.swap_percentage_axes => [(4, 5), (3, 3)],
            // Its medium page is already five rows.
            _ if tier == Tier::T960 => [(4, 5), (2, 2)],
            _ => [(4, 4), (2, 2)],
        },
        // A digital 240p page is 2x2 at medium, and nothing makes its logos
        // bigger: they already fill the height of two rows.
        (GridKind::Systems, false) if low && !inputs.crt_native_path => [(3, 3), (2, 2)],
        (GridKind::Systems, false) if low => [(4, 4), (2, 2)],
        // Three columns at medium, where three again would widen nothing.
        (GridKind::Systems, false) if narrow && tier != Tier::T960 => [(4, 4), (2, 2)],
        (GridKind::Systems, false) => [(5, 4), (3, 2)],
        (GridKind::Systems, true) if low => [(3, 4), (1, 3)],
        (GridKind::Systems, true) if narrow => [(3, 5), (1, 3)],
        (GridKind::Systems, true) => [(3, 5), (1, 4)],
    };
    match inputs.grid_tile_size {
        TileSize::Small => {
            GridShape::new(small.0.max(medium.columns + 1), small.1.max(medium.rows))
        }
        TileSize::Medium => medium,
        TileSize::Large => {
            let fewer = large.0 * large.1 < medium.columns * medium.rows;
            if portrait && fewer {
                return GridShape::new(large.0, large.1);
            }
            let shape = GridShape::new(large.0.min(medium.columns), large.1.min(medium.rows));
            if shape == medium && medium.rows > 2 {
                GridShape::new(medium.columns, medium.rows - 1)
            } else {
                shape
            }
        }
    }
}

/// Games page shape for a viewport. Comes from the logical viewport rather
/// than from height-only breakpoints, so rotating the scene changes how many
/// tiles fit without stretching the cards into a different shape.
pub fn games_grid_shape(inputs: &Inputs, viewport_width: f64, viewport_height: f64) -> GridShape {
    let medium = declared_grid_shape(inputs, GridKind::Games).unwrap_or_else(|| {
        select_grid_shape(viewport_width, viewport_height, &games_grid_config(inputs))
    });
    sized_grid_shape(inputs, GridKind::Games, medium)
}

/// Systems page shape for a viewport. System logos need more vertical capacity
/// than the compact 240p landscape grid provides, so both rotated layouts use
/// a fixed 2x3 page at the medium size.
pub fn systems_grid_shape(inputs: &Inputs, viewport_width: f64, viewport_height: f64) -> GridShape {
    let medium = if inputs.swap_percentage_axes {
        GridShape::new(2, 3)
    } else {
        declared_grid_shape(inputs, GridKind::Systems).unwrap_or_else(|| {
            select_grid_shape(
                viewport_width,
                viewport_height,
                &systems_grid_config(inputs),
            )
        })
    };
    sized_grid_shape(inputs, GridKind::Systems, medium)
}

/// Hub page shape. Deliberately a fixed table per scene class and tile size
/// rather than the adaptive scorer Systems and Games use: a hand-arranged Hub
/// layout must not reflow with every step of a resize, only when the scene
/// changes class or the user picks another size. Pagination is the intended
/// overflow path.
///
/// Tiles are square and the row count decides their size, so the columns are
/// what fills the width: each class takes as many as fit at about the tile
/// its rows allow. A class is the tier and the shape of the output, 16:9,
/// 16:10 or 4:3 (`ScreenShape`), and whether it is rotated.
///
/// The size changes page density, not persisted order: the same linear Hub
/// slots reflow into the new shape.
pub fn hub_grid_shape(inputs: &Inputs) -> GridShape {
    let shape = ScreenShape::of(inputs);
    let rotated = inputs.swap_percentage_axes;
    // Small, medium, large.
    let [small, medium, large] = match (inputs.tier(), rotated) {
        (Tier::T240 | Tier::T480, false) => [(6, 4), (5, 3), (4, 2)],
        // Six fit at the tile three rows allow; five left a sixth of the
        // width empty either side.
        (Tier::T960, false) => [(6, 4), (6, 3), (4, 2)],
        // Tiles stretch to fill both axes here, so a rotated page is the
        // same table on its side.
        (Tier::T240, true) => [(4, 6), (3, 5), (2, 4)],
        (tier, true) => match shape {
            ScreenShape::Wide => [(6, 9), (4, 6), (3, 4)],
            ScreenShape::Medium => [(6, 7), (4, 5), (3, 4)],
            // Five columns are too small to read at 480p.
            ScreenShape::Narrow if tier == Tier::T480 => [(6, 6), (4, 4), (3, 3)],
            ScreenShape::Narrow => [(6, 6), (5, 5), (4, 4)],
        },
        (_, false) => match shape {
            ScreenShape::Wide => [(11, 4), (8, 3), (5, 2)],
            ScreenShape::Medium => [(10, 4), (7, 3), (5, 2)],
            ScreenShape::Narrow => [(9, 4), (7, 3), (5, 2)],
        },
    };
    let (columns, rows) = match inputs.hub_tile_size {
        TileSize::Small => small,
        TileSize::Medium => medium,
        TileSize::Large => large,
    };
    GridShape::new(columns, rows)
}

/// How wide an output is for its height, held level.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ScreenShape {
    /// 16:9 and wider.
    Wide,
    /// 16:10 and 3:2.
    Medium,
    /// 4:3 and squarer.
    Narrow,
}

impl ScreenShape {
    fn of(inputs: &Inputs) -> Self {
        // 720x480 less the tuned safe area. The user's margins trim one axis
        // more than the other, and must not reflow the page.
        if inputs.interlaced_crt() {
            return Self::Medium;
        }
        let (width, height) = if inputs.swap_percentage_axes {
            (inputs.screen_height, inputs.screen_width)
        } else {
            (inputs.screen_width, inputs.screen_height)
        };
        let aspect = width / height.max(1.0);
        if aspect >= 1.7 {
            Self::Wide
        } else if aspect >= 1.45 {
            Self::Medium
        } else {
            Self::Narrow
        }
    }
}

/// Cover decode tiers, mirroring Core's resize ladder. A cover's source size
/// must be one of these so the decoded texture matches the WebP Core delivers
/// with no resample, and so small resolution wobble does not move the tier.
pub fn snap_cover_tier(px: f64) -> i32 {
    if px <= 128.0 {
        128
    } else if px <= 256.0 {
        256
    } else if px <= 512.0 {
        512
    } else {
        768
    }
}

/// Header-logo asset ladder (`resources/images/logo/logo-<variant>-<w>.png`).
/// Pre-sized rungs so the header decodes close to its painted width instead of
/// bilinearly downscaling the 600 px master at paint time.
pub fn snap_logo_width(px: f64) -> i32 {
    if px <= 96.0 {
        96
    } else if px <= 144.0 {
        144
    } else if px <= 192.0 {
        192
    } else if px <= 256.0 {
        256
    } else if px <= 384.0 {
        384
    } else {
        600
    }
}

/// Largest cover tier not wider than the viewport itself. A decode wider than
/// the scene can only ever be shown downscaled, so requesting it wastes
/// resample time and decoded-cache bytes.
pub fn max_expressible_cover_tier(viewport_width: f64) -> i32 {
    if viewport_width >= 768.0 {
        768
    } else if viewport_width >= 512.0 {
        512
    } else if viewport_width >= 256.0 {
        256
    } else {
        128
    }
}

/// Raw painted height of a games-grid cover in caption mode: the raised face
/// height minus top padding and the bottom caption band. Box art is portrait,
/// so this height is the bounding side. A pure function of the resolution, and
/// therefore the same value for every tile, which is what lets callers use it
/// as a stable decode-size input instead of the live painted height (which
/// fluctuates per layout and would force a reload on every change).
pub fn games_grid_cover_box(inputs: &Inputs, viewport_width: f64, viewport_height: f64) -> i32 {
    let shape = games_grid_shape(inputs, viewport_width, viewport_height);
    let tile_height = (viewport_height.max(1.0) / f64::from(shape.rows.max(1))).ceil() as i32;
    let cover_box = tile_height
        - derived_press_edge_height(inputs)
        - inputs.pct_h(2.0)
        - (inputs.pct_h(5.5) + inputs.pct_h(0.4));
    cover_box.max(1)
}

/// Stable per-view cover decode size, snapped to a Core tier. One source of
/// truth for both the Core fetch request and the grid tile's decode size, so
/// request size equals decode size.
pub fn games_grid_cover_source_size(
    inputs: &Inputs,
    viewport_width: f64,
    viewport_height: f64,
) -> i32 {
    snap_cover_tier(f64::from(games_grid_cover_box(
        inputs,
        viewport_width,
        viewport_height,
    )))
}

/// Detail-pane cover decode size: roughly twice the grid cover, snapped to its
/// own tier, then capped at the largest tier the viewport can actually
/// express. Without the cap a CRT-native scene requests 512-wide decodes the
/// framebuffer can never display, at roughly 1.1 MB of decoded cache each.
///
/// Measured on the medium grid whatever the grid tile size: the surfaces this
/// serves are not grid tiles and do not change with it.
pub fn detail_cover_source_size(inputs: &Inputs, viewport_width: f64, viewport_height: f64) -> i32 {
    let inputs = &Inputs {
        grid_tile_size: TileSize::Medium,
        ..*inputs
    };
    let doubled = snap_cover_tier(f64::from(
        games_grid_cover_box(inputs, viewport_width, viewport_height) * 2,
    ));
    doubled.min(max_expressible_cover_tier(viewport_width))
}

/// Which parts of a grid tile take room from its art.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TileArt {
    /// Hub and Settings tiles: art runs to the focus ring's inner edge.
    pub compact_padding: bool,
    /// A name band along the bottom (the Games grid).
    pub caption: bool,
}

/// The painted art area of a grid tile, `(width, height)`: the box
/// `Tile` in `ui/tiles.slint` lays its cover out in (`art-w`, `art-h`).
/// Covers are resized to it before they are cached, so keep the two in
/// step. The view's percentages are unrounded lengths, so this rounds
/// only the result.
pub fn tile_art_box(
    inputs: &Inputs,
    cell_width: i32,
    cell_height: i32,
    art: TileArt,
) -> (i32, i32) {
    let (width, height) =
        tile_art_extent(inputs, f64::from(cell_width), f64::from(cell_height), art);
    (js_round(width) as i32, js_round(height) as i32)
}

/// The whole pixels inside that art box, `(width, height)`: the largest
/// bitmap the tile can paint one pixel for one. A bitmap prepared for these
/// bounds never overflows the box, where a rounded size can by a pixel, and
/// a bitmap one pixel too large is squeezed by a renderer that samples
/// nearest-neighbor, which drops rows and columns out of it.
///
/// The cell size is fractional so the focused tile, grown about its center
/// by `zoom` (1.04 for 104%), is measured as the view grows it; `zoom` of
/// 1.0 is the tile at rest.
pub fn tile_art_pixels(
    inputs: &Inputs,
    cell_width: i32,
    cell_height: i32,
    zoom: f64,
    art: TileArt,
) -> (u32, u32) {
    let (width, height) = tile_art_extent(
        inputs,
        f64::from(cell_width) * zoom,
        f64::from(cell_height) * zoom,
        art,
    );
    // The view computes the same box in single precision. A box that is a
    // whole number there can come out a hair under it here; the nudge keeps
    // that pixel without ever reaching the next one.
    let whole = |extent: f64| (extent + 1e-3).floor().max(0.0) as u32;
    (whole(width), whole(height))
}

fn tile_art_extent(inputs: &Inputs, cell_width: f64, cell_height: f64, art: TileArt) -> (f64, f64) {
    let axis = if inputs.swap_percentage_axes {
        inputs.screen_width
    } else {
        inputs.screen_height
    };
    let pct = |percent: f64| axis * percent / 100.0;
    let pad = if art.compact_padding {
        pct(0.4) + f64::from(inputs.stroke(0.6)) + pct(0.4)
    } else {
        pct(2.0)
    };
    // A system label rides over the top of the art on its scrim, so it
    // takes no room from it.
    let band = pct(5.5) + pct(0.4);
    let top = pad;
    let bottom = if art.caption { band } else { pad };
    let edge = f64::from(derived_press_edge_height(inputs));
    let face = cell_height - edge.min(cell_height);
    (
        (cell_width - 2.0 * pad).max(0.0),
        (face - top - bottom).max(0.0),
    )
}

fn derived_press_edge_height(inputs: &Inputs) -> i32 {
    inputs.stroke(0.8)
}

/// Every value the view reads back as a plain property. Computed once per
/// input change rather than per read, which is what lets the adapter expose
/// them as plain properties.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Derived {
    pub effective_height: i32,
    pub resolution_height: i32,
    pub tier: Tier,
    pub handheld_profile: bool,

    pub radius_md: i32,
    pub radius_sm: i32,
    pub corner_antialiasing: bool,

    pub font_hero: i32,
    pub font_title: i32,
    pub font_section: i32,
    pub font_body: i32,
    pub font_caption: i32,
    pub font_small: i32,

    pub card_border_width: i32,
    pub focus_border_width: i32,
    pub focus_ring_width: i32,
    pub press_edge_height: i32,

    pub help_bar_height: i32,
    pub help_bar_clearance: i32,
    pub help_glyph_size: i32,
    /// The share of the height the layout tables reserve for the help bar
    /// inside their bottom margins (`layouts::Tok::LessHiddenBar`): 6%, or
    /// nothing while the bar is hidden.
    pub help_bar_band: i32,
    pub visible_covers: i32,

    pub hub_grid_columns: i32,
    pub hub_grid_rows: i32,
    pub hub_active_label_height: i32,
    pub hub_grid_top_margin: i32,
    pub hub_grid_height_budget: i32,
    pub hub_grid_side_inset: i32,
    pub hub_grid_column_gap: i32,
    pub hub_grid_top_inset: i32,
    pub hub_grid_bottom_inset: i32,
    pub hub_grid_row_gap: i32,
    pub hub_grid_width_fit: i32,
    pub hub_grid_height_fit: i32,
    pub hub_tile_size: i32,
    pub hub_tile_width: i32,
    pub hub_tile_height: i32,

    pub systems_grid_columns: i32,
    pub systems_grid_rows: i32,
    pub games_grid_columns: i32,
    pub games_grid_rows: i32,

    pub header_row_height: i32,
    pub header_stack_gap: i32,
    pub header_top_margin: i32,
    pub header_side_margin: i32,
    pub header_height: i32,
    pub header_bottom: i32,

    /// The Menu chip row (`crate::page_bar`): its height, the gap above it,
    /// and the band the two take from a screen that has one. Zero where
    /// there is no row.
    pub menu_row_height: i32,
    pub menu_row_gap: i32,
    pub menu_row_block: i32,
    /// The scene has a Menu chip row: above the 240p tier, and only while
    /// the setting has it on.
    pub menu_row: bool,
}

/// The Hub's resolved page geometry: its fixed per-tier shape plus the insets,
/// gaps and cell fits derived from it. Settings reuses these to render a Hub
/// preview without a live Hub screen, which is why they are resolved here
/// rather than inside the screen driver.
#[derive(Debug, Clone, Copy)]
struct HubMetrics {
    columns: i32,
    rows: i32,
    hub_active_label_height: i32,
    hub_grid_top_margin: i32,
    hub_grid_height_budget: i32,
    hub_grid_side_inset: i32,
    hub_grid_column_gap: i32,
    hub_grid_top_inset: i32,
    hub_grid_bottom_inset: i32,
    hub_grid_row_gap: i32,
    hub_grid_width_fit: i32,
    hub_grid_height_fit: i32,
    hub_tile_size: i32,
    tile_width: i32,
    tile_height: i32,
}

/// Whether Hub tiles stretch to fill both axes instead of staying square: every
/// CRT mode, so 480i keeps the look of the others instead of small tiles with
/// wide gaps.
pub fn hub_fills_screen(inputs: &Inputs) -> bool {
    inputs.tier() == Tier::T240 || inputs.interlaced_crt()
}

fn derive_hub(
    inputs: &Inputs,
    header_bottom: i32,
    help_bar_height: i32,
    menu_row_block: i32,
) -> HubMetrics {
    let is_240 = inputs.tier() == Tier::T240;
    let fills = hub_fills_screen(inputs);
    // 240p pixels, doubled for the finer 480i raster.
    let px = |value: i32| if is_240 { value } else { 2 * value };
    let shape = hub_grid_shape(inputs);
    let hub_active_label_height = if is_240 { 8 } else { inputs.pct_h(7.0) };
    let hub_grid_top_margin = if fills { inputs.pct_h(1.0) } else { 0 };
    // Kept in f64 to the end: the golden fixture computed this in
    // double-precision and truncated only at the final assignment.
    // The Menu chip row under the header takes its band first; zero where
    // there is no row (240p, or the setting off).
    let hub_reserved =
        f64::from(header_bottom + menu_row_block + help_bar_height + hub_active_label_height)
            + if fills {
                f64::from(hub_grid_top_margin)
            } else {
                f64::from(3 * inputs.pct_h(2.0))
            };
    let hub_grid_height_budget = (inputs.screen_height - hub_reserved).max(0.0) as i32;
    // CRT keeps the grid inset independent of the header margin: the
    // CRT hub tiles are centered by block_offset_x; the inset matches
    // the header margin so the grid's outer edge aligns with the header.
    // 480i's safe area trims half as much of the width as 240p's, so its grid
    // and page number keep the difference.
    let hub_grid_side_inset = if is_240 {
        2
    } else if fills {
        inputs.pct_w(1.7)
    } else {
        inputs.pct_w(3.0)
    };
    let hub_grid_column_gap = if fills { px(4) } else { inputs.pct_w(2.0) };
    let hub_grid_top_inset = if fills { px(2) } else { inputs.pct_h(2.0) };
    let hub_grid_bottom_inset = if fills { px(4) } else { inputs.pct_h(2.0) };
    let hub_grid_row_gap = if fills { px(4) } else { inputs.pct_h(4.0) };

    let hub_grid_width_fit = ((inputs.screen_width
        - f64::from(2 * hub_grid_side_inset + (shape.columns - 1) * hub_grid_column_gap))
        / f64::from(shape.columns))
    .floor()
    .max(0.0) as i32;
    let hub_grid_height_fit = (f64::from(
        hub_grid_height_budget
            - hub_grid_top_inset
            - hub_grid_bottom_inset
            - (shape.rows - 1) * hub_grid_row_gap,
    ) / f64::from(shape.rows))
    .floor()
    .max(0.0) as i32;
    let hub_tile_size = hub_grid_width_fit.min(hub_grid_height_fit);

    HubMetrics {
        columns: shape.columns,
        rows: shape.rows,
        hub_active_label_height,
        hub_grid_top_margin,
        hub_grid_height_budget,
        hub_grid_side_inset,
        hub_grid_column_gap,
        hub_grid_top_inset,
        hub_grid_bottom_inset,
        hub_grid_row_gap,
        hub_grid_width_fit,
        hub_grid_height_fit,
        hub_tile_size,
        // CRT pages let each side use its own fit and keep the gaps balanced.
        // Other scenes keep the established square tile.
        tile_width: if fills {
            hub_grid_width_fit
        } else {
            hub_tile_size
        },
        tile_height: if fills {
            hub_grid_height_fit
        } else {
            hub_tile_size
        },
    }
}

/// The height of the button hints bar, 0 when it is hidden.
///
/// One row, except at 240p and 480i on a CRT. Those can run out of width for the
/// atomic icon-plus-label groups, and take the two-row height while the entries
/// on screen actually wrap. At 240p the bar is sized from its glyphs: a 1% pad
/// above and below, and a 1% gap between two rows (the view's `row-spacing`).
fn help_bar_height(inputs: &Inputs, glyph_size: i32) -> i32 {
    let pad = inputs.pct_h(1.0);
    let is_240 = inputs.tier() == Tier::T240;
    if !inputs.help_bar {
        0
    } else if inputs.help_bar_two_rows && (is_240 || inputs.interlaced_crt()) {
        2 * glyph_size + 3 * pad
    } else if is_240 {
        glyph_size + 2 * pad
    } else {
        inputs.pct_h(6.0)
    }
}

/// Resolve every derived value for one set of inputs.
pub fn derive(inputs: &Inputs) -> Derived {
    let tier = inputs.tier();
    let is_240 = tier == Tier::T240;

    // Header first: the Hub's vertical budget is measured from `header_bottom`.
    let header_row_height = inputs.font_size(3.4);
    let header_stack_gap = inputs.pct_h(0.8);
    let header_top_margin = inputs.pct_h(2.0);
    let header_side_margin = if is_240 { 2 } else { inputs.pct_w(2.0) };
    let header_height = 2 * header_row_height + header_stack_gap;
    let header_bottom = header_top_margin + header_height;

    // The help bar's controller glyphs: 11 px pixel art at 240p, where 4% of
    // the height would squeeze the vectors to 9 px of blur, and 4% above it.
    let help_glyph_size = if is_240 {
        11
    } else if inputs.interlaced_crt() {
        // Under 16 px a glyph falls back to the 11 px art, half as tall here.
        inputs.pct_h(4.0).max(16)
    } else {
        inputs.pct_h(4.0)
    };

    let help_bar_height = help_bar_height(inputs, help_glyph_size);

    let radius_md = tier.radius_md();

    // A chip holds one line of body text with room to breathe, the same
    // height a list picker row gets.
    let menu_row = !is_240 && !inputs.interlaced_crt() && inputs.menu_row;
    let (menu_row_height, menu_row_gap) = if menu_row {
        (inputs.pct_h(6.0), inputs.pct_h(1.0))
    } else {
        (0, 0)
    };

    let hub = derive_hub(
        inputs,
        header_bottom,
        help_bar_height,
        menu_row_gap + menu_row_height,
    );

    let systems_shape = systems_grid_shape(inputs, inputs.screen_width, inputs.screen_height);
    let games_shape = games_grid_shape(inputs, inputs.screen_width, inputs.screen_height);

    Derived {
        effective_height: inputs.effective_height(),
        resolution_height: inputs.resolution_height(),
        tier,
        handheld_profile: inputs.handheld(),

        radius_md,
        radius_sm: js_round(f64::from(radius_md) / 2.0).max(1.0) as i32,
        corner_antialiasing: tier.corner_antialiasing(),

        font_hero: inputs.font_role(0, 4.0),
        font_title: inputs.font_role(1, 3.2),
        font_section: inputs.font_role(2, 2.9),
        font_body: inputs.font_role(3, 2.6),
        font_caption: inputs.font_role(4, 2.4),
        font_small: inputs.font_role(5, 2.2),

        card_border_width: inputs.stroke(0.2),
        focus_border_width: inputs.stroke(0.4),
        focus_ring_width: inputs.stroke(0.6),
        press_edge_height: derived_press_edge_height(inputs),

        help_bar_height,
        help_bar_clearance: help_bar_height + inputs.pct_h(2.0),
        help_glyph_size,
        help_bar_band: if inputs.interlaced_crt() {
            // A 480i bar can wrap, and every margin that clears it follows.
            help_bar_height
        } else if inputs.help_bar {
            inputs.pct_h(6.0)
        } else {
            0
        },
        // Fewer visible covers at very low resolution, to avoid crowding.
        visible_covers: if inputs.effective_height() < 300 {
            3
        } else {
            5
        },

        hub_grid_columns: hub.columns,
        hub_grid_rows: hub.rows,
        hub_active_label_height: hub.hub_active_label_height,
        hub_grid_top_margin: hub.hub_grid_top_margin,
        hub_grid_height_budget: hub.hub_grid_height_budget,
        hub_grid_side_inset: hub.hub_grid_side_inset,
        hub_grid_column_gap: hub.hub_grid_column_gap,
        hub_grid_top_inset: hub.hub_grid_top_inset,
        hub_grid_bottom_inset: hub.hub_grid_bottom_inset,
        hub_grid_row_gap: hub.hub_grid_row_gap,
        hub_grid_width_fit: hub.hub_grid_width_fit,
        hub_grid_height_fit: hub.hub_grid_height_fit,
        hub_tile_size: hub.hub_tile_size,
        // Four-column low-resolution Hub pages are width-bound, so let tile
        // height use its independent fit and keep the gaps balanced. Larger
        // tiers keep the established square tile.
        hub_tile_width: hub.tile_width,
        hub_tile_height: hub.tile_height,

        systems_grid_columns: systems_shape.columns,
        systems_grid_rows: systems_shape.rows,
        games_grid_columns: games_shape.columns,
        games_grid_rows: games_shape.rows,

        header_row_height,
        header_stack_gap,
        header_top_margin,
        header_side_margin,
        header_height,
        header_bottom,

        menu_row_height,
        menu_row_gap,
        menu_row_block: menu_row_gap + menu_row_height,
        menu_row,
    }
}

#[cfg(test)]
mod tests {
    use super::InterfaceProfile;
    use super::{derive, tile_art_box, tile_art_pixels, GridKind, Inputs, Tier, TileArt, TileSize};

    #[test]
    fn tile_art_box_follows_the_tile_bands() {
        let inputs = Inputs {
            screen_width: 960.0,
            screen_height: 540.0,
            ..Inputs::default()
        };
        let art = |compact_padding, caption| TileArt {
            compact_padding,
            caption,
        };
        // Press edge 0.8% (4 px), pad 2% (10.8 px), band 5.9% (31.86 px).
        assert_eq!(
            tile_art_box(&inputs, 150, 200, art(false, true)),
            (128, 153)
        );
        // Compact: 0.4% + the 3 px ring + 0.4% on every side.
        assert_eq!(
            tile_art_box(&inputs, 150, 200, art(true, false)),
            (135, 181)
        );
        assert_eq!(tile_art_box(&inputs, 4, 4, art(false, true)), (0, 0));
    }

    /// 480i draws twice as many dots each way as 240p, and each text line is
    /// half as high on the glass, so its type has to be twice as tall.
    #[test]
    fn interlaced_crt_type_is_never_the_small_strike() {
        use super::Tier;
        // 720x480 less the safe area, upright and rotated.
        for (w, h, swap) in [(708.0, 432.0, false), (432.0, 708.0, true)] {
            for two_rows in [false, true] {
                let inputs = Inputs {
                    screen_width: w,
                    screen_height: h,
                    crt_native_path: true,
                    bitmap_type: true,
                    swap_percentage_axes: swap,
                    help_bar_two_rows: two_rows,
                    menu_row: true,
                    help_bar: true,
                    ..Inputs::default()
                };
                let d = derive(&inputs);
                assert_eq!(d.tier, Tier::T480);
                for size in [
                    d.font_hero,
                    d.font_title,
                    d.font_section,
                    d.font_body,
                    d.font_caption,
                    d.font_small,
                ] {
                    assert_eq!(size, 16);
                }
                // No room for the chips, as at 240p.
                assert_eq!(d.menu_row_height, 0);
                // What clears the bar clears both of its rows.
                assert_eq!(d.help_bar_band, d.help_bar_height);
                if two_rows {
                    assert!(d.help_bar_height >= 2 * d.help_glyph_size);
                }
            }
        }
    }

    #[test]
    #[allow(
        clippy::float_cmp,
        reason = "the rule returns one of two exact constants"
    )]
    fn only_the_240p_tier_and_the_test_switch_turn_the_focus_zoom_off() {
        use super::{focus_zoom_percent, Tier, FOCUS_ZOOM_PERCENT};
        for tier in [Tier::T480, Tier::T540, Tier::T720, Tier::T960, Tier::T1080] {
            assert_eq!(focus_zoom_percent(tier, false), FOCUS_ZOOM_PERCENT);
            assert_eq!(focus_zoom_percent(tier, true), 100.0);
        }
        assert_eq!(focus_zoom_percent(Tier::T240, false), 100.0);
        assert_eq!(focus_zoom_percent(Tier::T240, true), 100.0);
        assert_eq!(FOCUS_ZOOM_PERCENT, 104.0);
    }

    #[test]
    fn a_hidden_help_bar_takes_no_height_and_the_hub_gets_it_back() {
        for (w, h, crt) in [
            (316.0, 216.0, true),
            (960.0, 540.0, false),
            (1920.0, 1080.0, false),
        ] {
            let shown = Inputs {
                screen_width: w,
                screen_height: h,
                crt_native_path: crt,
                bitmap_type: crt,
                ..Inputs::default()
            };
            let hidden = Inputs {
                help_bar: false,
                ..shown
            };
            let (on, off) = (derive(&shown), derive(&hidden));
            assert!(on.help_bar_height > 0);
            assert_eq!((off.help_bar_height, off.help_bar_band), (0, 0), "{w}x{h}");
            assert_eq!(on.help_bar_band, shown.pct_h(6.0), "{w}x{h}");
            // Content still keeps its gap off the bottom edge.
            assert_eq!(off.help_bar_clearance, hidden.pct_h(2.0), "{w}x{h}");
            assert_eq!(
                off.hub_grid_height_budget - on.hub_grid_height_budget,
                on.help_bar_height,
                "{w}x{h}"
            );
            // Hidden, the wrap measurement has nothing to grow.
            let wrapped = derive(&Inputs {
                help_bar_two_rows: true,
                ..hidden
            });
            assert_eq!(wrapped.help_bar_height, 0, "{w}x{h}");
        }
    }

    #[test]
    fn the_menu_row_setting_lays_out_as_240p_does() {
        let on = derive(&Inputs {
            screen_width: 960.0,
            screen_height: 540.0,
            ..Inputs::default()
        });
        assert!(on.menu_row);
        assert_eq!(on.menu_row_block, on.menu_row_gap + on.menu_row_height);
        assert!(on.menu_row_block > 0);
        let off = derive(&Inputs {
            screen_width: 960.0,
            screen_height: 540.0,
            menu_row: false,
            ..Inputs::default()
        });
        assert!(!off.menu_row);
        assert_eq!(off.menu_row_block, 0);
        // The Hub gets the band back.
        assert_eq!(
            off.hub_grid_height_budget - on.hub_grid_height_budget,
            on.menu_row_block
        );
        let t240 = derive(&Inputs {
            screen_width: 320.0,
            screen_height: 240.0,
            ..Inputs::default()
        });
        assert!(!t240.menu_row);
        assert_eq!(t240.menu_row_block, 0);
    }

    #[test]
    fn tile_art_pixels_never_exceed_the_box_and_follow_the_zoom() {
        let art = |compact_padding, caption| TileArt {
            compact_padding,
            caption,
        };
        let inputs = Inputs {
            screen_width: 960.0,
            screen_height: 540.0,
            ..Inputs::default()
        };
        // 150 - 2 * 10.8 = 128.4 wide; 200 - 4 - 10.8 - 31.86 = 153.34 tall.
        // The rounded box agrees here, and would overflow at 128.6.
        assert_eq!(
            tile_art_pixels(&inputs, 150, 200, 1.0, art(false, true)),
            (128, 153)
        );
        // 151 - 21.6 = 129.4: floor, where the cover box rounds the same.
        // 201 - 4 - 21.6 = 175.4.
        assert_eq!(
            tile_art_pixels(&inputs, 151, 201, 1.0, art(false, false)),
            (129, 175)
        );
        // Whatever the cell, the bitmap is the box's whole pixels: never
        // past it, never a full pixel short of it.
        let tall = Inputs {
            screen_width: 740.0,
            screen_height: 416.0,
            ..Inputs::default()
        };
        let pad = 416.0 * 0.02;
        let edge = f64::from(tall.stroke(0.8));
        for cell in 60..260 {
            let (width, height) = tile_art_pixels(&tall, cell, cell, 1.0, art(false, false));
            let (box_w, box_h) = (
                f64::from(cell) - 2.0 * pad,
                f64::from(cell) - edge - 2.0 * pad,
            );
            assert!(f64::from(width) <= box_w + 1e-3 && f64::from(width) > box_w - 1.0);
            assert!(f64::from(height) <= box_h + 1e-3 && f64::from(height) > box_h - 1.0);
        }
        // The focused tile grows 4% about its center and its paddings do
        // not: 156 - 21.6 = 134.4 wide, 208 - 4 - 21.6 = 182.4 tall.
        assert_eq!(
            tile_art_pixels(&inputs, 150, 200, 1.04, art(false, false)),
            (134, 182)
        );
        // A whole-number box keeps its last pixel, and nothing goes negative.
        let even = Inputs {
            screen_width: 800.0,
            screen_height: 500.0,
            ..Inputs::default()
        };
        assert_eq!(
            tile_art_pixels(&even, 120, 120, 1.0, art(false, false)).0,
            100
        );
        assert_eq!(
            tile_art_pixels(&inputs, 4, 4, 1.0, art(false, true)),
            (0, 0)
        );
    }

    #[test]
    fn device_profile_is_the_only_one_that_asks_the_hardware() {
        // A pinned profile means the same thing everywhere.
        for device_is_handheld in [false, true] {
            assert_eq!(
                InterfaceProfile::resolve("handheld", device_is_handheld),
                InterfaceProfile::Handheld
            );
            assert_eq!(
                InterfaceProfile::resolve("standard", device_is_handheld),
                InterfaceProfile::Standard
            );
            // An unknown token stays standard rather than inheriting the
            // device answer, so a stale setting cannot change density.
            assert_eq!(
                InterfaceProfile::resolve("future-profile", device_is_handheld),
                InterfaceProfile::Standard
            );
        }
        assert_eq!(
            InterfaceProfile::resolve("device", true),
            InterfaceProfile::Handheld
        );
        assert_eq!(
            InterfaceProfile::resolve("device", false),
            InterfaceProfile::Standard
        );
    }

    /// Every class of scene the Hub has a page shape for, with its shape at
    /// each size. No large shape means the scene offers none.
    struct HubScene {
        width: f64,
        height: f64,
        crt: bool,
        rotated: bool,
        shapes: [(i32, i32); 3],
    }

    fn hub_scenes() -> Vec<HubScene> {
        type Shapes = [(i32, i32); 3];
        let scene = |(width, height): (f64, f64), crt, shapes: Shapes| HubScene {
            width,
            height,
            crt,
            rotated: width < height,
            shapes,
        };
        let mut scenes = Vec::new();
        for (sizes, shapes) in [
            (
                &[
                    (1920.0, 1080.0),
                    (1366.0, 768.0),
                    (1280.0, 720.0),
                    (960.0, 540.0),
                    (2560.0, 1080.0),
                ][..],
                [(11, 4), (8, 3), (5, 2)],
            ),
            (
                &[(1280.0, 800.0), (1920.0, 1200.0), (2160.0, 1440.0)],
                [(10, 4), (7, 3), (5, 2)],
            ),
            (
                &[(800.0, 600.0), (1024.0, 768.0), (1280.0, 1024.0)],
                [(9, 4), (7, 3), (5, 2)],
            ),
            (&[(1280.0, 960.0)], [(6, 4), (6, 3), (4, 2)]),
            (
                &[(640.0, 480.0), (854.0, 480.0), (320.0, 240.0)],
                [(6, 4), (5, 3), (4, 2)],
            ),
            (
                &[(1080.0, 1920.0), (720.0, 1280.0), (540.0, 960.0)],
                [(6, 9), (4, 6), (3, 4)],
            ),
            (&[(480.0, 854.0)], [(6, 9), (4, 6), (3, 4)]),
            (
                &[(800.0, 1280.0), (1000.0, 1500.0)],
                [(6, 7), (4, 5), (3, 4)],
            ),
            (&[(480.0, 768.0)], [(6, 7), (4, 5), (3, 4)]),
            (&[(600.0, 800.0), (960.0, 1280.0)], [(6, 6), (5, 5), (4, 4)]),
            (&[(480.0, 640.0)], [(6, 6), (4, 4), (3, 3)]),
            (&[(240.0, 320.0)], [(4, 6), (3, 5), (2, 4)]),
        ] {
            scenes.extend(sizes.iter().map(|&size| scene(size, false, shapes)));
        }
        scenes.push(scene((320.0, 216.0), true, [(6, 4), (5, 3), (4, 2)]));
        scenes.push(scene((216.0, 320.0), true, [(4, 6), (3, 5), (2, 4)]));
        scenes
    }

    #[test]
    fn hub_tile_sizes_are_one_page_shape_per_scene_class() {
        for scene in hub_scenes() {
            for profile in [InterfaceProfile::Standard, InterfaceProfile::Handheld] {
                let at = format!(
                    "{}x{} crt={} {profile:?}",
                    scene.width, scene.height, scene.crt
                );
                let inputs = Inputs {
                    screen_width: scene.width,
                    screen_height: scene.height,
                    crt_native_path: scene.crt,
                    bitmap_type: scene.crt,
                    swap_percentage_axes: scene.rotated,
                    interface_profile: profile,
                    ..Inputs::default()
                };
                let shapes = scene.shapes;
                let mut last_area = 0;
                for (size, shape) in [TileSize::Small, TileSize::Medium, TileSize::Large]
                    .into_iter()
                    .zip(shapes)
                {
                    let d = derive(&Inputs {
                        hub_tile_size: size,
                        ..inputs
                    });
                    assert_eq!(
                        (d.hub_grid_columns, d.hub_grid_rows),
                        shape,
                        "{size:?} {at}"
                    );
                    let area = d.hub_tile_width * d.hub_tile_height;
                    assert!(area > last_area, "{size:?} is no bigger at {at}");
                    last_area = area;
                    let used_width = 2 * d.hub_grid_side_inset
                        + d.hub_grid_columns * d.hub_tile_width
                        + (d.hub_grid_columns - 1) * d.hub_grid_column_gap;
                    let used_height = d.hub_grid_top_inset
                        + d.hub_grid_bottom_inset
                        + d.hub_grid_rows * d.hub_tile_height
                        + (d.hub_grid_rows - 1) * d.hub_grid_row_gap;
                    assert!(
                        f64::from(used_width) <= inputs.screen_width,
                        "{size:?} {at}"
                    );
                    assert!(used_height <= d.hub_grid_height_budget, "{size:?} {at}");
                }
            }
        }
    }

    /// What the columns are for: a page no longer leaves a fifth of a
    /// rotated screen, or a tenth of a level one, empty on each side.
    #[test]
    fn the_hub_grid_fills_the_width_it_has() {
        for scene in hub_scenes() {
            // Wider than 16:9, 1280x960 and the low tiers' two rows keep
            // their margins.
            let aspect = scene.width / scene.height;
            let level_960 = (scene.width, scene.height) == (1280.0, 960.0);
            if aspect > 1.8 || level_960 || (!scene.rotated && scene.height < 520.0) {
                continue;
            }
            for (size, limit) in [
                (TileSize::Small, 0.075),
                (TileSize::Medium, 0.08),
                (TileSize::Large, 0.105),
            ] {
                let d = derive(&Inputs {
                    screen_width: scene.width,
                    screen_height: scene.height,
                    crt_native_path: scene.crt,
                    bitmap_type: scene.crt,
                    swap_percentage_axes: scene.rotated,
                    hub_tile_size: size,
                    ..Inputs::default()
                });
                let used = d.hub_grid_columns * d.hub_tile_width
                    + (d.hub_grid_columns - 1) * d.hub_grid_column_gap;
                let side = (scene.width - f64::from(used)) / 2.0 / scene.width;
                assert!(
                    side < limit,
                    "{size:?} at {}x{} leaves {side:.3} a side",
                    scene.width,
                    scene.height
                );
            }
        }
    }

    /// 480i is a CRT mode like the others: its tiles fill the page. HDMI at
    /// the same size keeps square ones.
    #[test]
    fn hub_tiles_fill_a_480i_crt_and_stay_square_at_480p() {
        let at = |crt| {
            derive(&Inputs {
                // 720x480 less the safe area.
                screen_width: 708.0,
                screen_height: 432.0,
                crt_native_path: crt,
                bitmap_type: crt,
                ..Inputs::default()
            })
        };
        let crt = at(true);
        let used = 2 * crt.hub_grid_side_inset
            + crt.hub_grid_columns * crt.hub_tile_width
            + (crt.hub_grid_columns - 1) * crt.hub_grid_column_gap;
        assert!((708 - used) < crt.hub_grid_columns, "{used} of 708 used");
        assert_eq!(crt.hub_grid_column_gap, crt.hub_grid_row_gap);
        let hdmi = at(false);
        assert_eq!(hdmi.hub_tile_width, hdmi.hub_tile_height);
        assert!(crt.hub_tile_height > hdmi.hub_tile_height);
    }

    /// Small, medium and large page shapes.
    type SizedShapes = [(i32, i32); 3];

    /// Every class of scene the browse grids have shapes for: its size, whether
    /// it is a CRT, and the games and systems shapes.
    const GRID_SCENES: [((f64, f64), bool, SizedShapes, SizedShapes); 24] = {
        const WIDE: SizedShapes = [(7, 2), (5, 2), (4, 1)];
        const NARROW: SizedShapes = [(6, 2), (4, 2), (3, 1)];
        const T480: SizedShapes = [(5, 2), (4, 2), (3, 1)];
        const T240: SizedShapes = [(5, 2), (3, 2), (3, 1)];
        const T240_ROTATED: SizedShapes = [(3, 3), (2, 3), (2, 2)];
        const SYSTEMS: SizedShapes = [(5, 4), (4, 3), (3, 2)];
        const SYSTEMS_NARROW: SizedShapes = [(4, 4), (3, 3), (2, 2)];
        const SYSTEMS_ROTATED: SizedShapes = [(3, 5), (2, 3), (1, 4)];
        const SYSTEMS_ROTATED_NARROW: SizedShapes = [(3, 5), (2, 3), (1, 3)];
        const SYSTEMS_ROTATED_LOW: SizedShapes = [(3, 4), (2, 3), (1, 3)];
        [
            ((1920.0, 1080.0), false, WIDE, SYSTEMS),
            ((1280.0, 720.0), false, WIDE, SYSTEMS),
            ((960.0, 540.0), false, WIDE, SYSTEMS),
            ((1280.0, 800.0), false, WIDE, SYSTEMS),
            ((1280.0, 960.0), false, [(6, 2), (5, 2), (3, 1)], SYSTEMS),
            ((1024.0, 768.0), false, NARROW, SYSTEMS_NARROW),
            ((640.0, 480.0), false, T480, SYSTEMS_NARROW),
            ((720.0, 480.0), false, T480, SYSTEMS),
            ((320.0, 240.0), false, T240, [(3, 3), (2, 2), (2, 2)]),
            ((320.0, 216.0), true, T240, SYSTEMS_NARROW),
            ((424.0, 216.0), true, T240, SYSTEMS_NARROW),
            ((640.0, 432.0), true, T240, SYSTEMS_NARROW),
            ((708.0, 432.0), true, T240, SYSTEMS_NARROW),
            ((1152.0, 648.0), true, T240, SYSTEMS_NARROW),
            (
                (1080.0, 1920.0),
                false,
                [(4, 5), (2, 5), (3, 3)],
                SYSTEMS_ROTATED,
            ),
            (
                (540.0, 960.0),
                false,
                [(4, 5), (2, 5), (3, 3)],
                SYSTEMS_ROTATED,
            ),
            (
                (900.0, 1600.0),
                false,
                [(4, 5), (3, 4), (3, 3)],
                SYSTEMS_ROTATED,
            ),
            (
                (800.0, 1280.0),
                false,
                [(4, 4), (3, 3), (2, 2)],
                SYSTEMS_ROTATED,
            ),
            (
                (960.0, 1280.0),
                false,
                [(4, 5), (2, 5), (2, 2)],
                SYSTEMS_ROTATED_NARROW,
            ),
            (
                (768.0, 1024.0),
                false,
                [(4, 4), (3, 3), (2, 2)],
                SYSTEMS_ROTATED_NARROW,
            ),
            (
                (480.0, 640.0),
                false,
                [(4, 4), (2, 4), (2, 2)],
                SYSTEMS_ROTATED_NARROW,
            ),
            ((240.0, 320.0), false, T240_ROTATED, SYSTEMS_ROTATED_LOW),
            ((216.0, 320.0), true, T240_ROTATED, SYSTEMS_ROTATED_LOW),
            ((432.0, 640.0), true, T240_ROTATED, SYSTEMS_ROTATED_LOW),
        ]
    };

    fn grid_scene((width, height): (f64, f64), crt: bool, size: TileSize) -> Inputs {
        Inputs {
            screen_width: width,
            screen_height: height,
            crt_native_path: crt,
            bitmap_type: crt,
            swap_percentage_axes: width < height,
            grid_tile_size: size,
            ..Inputs::default()
        }
    }

    /// The art box of a grid tile, laid out as the browse screens do.
    fn grid_art(inputs: &Inputs, kind: GridKind) -> (i32, i32) {
        use crate::layouts::{profile, Body, ThemeId, View};
        let d = derive(inputs);
        let (view, columns, rows) = match kind {
            GridKind::Games => (View::GamesGrid, d.games_grid_columns, d.games_grid_rows),
            GridKind::Systems => (
                View::SystemsGrid,
                d.systems_grid_columns,
                d.systems_grid_rows,
            ),
        };
        let profile = profile(ThemeId::current(inputs), view, inputs);
        let Body::Grid { grid, footer } = profile.body else {
            unreachable!("a grid view resolves to a grid body");
        };
        let top = d.header_bottom
            + profile.status.top_margin
            + profile.status.strip_height
            + d.menu_row_block;
        let bottom = if d.tier == Tier::T240 {
            d.help_bar_height + footer.active_label_height
        } else {
            footer.grid_bottom_margin
        };
        let fit = crate::paged_grid::fit(
            columns,
            rows,
            inputs.screen_width as i32,
            inputs.screen_height as i32 - top - bottom,
            None,
            false,
            &crate::paged_grid::Insets {
                left: grid.left_inset,
                right: grid.right_inset,
                top: grid.top_inset,
                bottom: grid.bottom_inset,
                column_gap: grid.column_gap,
                row_gap: grid.row_gap,
            },
        );
        tile_art_box(
            inputs,
            fit.cell_width,
            fit.cell_height,
            TileArt {
                compact_padding: false,
                caption: kind == GridKind::Games,
            },
        )
    }

    const TILE_SIZES: [TileSize; 3] = [TileSize::Small, TileSize::Medium, TileSize::Large];

    #[test]
    fn grid_tile_sizes_are_one_page_shape_per_scene_class() {
        for (scene, crt, games, systems) in GRID_SCENES {
            for (index, size) in TILE_SIZES.into_iter().enumerate() {
                let d = derive(&grid_scene(scene, crt, size));
                let at = format!("{scene:?} crt={crt} {size:?}");
                assert_eq!(
                    (d.games_grid_columns, d.games_grid_rows),
                    games[index],
                    "games {at}"
                );
                assert_eq!(
                    (d.systems_grid_columns, d.systems_grid_rows),
                    systems[index],
                    "systems {at}"
                );
            }
        }
    }

    /// What a size is for: a larger one never draws art smaller, and Large draws
    /// at least one shape of it bigger.
    #[test]
    fn a_larger_grid_size_never_draws_smaller_art() {
        // Portrait and landscape boxes, then a tall, a typical and a wide logo.
        for (kind, aspects) in [
            (GridKind::Games, &[0.71, 1.43][..]),
            (GridKind::Systems, &[1.8, 3.55, 5.2]),
        ] {
            for (scene, crt, ..) in GRID_SCENES {
                let drawn = TILE_SIZES.map(|size| {
                    let (w, h) = grid_art(&grid_scene(scene, crt, size), kind);
                    assert!(w > 0 && h > 0, "{kind:?} {scene:?} {size:?} has no art");
                    aspects
                        .iter()
                        .map(|aspect| f64::from(w).min(f64::from(h) * aspect))
                        .collect::<Vec<_>>()
                });
                for (pair, step) in drawn.windows(2).zip(["medium", "large"]) {
                    let at = format!("{kind:?} {scene:?} crt={crt} {step}: {pair:?}");
                    // Rounding moves a box by under two pixels, and a 16:10
                    // screen on its side gives up 3% of a tall logo for a
                    // fourth row of wide ones at double the size.
                    assert!(
                        pair[0]
                            .iter()
                            .zip(&pair[1])
                            .all(|(a, b)| *b >= a * 0.96 - 2.0),
                        "{at}"
                    );
                    // The small size can cost a box nothing, where the rows
                    // bound it. The large one has to earn its shorter page.
                    let no_larger = kind == GridKind::Systems && scene == (320.0, 240.0);
                    assert!(
                        step == "medium"
                            || no_larger
                            || pair[0].iter().zip(&pair[1]).any(|(a, b)| *b > a + 2.0),
                        "{at}"
                    );
                }
            }
        }
    }

    #[test]
    fn a_tall_window_takes_the_rotated_grid_shapes() {
        for (size, games, systems) in [
            (TileSize::Small, (4, 4), (3, 5)),
            (TileSize::Large, (2, 2), (1, 4)),
        ] {
            let d = derive(&Inputs {
                swap_percentage_axes: false,
                ..grid_scene((540.0, 960.0), false, size)
            });
            assert_eq!((d.games_grid_columns, d.games_grid_rows), games);
            assert_eq!((d.systems_grid_columns, d.systems_grid_rows), systems);
        }
    }

    #[test]
    fn the_grid_size_leaves_the_detail_art_and_the_hub_alone() {
        for (scene, crt, ..) in GRID_SCENES {
            let of = |size| {
                let inputs = grid_scene(scene, crt, size);
                let d = derive(&inputs);
                (
                    super::detail_cover_source_size(&inputs, scene.0, scene.1),
                    (d.hub_grid_columns, d.hub_grid_rows, d.hub_tile_size),
                )
            };
            assert_eq!(of(TileSize::Small), of(TileSize::Medium), "{scene:?}");
            assert_eq!(of(TileSize::Large), of(TileSize::Medium), "{scene:?}");
        }
    }

    #[test]
    fn an_unknown_tile_size_reads_as_medium() {
        for size in [TileSize::Small, TileSize::Medium, TileSize::Large] {
            assert_eq!(TileSize::from_token(size.token()), size);
        }
        assert_eq!(TileSize::from_token("huge"), TileSize::Medium);
        assert_eq!(TileSize::from_token(""), TileSize::Medium);
    }

    /// Away from the common sizes the medium page is scored to fit the window,
    /// so small and large have to follow it rather than a table.
    #[test]
    fn grid_tile_sizes_stay_in_order_at_any_window_size() {
        for (width, height) in (480..=2560)
            .step_by(40)
            .flat_map(|w| (480..=1600).step_by(40).map(move |h| (w, h)))
            .filter(|(w, h)| w * 2 <= h * 5 && h * 2 <= w * 5)
        {
            let scene = (f64::from(width), f64::from(height));
            for (kind, aspects) in [
                (GridKind::Games, &[0.71, 1.43][..]),
                (GridKind::Systems, &[1.8, 3.55, 5.2]),
            ] {
                let sizes = TILE_SIZES.map(|size| {
                    let inputs = Inputs {
                        swap_percentage_axes: false,
                        ..grid_scene(scene, false, size)
                    };
                    let d = derive(&inputs);
                    let tiles = match kind {
                        GridKind::Games => d.games_grid_columns * d.games_grid_rows,
                        GridKind::Systems => d.systems_grid_columns * d.systems_grid_rows,
                    };
                    (tiles, grid_art(&inputs, kind))
                });
                let at = format!("{kind:?} {width}x{height}: {sizes:?}");
                let [(small, small_art), (medium, medium_art), (large, _)] = sizes;
                assert!(small > medium && medium > large, "{at}");
                for aspect in aspects {
                    let drawn = |(w, h): (i32, i32)| f64::from(w).min(f64::from(h) * aspect);
                    assert!(drawn(medium_art) >= drawn(small_art) * 0.96 - 2.0, "{at}");
                }
            }
        }
    }
}
