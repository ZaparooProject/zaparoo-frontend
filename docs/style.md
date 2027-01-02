# UI Style

Zaparoo Frontend's design language. Tokens live in the Slint globals in
`rust/frontend/ui/theme.slint`: `Theme` owns color and font tokens, `Sizing`
owns geometry, resolution tiers, radii, type roles, and stroke weights,
`Layout` owns the browse layout profile, and `Motion` owns durations. The
rules behind them are toolkit-free Rust in `zaparoo_app::palette`,
`zaparoo_app::sizing`, and `zaparoo_app::layouts`, pushed into the globals by
`rust/frontend/src/theme.rs` and `rust/frontend/src/sizing.rs`. Anything not
covered here defers to those globals.

MiSTer renders through Slint's software renderer with no GPU, so the UI uses
no shaders, shadows, or gradients. Build surfaces from `Rectangle`, `Text`,
and `Image`.

## Color schemes

A preset authors exactly **three** colors and `zaparoo_app::palette`
(`rust/zaparoo-app/src/palette.rs`) derives every other role from them,
through a semantic tier (below) before it reaches components:

| Authored | Role |
|---|---|
| `primary` | Page background, and the base every surface mixes from |
| `accent` | Focus, selection, and every highlight in the UI |
| `text` | Primary content color |

There is no fourth *authored* color, presets still author exactly three
hexes. The semantic tier below is derived, not authored, and exists because
state markers (the favorite heart, the Hidden badge) used to ride directly on
`accent` too, a convention that assumes a dark accent and breaks on a
mid-luma one.

Two roles do not derive. `scrim` is always a dark veil, because its job is to
separate a panel from what sits behind it whichever direction the preset runs.
`error` is a semantic constant: deriving it from the accent would make an
amber preset signal danger in amber.

Derivation direction follows `up = luma(text) > luma(primary)`, so light presets
work without a separate ladder. Slint's `color.brighter()`/`color.darker()`
scale the HSV value and do nothing to pure black, so the palette mixes channels
explicitly instead, and components must too.

`marker-outline` (below) does not mix toward `primary`/`text` directly, that
axis is what silently ran backwards on the `zaparoo-light` preset. It mixes
toward `light_pole`/`dark_pole` instead, the same two colors ordered by luma
(`up ? text : primary` / `up ? primary : text`), so the outline is always the
pole opposite the marker's own luma regardless of which of `primary`/`text`
happens to be light on a given preset.

### Semantic tier

Standard token pipelines run primitive → semantic → component. Three semantic
roles sit between the three authored hexes and the ~20 component roles:

| Role | Job |
|---|---|
| `on-accent` | Body text, glyphs, and control fills sitting on the solid selection fill: the inverted row content, the favorite heart on a selected row, the toggle track on a selected row |
| `on-accent-muted` | Subordinate on-accent content, tag suffixes, the "off" toggle track on a selected row |
| `marker` | Fixed-hue state marker, the favorite heart and the Hidden badge, kept independent of `accent` so a favorited tile can't blend into the focus ring |

`on-accent` starts from whichever of the preset's own `primary`/`text` already
contrasts better against `selection-fill` (the accent at reduced chroma; see
"Colors" below), then walks that color's OKLCh lightness (holding its own
chroma and hue) until it clears 4.5:1, so it stays tied to the preset's
identity rather than snapping to flat black or white.
`on-accent-muted` is the same hue/chroma walked toward `accent` until contrast
lands in the 3.0–4.5 band. `marker` is a fixed warm-red OKLCh hue (~29°,
matching the iOS-red/heart convention), rotated in 90° steps away from
`accent`'s own hue when they would collide within 40°, with lightness fitted
per preset for ≥3:1 against `surface-card`. It is a semantic constant rather
than a derived hue for the same reason `error` is: deriving it from the
accent would make an amber preset signal "favorited" in amber.

### OKLCh derivation ladder

The neutral surface ladder (`bg-panel`, `surface-card`, `border-subtle`,
`border-mid`, `text-variant`, the pressable edges) stays on the old per-channel
sRGB `mix()`, it only mixes near-neutrals, where the error is small. Anything
that carries the accent's own hue, the two logo ramps, `on-accent`,
`on-accent-muted`, `marker`, is derived in OKLCh instead (Björn Ottosson's
perceptually uniform space), holding chroma and hue fixed while only
lightness moves. sRGB per-channel lerp does not preserve chroma: mixing a
saturated accent toward a near-black or near-white pole desaturates it along
the way, which is what made a focused amber tile read near-white and a
focused blue tile read closer to brown than orange before this ladder existed.
Gamut-fitting (`gamut_fit` in `palette.rs`) reduces chroma via binary search at a
fixed lightness/hue when a requested OKLCh coordinate falls outside sRGB,
lightness and hue are never altered, only chroma, and only as far as needed.

**Guardrail.** `clamp_accent(accent, primary)` walks an authored (or, later,
user-supplied) accent's OKLCh lightness away from `primary` until it clears
4.5:1, preserving hue and chroma. Inert for every shipped
preset, they already clear this floor, but is what makes the whole ladder
safe to seed from an arbitrary hex rather than only the curated ones, ahead of
any future custom-palette config surface.

`rust/frontend/src/theme.rs` pushes the derived roles into the `Theme` global,
which is what components read. Never branch on scheme ID in
a component or hardcode a preset color outside the catalog. `zaparoo-dark` is
fallback for missing, unknown, or removed IDs.

### Preset catalog

19 presets ship. **Zaparoo Dark**, **Zaparoo Light**, and **Classic Purple**
are the three original Zaparoo themes (renamed from `zaparoo-black` /
`zaparoo-white` / `midnight-amber` in round 6 so the id describes the
preset rather than an implementation detail; Classic Purple's triad was
further retuned in round 7, see below). **Nord**, **Dracula**, **Synthwave
'84**, **Gruvbox**, **Everforest**, **Solarized Dark**, **Rosé Pine**, and
**Oxocarbon** cover the editor/terminal world. **Amber Phosphor**, **Green
Phosphor**, **Neo Geo**, **NES**, **Virtual Boy**, and **Game Boy** are
documented retro/console references. **Flexoki Paper** and **Solarized
Light** join Zaparoo Light as the light-register options. None of these are
invented colors, every triad is `primary`/`accent`/`text` picked from that
theme's own published palette, with two exceptions where a real value was
deepened to clear a guardrail: Game Boy's background sits below the real
DMG value so text/bg clears 7.0:1, and its text uses the real DMG palette's
lightest tone (`#9bbc0f`) rather than its second-lightest, which additionally
lets it clear `text-primary`/`border-mid`'s 4.0:1 floor; Everforest's
background sits a few steps below its own published `bg_dim` "hard" tone
(`#1e2326`) for the same `text-primary`/`border-mid` reason, `#1e2326` itself
falls just short at 3.98:1.

**Round 5 shipped 24 presets; round 6 pruned to 11; round 7 grew back to
19.** Round 6 kept Zaparoo, phosphor, and console presets unconditionally as
the identity and differentiated end of the catalog, and cut everything else
that read as a near-duplicate of one of them: `catppuccin-mocha`/`-macchiato`/`-frappe`
(next to Dracula, same dark-purple-on-slate register), `tokyo-night`,
`one-dark-pro`, `nightfox`, and `kanagawa-wave` (all blue-accent-on-slate,
next to Nord), `monokai` and `gruvbox-dark` (no console/phosphor counterpart
distinct enough to earn a slot at the time), `rose-pine` and
`everforest-dark` (same reasoning), and `ayu-dark`.

Round 7's problem was the opposite: the round-6 survivors fixed redundancy
but left several presets reading as near-duplicates of *each other*
(Classic Purple/Dracula/Nord/Synthwave '84 are all "dark bg + one accent,"
and Neo Geo/NES/Amber Phosphor cluster the same way), with no room for a
preset whose *background register* differs rather than just its accent hue.
Round 7 re-added Gruvbox and Everforest (this time judging them as
distinct, Gruvbox's neutral warm-grey background and Everforest's
blue-green slate are backgrounds nothing else in the catalog covers, not
just new accent hues on the same near-black canvas Neo Geo/NES/Amber
Phosphor already occupy), added Solarized Dark (deep teal-black, its own
register) and Rosé Pine (purple-black bg, but a rose-pink accent rather
than Dracula's violet), added Oxocarbon (true neutral near-black + electric
cyan, a modern/SaaS register with no precedent in the catalog), and added
Game Boy as a third retro-console preset. Two accent-hue near-collisions
were accepted rather than treated as automatic disqualifiers, matching how
the existing catalog already tolerates Classic Purple/Amber
Phosphor/Neo Geo sharing the amber-orange family: Oxocarbon's cyan sits
close to Solarized Dark's, and Gruvbox's orange sits between the
NES/Virtual Boy red-oranges and the Classic Purple/Amber Phosphor/Neo Geo
amber-oranges. In both cases the background register (not the accent hue)
is what earns the slot, so a nearby accent hue on a genuinely different
background was judged as distinct rather than redundant.

`gruvbox-light` cleared every guardrail in round 6 but was cut anyway: on a
light page the accent must sit dark to clear `clamp_accent`'s 4.5:1 floor,
so its selected row lands on `#af3a03`, cream text at 5.4:1, technically
passing but reading as a heavy brown next to near-black body text. That
tension is structural to light presets with warm accents, not a tuning miss
that a different hex would fix, and round 7 didn't find a fix for it either
Gruvbox Light still doesn't ship. Zaparoo Light's cool blue (`#0a63c9`,
5.19:1) carried the light-preset slot alone through round 6.

Two guardrail floors were relaxed in round 5, kept relaxed since:

- `text-primary`/`surface-card` contrast: AAA 7.0:1 → AA 4.5:1.
  `text-primary`/`bg-deep` stays at 7.0, the primary background is the
  highest-traffic surface and keeps the stricter floor; only the *card*
  surface (mixed partway toward text/accent) relaxes. This is a legitimate
  AA guarantee in its own right, not a number tuned to a handful of
  presets.
- The focus ramp's *primary*-rung chroma-retention floor: 45% of the
  accent's own OKLCh chroma → 33%. The *shadow*-rung floor stays 55%, sRGB's
  own gamut holds less chroma at high lightness regardless of color space,
  which is why the light end needed the lower floor and the dark end didn't.
  Dracula's purple (~39%) and Synthwave '84's pink (~38%) both still rely on
  this relaxation.

Round 6 documented Solarized (both variants), Catppuccin Latte, Everforest
Light, Rosé Pine Moon/Dawn, and Night Owl as unable to clear the catalog
even with those two floors relaxed. Round 7 revisited that list and found
the real blocker for several of them wasn't the palette itself but which of
the theme's *own* published colors was picked for `text`: Solarized's
default body text (`#93a1a1` dark-on-dark, `#586e75` light-on-light) is
deliberately soft for reduced eye strain, and that softness is exactly what
fails `text-primary`/`bg-deep`'s 7.0:1 floor. Substituting Solarized's own
higher-contrast tone, `base2`/`base02` on the dark variant, `base01` on the
light variant, both still colors Solarized itself publishes, not invented
ones, clears every guardrail with room to spare (12.3:1 and 12.1:1
respectively). The same substitution (a theme's own darker ink in place of
its default body text) is what unlocked Flexoki Paper. Catppuccin Latte,
Everforest Light, Rosé Pine Moon/Dawn, and Night Owl were not revisited in
round 7 and remain out, each fails a *different*, deeper guardrail
(`clamp_accent`'s 4.5:1 floor, which would silently mutate the authored
accent away from its real hex; the `text-label`/`bg-deep` 3:1 floor; or
`tile-edge` failing to read as more saturated than the card) that would need
its own justified substitution to fix, not just a swapped text tone.
Revisit only deliberately.

Adding or removing a preset touches: `CATALOG` in
`rust/zaparoo-app/src/palette.rs` (its order is the picker order) and the
id-count and named-id assertions in its `catalog_order_is_the_picker_order`
test; the display name in `SettingsLabels`'s `color-scheme` function in
`rust/frontend/ui/settings.slint` (a literal `@tr()` per id so the translation
catalog picks it up); `rust/zaparoo-app/tests/fixtures/palette_golden.txt` and
the case counts in `rust/zaparoo-app/tests/palette_golden.rs`, which pin every
role of every preset at every intensity; and, for a rename specifically, every
`rust/zaparoo-core/src/{config,persist}.rs` test fixture that hardcodes the
old id as an example value (not validated against the catalog, but kept in
sync for clarity). The Settings picker lists `palette::ids()` directly, so it
needs no change. The golden fixture was captured from the retired Qt build,
whose tests enforced the contrast guardrails this section describes; nothing in
the current tests re-checks those floors.

**Round 10 reordered the catalog** from plain addition-history order (each
round's new presets appended at the end, which read as random rather than
deliberate on the picker) into family blocks: the three Zaparoo/identity
presets first, then the six retro/console presets, then the eight editor/
terminal presets, then the two light presets, alphabetical by display
name within each block. No id was added, removed, or renamed; this is a
pure reorder of the catalog.

Selection applies live and persists as `[settings] color_scheme` in
`frontend.toml` plus `state.toml`. Tinted glyph rasters are cached per key,
size, and color, so a scheme change re-rasterizes them; custom and full-color
artwork remains unchanged.

Status icons (`resources/images/status/`), the general UI glyph set
(`resources/images/icons/`), and the controller button and D-pad glyphs
(`resources/images/buttons/<style>/`) are all SVGs. `GlyphSource.glyph(key,
size, color)` in `chrome.slint` hands them to `rust/frontend/src/glyphs.rs`,
which rasterizes each at its exact painted size with the color baked in, so the
glyph is a flat tint rather than a ramp. Every source SVG is authored
white-on-transparent, and a raw white glyph disappears on a light preset whose
`bg-bar` resolves lighter than white; callers pass `Theme.text-primary` (or
another in-scope text/accent role for context, e.g. `Theme.logo-focus-primary`
where a glyph shares a slot with tinted cover art). A fully transparent color
keeps the artwork's own colors, which is how the two-tone favorite heart
renders: `glyphs.rs` maps its fill and keyline to `marker` and
`marker-outline` before rasterizing.

Where the bitmap face is in use (`Sizing.pixel-grid`: CRT, and MiSTer outputs
under 400 px tall) the small glyphs come from hand-drawn pixel art instead
(`resources/images/pixel/`): the status icons, the setup rows' icons and
warning mark, the stand-in icons, the list and tile heart, Filter, the scroll
and chevron arrows, and the keyboard's Search, Check and Shift glyphs. A
vector icon squeezed into 6-9 px turns to grey blur, and these are drawn on
their own few-pixel grid. `glyph()` passes the pixel-grid flag to Rust with
every request, and Rust blits the art at the largest whole multiple of its
grid that fits the slot, centered on whole pixels, with no anti-aliasing, at
2x at most; a slot smaller than the art, one three times its size or more (the
same icon as a Hub tile's art), or any HD output, gets the vector source. The
help bar's controller buttons (`resources/images/pixel/buttons/`, one folder
per button style) are 11 px art for the 240p bar; a slot of 16 px or more, the
grid their vectors are drawn on, gets the vector. The heart's `#` and `+`
cells are its fill and keyline, so it keeps the same two marker roles. A new
small glyph that shows on CRT gets art there too.

The header shows each controller's battery as a gamepad with its charge inside
(`status/ControllerEmpty`, `Low`, `Half`, `Full`, on the same steps as the
header's own battery glyph), before the battery reading, in Core's order, four
at most (`zaparoo_app::controllers::header_pads`), where a pad running low is
never the one left out. A wired pad, or one whose charge Core cannot read,
gets none. A charging pad has the charging bolt tucked against it, and a pad
that is low or empty with nothing charging it is drawn in the error color. No
percentage goes with them; the percentages live on the Controllers page's
cards. The compact header (240p and the CRT profile) shows both sets side by
side while they fit between the logo, or the title where it shares the line,
and the clock. When they don't, the controller glyphs take turns with the
status icons, a hard cut every `Motion.header-cycle-ms`. While they take
turns, the icons keep the wider set's room throughout, so the title, the
profile and the clock never move, and the status icons also hold one
`status/ControllerLow` glyph while some controller is running flat, so the
warning shows on both turns. Under Reduce motion the status icons stay.

The Controllers page (`ui/controllers.slint`) is laid out to stay still.
Every figure comes from `zaparoo_app::controllers::page_layout` and is
fixed per scene: four card slots across the top (at 240p and on the
bitmap face, two lines of two compact lines: name, battery bar, reading),
the search's status line, a found list with the rows it has room for, and
the Paired controllers row pinned to the bottom under a rule. A card keeps
its slot while the page is open; one that disconnects leaves its slot
empty rather than pulling its neighbors along. The found list only
appends, scrolls only to keep the cursor on it, and keeps a device listed
after Core stops reporting it. Nothing on the page animates but the
cursor. The battery bar is drawn with rectangles: an outline, a nub, and
a charge in the error color when the pad is running flat; a charging pad
adds `icons/Charging` after its reading, and a pad with no battery reads
`Wired` with no bar.

## Two registers

Everything in the frontend is drawn with one of two visual treatments, and
which one a component gets follows from what the component *is*, not from
where it happens to live on screen.

- **Grids and commitments get physical treatment.** Tiles (`Tile` in a
  `PagedGridView`), `LetterJumpModal`'s A–Z keypad cells, and
  standalone commitment buttons (`DialogModal`'s OK / Cancel / No / Yes) are things
  you pick up and press, a raised plate on `PressableSurface`, a chromatic
  front edge, an accent focus ring, a press-down on activation. See
  "Pressable front edge" below.
- **Vertical option lists get typographic treatment.** `BrowseList` rows,
  `SettingsRowView` rows, `ContextMenu` rows, and list panel rows are all
  the same interaction, scan a list, pick one, and are read, not handled: no
  fill or border at rest, and selection is inverse video, the list's
  `SelectionCursor` fill swapping foreground and background rather than lifting
  off the page. See "Inverse-video rows" below.

An earlier version of this split ran the other way: `ContextMenu` and
list panel rows were raised buttons on the reasoning that "a menu entry
*is* a button." That put a Settings row and the list panel row it
opens, literally the same choice, continued, in opposite registers, and cost
real legibility doing it. At 240p, a `ContextMenu` row (`Sizing.pct-h(6)` = 14px)
has 2px of `press-edge-height` plus a 3px border/ring band on each side, leaving
6px of clear face for an 8px bitmap glyph, the label painted *on* the focus
ring rather than inside it, on the app's smallest interactive text. A solid
accent-filled row is also a stronger low-resolution focus cue than a 1px ring
plus a 2px edge. Reclassifying them lost nothing from the app's physical
identity: tiles carry that identity (on screen essentially always, taking the
press-in on every launch), not menu rows next to them, and flat rows next to
a bright anchored tile make the tile read more like the object it is, not
less.

Both idioms come from the same constraint: this is software rendering on
hardware that cannot composite. A raised button is what depth looks like when
all you have are filled rects and two flat colors on adjacent edges. Inverse
video is what selection looks like under that same limit, no tint, no shade,
so you swap the two colors you already have. Neither idiom is decoration for
its own sake; each is the cheapest correct answer to "how does this state
read" given no shaders, no gradients, and no alpha compositing over busy
content.

Resolution, not geometry, does the era-signalling. The row geometry and the
inverse-video mechanic are identical at 1080p and at 240p, what changes is
`Theme.bitmap-fonts` (the 6x8 bitmap face, quantized to 8/16px strikes), which
auto-engages on the CRT path and at 240p on MiSTer. A solid accent bar with near-black
text at 1080p in Noto Sans reads as high-contrast modern chrome; the same bar
in the bitmap face at 240p reads as a DOS-terminal flash. The geometry never
branches; only the font and the pixel density shift the connotation.

That also sets the refusals that keep this from tipping into retro pastiche:

- No monospace for ordinary lists. The build embeds no monospace face, and
  one added later is for diagnostic/log text only, see "Fonts" below.
- No scanlines, glow, or box-drawing chrome anywhere in the UI.
- No blinking block cursor. `SelectionCursor`'s flash is a single one-shot cue
  on activation (see "Sanctioned one-shot cues" in `docs/slint-gotchas.md`),
  never a persisting blink, the animation-cost rule in `AGENTS.md` bans
  looping cues over content regardless of theme.

Integer-pixel precision (see "Integer-pixel drawing" below) is not only a
240p/MiSTer concern. At 4K, a glyph run that straddles a half-pixel or a card
edge that lands on a fractional coordinate is the difference between "this was
designed" and "this is nostalgic clip art", softness reads as sloppiness at
high resolution even though nothing is functionally broken.

## Cards: focusable surface recipe

Card means selectable surface that guarantees content contrast regardless of
page background. Keep opaque card plates under cover art; future custom
backgrounds must not weaken art, caption, or focus contrast.

| Property | Value |
|---|---|
| Fill | `Theme.surface-card` |
| Static border | `Sizing.card-border-width`, `Theme.border-mid` |
| Focus border | `Sizing.focus-border-width`, `Theme.accent` |
| Outer/card radius | `Sizing.radius-md` |
| Nested control radius | `Sizing.radius-sm` |
| Inset | `Sizing.surface-pad` (see "Surface containment") |

Tile bodies, browse cards, detail panes, and About body use `radius-md`.
Settings rows, modal buttons, menu/picker rows, nested list selection,
toggle tracks/handles, and rapid-scroll chrome use `radius-sm`.
See "Toggle rows" below for the track/knob color rule. Handle insets preserve
integer centering.

### Tile focus ring

A grid's focus ring is `FocusCursor` in `focus.slint`: one accent-bordered
rectangle, `Sizing.focus-ring-width` thick, inset `Sizing.pct-h(0.4)` inside
the focused cell. `PagedGridView` draws it over the page rather than on the
tile, glides it between adjacent cells, and moves it down with the face during
a press (`press-y`), so ring and face never separate. The selected tile itself
sets `own-ring: false`. `Tile`'s own ring, two stacked filled rectangles (an
outer accent rect and an inner `surface-card` mask) inside the card edge, is
what the held tile in a Move session draws.

`PressableSurface` in `tiles.slint` (`DialogModal`'s buttons and
`LetterJumpModal`'s letter cells) draws the two-rect construction when
`focused`, inset inside the face rather than outset (the surface clips). This
gives a focused modal button a solid accent band, like a focused tile, instead
of the older thin border color/width swap. The face's own border
(`border-mid`, `card-border-width`) does not change with focus, the ring is
additive, not a replacement for the resting border.

Ring *thickness* is not shared with `Tile`, though, `PressableSurface`
derives its own `ring-gap`/`ring-width` from `Sizing.card-border-width`, the
same token that already draws the row's own resting border. Two earlier
versions got this wrong in opposite directions: a screen-relative percentage
(matching `Tile`'s own tokens) ate ~38% of a short pressable row's face
height on top of its existing static border and press edge, three
concentric frames reading as clutter instead of one clear "this is focused"
cue. (This history predates `ContextMenu` and the list panel moving off
`PressableSurface` entirely, see "Two registers" above, but the fix still
governs every remaining `PressableSurface` caller.) Rescaling that same
percentage to the row's OWN height instead floored to exactly 1px at every
real resolution tier, no heavier than the row's resting border, so focus
read as barely more prominent than idle chrome. Deriving from
`card-border-width` fixes both by construction: `ring-gap: card-border-width`,
`ring-width: card-border-width * 2`, the band is always exactly double the
resting border's weight, and both scale together off the same token, so they
can't drift out of relative proportion at some resolution neither was tested
at. The resting border itself stays untouched (still additive, per above),
and the ring construction (two stacked filled rects, `Theme.accent`) is
unchanged, this is a thickness-derivation fix only.

Thickness alone was still not the whole fix. `Tile`'s own focus cue is not
ring-only: the caption dims to `Theme.text-label` at rest and brightens to
`Theme.text-primary` when focused, and bundled artwork/logos swap
`logo-primary` → `logo-focus-primary` the same way. `PressableSurface` callers
(`DialogModal`'s buttons, `LetterJumpModal`'s letter cells) never picked up
that half, their label text sat at `Theme.text-primary` unconditionally, so
every unfocused row already looked fully lit and the ring was the only signal
carrying focus at all. Each of those now dims/brightens its own label the
same way `Tile` does, so two independent signals reinforce each other. Rows
with only one possible focus target (`focused: true`, no other row to
contrast against, `LogUploadModal`, `CardWriteModal`) are left alone;
there's nothing for dimming to distinguish there.

Tiles use a physical front edge inside their existing cell footprint. Activation
lowers artwork, caption, and ring together without scaling cover art.

### Launch feedback stays on the control that was pressed

Accept dispatches immediately; feedback never delays the action. Work that
finishes in the same turn retires its feedback with it. A launch or deferred
route keeps the accepting control down (`press_feedback::keep_held`) until the
work resolves, fails, or the frontend goes dormant behind the game it started.
A cap (`HOLD_MAX_MS`) releases anything still held after ten seconds: a Core
that never answers must not leave a tile pushed in.

The reason to keep it there rather than in the header is that the eye is on
the tile that was just pressed, and on a handheld at arm's length or a TV
across a room the status line is nowhere near it. No WCAG criterion governs
where feedback is placed, so this is a usability rule, not an accessibility
one; what accessibility does require is that a held state carry a 3:1 step
from its resting state if colour is the only difference, and that it have a
form under Reduce Motion.

The header line is the second, worded cue, on the same pattern as a hidden
tile's muted edge plus its worded reason. It waits out `CUE_DELAY_MS`
first, so a launch that answers quickly never flashes a word into the header
and away again. Nothing floats on the tile itself: no spinner, no badge, no
looping cue over content.

### Hidden and disabled tiles, muted material, never a badge

A tile that isn't in its normal, fully-live state, a user-hidden game,
folder or system, or a Hub tile whose live precondition isn't currently met (Resume
with no history, Update with no internet, a category Core hasn't confirmed)
never disappears and never fades its text or icons. The cues, none of them
a floating badge:

- **Muted front edge**, the glanceable cue, visible on every affected tile
  at once, focused or not. `Tile` in `tiles.slint` swaps its surface's
  `edge-color` from `Theme.tile-edge` to `Theme.border-mid` (the same neutral
  "resting card edge" role `PressableSurface`'s own static border already
  uses) whenever the `GridCell` is `hidden` or `disabled`. No new palette
  engineering, reusing
  an existing neutral role is the point.
- **Veiled art** on a hidden game or folder: a static card-colored veil
  over the art box only, so the cover reads as set aside. The name caption,
  the system label and the heart draw above it at their normal colors, so
  no text loses contrast. A hidden list row keeps its name in
  `Theme.text-variant` instead.
- **The eye-off icon** in the focused item's info line, the detail cue. A
  games screen never words it: no `Hidden` in the caption or the tags.
  Non-captioned tiles (Hub, Systems) have no info line, so their reason
  surfaces through the screen's `ActiveLabel` (a `tags` suffix) while that
  tile is focused.

The muted edge replaces an earlier "Hidden" corner-pill component (`TileBadge`, since
removed) and a considered opacity-based "disabled" treatment. Both were
rejected for the same reason: a raw alpha multiplier has no contrast floor.
Measured against this app's own derived `zaparoo-dark` palette, icon+label at
40% opacity landed at 2.1:1 resting / 3.6:1 focused contrast against the tile
face, both fail WCAG AA text contrast (4.5:1), and the resting case fails
even the 3:1 floor for non-text UI components. Every other semantic color in
this app (`accent`, `on-accent`, `marker`) is explicitly OKLCh-walked to
guarantee a minimum ratio; an opacity trick was the one state cue that
wasn't. Icon/label color for a hidden or disabled tile stays locked to the
tile's normal resting tier permanently (focused or not) instead, the exact
color every tile's unfocused state already ships, so it inherits that
state's already-passing contrast for free, with no new number to get wrong.

A badge was also the wrong shape for the job on its own terms, independent of
contrast: UX writing on disabled-state design consistently flags that a
disabled control giving no reason why is a discoverability failure ("users
wonder why it is not available"), and badge-design guidance separately
warns against overlay pills as clutter when they compete with the content
they're stuck on. Reusing an existing screen surface for the reason (rather
than adding a new overlay) avoids both: it's read, not scanned for, and nothing
new is drawn on top of the artwork.

### Notification badge

`NotificationBadge` (`tiles.slint`), through `GridCell.badge`, says that
something new waits for the user in the place a tile opens. It is not a
state of the item, which is what the rule above keeps off tiles.

- **Only on a tile that opens a place**: a Settings page, or a Hub tile for
  one. Never on a game, a folder of games or a system, where it would sit on
  artwork and compete with the heart.
- **Something new**, since the user last looked. Opening the place clears
  it, whether or not what is wrong was fixed; the place itself still says
  so. A problem that went away and came back is new again. A badge that
  never clears is one nobody reads.
- **A dot (`-1`) or a count.** A count is of things to do in that place,
  one per row there, and reads "9+" past nine.
- **It passes up**: a tile that opens Settings carries what Settings' own
  tiles do.
- **In words when focused**: the caption under the grid adds `Labels.badge`
  after the name, so the badge is never the only cue.
- **Drawn half off the top right corner**, over the focus ring, with a gap
  of `bg-deep` cut around it. Inside the tile it covers the glyph. The top
  left belongs to the heart.
- `marker` fill with `on-marker` text (4.5:1 on every preset). Never
  `accent`, which means focus.
- **On the CRT, always the dot**, as a square of six whole pixels. A count
  at 240p is a few pixels tall, and the caption gives it.

### Folder rows, the icon until artwork arrives, a disc token on disc sets

A folder draws the folder icon. When Core reports artwork for it, the art
replaces the icon once it has loaded; the icon never gives way to a blank
slot, and it stays when the request finds nothing. The folder's art is asked
for by its path, never by a media id, so a folder's own artwork wins over
that of the game inside it.

A folder holding the discs of one game is a single launchable row. Its dim
suffix leads with the disc Accept launches, in the same compact token a
separate disc file carries (`D1`), and its menu's `Choose disc` lists the
rest.

Search results work the same way for one title's versions. Core groups the
search by title and system, so regional releases, revisions and copies in
other folders are one row, carrying the version Core would launch. Its dim
suffix keeps that version's tags and adds the count (`US (3)`),
and its menu's `Choose version` lists every version the search matched,
told apart by their tags and, where those match, by the folder each copy
sits in (`Hacks`, `Mario`), or where those folders share a name, by the
first folder where their paths part (`fat` and `usb0`). Favorites and Recently
played stay one row per file: they hold the files the user chose.

### Items without a picture, a small faint icon

Where a picture is missing, `StandIn` (`ui/tiles.slint`) draws an icon for
what the item is, at a third of the art box (on CRT at least 17 px, the widest
of the pixel art) in `Theme.stand-in-ink`, the logo ink drawn back toward the
card so it is faint on light schemes too. A library without artwork is a page
of these, so they have to stay quiet: the same icon at full size in the logo
ink turned such a grid into a wall of outlines. The selected tile's icon takes
the focus ink, and the details pane's keeps the faint one.

| Item | Icon |
|---|---|
| Game | `icons/Game` |
| Item of a Media system | `categories/Media` |
| Item of a Software system | `categories/Software` |
| Script in a deck that names no game, card in a deck | `icons/Script`, `icons/Card` |
| File, image that cannot be read | `icons/Document`, `icons/ImageOff` |
| Anything else | `icons/File` |

`zaparoo_app::media_list::StandIn` owns the table, and `missing_art` beside it
the order of what is tried first: the system's `custom/covers/` image, then
`covers/default`, then the icon. The grids of lists that mix systems try the
system logo before `covers/default`; the details pane names the system beside
it, so it never shows the logo. The slot stays blank while art, a logo or the
user's image is still loading, except in the file browser, where the file icon
holds a preview's place.

An icon that is the tile's own identity is not a stand-in and keeps its full
size: folders, decks (two thirds of the box in the details pane), and
everything on the Hub, a pinned game without art included, where a small faint
icon among full ones would read as disabled. A category without art of its own
shows `icons/Shapes`.

### Inverse-video rows (browse lists, Settings rows, menus, and pickers)

Browse lists and Settings rows are both one containing card with flat rows;
never turn every row into a separate raised button. The selected row fills
solid with `Theme.selection-fill` and most content on it, label, value text,
chevron, and the dim disambiguating tag, flips to `Theme.on-accent` (or
`Theme.on-accent-muted` for the tag), the semantic-tier role walked to ≥4.5:1
against that fill (see "Semantic tier" above). The favorite heart flips to
`Theme.on-accent` too rather than `Theme.marker`, `marker` is tuned for
legibility against `surface-card`, not against the solid selection fill.
Nothing moves: no rail, no inset, no push-in. A
text row is not a button, so it doesn't get a button's depth cue.

`ContextMenu` and list panel rows follow the identical recipe against
their own `bg-panel` host instead of a `surface-card`: the same
`SelectionCursor`, the same fill-plus-`on-accent` swap, no separate row card
nested inside the panel. The color-scheme picker's swatch-preview border is
the one row element with a per-register color: it sits at `Theme.text-label`
at rest (a mid neutral guaranteed ≥3:1 against `bg-deep` on every preset, so it
separates a near-black or near-white swatch from the row) and flips to the
cursor's `content` color on the selected row, the same fix the favorite heart
uses against the solid selection fill.

Activation is a one-shot inverse blink: the fill and its content hard-swap
colors for `Motion.press-ms`, then swap back, rather than a crossfade. This is
deliberate, punchier, era-correct for the DOS-terminal-flash half of the
[Two registers](#two-registers) language, and two repaints total instead of
one per animated frame. Under Reduce Motion (`Motion.enabled: false`) the
blink resolves in a single frame and is effectively invisible, the same
convention every other one-shot cue in the app follows.

The fill is not part of the row, so it can travel between rows:
`SelectionCursor` in `focus.slint` owns the rectangle, the flash and the two
swap colors, and each row paints an inverted copy of itself inside a
`SelectionClip` bounded by the fill's current band. See "Selection motion"
below.

The highlight lives once in `SelectionCursor` so no two lists can drift
apart, each list mounts one, paints each row's inverted copy from the
cursor's `fill` and `content` colors (`content` is `Theme.on-accent` outside a
flash; see "Semantic tier" above), and forwards its host's
`activate-pulse`/`release-pulse`/`screen-settling`. `release-pulse` and
`screen-settling` only cut a flash short; they don't hold it open past
`Motion.press-ms`. What does hold it is `press-held`, for as long as the router
keeps the accepting row down before it dispatches. Toggle rows are exempt from
the flash (`flash-enabled` is false on them): the knob slide is their own
activation cue. See "Toggle rows" below for how the track/knob colors work on
a selected row. `ContextMenu` and the list panel bind only `press-held`:
they close on accept rather than settling back into an idle list, so there is
no pulse to cut short and no `screen-settling` transition to forward.

The physical register still stays visible in the same app, tiles carry it on
every launch, `DialogModal`'s buttons and `LetterJumpModal`'s keypad carry
it inside modals, so this isn't the language collapsing into one idiom, just
narrowing physical treatment to things that are genuinely objects rather than
list choices. See "Two registers" above.

#### Selected-row text weight

Dark-on-light (inverted) text suffers irradiation, it reads as thinner
than light-on-dark text at the identical weight, a real optical effect,
not a rendering bug. Resting rows are `Theme.text-primary` on
`Theme.surface-card`; a selected row is `Theme.on-accent` on the solid
`Theme.selection-fill`, the inverted case. Round 8 added a weight step to
correct it: the selected copy of a row, the one painted inside the
`SelectionClip`, draws at `FontWeight.medium` and the resting copy at
`FontWeight.normal`, in `SettingsRowView` (`content-weight`), `BrowseList`
(through `MarqueeCaption`'s `caption-weight`), `ContextMenu`, and
the list panel alike. The goal is parity with the resting row, not
emphasis, `FontWeight.medium` is deliberately one notch, not a jump to
bold. It resolves to a real cut rather than a synthesized one: the binary
embeds static `resources/fonts/NotoSans-Medium.ttf` and
`NotoSans-DemiBold.ttf` instances beside `NotoSans.ttf` (imported in
`ui/app.slint`), because Slint only rasterizes a variable font's default
instance.

No-op under `Theme.bitmap-fonts`: the CRT/240p 6x8 face has a single
strike, and unantialiased 1-bit text has no irradiation to correct in the
first place, the same reasoning `Theme.font-ui`'s bitmap branch already
gets a pass on for size (see "Type ladder" below).

Panel-width measurement (`desired-panel-w` in `ContextMenu`, `desired-w` in
the list panel) must size against the *selected* weight, not the resting
one, or the widest label can elide the moment it becomes selected, both
measure every label in a hidden `VerticalLayout` fixed at `FontWeight.medium`
for exactly this.

#### Info rows only report

`ControlKind.info` rows (the Online page's Status, Warp and remote Status)
show a live value and nothing else. The value sits flush right in
`Theme.text-label`, there is no chevron, and the cursor steps over the row:
`Row::is_navigable` in `zaparoo_app::settings` is false for it, and it does
not count toward the "N/M" position cue. A value row drawn as a picker with
no options took focus and drew a chevron but did nothing on Accept, which
read as a broken button next to the action row beside it.

#### Disabled controls

One rule for every control that cannot be used right now, on every screen:
a Hub tile whose precondition is not met, a Settings row waiting on an
account or on another job, a snapshot this Zaparoo cannot restore.

1. **It stays, and it takes focus.** A controller has no hover: focus is the
   only way to ask a control what it is and why it is unavailable. Skipping
   it hides the reason and makes the cursor jump past a row the user can
   see. (The exception is a row that was never a control: an info row only
   reports, so it is skipped. See "Info rows only report".)
2. **It is muted through its color tier, never through opacity.** A raw
   alpha multiplier has no contrast floor; see "Hidden and disabled tiles"
   for the measurement. A Settings row drops its label and value to
   `Theme.text-label`, or `Theme.on-accent-muted` under the selection fill.
3. **It says why, in text the screen already shows.** The Hub's active
   label, a captioned tile's tag suffix, a list row's detail column, or the
   Settings hint line, where `SettingsLabels.disabled-reason` replaces the
   row's description. No badge, no dialog on Accept.
4. **The help bar stops offering Accept.** The help bar is the contract for
   what each button does. A control that will not act must not advertise
   "Open", "Change" or "Select"; the bar shows Move and Back only.
5. **Nothing acts on it.** Not Accept, not Left or Right on a toggle, not
   the pointer. In Settings every input path asks `blocked` in
   `frontend::settings` first, so a new path cannot forget. It gets no
   press cue either: `press_feedback` gives a disabled control no target.

Rules 4 and 5 go together. A disabled row that still showed "Select" and
then did nothing on Accept read as a broken button; a muted row with its
reason on screen and no Accept in the bar reads as what it is.

Where this applies today:

| Control | Why it is unavailable | Where the reason shows |
|---|---|---|
| Hub tile (Resume, Update, a category) | no history, no internet, not confirmed by Core | active label suffix |
| Online toggles, Schedule, Manage backups | no linked account (`needs_online_link`) | Settings hint line |
| Cloud backup snapshot | made by a newer Zaparoo | the row's detail column |

A launcher picker row that is not ready is not disabled: it stays
pickable on purpose and shows its reason in the detail column. The rows are
the names Core gives the launchers, with the core or emulator each one runs
in that column; Default shows the launcher it means now. A core's filename
only adds to the name, so a row too narrow for both drops it
(`ListRow.value-yields`) instead of shortening the name.

The same honesty goes for a request Core refuses: name the cause when
Core's answer gives one, and fall back to the network wording only for
the rest. A backups list that fails to load says so in the modal (not
linked, no Warp subscription). A backup or restore that fails opens the
`backup` error dialog, whose body is chosen by cause: uploaded too
recently, storage full, another backup running, a game running, a restart
pending, a snapshot from a newer Zaparoo, no room on the device. Core
sends all of these as plain messages with no error category, so
`online_lists::failure` matches the phrases Core's own TUI matches
(`backupActionErrorText`); a cause it does not recognize gets the generic
body. Two earlier versions got this wrong the same way: an unlinked
device was told to check its network, and a rate-limited backup was
reported as "Online account unavailable" on an account that was working.

#### Action rows are the one row kind that centers its label

`ControlKind.action` rows (`updateMediaDb`, `runScraper`, `uploadLog`) used
to signal "this row runs something" purely by tinting the label
`Theme.accent` instead of `Theme.text-primary`, the only cue, and one that
disappeared entirely on a selected row (the label collapsed to the selected
content color regardless of control, identical to every other
selected row). Round 8 kept the tint but added a stronger, selection-proof
signal: the label centers, following Apple's own convention for an
accessory-less "runs an action now" row (Sign Out, Erase All Content and
Settings) rather than inventing a new glyph with no real precedent. It is
deliberately the *one* row kind that centers, every other row stays
left-aligned per "Two registers" above, and an embedded button (WinUI's
`SettingsCard.ActionButton`, libadwaita's `AdwButtonRow`) was considered
and rejected for the same reason `ContextMenu` and the list panel moved off
`PressableSurface`: it would reintroduce a button-shaped object into a row
register this file deliberately keeps flat and borderless.

Centered by item position (`x: (parent.width - self.width) / 2` on a label
whose width is its measured text, in `SettingsRowView`), never a full-width
`Text` with `horizontal-alignment: center` (see "Integer-pixel drawing"
below). The row's live status readout ("100,000 found", "In progress",
"Paused") moved from right-aligned-next-to-the-label to a second centered
line below it, one type size down (`Sizing.font-caption`), keyed off the
row's `status-key`. Rust adds that line and its gap to the row's height, so
the pair centers as the two-line stack it is.

#### Toggle rows

One rule, both row registers: **the track alone carries on/off + row-register
state, at maximum contrast against the row's own current background; the
knob fill always matches that same background (a hole punched through the
track), with a border in the track's own "on" color for that register**:

| | On track | Off track | Knob fill | Knob border |
|---|---|---|---|---|
| Unselected row | `Theme.accent` | `Theme.border-mid` | `Theme.surface-card` | `Theme.accent` |
| Selected row | `Theme.on-accent` | `Theme.on-accent-muted` | `Theme.selection-fill` | `Theme.on-accent` |

A tri-toggle (`ControlKind.tri-toggle`, the Online page's "All" row) is the
same control with a third knob position: left when everything it covers is
off, centred when some of it is on, right when all of it is. The centred
track is the on and off colors mixed half and half on an unselected row and
stays `on-accent-muted` on a selected one; position is still the primary
cue. It never shows its state as a word.

Before this rule, the track and the knob branched on row-selection
independently of each other, so which element carried state flipped
depending on whether the row was selected, that inconsistency, not the
switch metaphor, was what read as broken. Round 4 fixed the track/knob
inconsistency by having the knob fill mirror the row's own current
background, but on a selected row that background is the solid selection
fill, the same color the knob fill uses, so the knob visually merged into the row
itself on lower-chroma presets (Nord, Ayu, Kanagawa). Round 5 kept the
fill rule (it is still correct by construction, the knob fill is never
anything but the row's own two possible backgrounds) and added the border:
the track's own "on" color for that register, which the palette derivation
already holds well clear of the fill (`on-accent` is walked to 4.5:1 against
`selection-fill` for the selected case; `accent` is clamped to 4.5:1 against
`bg-deep`, a proxy for the unselected case), so the knob keeps a visible
silhouette on every preset with no new color derivation needed. Knob position and travel stay the
primary on/off cue in every state; the off/unselected knob-vs-track contrast
is deliberately low (`border-mid`/`surface-card` are both subtle near-card
neutrals), position, not fill color, carries that state, and the border is
what keeps the knob's own silhouette legible regardless.

### Section headings

`SectionHeader` in `chrome.slint` titles a group inside a vertical list: the
Settings form's bands ("Analog video"), Game info's Description block, and the
picker page inside the setup panel. It is a `Theme.text-label` label at
`Sizing.font-body` (semi-bold where weight exists), inset `Sizing.pct-w(2)` like
the row labels under it, on a one-stroke `Theme.border-mid` rule that runs the
row width. The same component, unchanged, on the settings card, in a modal
panel and on the detail sheet, a heading is a heading wherever the list is.

Color and a rule, not size or weight. A bigger, bolder label silently
stops working in bitmap mode: `Sizing.font-size()` quantizes `font-section`
and `font-body` to the same 8/16px there, and `Theme.font-ui`'s bitmap face
("MxPlus HP 100LX 6x8") has a single weight, so `FontWeight.semi-bold` is a
no-op and the heading is pixel-identical to a field label. What survives that
tier is a color step (`text-label` against `text-primary` rows, the same
signal the hint band below leans on) and a rectangle (the rule). `border-mid`
measures 1.5:1+ off both `surface-card` and `bg-panel` across the catalog, and
`text-label` holds 3:1 on both. The rule stays off `Theme.accent`, which
`SettingsRowView` reserves for "this row is an action" (see "Toggle rows"
above and the action-row label rule below it).

An earlier version was a full-card-width `Rectangle` filled `border-mid`
with the label inside it, mounted without the card padding so the band met
the settings card's own frame edge to edge. That only worked where there
was a frame to meet; inside a modal panel it was a gray block with margins,
and it gave one job two looks. The rule-under-label heading needs no mount
special case.

#### Settings hint band

A per-row description line under the label (round 7) did not survive
contact with 540p and CRT: a described row grew from `pct-h(8)` to
`pct-h(11.2)` and painted the description at `Sizing.font-caption`, but
`font-caption`/`font-body` both quantize to the same 8px bitmap strike under
`Theme.bitmap-fonts`, so at 240p/CRT there was no size hierarchy left and the
band clipped, and on a selected row both lines collapsed to the identical
selected content color, losing the colour hierarchy too.

Round 8 replaced it with one shared band pinned to the bottom of the
settings card, showing the *focused* row's description instead of every
described row's own line. The card frame is static: the rows scroll inside
a clipped band above a hairline `Divider`, with the hint `Text` below it.
`Sizing.font-body`/`Theme.text-label`, not `font-caption`, the same
reasoning as above, colour is the only hierarchy signal that survives the
bitmap tier, so lean on it alone rather than a size step that collapses to
nothing there.

The reservation is **two lines at the 240p/bitmap tier and one line
everywhere else**. Descriptions are authored against that tier's line
budget (`docs/content-style.md`), which is the narrowest card we ship, so
every wider tier fits them on one line and a second reserved line is a
blank band holding the rows up for nothing. What is not negotiable is that
the reservation is fixed *per tier* rather than per row: it sets the rows
viewport, so a band that grew and shrank with the focused row's
description would reflow the list under the cursor, which is the bug the
unconditional reservation was there to prevent in the first place.

A hint line is one line of the body face: 1.362 em on Noto Sans, and exactly
the font size on the bitmap face, which has no leading. Two 8px lines are
16px, where the scaled figure reserved 22px and left a blank strip under
every description. The card's position, its inset, the hint height and the
rows viewport are solved together in whole pixels by
`zaparoo_app::settings::page_geometry` and pushed through `SettingsView`;
the view does not derive them again, because a card placed on fractional
percentages put the band's clip edge between two pixels of the rule.

The divider above the band is a structural line: the rows clip and scroll
under a pinned band, so it runs the **full card width**, edge to edge like
the card's own frame, with `surface-pad` either side of it. The rows band
stops one hairline above it, so a row gliding out never touches the rule.
That is the opposite job to a `SectionHeader` rule, which runs the row width
because it belongs to the rows. See "Lines".

A right-hand detail pane (the more common modern pattern, Kodi, Android
TV, Switch) was considered and rejected: the card is already capped at
`pct-w(70)`, and splitting that horizontally at the 240p/CRT tier would
leave row labels roughly half their current width. A bottom band costs
one vertical slot, identical at every tier, and doubles as the fix for a
separate bug: because the card frame is no longer scrollable content
itself, its top/bottom edges can no longer be scrolled out of view the
way they could when the whole card lived inside the scrolling list.

### Pressable front edge

Grid tiles, modal buttons, and `LetterJumpModal`'s letter cells use
`PressableSurface` in `tiles.slint`. Its focus ring is `Tile`'s two-rect
construction reused, see "Tile focus ring" above. `ContextMenu` and
list panel rows do not, see "Two registers" above for why they moved to
the list's selection fill.

**Front edge is not a shadow.** It is opaque physical material. Grid tiles use
`Theme.tile-edge` against `bg-deep`; controls use `Theme.control-edge`, one step
further along the accent ramp, when embedded in panels. Do not describe either as
"lighter", on a light preset both are darker than their ground. The invariant
is that the control edge sits *further from the ground* than the tile edge, in
whichever direction the preset runs.

Edge top corners are square and extend behind the face by its corner radius,
while only bottom corners remain rounded. Never use black, transparency,
gradients, or shader effects. Rest exposes `Sizing.press-edge-height`; press moves
face/content down and collapses exposed bottom edge. Motion routes through
`Motion`, so Reduce motion and native 1080p MiSTer snap immediately.

**Why it reads as gloss.** Two properties do the work, and both are easy to lose
in a refactor that "simplifies" the edge:

1. The edge is *more saturated* than the face and sits well off it on the accent
   ramp. A cast shadow would be a desaturated darkening; a chromatic strip along
   the near face reads as reflected light instead.
2. Because the edge rect is `edge-height + radius` tall with square top corners
   and rounded bottom corners, its color fills the notch left by the face's
   rounded corner and follows that curvature. A highlight that follows curvature
   is the canonical gloss cue and is the larger of the two contributions.

The specular read genuinely depends on a dark ground. On a light preset the
accent-derived edge is darker than the face and reads as a correctly-lit bevel
rather than a shine. Depth survives; the shine is a dark-preset property. Any
check on the edge roles therefore asserts chromatic separation along the accent
ramp, not lightness.

## Plain text on background

Non-interactive text may sit directly on `Theme.bg-deep`:

- TopStatusStrip titles
- Section headings
- global Loading cue
- ActiveLabel selected name
- header status line (see "Header status line" below)

Use `Theme.text-primary` for primary content and `Theme.text-label` for metadata.
Use Body or larger unless space has an explicitly documented specialist role.
Pressable content belongs on card/control surface.

### Over a background image

With a background image (`docs/customization.md` → "Background") the same
text sits on the prepared image instead of flat `bg-deep`. Readability is
the image's job, not each label's: the Readable dimming holds
`text-primary` at 4.5:1 against the brightest 1% of the blurred image,
dimming toward `bg-deep` so light schemes keep their register. Secondary
labels get no floor of their own; holding them to 3:1 too darkened most
art past recognition, and the blur removes the busy detail that hurts
small text most. Lighter steps are the user's choice and may go below that.

- The help bar's band and the glass card are darker areas *of the image*,
  never a translucent fill over it at runtime; the bar and the card paint
  no fill. The bar's band is baked in when the image is prepared. The card
  can be anywhere, so the image is also prepared whole at the card's
  darkness, and that copy shows inside the card's rounded outline: the GPU
  build draws it clipped to the card, the MiSTer presenter fills the card
  from it. Either way it follows the card in the same frame, so a screen
  change never shows a solid card or a leftover dark one. Glass applies to
  each screen's main card: the browse lists, the Settings page card, About,
  the music player and its lists, and the file browser's list.
- Tile faces, cover-art plates, the detail pane's art and every modal stay
  as they are: a background never weakens art, caption or focus contrast.
- The card's position comes from the view (`GlassCard` in `theme.slint`
  sets `Backdrop.card-*` and calls `Backdrop.card-moved`), so the darker
  area and the card's border always line up. A new screen with a main card
  places a `GlassCard` over it and joins `has_card` in `background.rs`.

## Focus

Focus is always `Theme.accent`. No second focus color. Accent configurability is
future theme work, not per-surface override.

## Text entry

Text is typed on the shared on-screen keyboard (`OnScreenKeyboard` in
`ui/keyboard.slint`; layout and editing rules in `zaparoo_app::keyboard`),
into the shared field (`TextField` in the same file). The Search screen,
the rename screen and the RetroAchievements login use it;
`frontend::keyboard` holds the buttons they share, and `input::text_owner`
names the one screen whose field takes what a real keyboard types.

- **Layout.** QWERTY, every row ten units wide, with a digit row on top.
  A use that does not care about case or punctuation takes the basic
  layer only (letters, digits, Space, Backspace and the submit key); the
  full keyboard adds Shift and Symbols and their layers.
- **Keys are raised controls** (the pressable front edge), and one focus
  ring travels between them.
- **Shift covers one letter.** A tap makes the next character uppercase,
  then Shift lets go; tapping it again first cancels it. Holding Accept on
  Shift for `SHIFT_LOCK_HOLD_MS` (half a second) locks caps until Shift is
  tapped again: the tap takes effect at once, and holding past the
  threshold upgrades it. A one-letter Shift shows as the accent arrow; caps
  adds a bar under it, since colour alone does not tell the two apart at
  240p. Symbols drops a one-letter Shift and keeps caps for the letters'
  return. The rules are `keyboard::Case` in `zaparoo_app`.
- **The field being typed in has a block cursor, not a ring.** A ring there
  would be a second one on screen beside the focused key's. It blinks while the
  keyboard has focus and rests dimmed while anything else does. Moved back
  into the text, it sits on a character and inverts it. Reduce motion
  holds it solid.
- **Buttons.** Accept presses the focused key, and repeats while held on a
  key that types or deletes. Menu deletes and repeats while held; held past
  `TEXT_CLEAR_HOLD_MS` it clears the whole field. Options types a space and
  the shoulder buttons move the cursor. They work from anywhere on the
  screen, so fixing a typo never needs a trip to the Backspace key. The
  help bar names them.
- **A real keyboard types directly.** Characters go to the field before
  any key binding sees them, Backspace deletes, and focus moves to the
  submit key so Enter runs the action. The help bar then drops the Delete
  and Space hints, which that keyboard's own keys already cover. On MiSTer
  the host sends a pad's Menu button as Space, so Space keeps its pad
  meaning (delete) whenever the input report says a controller sent it.
- **Every edge wraps.** The fields above the keyboard and its key rows are
  one vertical loop: Down from the bottom row reaches the field above that
  half of the keyboard, and Up from a field reaches the bottom row. A key
  row and the card beside it are one horizontal loop: Right from the last
  key enters the card, Right again comes round to the row's first key, and
  Left from the card returns to the key it was entered from. With nothing
  beside the keyboard a row wraps on itself. The card's rows loop top to
  bottom, like a list picker's.
- **A password shows only the character just typed.** Every other
  character is a dot. The new one stays readable for
  `PASSWORD_REVEAL_MS` (a second and a half), then joins the dots; the
  next character, a delete or a cursor move hides it at once. The same
  rule covers the on-screen keys, a pad and a real keyboard. Only the
  field repaints when the reveal runs out. A password keeps its spaces
  as typed (`TextBuffer::verbatim`), and is never written to the state
  file. The rules are `keyboard::Mask` in `zaparoo_app`.
- **No system keyboard.** Latin letters and digits only; other scripts
  need a real keyboard.

The Search screen puts the Name field on top, then the System and Tags
fields side by side above the keyboard, with a card beside them: recent
searches while there is nothing to search on, then the matches as the query
is typed: every title on the first page of results, once per system, as
Core groups them. Each field carries its name on the left and no placeholder.
A focused System or Tags field wears the accent ring; inverting it left
the name unreadable on the fill. The stack fills the height between the
strip and the help bar. The Tags field shows
the chosen tags as one line (`Platformer +1`), the same summary the Games
header shows; values are changed and cleared in the tags picker. The card follows the Settings card: a
`SectionHeader`, rows the selection fill travels over, and as many rows as
its height fits. A longer list scrolls, with a `ScrollCue` above and below
it as in the list pickers. Clearing the recent searches is an action row at the
card's foot, drawn as Settings draws one: centered, in the accent, and
inverted under the fill. The match count heads the card and counts the
titles listed; it is exact up to one page of results and reads
`Matches: 100+` beyond it, because Core reports no total. At the 240p tier and on a rotated scene or one narrower
than 4:3 the card collapses and the count moves into the query field.

"Search here…" opens the same screen limited to what the screen it came
from shows: a system and, inside a folder, that folder (with the folder's
tags carried into the Tags field); a category's systems; or the favorites,
all of them or one system's. Recently played has none, as Core cannot
limit a search to it. The title strip, and the header title at 240p, read
`Search in {}` with the folder, system, category or Favorites; the System
field becomes "Search in", shows the scope from the system down, and takes
no focus. Back returns to the screen the search was opened from, and the
search is not added to the recent searches. The results' title names the
scope where the systems would be (`"mario" · Consoles · RPG`).

The Search results' Menu has two actions. "Edit search…" opens the Search
screen with the search on screen, to change its name, systems or tags.
"Save to Hub" pins the search as a Hub tile and reads "Remove from Hub"
once it is there; focus stays on its chip after a press so the changed
words show what happened. At 240p both are rows of the Menu list. Results
opened from such a tile have no Search screen behind them: Back returns to
the Hub, and the search is not added to the recent searches. A tag search
from Game Info has none either: Back returns to Game Info, and Edit search
is how to widen it (another system, or every one). Back from the Search
screen it opens goes to Game Info as well, and so does Back from the
results of the edited search.

A tag search or a Hub tile can carry tags the tags picker cannot show: a
type it has no category for (a series, a revision), a value its category
cannot hold (`user:hidden`), or two plain values of one category
(`genre:rpg` and `genre:action`, both required), which the picker's
alternatives cannot express. The Tags field counts them in
its summary and offers Clear filter for them alone. Changing a category in
the picker replaces that category's extras and leaves the rest, a change of
system keeps the ones it cannot rule out, and Clear filter drops them all
(`zaparoo_app::search::extra_tags`, `with_picked`).

### Rename tile

Rename tile… on a Hub tile's Options menu opens a screen of its own, not a
panel: a tile name needs case and punctuation, so it takes the full keyboard
(Shift and Symbols), and five key rows under a field do not fit a modal at
240p. The name field is on top, labelled Name, with the keyboard filling the
rest; nothing sits beside it, so every edge wraps on the keyboard itself.
The submit key is a check and the help bar calls it Save. Back leaves
without saving. The draft is persisted with the tile it belongs to, and a
cold start restores it only while that tile is still where it was.

## File browser

One reusable browser over the frontend's own disk (`ui/file_browser.slint`,
`frontend::file_browser`, rules in `zaparoo_app::file_browser`), except for
the Hub's Browse…, which lists Core's folders and launchable files through
`media.browse` `live` with Core's browse roots as its Places. A caller
opens it with a purpose, which decides what a pick does; the browser only
walks folders. It is a screen, because folders are more than one page of a
panel (see "Modal depth").

- **Two modes.** Plain lists every file in a `BrowseList`, folders first
  and ending in a slash. Images lists folders and the image types the
  artwork loader accepts as tiles in a `PagedGridView` on the shared
  `PageStrip`, each image fading in as a cover does once it is prepared; the
  file glyph holds its place until then. Both use the games family's
  layout tables, with no Menu chip band.
- **It moves as the games screens do**, from the same parts: page turns
  (`page_motion`), the list window and glide, the press cue, the strip and
  footer page cues, a long hold paging and then stepping a letter at a
  time with the fast-scroll rail (a folder's total is fixed, so it gets
  one), held page flips stopping at the ends, and the debounced selection
  write.
- **Places** sit above every folder: the custom folder, then the drives
  the machine has (Core's browse roots for Browse…). Back goes up a folder, from a drive's top to Places,
  and from Places back to where the browser was opened.
- **Folder reads** run off the event loop under a ticket. The folder on
  screen stays, taking only Back, until the next one is ready, and the
  header shows the loading cue past the usual delay. A folder that cannot
  be read says so in the content area. Hidden names are left out, and a
  folder past 2,000 entries ends in a row counting the rest.
- **Previews** go through the customization pipeline: the same decode
  limits, the same serial worker and the same 16 MiB cache.
- **Menu** opens the Menu list of the caller's screen actions (Change
  icon… offers Use default icon). There is no chip row.

## Music player

The player for Core's background slot (`ui/music.slint`, `frontend::music`,
rules in `zaparoo_app::music`). The Settings tile "Background music" opens
it, as does the same tile pinned to the Hub; Back returns to whichever
opened it. It is a screen of three pages, never a modal (see "Modal
depth"), laid out as a Settings page is at every tier: every page keeps
the Settings card's margins (`settings::page_geometry`), while the title
strip and the Menu chip row span the screen as on every other page. The
strip names the page, gives a list's total on its left ("12 tracks", the
bare number at 240p) as a games list does, and above 240p shows the
position on its right while there is more to scroll to. The player's card is as tall as what it holds and
centers in the band the Settings card would fill; the playlist and
library pages fill that band with one browse list.

- **Player.** Titled "Background music", like its tile. The cover (the
  music glyph when the track has none) is as tall as the text beside it at
  every tier, so the card never frames an empty art box, and fades in as
  it lands, as a browse pane's does. Title (the detail title's rung),
  artist, album and "Up next" sit beside it; with nothing playing, "Not
  playing" centers on the art. Under them,
  one progress row across the card: elapsed time, `ProgressTrack`'s cells
  as many as the span holds, the length. The cells fill a whole cell at a
  time and never blink: a track's position is not a task in progress.
  Then one row of controls in the order players share: Shuffle, Previous,
  Play/Pause, Next, Repeat. The line under the row names the focused
  control and its state ("Repeat: All"), or why it cannot act ("Next:
  Starting track"): a row of the card in its own right, as far below the
  buttons as they are below the progress row, at body size, with the name
  in the label color and the value in the primary one, as a Settings row
  pairs a name with its value. At 240p artist and album share a
  line.
- **The transport row is a row of controls like any other.** Raised
  `PressableSurface` buttons, glyphs in `text-label` at rest and
  `text-primary` focused, one `FocusCursor` ring that glides between them,
  rides the face down with a press, and carries the tile focus zoom. Accept
  goes through `press_feedback` (`PressOwner::Music`), so the button is
  pushed for its moment and a second Accept waits for it; a click is the
  same Accept, and hovering a button focuses it.
- **One focus row.** Focus starts on Play/Pause, so A pauses. Left and
  Right walk the row and stop at its ends, and the help bar names them
  (not the whole d-pad), as on every row that only moves sideways. L and
  R skip tracks.
- **A track starting.** Core takes no other launch until a track it was
  asked for has started, so after Previous, Next, a playlist row or new
  music, Previous, Play/Pause and Next wait, muted with "Starting track",
  until Core reports the new track (or five seconds pass). A second press
  in that gap does nothing rather than raise an error.
- **Disabled controls.** A control that cannot act stays focusable, keeps
  its resting tint when focused and mutes its front edge, as a disabled
  tile does; it takes no press. The line under the row says why ("Next: No
  playlist") and the help bar drops A.
- **Shuffle and Repeat** draw their glyph in the accent while they are on.
  Repeat One has its own glyph.
- **Menu.** The player's page actions are a Menu chip row (see below):
  Show playlist, Browse music, Stop, Volume, and More with Play on startup,
  Pause during games, Show track name (only with a CRT output, the one
  header that shows it), Visualizer and Visualizer style. A chip the slot
  cannot take right now is left off.
  Where the scene has no row, Menu opens the same actions as the Menu
  list, where a row that cannot act stays, muted, with its reason; while
  Core's settings have not answered, the setting rows say so rather than
  claim Core lacks them. Play on startup and Pause during games are toggle
  switches and Volume is a slider, all changed in place; the Volume chip
  opens a panel holding the slider alone.
- **Playlist page.** The open playlist as one list, titled by its name and
  seated on the playing track, which ends in a play glyph in the row's
  text color, as a heart does. A plays a track, or pauses the one
  playing. B returns to the player. It has no chips.
- **Library page.** Core's Audio index routes, then folders and tracks,
  in the browse list with its lettered rail; a long hold steps by letter.
  A on a folder opens it; A on a track plays the folder from that track.
  Options (or a right click) on a folder: Play folder, Shuffle folder; on
  a track, the same for the folder it is in. Menu: Play all, Shuffle all,
  as chips where there is a row. B goes up a folder, and from the top back
  to the player. Music starts as the folder itself
  (`**playlist.play:<folder>`), which Core lists exactly as the folder's
  browse, so a picked track is `start=n` and the script stays small however
  many tracks the folder holds. Starting music is a deferred route like a
  folder read: the library stays on screen, taking only Back, until Core
  takes the command, and only then does the player open; if Core refuses,
  the library stays where it was with the error. Folder reads keep the
  page on screen until the next one lands; one that fails or comes back
  empty says so, and A tries again.
- **Live state.** Core pushes `media.playback` on a start, a pause, a
  resume, a seek and when a track's tags land, and `playlists.changed` for
  the playlist. Between pushes the time advances on a local clock once a
  second; asking Core again every 30 seconds is only a backup (every 5
  seconds against a Core that does not push). A background `media.stopped`
  is held 750 ms before the card reads as idle, so a track change never
  blanks it. The header's music note is a status icon (`status/Music`); the
  CRT header also names the track (see "Header status line").

## Menu chip row

Two buttons act on two scopes. Options (North) acts on the focused item and
is anchored to it. Menu (West) acts on the screen. Above the 240p tier a
screen's page actions are a row of chips on the page, so they can be seen
before anyone thinks to look for them; Menu puts focus on the row. At 240p
there is no room for the row, and Menu opens the same actions as the Menu
list. Rules and their tests: `zaparoo_app::page_bar`.

The row can be turned off: Settings > Appearance > Show Menu row
(`show_menu_row` in the persisted settings and `[settings]` in
`frontend.toml`, on by default; a state file from before the setting keeps
the row). Off, every tier lays out as 240p does for the row: no band, the
content takes the height back, and Menu opens the Menu list. It applies at
once, through the same relayout a scene change runs.

| Screen | Chips | More |
|---|---|---|
| Hub | Search, Add item | Reset layout, Settings, Restart, Shut down, Sleep, Quit (the power rows only where Core offers them) |
| Games | Go to, Tags [value], Search here | |
| Systems | Sort [value], Search here | |
| Favorites | Sort [value], Group by [value], Random game, Search here | Back to Hub |
| Favorite systems | Group by [value], Search here | |
| Search results | Edit search, Save to Hub / Remove from Hub | |
| Background music (player) | Show playlist, Browse music, Stop, Volume [value] | Play on startup, Pause during games, Show track name (CRT output only), Visualizer, Visualizer style [value] |
| Background music (library) | Play all, Shuffle all | |

- **Placement.** Directly under the title strip and above the grid or list
  card; on the Hub, under the header at the header's side margin, so it
  reads as part of the header. The row's band (`Sizing.menu-row-block`,
  zero at 240p) comes out of the content's budget on every screen that has
  chips, and only there, so it never appears or disappears under a grid.
- **Way in.** The row opens with the Menu button's glyph, the same glyph
  the help bar uses. The row is never drawn as disabled: its chips work,
  and a muted or grayed look would say they do not.
- **Chips.** Text in `text-label`, with no fill or border, so the row reads
  as header chrome rather than a strip of cards. A chip is as wide as its
  words, up to an even share of the row, and names its current value where
  it has one (`Sort: A-Z`), so the row doubles as the screen's state.
- **Focus.** Only Menu enters the row; the d-pad never walks into it from
  the content, so grid wrap and paging are untouched. The focused chip
  turns `text-primary` and takes the accent ring, which glides and resizes
  between chips and carries the tile focus zoom (a transform where the
  renderer has one, a grown ring where it does not). Left and Right walk
  the chips and wrap. Accept runs a chip. Back, Menu and Down return to the
  content at the same selection; Up does nothing. While the row has focus
  the content shows no selection: no ring, zoom, tint, fill or caption. Row focus is
  not persisted, like an open modal.
- **Pickers.** A chip opens the same picker its Menu list row does. Backing
  out of it returns focus to the chip; a pick returns it to the content.
- **Routes.** A chip that starts a route keeps focus while the route
  loads its destination, so the content does not take focus back for the
  wait; the route's commit releases the row, and Cancel leaves the source
  with its chip focused.
- **More.** Rare actions sit behind a last chip, More, which opens the Menu
  list titled More. A screen with nothing rare has no More chip.
- **Dual head.** The CRT head of a dual-head pair draws the 240p layout,
  which has no row, and one input drives both heads, so neither head
  draws the row (`Sizing.menu-row-blocked` on the HDMI head) and Menu
  opens the Menu list on both.
- **Shortcuts.** Every shortcut duplicates something reachable on screen,
  so a pad without the buttons loses nothing. Holding Back for
  `BACK_HOLD_TO_HUB_MS` (half a second) goes straight to the Hub, with no
  step back on the way and no progress indicator: the route is the
  feedback. So a screen's Back waits for its release to know which it
  was, and a tap goes back one level when the button comes up. A Back
  that closes a modal, leaves the Menu row or deletes text has no hold
  and still acts on the press. L1 and R1 together open Go to: on a screen
  with Go to, a shoulder press waits `CHORD_WINDOW_MS` for its partner
  before it pages.

## List panels

Every list a modal shows is one panel: `ListModal` for the Menu and picker
lists, and the same `ListViewport` and `ListRow` (`ui/list_panel.slint`) under
Core's picker, the Online lists and the launcher preference. A title sits
centered over the rows; the rows read like Settings rows.

- **Rows are left-aligned**, the name from the left and, on the right,
  whatever the row carries: a value in the muted tier (a chosen tag, a game
  count, "80%", "A-Z"); why the row cannot act ("no playlist", "not
  installed"), in the same place; a check on a picker's current choice
  (`MenuRole::Chosen`); a checkbox on a checklist's value (`CheckOn`,
  `CheckOff`, the `CheckBox` the context menu draws too); a chevron on a
  row that opens a page; a color
  scheme's three swatches; or a toggle switch for a setting changed in
  place (`ToggleOn`, `ToggleOff`). A value never rides inside the name:
  "Volume" and "80%", not "Volume: 80%" (a Menu chip has no right side, so
  it keeps the phrase).
- **One width.** The panel is the same share of the screen for every list
  (`ListPanel.width`), not the width of its longest row, so a panel keeps
  its size from one list to the next, and a name and its value always sit
  side by side. At 240p it takes most of the screen.
- **A toggle is the Settings toggle.** `ToggleSwitch` (`settings.slint`)
  draws both. Its knob sliding is the whole activation cue, so a toggle row
  takes no press and no flash (`press_feedback` gives it no target), the
  help bar says Toggle, and a changed value is written into the rows the
  panel already has so the knob slides instead of the list being rebuilt.
- **A slider is a setting adjusted in place.** Its row (`MenuRole::Slider`)
  is the name, the value ("80%") and a track of ten cells, each a whole
  number of pixels so the fill moves a cell at a time. Left and Right step
  it by ten and a held direction repeats; Accept does nothing on it, and the
  help bar says Adjust. A click left of the track's middle steps down, right
  of it up. The change is heard as it is made; Core is told once the steps
  stop (250 ms), and the rows are updated in place so nothing is rebuilt
  under the cursor. Like a toggle it takes no press. Settings' Blur and
  Dimming are sliders too, drawn with the same `SegmentedTrack`
  (`settings.slint`): one cell a step, so Dimming has nine.
- **A picker marks its current choice** with a check; focus starts on it.
- **A checklist ticks in place.** Accept on a checkbox row ticks or unticks
  it and the rows are rewritten under the cursor, which stays put; the help
  bar says Toggle.
- **Section headers** name the rows under them, in the caption tier over a
  rule. They take no focus: Up and Down pass over them, and the row under
  a header brings the header into view with it.
- **Sideways or the shoulder buttons jump a section**, forward to the next
  one's first row, back to the start of this one and then the one before.
  On a page of plain values they page instead.
- **Actions sit at the foot, apart from the options:** centered, in the
  accent, under a rule, as a Settings action row. An action never looks
  like an option.
- **Back leaves, on every list.** There is no Apply: a pick is kept as it
  is made. The help bar says Back, never Cancel.
- **A long list builds only the rows on screen** (the tags and systems
  pickers), so a list of every system costs no more than a short one, and
  its window snaps; a short list builds every row and its window glides.
- A disabled row stays and takes focus, muted, with its reason on the
  right (see "Disabled controls").

The system list is the same wherever it is offered (the Search screen, the
media update setup): All systems, the systems used lately where the screen
has a notion of that, then every system under its manufacturer, with the
ones Core names no manufacturer for under Other. Eight systems or fewer are
one plain alphabetical list. Rules: `zaparoo_app::system_picker` and
`zaparoo_app::form_list`.

The tags picker is the same from the Games Menu (its Tags chip, or the Menu
list's row at 240p) and from the Search screen's Tags field: a page of
categories, each showing its first ticked value and how many more ("Shooter
+1") or Any, then a checklist of one category's values with their game
counts. Values ticked in one category are alternatives, and the categories
are required together: "Platformer or Shooter, from Japan". One value is
sent plain (`genre:rpg`); two or more are each sent with Core's `~`
operator, which Core groups by tag type. Any, first on the values page and
the choice while nothing is ticked, clears the category and goes back to
the categories. Core takes at most 50 tags, so at that count the unticked
values stay listed but cannot be ticked ("tag limit reached"). It is
called Tags everywhere. Its Collections category lists the built-in
collections first (Favorites, Liked, Play later), then the user's decks by
name. Core tags a deck's games with the deck's id alone, so the names come
from its `decks` list, asked for only when the library has such tags; a
deck whose name is not known is left out rather than shown as an id.

## Pills

Toggle track/thumb use `height / 2` or `width / 2`. Pills are distinct from
rounded squares and remain borderless; outer Settings row carries focus. See
"Toggle rows" above for the track/knob fill rule, which differs between an
unselected and a selected row.

## Header status line

The header's second row shows Core connection problems and background-task
progress (indexing / optimizing / scraping) as plain text plus a segmented
progress track, never a pill. It replaced a stadium-shaped status pill
card: a bordered, half-height-radius surface is the toggle-track family's
shape (see "Pills" above), not a status readout's, and squeezing a label,
counts, and a spinner into one intrinsically-sized chip is what forced
abbreviated CRT-only wording ("Idx…", "Scr…").

`StatusLine` in `chrome.slint` lays out a right-aligned pair, not a full-width
stretch: a shrink-wrapping primary-text label (`overflow: elide`,
width capped to its own measured content so it hugs the track instead of
leaving a gap), then a fixed-width `ProgressTrack` as the rightmost element,
flush against the header's own right margin. A short message just sits
closer to the right edge, idle space moves to the left of the pair,
between it and the logo, rather than opening a gap in the middle of the
message the way a full-width stretch would. No card fill, no border, no
radius, this is the same "plain text on background" treatment
TopStatusStrip and the global Loading cue already use (above). The row is
reserved by the header's own fixed height (`Sizing.header-height`) whether or
not the line has anything to show, matching every other fixed-slot
discipline in this file; the line itself still collapses to zero height
when idle.

On a CRT output (`Sizing.crt`, not the 240p layout an HDMI output can share),
an idle line names the playing track (`StatusLine`'s `track-name`, from
`Shell.music-track`). It is the last thing the line says: any status or cue
takes the row at once and the name returns after it. It is `text-label`, not
`text-primary`, so it never reads as a status. It has the same room as one
(over the Zaparoo logo, up to the kangaroo's tip) and elides rather than
scrolls, and it has no glyph, since the header's music note sits under it.
The Background music screen leaves it off, as the player shows the title.
"Show track name" in the player's Menu (`music_track_name` in `[settings]`
in `frontend.toml`, on by default) turns it off.

There is deliberately no trailing count next to the track. Two things were
tried and both cut: a step ratio ("3 / 10", redundant with what the track
already shows visually) and, after that, an absolute running total
("18 files" / "1250 scraped"), a real number the track can't express, but
still not worth the layout cost it added. A fixed worst-case reservation
for it ("999999 scraped") left a visibly blank void next to the track
whenever the actual count was short or absent (every optimize/vacuum
phase); sizing it to live content instead fixed the void but reintroduced
the exact kind of shifting anchor point the fixed-slot rules elsewhere in
this file exist to prevent. What does sit between the label and the track is
a whole percent, when the task has a known total: it has a fixed width
(measured from "100%"), so it never moves the label's anchor.

Label and detail join with a plain colon (`"Finding games: {}"`), not a
mid-dot, the bitmap CRT font renders `·` as a genuine pixel glyph (it's
not a missing-glyph problem), but at 6×8 a single centered dot is one or
two lit pixels, easy to miss at a glance, and not a character anyone types
by hand. Round 8 gave the *reason*-clause states on this same line
(`"Core error — {}"`, `"… paused — game running"`, `"Scrape failed —
{}"`) a separate em dash join, distinct from the colon a *live detail*
state uses. Round 9 dropped the em dash from every user-visible string,
see `docs/content-style.md` → "Punctuation", so all four now join with
the same colon (`"Core error: {}"`, `"Finding games paused: game running"`,
`"Scraping paused: game running"`, `"Scrape failed: {}"`). The words
already carry the reason-vs-detail distinction ("error", "paused",
"failed" vs. a bare progress readout), so nothing is lost by collapsing
the two joins into one.

The router's own cue (`crate::cue`: what the user's action is waiting on, or
its confirmation) shares the slot. It yields to a Core connection problem and
takes the line from everything below that for as long as it has something to
say, because a page load lasts a second and an index lasts minutes.

Otherwise one slot, resolved in priority order by `zaparoo_app::status_line`: a Core
connection problem; an active
background task (including why it's paused, "game running"); a terminal
message held ~6 s after a task ends (a scrape failure lands here too, not as
its own tier, since Core only reports `state: "failed"` on that same
terminal frame); a transient event (playtime warning, inbox message)
dropped rather than queued while a higher tier owns the line; or nothing.

A token at a reader answers what the person just did, so its line speaks over
a background task the way Core's own lines do. `tokens.added` shows a short
"Token read" cue (about 2 s), never the token's text. `run.failed` shows
Core's reason under its category (media not found, invalid ZapScript, blocked,
playtime limit, busy, blank token) and replaces the read cue, held about 10 s;
a later read never hides a failure still held. `profiles.data` with `failed`
or `unavailable` holds its reason the same way. Nothing shows for a success.

### Progress track

`ProgressTrack` in `chrome.slint` is a row of discrete cells, not a continuous bar.
Determinate progress (indexing/scraping systems) fills cells up to the
fraction complete; indeterminate progress (optimize/vacuum, or before Core
has reported a total) marches one lit cell along the track instead. Either
way, exactly one cell, the fill's leading edge, or the marching cell,
blinks on and off at `Motion.pulse-ms` (~2 Hz), pausing along with the task
it represents.

**Blinks, does not fade.** A `Timer` flips a bool every `pulse-ms`; the
cell's `background` binding reads it straight through with no `animate` in
between, every tick is a hard cut between `Theme.accent` and its dim color,
never an interpolated crossfade. A breathing/throbbing pulse was tried and
rejected: the spec is a blink, on then off, the same instant-swap register
`SelectionCursor`'s inverse-video flash already uses (a timer-held bool, not
an animated transition), this component just repeats that swap on a timer
instead of firing it once.

Discrete cells are a structural choice, not a stylistic one: a continuous
fill's right edge lands on a fractional pixel as the fraction changes,
which softens under any 240p rendering, the same class of bug "Integer-
pixel drawing" below exists to rule out everywhere else. Cells fill whole,
and the track's width depends only on the cell count, never on the fill
fraction, mirroring how `PageIndicator` reserves its width unconditionally in
the footer.

The blink is the one exception to the no-persistent-motion rule (see
`docs/slint-gotchas.md` → "The one continuous exception: ProgressTrack's
leading-cell blink"): it is header
chrome, never painted over content; its dirty rect is a single small cell;
it only runs while a task is genuinely active and not paused; and it stops
outright under Reduce Motion rather than collapsing to a 0 ms loop. This is
the same small-dirty-rect exemption AGENTS.md already grants a page-dot
pulse or focus-ring blink, just continuous instead of one-shot, because a
background task has no natural per-frame "done" edge the way a press/release
cue does.

## Colors

Every UI color comes from the `Theme` global in `theme.slint`; never inline hex
except diagnostic calibration surfaces with documented reason. Roles have no
fixed hex, they are derived per preset from `primary`, `accent`, and `text`. `mix(a, b, t)` is a
per-channel sRGB lerp; `surface(t, bias)` is `mix(mix(primary, text, t), accent, bias)`,
the neutral ladder with a slight accent cast; `ink` is the pole away from `text`.
`oklch(L, C, h)` below means "hold this OKLCh lightness/chroma/hue, gamut-fit
into sRGB if needed", see "OKLCh derivation ladder" above.

| Token | Derivation | Use |
|---|---|---|
| `bg-deep` | `primary` | Flat page background |
| `bg-bar` | `mix(primary, ink, 0.35)` | Help bar |
| `bg-panel` | `surface(0.05, 0.04)` | Modal/ContextMenu panel |
| `surface-card` | `surface(0.08, 0.05)` | Card/control face |
| `border-subtle` | `surface(0.14, 0.03)` | Low-contrast edges |
| `border-mid` | `surface(0.32, 0.05)` | Resting card edge |
| `tile-edge` | `mix(edgeBase, accent, 0.44)` | Grid tile front edge |
| `control-edge` | `mix(edgeBase, accent, 0.54)` | Control front edge in panels |
| `scrim` | `#000000cc` (80% black) | Modal scrim, always dark |
| `text-primary` | `text` | Primary text |
| `text-label` | `mix(primary, text, 0.62)` | Secondary text |
| `text-variant` | `surface(0.58, 0.14)` | Tinted secondary text |
| `accent` | `accent`, clamped ≥4.5:1 against `primary` | Focus and selection |
| `selection-fill` | `accent`'s OKLCh L and hue, chroma ×0.7 (Subtle) or ×0.9 (Vivid) | Inverted row fill (`SelectionCursor`) |
| `on-accent` | Better-contrasting of `primary`/`text`, OKLCh L walked to clear 4.5:1 vs. `selection-fill` | Body text/glyphs on the solid selection fill |
| `on-accent-muted` | `on-accent`'s OKLCh hue/chroma, L walked toward `accent` into the 3.0–4.5 band | Subordinate on-accent content (tag suffixes, off toggle track) |
| `logo-shadow` / `logo-secondary` / `logo-primary` | `oklch(max(0.26, aL−0.28), 0, ah)` / `oklch(max(0.10, aL−0.16), 0, ah)` / `oklch(min(0.74, aL), 0, ah)` | Resting tinted-artwork ramp |
| `logo-focus-shadow` / `logo-focus-secondary` / `logo-focus-primary` | `oklch(max(0.32, aL−0.22), aC, ah)` / `accent` / `oklch(min(0.90, aL+0.16), aC×0.72, ah)` | Focused tinted-artwork ramp |
| `marker` | Fixed ~29° OKLCh hue (rotated ±90° away from `accent`'s hue if within 40°), L fitted for ≥3:1 vs. `surface-card` | Favorite heart, Hidden badge |
| `on-marker` | Built like `on-accent`, against `marker` (≥4.5:1) | A badge's count |
| `marker-outline` | `mix(luma(marker) > 0.5 ? dark_pole : light_pole, marker, 0.12)` | Favorite-heart / marker keyline |
| `error` | `#ff4f91` dark / `#c2185b` light | Failure text |

`aL`/`aC`/`ah` are `accent`'s own OKLCh lightness/chroma/hue. `edgeBase` is
`mix(primary, text, 0.06)`, one rung up the neutral ladder, so the accent
ramp keeps some body on a near-black primary; `tile-edge` and `control-edge` are
the only roles built on it now that selection is no longer a mixed surface
tint, a selected row is `selection-fill`/`on-accent` inverse video
(`SelectionCursor`). The resting logo ramp reuses the focus
ramp's three lightness rungs desaturated to grey (`C = 0`) and pulled dimmer
on every rung, so an unfocused tile reads as clearly dimmer, not just
ring-less, collapsing that gap is what makes focus read as "ring only." Both
ramps hold `accent`'s own OKLCh hue (and, on the focus ramp, most of its
chroma) rather than mixing toward `primary`/`text` in sRGB, which is what
fixed a focused amber tile reading near-white and a focused blue tile reading
closer to brown than orange.

### Header logo rasterization

The bundled wordmark is full-color artwork, not a tinted glyph.
`Theme.light-surface` (from `zaparoo_app::palette::is_light_surface`) selects
the embedded `logo-on-dark-600.png` or `logo-on-light-600.png` master under
`resources/images/logo/`. This selects an asset, not a palette color.

`Brand.logo(light, painted-width)` delegates to `rust/frontend/src/brand.rs`,
which resizes the master to the painted width with a premultiplied-alpha
Lanczos filter. Slint's software renderer uses nearest-neighbor bitmap
sampling: drawing a larger asset rung at a smaller size skips source rows
and makes diagonals uneven. Preparing the final raster avoids that extra
resampling without changing layout geometry or the source artwork.

Header, About, and screensaver share this provider; `Brand.saver-logo`
always selects the on-dark variant over its black backstop. Each window's
LRU retains at most four rasters and 2 MiB, with a 1024-pixel raster-width
cap. Repainting or moving an unchanged logo shares its existing image;
filtering happens only on a size or surface-color cache miss.

## Resolution tiers

Shape/type tier uses unrotated output resolution height. TATE swaps axes before
tier selection. CRT scenes reconstruct that axis before safe-area reduction;
bitmap type and browse profiles use their dedicated flags. Rendering path does
not affect geometry tier.

| Tier | Effective height |
|---|---|
| `240` | below 400 |
| `480` | 400–519 |
| `540` | 520–659 |
| `720` | 660–899 |
| `1080` | 900+ |

Thickness scales with resolution. Shape and hierarchy use discrete tiers.

## Fonts

`Theme.font-ui` is Noto Sans normally and MxPlus HP 100LX 6x8 when
`Theme.bitmap-fonts` is set. The build embeds no monospace face; if one is
added, it is for diagnostic/log text only.

`bitmap-fonts` (on both `Theme` and `Sizing`) is a typography-only flag,
separate from the CRT *layout* flag (`Sizing.crt`, `crt_native_path` in
`zaparoo_app::sizing::Inputs`: overscan insets, grid density, TATE). It is
true on the CRT native path, and also auto-engages on embedded hardware at
240p (framebuffer height under 400) even without `--crt`, a proportional
antialiased face at 8-14px is illegible at that resolution, and the desktop
build never sets it outside the CRT path because a resizable window can cross
the 400px tier boundary at runtime. See `display::bitmap_type` in
`rust/frontend/src/display.rs`.

### Type ladder

Six ordinary text roles only:

| Token | Role | 240 | 480 | 540 | 720 | 1080 |
|---|---|---:|---:|---:|---:|---:|
| `Sizing.font-hero` | Page/selected title | 14 | 22 | 24 | 29 | 43 |
| `Sizing.font-title` | Modal/detail title | 12 | 18 | 20 | 23 | 35 |
| `Sizing.font-section` | Section/list/status | 11 | 17 | 18 | 21 | 31 |
| `Sizing.font-body` | Body/control/help | 10 | 16 | 17 | 19 | 28 |
| `Sizing.font-caption` | Secondary/menu/tile fallback | 9 | 14 | 15 | 17 | 26 |
| `Sizing.font-small` | Tile/detail small print | 8 | 13 | 14 | 16 | 24 |

`zaparoo_app::sizing::derive` resolves the six tokens and Rust pushes them
into `Sizing`. When `bitmap-fonts` is set, they resolve through the percentage
font size (`Sizing.font-size(percent)` in Slint, `Inputs::font_size` in Rust)
instead of this ladder and retain mandatory 8/16px bitmap quantization, the
bitmap face only ships those two strikes, so the ladder and the quantization
must move together. `font-size(percent)` remains for approved specialist sizes
and geometry such as header row height; do not use it to invent a seventh
ordinary text role.

Center a `Text` item itself, with natural geometry
(`x: (parent.width - self.width) / 2` on a width that hugs the text), and keep
its glyph run left-aligned when pixel sharpness matters; Slint snaps the item
to physical pixels.

## Stroke ladder

| Token | Formula | Use |
|---|---|---|
| `card-border-width` | `stroke(pct-h(0.2))` | Resting card edge |
| `focus-border-width` | `stroke(pct-h(0.4))` | Focused controls |
| `focus-ring-width` | `stroke(pct-h(0.6))` | Tile focus ring |
| `press-edge-height` | `stroke(pct-h(0.8))` | Control front edge |

`zaparoo_app::sizing::derive` resolves these (a percentage of the height axis,
never below 1px) and Rust pushes them into `Sizing`.

Dividers, tiny badges, help-bar edges, and other literal hairlines stay
`Sizing.stroke(1)` unless promoted deliberately. A line inside a surface goes
through the shared `Divider` component rather than being written out, see
"Lines" for which of the four jobs it is doing.

## Radius ladder

| Tier | `radius-md` | `radius-sm` |
|---|---:|---:|
| `crt` / `240` | 2 | 1 |
| `480` | 3 | 2 |
| `540` | 4 | 2 |
| `720` | 6 | 3 |
| `1080` | 8 | 4 |

Nesting rule: inner surface uses smaller rung. Pills remain separate family.
No percentage-derived rounded-square radius.

True super-ellipses need vector paths or shaders. Frontend no longer
wants large squircle arcs anyway: small circular corners land close to integer
right angles and avoid software-rasterizer fringe artifacts.

## Surface containment

Every container in the app is one of two things, and each carries exactly one
containment signal:

| Role | Where it sits | Fill | Edge | Radius |
|---|---|---|---|---|
| **Panel** | over a scrim, modal, anchored menu | `Theme.bg-panel` | none | `Sizing.radius-md` |
| **Card** | directly on the page ground | `Theme.surface-card` | `Sizing.card-border-width`, `Theme.border-mid` | `Sizing.radius-md` |

**One signal, not two.** Material's three container variants, elevated, filled,
outlined, are alternatives you choose between, not layers you stack. We have no
shadows (software renderer, and `docs/slint-gotchas.md` rules out shader-like
effects), so the choice
is fill-only or fill-plus-outline. A scrim already separates a panel from the
page behind it; that is the backdrop's whole job, so an outline over a scrim is
a second mark for one state, the same argument that took the focus ring off
inverted rows. A card has live content beside it and only a small fill step off
`bg-deep`, so it needs the outline: that is Material's outlined card exactly.

Plates that are card recipes are cards. The rapid-scroll letter plate used
`radius-sm` while carrying a `surface-card` fill and a `border-mid` frame; it takes
`radius-md` like everything else with that recipe. The About card used a bare
`Sizing.stroke(1)` where every sibling used `card-border-width`, so its frame was
half the thickness of the Settings card at 800p and 1080p.

The screensaver overlay, the CRT calibration plate and the help bar are screen
chrome rather than containers and keep their own treatment.

The help bar is one row, `pct-h(6)` tall, above the 240p tier. At 240p it is
sized around its controller glyphs instead: 11 px pixel art
(`Sizing.help-glyph-size`) beside 8 px labels, plus a `pct-h(1)` pad above and
below, 15 px in all. Only 240p can run out
of width for its entries, which are atomic icon-plus-label groups and never
split: when the row would overflow the bar's safe width they wrap to two
centered rows and the bar grows to two glyphs plus a `pct-h(1)` row gap. The bar measures that itself
(`HelpBar.wrap-entries`), Rust copies it into the `help_bar_two_rows` sizing
input and re-solves the sizing table and every screen, so the grid or card
above gives up exactly the second row and gets it back when the entries fit
again. The wrap is decided from the entries' width alone, never from the
bar's height, so growing the bar cannot change the answer. Only the bar's
change handler (`sizing::bind_help_bar_rows`) writes that input: a read taken
at startup, before the window has a size, can leave the bar stuck at two rows.

The bar can be hidden: Settings > Appearance > Show button hints
(`show_help_bar` in the persisted settings and `[settings]` in
`frontend.toml`, on by default; a state file from before the setting keeps
the bar), for a CRT owner who wants every line. Hidden, it takes no height
and every screen spends the room on content. The `Layout` bottom margins
reserve the bar's 6% (`Tok::LessHiddenBar` in `zaparoo_app::layouts`) and
drop exactly that share while it is hidden; content keeps its `pct-h(2)` gap
off the bottom edge. It applies at once, through the same relayout a scene
change runs, and the CRT head of a dual-head pair follows it.

## Padding scale

**One inset.** `Sizing.surface-pad` is the lip on all four sides of every card and
every panel, the context menu included, and it is also the gap between the
blocks stacked inside one: title to content, content to buttons, content to
divider. It resolves to `pct-min(2)`:

| | 352×240 | 640×480 | 960×540 | 1280×720 | 1280×800 | 1920×1080 |
|---|---:|---:|---:|---:|---:|---:|
| `surface-pad` | 4.8 | 9.6 | 10.8 | 14.4 | 16 | 21.6 |

Other insets, which are not container lips:

| Layer | Inset |
|---|---|
| Grid edge | `pct-w(3)` sides, `pct-h(2)` vertical |
| Row text inside a list row | `pct-w(2)` (Settings, ContextMenu), `Layout.row-text-left-padding` (browse) |
| Tile caption side inset | `pct-h(2)` (matches `Tile`'s `pad`, the cover art's own inset) |
| Scroll-cue band | `pct-h(3)` plus `pct-h(0.5)`, reserved inside the lip |

### Square insets

A container's inset is **one margin seen four times**, so it measures the same on
both axes. `Sizing.pct-min(p)` is p% of the *shorter* axis and is what every
enclosing inset uses.

Deriving the sides from the width and the ends from the height is the mistake
this rule exists to stop. It produces 26px beside 14px on a 16:9 screen and 38px
beside 22px at 1080p, which does not read as a considered margin, it reads as a
bug, and it got worse the wider the screen got. Nine different scales had
accumulated across the surfaces before this rule existed. The short axis is also
the right one to spend from: it is the scarce dimension, it stops an ultrawide
from inflating the sides, and taking the minimum means nothing ever grows
relative to what the height axis was already giving. On a landscape screen
`pct-min(p) ≡ pct-h(p)`, so squaring an inset only pulls the over-wide sides in.

`pct-w`/`pct-h` stay for things that genuinely belong to one axis. A **screen-edge**
margin is the clear case: an overscan safe area is 5% of the width at the sides
and 5% of the height top and bottom (Android TV), so grid insets and a card's
margin from the screen edge stay per-axis. So does a vertical rhythm between two
stacked lines of text.

`zaparoo_app::sizing::Inputs::pct_min` and `Tok::PctMin` are the same rule on the
Rust side, for the geometry Rust stacks, the settings rows viewport and the
browse card and detail pane. The layout golden fixture was captured from the
retired Qt build, which still had the split, so
`rust/zaparoo-app/tests/layout_golden.rs` skips those four keys
(`SQUARE_INSET_KEYS`) and `default_card_insets_are_square` owns them instead.

Two documented anisotropic exceptions, both commented in `layouts.rs`: the CRT
list tables keep hand-calibrated pixel insets, because 240p is measured against a
real analog frame rather than derived; and the TATE detail pane below the list
keeps `pct-w(3)` / `pct-h(1.2)`, because it is a short wide strip where vertical
padding costs a metadata row. Beside the list it is a column, and takes the
landscape pane's insets.

The CRT safe area is tuned by eye on real sets: 6 px at each side and 5% top
and bottom, on the scene a 240-line picture draws. Those are the defaults and
stay as they are. A user whose set crops more, or less, moves them under
Settings > Display > Screen position (`crt_margin_h` and `crt_margin_v` in
`[settings]` in `frontend.toml`, `zaparoo_core::config::CrtMargins`): pixels
added to each side and to the top and bottom, on top of the tuned inset, so 0
is the tuned layout. They are 240-line pixels, doubled at 480i.
`sizing::scene_size` applies them. Any layout change to
the CRT profile has to hold at both ends of their range, and `just
crt-text-check` renders it there.

Radius never doubles as padding.

## Lines

One component, `Divider` in `chrome.slint`. Before it existed every rule was
hand-rolled, and they drifted to two weights and two colours. Four jobs:

| Line | Weight | Colour | Extent |
|---|---|---|---|
| Card edge | `card-border-width` | `border-mid` | the surface |
| Structural divider | `stroke(1)` | `border-mid` | full surface width |
| Group heading rule (`SectionHeader`) | `stroke(1)` | `border-mid` | content column |
| Row separator in a table | `stroke(1)` | `border-subtle` | content column |

**Extent** follows Material: a full-width divider separates unrelated regions and
separates interactive content from non-interactive; an inset one groups related
content inside a region.

**Where a structural divider goes** is the boundary between a pinned region and a
region that scrolls under it, which is where MDC puts its dialog dividers, and
it decides every case in the app from a boolean the component already has. The
settings card gets one always, because the rows clip under the pinned hint band,
and a titled list panel gets one always, because the title is chrome and the
rows under it are interactive. That second one is deliberately not conditional
on length: gating it on whether the list scrolls put a rule on the Color scheme
picker and none on Color intensity, which is the same component doing the same
job and reads as a defect. Nothing else qualifies, so the dialog, setup, QR,
letter-jump, card-write and About surfaces carry no line. Game info is the one place with a pinned/scrolling boundary and no rule:
its scroll chevrons already mark it, and a rule as well would be two cues for one
state.

**Colour** follows M3's `outline` / `outlineVariant` split: a line carrying
structure needs a visible boundary, a row separator inside a table is decorative
and has no contrast requirement. Our `border-subtle` is #262b30 against a #181f26
card and does not survive 240p, see "Section headings", so structure takes
`border-mid` and only decoration takes `border-subtle`. The settings hint divider
had it backwards: the heavy `card-border-width` weight *and* the invisible
`border-subtle` colour.

**Weight** carries the hierarchy. The edge is `card-border-width`, every line inside
is a `stroke(1)` hairline; that is the stroke ladder above, unchanged.

**Spacing.** A structural divider is separated from the content on both sides by
`surface-pad`, the same value as the lip beside it.

## Modal chrome

| Surface | Token |
|---|---|
| Panel | see "Surface containment" |
| Scrim | `Theme.scrim` |
| Title | `Sizing.font-title`, `Theme.text-primary`, centered |
| Body/button | `Sizing.font-body` |
| Button surface | `PressableSurface`, `Sizing.radius-sm` |
| Button slot | `pct-h(7)` |
| Inset and every internal gap | `Sizing.surface-pad` |

**One shell owns the chrome.** `ModalShell` in `chrome.slint` draws the scrim,
the panel, the title and the rule; a host supplies a width and its own content
height and positions its content against `content-y`. Before it existed each
modal was a bespoke panel, which is how four different title gaps, two QR
presentations and three different header treatments grew, and why a change to
any one of them landed on one modal at a time.

One trap when hosting: `@children` are laid out inside the panel, but `parent`
in a host's own declaration still resolves lexically to the host's root, which
is the full-screen scrim. Position against `panel-width` and `content-width`,
never `parent.width`, or the content is measured against the screen and clipped
away at the panel edge.

**One width rule.** A panel that sizes to measured content caps at `0.92` of the
screen; a panel with a fixed width caps at `0.78`. Three different formulas had
grown here.

Panel has no border. Prefer extending the shell over bespoke chrome. Every
modal panel is shell-based: `DialogModal`, `ListModal`,
`LetterJumpModal`, `CardWriteModal`, `QrCodeModal` and `CoreDownloadModal`
(a one-button dialog in shape, with the music player's progress row: the
amount done, the header's `ProgressTrack` at its own cell count, the total)
in `app.slint`,
`SetupModal` and `LogUploadModal` in `setup.slint`, and `GameInfoModal` in
`game_info.slint`. The setup panel's form rows are `SettingsRowView` rows.
`GameInfoModal` caps its scrolling body at a budget taken from the screen
height rather than growing past it, and round 10 gave its internal breaks the
shared `SectionHeader` heading (see "Section headings") instead of bare
spacing, borrowing the Settings vocabulary rather than inventing new bespoke
chrome for them. `ContextMenu` is the one panel outside the shell, because it
is an anchored transient; see "ContextMenu chrome".

### Modal depth

One modal at a time. Every design system that states a position says the
same thing (Apple's sheets: "display only one sheet at a time"; Material:
"avoid opening dialogs from within a dialog"; GNOME: "avoid stacking
dialog windows"; Fluent: "don't nest dialogs"; Carbon: "one modal should
never trigger another"; WinUI throws), and on a d-pad UI with no visible
back button two identical cards on two scrims give the user no cue of how
deep they are or how many Back presses get out. The rules:

1. A modal never opens another modal. Nothing warns at runtime: each modal
   is its own open flag on a Slint global (`Overlays`, `SetupModalView`,
   `LogUploadView`, `GameInfoView`), and `dispatch_action` in
   `rust/frontend/src/router.rs` hands a press to the first open surface in
   a fixed order that is not the order `App` paints them in. Two open at once
   would split what the user sees from what takes input.
2. A choice made inside a modal is made inside that modal. The panel swaps
   its content to the option list and back: a *page* of the same panel,
   the row's own name replacing the form title while the picker is open.
   Do not repeat that name in a second heading above the options. A picks
   and returns; Back returns without changing, with
   focus on the row that opened the page. One level of pages only. See
   `SetupModal` in `rust/frontend/ui/setup.slint`, whose `picker-page` swaps
   the form for its picker page, and its driver
   `rust/frontend/src/media_setup.rs`, where Back clears the page and leaves
   the form's `index` on the row that opened it.

   A page that takes several values has no confirm button, least of all one
   under the list: on a d-pad it sits a hundred rows away. The setup panel's
   Systems page is the pattern. A on a system row checks or unchecks it and
   the page stays (the help bar reads Toggle there, and the row's box fills
   instead of flashing); Back returns to the form with the checks as its
   value, which the row words as a count; the panel title counts them
   while the page is open. Leaving with nothing checked keeps the value the
   form had. One-press rows (All systems, a category) still pick and
   return, and clear the checks. What was checked when the page opened
   leads the list under a Selected heading, and no row moves while the page
   is open. The form's own Start is the only commit, the same way the tag
   filter applies on Back.
3. A modal task that needs more than one such page, or a decision that
   needs information the panel can't show, is a screen (a Settings
   sub-page), not a modal.
4. The only thing that may appear over a modal is an action-error alert:
   a system interruption. `report_action_error` in `router.rs` shows it
   through the decision dialog (`DialogModal` with `DialogKind.action-error`),
   which `App` mounts after every other modal and `dispatch_action` checks
   before every other modal. It opens nothing itself. Two alerts never stack:
   `ErrorQueue` in `zaparoo_app::action_error` shows one failure at a time,
   drops a duplicate of one already showing or queued, and holds the rest
   until the dialog is free. A context-menu page that fails to load
   (a game's versions or discs) closes the context menu first
   (`closes_context_menu`), so Back never returns to a waiting row that can
   never resolve.
5. `ContextMenu` is an anchored transient, not a card. It closes before
   anything it triggers opens. A row that opens a screen of its own
   or a picker that waits on Core (`options_menu::Menu::holds_open`:
   Rename tile…, Change tile icon…, and a game's Change launcher) is the
   exception: the menu stays up with the row held down until what it opens
   is ready, as any deferred route keeps its control down, and leaves in
   the frame that appears. Closing it first showed the screen underneath
   on its own for a moment. Back while it waits calls off the route and
   closes the menu. The Menu list does the same for a pick that routes to a
   screen that has to fill first (Group by, between Favorites and Favorite
   systems); `router::hold_menu_through` holds either, and the route's end
   closes it, however it ends. Its pages are an in-place swap of its rows
   through `rust/frontend/src/context_page.rs`: Manage and Write to token,
   whose rows are the menu's own, and a multi-disc game's discs
   (`rust/frontend/src/discs.rs`) and a game's versions
   (`rust/frontend/src/title_versions.rs`), which Core is asked for. Back returns to
   the rows the page replaced, on the row that opened it (`context_action`
   in `router.rs`). One level only: a row on a page never opens a page.
6. A screen may open a modal (Settings rows open `ListModal`); a
   modal that closes and *then* opens another (Menu list -> letter jump,
   error -> retry) is a sequence, not a stack, and is fine.

Panel width is content-driven for the decision dialog (`DialogModal`),
mirroring [ContextMenu chrome](#contextmenu-chrome)'s pattern: the max of the
measured title, the body (capped at a 45-character line so a long paragraph
wraps instead of forcing a wide panel), and the summed button label widths,
clamped between a degenerate-case floor (`Sizing.pct-w(30)`) and 92% of the
viewport, with a second, height-derived cap (`Sizing.pct-h(90)`). A panel whose
content sets its own width
(the QR code, the setup and log-upload panels, the legal notice) takes the
78% breathing-room cap instead. The list panel takes one fixed share
(`ListPanel.width`, capped at the same 92% ceiling) rather than measuring
its rows, so lists keep one size.

### Game Info

Game Info follows the Zaparoo App's details modal: the art, an action row
(Play, Manual, Edit), the description, then a Details table and Technical details.
Play is there only when the panel was opened from Similar games, and is
focused then; the details a menu's own Details row opens never offer it.
Under the art of a similar or recommended game, one line says why it was
offered.
The system, years and players are rows of the table, not a caption under
the art as well. Under the art, the image's type and its place in the
set (`Box art 1/3`). The list's detail pane keeps one line under its art for
the count alone, between two chevrons, whenever Left and Right change the
image; nothing is drawn over the art. A tag type is one
row with its values joined; internal tags (preferences, decks, `scraper.*`)
never show, and tags without a row of their own share one Tags row as
`type:name`. `zaparoo_app::game_details` decides all of that and names the
values; `ui/tag_names.slint` holds the strings, each with a translation
context so a tag's "Save" or "Menu" is never a button's.

Focus moves over what acts, not over every line: the art (A views it full
screen), each action, the description (Up and Down read through it before
moving on) and each row that searches. A on a row searches the game's
system for that tag; a row with several values lists them first, as a page
of the panel. Back from those results returns to the screen Game Info was
opened on, with Game Info open on the same row and image; the screen and
the panel come back in one frame, from the metadata the panel already had.
Left and Right always step
the images. A new thing to do in Game Info is a new focus stop with its own
A, never a button of its own. The selection fill travels between rows as
it does in Settings (`SelectionCursor` with each row drawn again inside a
`SelectionClip`); the art and the description take a ring, and the action
buttons each their own fill. Back from details opened from Similar
games returns to that page on the same row. Opening the panel, or coming back to it, scrolls
straight to the focused row; only the user's moves glide.

Edit shows the game's fields in the panel's place, as the manual does, in the
list panel's rows. A heading says what the fields under it reach: every
version of the game, or this one. A row with one thing to do does it at once;
one with more (an edited field can be reset too) lists them on a page of
its own. A field the user set says "Edited". Each change is saved as it is
made, a checklist's when Back leaves it, so there is no Save button. Edit is
hidden under the kiosk lock.

### First start

`first_start.slint` is the one screen outside the list-in-a-card pattern. Its
pages with rows are a card over one button: that button, the way on, is a raised button below the card (`PressableSurface`, title size) and
has the focus from the first frame, since nothing on the page has to be done
first. The card's rows are `SettingsRowView`s: what is wrong first, then
choices, with a switch where Android turns the thing on or off. The job line
over the card uses the header's `ProgressTrack`, and the header leaves its own
out there. On the 240p tier, and wherever the rows a host has do not all fit at
full height, they keep only their name and control, and the line under the
button explains the focused one: the button never leaves the page.

### Back to Options

An Options row that opens something in the menu's place (Update metadata,
Change launcher, Write to token and its QR code, Details, a Hub tile's
Rename, Change icon and Move) hands Back to that thing, and Back there
brings the menu back: on the page it was on, with that row focused, so a
second try or a different row is one press away. Finishing it (Start, a
pick, Save, a token written, a move accepted) ends on the screen instead,
and so does an error. Details and the QR code have nothing to finish, so
either way out is Back. Back while a row is still waiting on Core or a
route calls that off and leaves the menu open on the row.

`zaparoo_app::options_menu::Menu::opens` names what each row opens;
`router::return_to_menu` brings the menu back and `forget_menu_return`
marks a finish. A new row that opens a surface adds itself to `opens` and
calls one or the other from that surface's Back and finish paths.

### Picker swatch preview

The color-scheme picker shows what a scheme looks like, not just its name.
Its list panel rows (`ListModal` with `setting-id` `colorScheme`) each paint
three boxes from `Theme.preview-color(id, n)`, a callback `theme.rs` binds to
`zaparoo_app::palette::preview_colors` (the preset's three authored colors, in
primary/accent/text order), at the right edge of the row; the current
scheme's check sits just inside them. Every other picker has no swatches.
`preview_colors` is independent of the applied scheme (it's a pure function of
the requested id). Each swatch box carries a `Theme.text-label` border at
rest, a near-black or near-white swatch would otherwise sit at the same
contrast as the row's own resting background and disappear into it;
`text-label` is a mid neutral held >=3:1 against `bg-deep` on every preset.
On a selected row the border flips to the cursor's `content` color
(`Theme.on-accent`) instead, the same fix the favorite heart uses against the
solid selection fill, see "Inverse-video rows" above.

### Themed QR codes

`QrCodeModal` (write-to-token and the documentation link) and
`LogUploadModal` (log upload success) both show a code rendered by
`rust/frontend/src/qr.rs`: the `qrcode`-crate matrix at one pixel per module
plus the four-module quiet zone, which the view scales to a whole multiple
with `image-rendering: pixelated` on the shared `QrPlate` in `chrome.slint`.
The two fills are palette roles, `Theme.qr-light` (quiet zone + background)
and `Theme.qr-dark` (modules), rather than hardcoded white and black.

`qr-light` stays the light rung and `qr-dark` stays the dark rung on every
preset, regardless of whether the preset itself is light or dark, inverted
QR is out of spec and scans unreliably on a phone camera, the primary use
of this component. Both ride the accent's own OKLCh hue instead, so the
code still reads as themed (a faint tint on the quiet zone, accent-hued
ink) without ever inverting (`zaparoo_app::palette::palette`):

```rust
qr_light: gamut_fit(0.965, accent_lch.c.min(0.022), accent_lch.h),
qr_dark: gamut_fit(accent_lch.l.min(0.45), accent_lch.c, accent_lch.h),
```

Measured contrast between the two rungs ranges 6.37:1 (Green Phosphor) to
7.43:1 (Synthwave '84) across the catalog, with `qr-light` always the lighter
rung; `palette_golden.txt` pins both roles for every preset.

`qr.rs` reads `Theme.qr-light` and `Theme.qr-dark` back off the global that
the rest of the frame is painted from (`code_colors`), so a code can never
disagree with the applied preset. The quiet zone is part of the code and
takes `qr-light` with the rest of the background, a white border around a
tinted matrix is the one thing here that would actually break a scan.
`QrPlate` rounds its corners by at most the quiet zone's width, so a radius
only ever eats light margin, never a module.

## ContextMenu chrome

A menu is a panel like any other: `bg-panel`, `radius-md`, no border, and
`Sizing.surface-pad` on all four sides, see "Surface containment". It had its
own inset a hair below every other panel's, which is how a scale becomes drift.
Rows are inverse-video directly against the panel fill, no nested row surface,
see "Two registers" and "Inverse-video rows" above. The row's own `pct-w(2)` text
inset is a horizontal measure inside a row, not the panel's lip; the two are
separate properties (`label-inset` and `pad`) so they cannot be conflated again.

**No fixed entry cap** (see `docs/content-style.md`'s menu-ordering and
menu-size rules for the content-side reasoning). `ContextMenu` in `app.slint`
scrolls to keep the focused row in view once `content-h` exceeds `panel-h`,
with the same reserved `ScrollCue` band the pickers use, and `context_action`
in `router.rs` wraps Up and Down, so the last entry is one press up from the
first. `panel-h` clamps to the window's usable area above the help bar and
the panel carries `clip: true` as a shipped-build safety net. Judge a menu by
whether it still fits without scrolling at 240p: a scrolled-past entry is an
undiscoverable one.

**Pages.** A row that turns the menu to a page (`MenuRole.submenu`) draws a
trailing `icons/NavRight` chevron at the Settings row's size, and reserves the
same room on its leading side so its label stays centered with the others. The
chevron marks a page of this menu, not every row that ends in another surface:
`Change launcher` opens a picker after the menu has closed and draws none, and
`Write to token` draws none when the App is the only way to write, since it
then runs directly. While a page shows (`Overlays.context-page`, the
`ContextPage` enum), its name is pinned above the rows in `Theme.text-label`,
in a band one row tall that never scrolls with them; the name is the opening
row's own label. The menu's own rows have no title: the bright anchor already
says what they are about. There is no Back row; the help bar reads Back in
place of Close.

Row labels center the `Text` item itself on its measured width
(`ContextRowBody`), per the integer-pixel rule below, never a full-width
`Text` with `horizontal-alignment: center`. Panel width tracks content:
`panel-w` clamps `desired-panel-w` (the widest of the entry labels, with a
chevron's room on both sides where a row has one, and the page title, plus
padding)
between a degenerate-case floor (`min-panel-w: Sizing.pct-w(12)`) and the
available width, so a menu with short labels narrows instead of always paying
for a fixed minimum panel width.

Four `Theme.scrim` bands frame the anchor's hole so the anchor stays bright;
when the anchored tile holds its focus zoom (`anchor-zoomed`), the hole grows
by the same `Motion.focus-zoom`. Dimensions clamp to nonnegative values. Row
`TapArea`s take hover, tap and swipe inside the panel; a press outside it lands
on `App`'s modal blocker and is swallowed rather than dismissing the menu.

When the caller passes `anchor-radius` (the anchored tile/row's own corner
radius, set through `set_context_anchor` in `router.rs`), four antialiased
quarter-disc masks cut the bands' square hole down to the anchor's actual
rounded silhouette, closing the bright square notches a plain rectangular hole
leaves past a rounded tile's arcs. Each mask is an `r` by `r` square with the
tile's own corner arc taken out of it, generated at the exact radius by
`corner_cut_svg` in `rust/frontend/src/glyphs.rs` and served through
`GlyphSource.glyph("corners/cut-tl", ...)` (and its three siblings) in
`Theme.scrim`. The masks sit inside the hole, never over a band: the scrim is
translucent, so an overlap would composite to a darker patch.
`anchor-radius: 0px` (the default) keeps the plain square hole. Corners are
skipped, not overlapped, when the hole is narrower than two radii on either
axis. `QrPlate` uses the same four masks to round a code's plate.

## Tiles and the info line

A tile carries identity only: the cover, the name caption, the system
label where the screen has one, and the Favorite heart. Everything else
about an item belongs to its info line, which describes the one item in
focus. A fact drawn on every tile at once competes with the art and turns
the grid into a field of icons; the same fact said once for the focused
item is read, not scanned for.

### On the tile

- **Art** fills the whole tile height above the caption. Nothing reserves
  a band above it.
- **System label** (the flat games lists: Favorites, Recents, Top played,
  Search results and a deck's games; not a system's own folders or the
  Decks screen) rides over the top of the art on a static dark
  gradient scrim, white text, one line. It keeps an equal margin on both
  sides, wide enough to clear the heart when the heart is there, so the
  label stays centered and never runs under it. On the 240p CRT it is one
  line of the bitmap font, placed through `Sizing.snap`/`Sizing.even`.
- **Favorite heart** sits top-left inside the label band: a light fill
  with a dark keyline, the same light-on-dark pair as the label on its
  scrim, in every scheme, so it reads over any cover. It is the one
  collection a tile shows. Like, Dislike, Play
  later, a deck's lock and every other fact stay off the tile.
- **Hidden** veils the art (see "Hidden and disabled tiles").

### The info line

Rust publishes the focused item's fields typed (`zaparoo_app::info_line`,
pushed as `InfoLineData`); `ui/info_line.slint` lays them out. The order
is fixed:

1. Name.
2. Collection icons: Favorite, Like, Dislike, Play later, only the ones
   set, in the strip's order.
3. Versions: the stack icon and how many versions of the title a search result stands for (Core's title grouping), shown only when there is more than one.
4. Play time: the clock icon and the total (`12h 5m`).
5. A deck's owner and lock: the lock icon, then `By {owner}`.
6. Hidden: the eye-off icon.
7. Tags, dim (`Theme.text-variant`). A deck shows its item count here.

When the line does not fit, the icons and the short facts always show,
the tags keep up to a quarter of the line (or drop out whole when that
share is narrower than a few characters, never a bare ellipsis), and the
name elides into what is left. Icons carry their facts without a
word beside them.

Every icon on the line takes the line's text color, the heart included
(`icons/HeartFilled`). No per-collection colors and no two-tone icons off
art. The strip in the context menu and the list rows follow the same rule:
an "on" button is filled in the strip's foreground color, and a row's
heart is in the row's text color. The two-tone `icons/Heart` is drawn only
over cover art.

Where it shows:

- **Grids**: the footer under the grid, as one centered run. A line with
  nothing but a name is the plain centered title, so the alignment never
  changes with the content; only the run grows.
- **Systems**: a category's grid has no icons to show, so its footer says
  the focused system's maker, release year and game count as dim text
  (`Nintendo · 1990 · 247 games`, `Labels.system-facts`), after `Hidden`
  when it is. Facts Core does not have are left out, and so is a count of
  zero. The maker is never shown at 240p. At every size a fact is shown
  whole or not at all (`ActiveLabel.whole-tags`): where the line does not
  fit beside the name, the maker goes first (`short-tags`), then the count
  (`least-tags`, which keeps only `Hidden` for a hidden system), then the
  rest. The same facts are rows in the list's detail pane. Favorite systems
  and Top played show only their own game count under the grid, cut short
  where it does not fit, and no count in the detail pane.
- **List with detail pane**: rows show the heart only; the pane adds one
  row each for Collections, Versions, Play time, Owner (with the lock)
  and Hidden, only those that apply.
- **Text list** (no pane): rows show the heart only, and the focused row
  shows the facts at its right end in place of the heart.

## Tile aspect and grid blocks

Hub tiles are square except at 240p and 480i on a CRT: the `square_cells`
argument of `zaparoo_app::paged_grid::fit` clamps the cell width and height to
the smaller of the two independent per-axis fits, fit against both axes of the
Hub's own reserved band (`zaparoo_app::hub::geometry` passes it wherever
`sizing::hub_fills_screen` is false). This is a grid-level, opt-in argument
(false for every other caller) rather than a Hub-only calculation, because a
naive width-only fit, capped by a constant hand-tuned for one specific row
count, silently stopped being square the moment the row count varied by tier
(round 6 follow-up; see `hub_grid_shape` in `zaparoo_app::sizing`). The Hub
also passes a `height_budget` (`hub_grid_height_budget`, a fixed ceiling
distinct from the grid's own height, since that height is itself derived FROM
the fitted cell size, fitting against it would be circular). Systems and media
grids use `declared_grid_shape`'s common resolution shapes with the adaptive
scorer as fallback for nonstandard desktop/TATE scenes, and do not ask for
square cells. That is their medium size; see "Browse grid density" for the
other two. `fit` floors uniform cell dimensions, then centers the
cells-plus-insets block against the full inset-to-inset width; odd remainders
may differ by one pixel only.

Default-theme grid gaps (`crt` keeps its own raw pixel values, unaffected):
the systems and games grids both take a column gap of `pct-w(2)` and a row gap
of `pct-h(3)` from the default profile in `zaparoo_app::layouts`, pushed as
`Layout.grid-column-gap` and `Layout.grid-row-gap`.

### Compact tile padding on full-bleed icon/cover grids

`Tile`'s `pad` (`Sizing.pct-h(2)` on three sides in non-caption mode) insets
art on every `Tile` caller by default, generic to the component, not
specific to any one screen. Hub tiles and Settings' own root category grid
(which caps its cells at the Hub's medium tile size, `hub_tile_width` and
`hub_tile_height`, so its tiles read as the same physical object as the
Hub's, see above) are both full-bleed icon/cover tiles with no caption band
competing for space, so round 8 gave them an opt-in `compact-padding` property
(same opt-in shape as `square_cells`) that tightens the inset. Round 8 shipped
this as an independent `Sizing.pct-h(1)`, which landed exactly on the focus
ring's own inner edge (`outline-gap + outline-width`, both also
`Sizing.pct-h`-derived) at every resolution tier, art touched the ring by
construction, not rounding. Round 9 derives `pad` from the ring's own geometry
instead (`ring-inner-edge + Sizing.pct-h(0.4)` under `compact-padding`), so a
future change to either ring token can't silently close the gap again.
Systems tiles are a separate, viewport-fitted grid and stay on the default
padding; only Hub and Settings' category grid opt in.

### Hub density

Hub tiles are square and the rows decide their size, so the columns are what
fills the width. 240p and the 480i CRT mode have no room to spare, so their
tiles stretch to fill both axes instead. The page shape is a fixed table by
scene class (`hub_grid_shape`), not a viewport fit: a hand-arranged layout
must not reflow with every step of a window resize. It re-pages only when the
scene crosses into another class or the user picks another size. The slot
order, gaps included, is kept either way, and so is the focused tile. Both
interface profiles share the table.

A class is the tier and, above 480p, the shape of the screen held level: wide
(16:9 and wider), medium (16:10 and 3:2) or narrow (4:3 and squarer).
Settings > Appearance > Hub tile size picks the column of the table
(`hub_tile_size` in `[settings]` in `frontend.toml`, `medium` by default,
`zaparoo_app::sizing::TileSize`). A size is a page shape, never a tile
dimension:

| Scene | Small | Medium | Large |
|---|---|---|---|
| Wide, 540p and up | 11×4 | 8×3 | 5×2 |
| Medium, 540p and up | 10×4 | 7×3 | 5×2 |
| Narrow, 540p and up | 9×4 | 7×3 | 5×2 |
| 1280×960 | 6×4 | 6×3 | 4×2 |
| 480p | 6×4 | 5×3 | 4×2 |
| 240p | 6×4 | 5×3 | 4×2 |
| Wide, rotated | 6×9 | 4×6 | 3×4 |
| Medium, rotated | 6×7 | 4×5 | 3×4 |
| Narrow, rotated | 6×6 | 5×5 | 4×4 |
| Narrow, rotated 480p | 6×6 | 4×4 | 3×3 |
| 240p, rotated | 4×6 | 3×5 | 2×4 |

A rotated page has its own rows rather than the level shape on its side,
which left a fifth of the width empty either side of the tiles. Only 240p
transposes, because its tiles stretch to fill both axes. Every scene offers
all three sizes. Settings' category grid always draws the Hub's medium tile,
whatever size the Hub uses (`zaparoo_app::settings::root_grid`): in two rows
where those leave room for it, otherwise in the medium page's own columns. At
480i its title strip takes some of the rows' height. A
dual-head CRT keeps showing the HDMI head's page shape.

A separate lever,
`image-fit: cover` for game covers, remains set aside: it enlarges art
but crops the top and bottom, where title art often sits.

### Browse grid density

Settings > Browsing > Grid tile size (`grid_tile_size` in `[settings]` in
`frontend.toml`, `medium` by default) does for the system and game grids what
Hub tile size does for the Hub. It is one setting for both, and it covers every
screen on those grids: the system lists, Games, the flat lists, Decks and the
file browser. Medium is the page described above. Small and Large are a fixed
table (`sized_grid_shape` in `zaparoo_app::sizing`), by the same scene classes
as the Hub's:

| Games | Small | Medium | Large |
|---|---|---|---|
| Wide and medium, 540p and up | 7×2 | 5×2 | 4×1 |
| Narrow, above 480p | 6×2 | 5×2 or 4×2 | 3×1 |
| 480p | 5×2 | 4×2 | 3×1 |
| 240p and every CRT mode | 5×2 | 3×2 | 3×1 |
| Wide, rotated | 4×5 | 2×5 or 3×4 | 3×3 |
| 1280×960, rotated | 4×5 | 2×5 | 2×2 |
| Medium, narrow and 480p, rotated | 4×4 | 3×3 or 2×4 | 2×2 |
| 240p and CRT, rotated | 3×3 | 2×3 | 2×2 |

| Systems | Small | Medium | Large |
|---|---|---|---|
| Wide, medium and 1280×960 | 5×4 | 4×3 | 3×2 |
| Narrow | 4×4 | 3×3 | 2×2 |
| CRT | 4×4 | 3×3 | 2×2 |
| 240p, not a CRT | 3×3 | 2×2 | 2×2 |
| Wide and medium, rotated | 3×5 | 2×3 | 1×4 |
| Narrow, rotated | 3×5 | 2×3 | 1×3 |
| 240p and CRT, rotated | 3×4 | 2×3 | 1×3 |

The level games table never takes a third row. A tile's name band and padding
cost the same height at any size, so a third row halves the box art (97 to 44
pixels at 540p). Small adds columns instead, and stops where a landscape box,
which the column width bounds, would get too small: eight columns on a wide
screen drew SNES boxes half as tall as today. For the same reason only a
single row makes a cover bigger, so Large is one.

The tables hold for the common sizes. The medium page of any other desktop
window is scored to fit it and can already be as dense as the table's small
page (5×3 games at 960×800), so there Small takes at least one more column than
medium and no fewer rows, and Large no more columns or rows than medium. Under
480 px a window can be too small for a larger page, and Large looks like Medium.

The detail pane, Game Info and the showcase layouts keep the cover size of
the medium grid (`detail_cover_source_size`). The CRT of a dual-head pair
follows the setting with its own shapes.

### Screenshots and title screens keep their pixels

A screenshot or title screen is a raw capture, often 256×224 or 320×240, and
blurring it when it is enlarged loses what it shows. In Game Info and the
detail pane, which paint one image at a time, a capture smaller than its art
box is enlarged in Rust before it is cached: by the largest whole multiple
that fits, with hard pixel edges, then smoothed only over the remainder to
fill the box (`zaparoo_app::covers::Fit::enlarged`,
`media_cache::fitted`). Every source pixel stays sharp and the same size at
any resolution. Box art and other scanned art are never enlarged this way, a
capture larger than its box is shrunk like any cover, and grid and Hub tiles
keep the decoded size.

### Spent cues

A directional cue whose direction has nothing left to reach stays painted and
changes color. It does not disappear: one press the other way brings it back,
and hiding it takes away the only sign that the surface scrolls at all. The
rule of thumb the industry settled on is to disable a control a user action can
re-enable and hide one nothing can, and a scroll arrow is squarely the first
case.

The spent color is `Theme.cue-spent`, **not** `Theme.text-label`. WCAG 1.4.1
allows a state carried by color alone only when the two colors differ by at
least 3:1 in luminance. Measured across the palette fixture at Subtle
intensity, `text-label` against `text-primary` manages that on three of the
twenty presets: 2.07:1 on Nord, 2.59:1 on the default, and only the three light
schemes pass. That is why a spent arrow read as "very easy to miss" rather than
as a state. `zaparoo_app::palette::spent_from` derives the role per scheme by
walking `text-primary`'s `OKLCh` lightness toward the page until the pair clears
the bar, preserving hue and chroma the way `clamp_accent` does; the two tests
beside it hold every preset above 3:1 against the text and above 1.5:1 against
the page, so a spent arrow is always both distinguishable and visible.

Color is not the only signal. A live scroll arrow is a filled triangle and a
spent one is the same triangle in outline (`ScrollUpOutline`,
`ScrollDownOutline`, with 7x4 pixel art on the bitmap-face scenes so the two
differ by more than a pixel there), so the state still reads for someone who
cannot tell the two colors apart. The game info image switcher's chevrons
have no filled form and change color only.

One component owns the rule: `ScrollCue` in `chrome.slint`. `PageIndicator`'s
own chevron pair, the list picker, the setup picker page, the About card, the
game info body and the game info image switcher all go through it. Hosts still
decide whether the *pair* appears at all, which is a different question: a
surface that does not scroll shows neither arrow.

Position is a separate job from direction, and `PageIndicator` carries it as
text. Three modes: page N/M for paged grids, item N/M for lists, and a
percentage for continuously scrolled prose that has no items to count.

There is deliberately no persistent position indicator beyond that readout.
Nothing in this product category has one: Steam Big Picture, EmulationStation,
ES-DE and Plex all answer "where am I in thousands of items" with a transient
alphabetical overlay during fast scroll plus a jump-to-letter control, which is
what the rapid-scroll letter plate (`GamesView.rapid-letter`) and
`LetterJumpModal` are. A segmented track was
prototyped and rejected: it collides with the header's own `ProgressTrack`, and
it degrades into mush long before a real library size.

### No scrollbars, grids are paged, not scrolled

`PagedGridView` has no in-grid scroll indicator of any kind, no gutter, no
proportional thumb. It never did have a scroll-position concept to represent
(it pages, it doesn't scroll); a right-side gutter conditionally reserved
whenever the dataset happened to be multi-page was the wrong metaphor, and
worse, it made the cell block visibly shift and shrink the instant a
single-page grid became multi-page (arming Hub Options → Move always reserves
a second page, so this fired on every single arm). `paged_grid::fit`'s
`available_width` is simply `width - left - right`, nothing subtracts space for a
gutter, so a grid's geometry is identical regardless of page count.

The "where am I" cue is a count badge plus `PageIndicator` (up/down chevrons,
`ScrollUp`/`ScrollDown`, the same glyphs the old gutter used, plus "N / M").
Paged grids pass page numbers; detailed lists pass focused-item and total-item
counts. The text only paints once there's actually somewhere else to navigate
to, `PageIndicator`'s `has-navigation-range`, since a single page or item never
needs a "1 / 1" readout. Round 9 changed the chevrons' own no-direction state from hidden to
dimmed so a bare glance could tell "there is scroll chrome here" even
mid-grid, and only the still-live direction reads as actionable, a colour
swap, not an opacity one: a translucent node would repaint everything it overlaps on every frame
under software rendering (see the animation-cost rules in AGENTS.md), while a
static colour costs nothing extra. Round 10 added the missing case: when
there's only **one** page or item total, both chevrons hide entirely
(`has-navigation-range`, the same gate the "N / M" text already used) rather
than painting two permanently-dim arrows that will never do anything,
dimming is for "this direction specifically has nothing," not for "nothing
here scrolls at all." Non-CRT browse screens put the **count and position cue
together at the right of the existing title strip**, with the title centered.
The group fits within one side slot and elides its count rather than colliding
with the title. Settings detail pages put item position there; About/License
puts scroll percentage there. Loading status stays independent. Hub has no
title strip or total count, so its cue stays beside the focused caption rather
than taking space from its grid. The Menu chip row is not a cue: a screen that
has one always reserves it (see [Menu chip row](#menu-chip-row)). CRT retains its calibrated footer and
in-card About cues. Modal cues remain inside their panels, and the fast-scroll
rail remains on the right, on a list with a fixed total only: Games, where
Core counts the folder. Favorites, Recently played and Search results are paged
with no total, so a marker there would rescale as each page landed; they get no
rail (`media_list::rail_offered`). Cue visibility never changes grid geometry: a
single-page grid becoming multi-page (arming Hub Options → Move always
reserves a second page) cannot shift or shrink its tiles. The Settings card, the About
card, and `GameInfoModal`'s own scroll chevrons got the same
dim-plus-hide-on-single-page treatment for one consistent rule. The list
picker's chevrons were once claimed to satisfy it by construction and did not:
they hid one arrow per direction and painted the other dim in *both* states.
Every one of them now goes through `ScrollCue`; see "Spent cues" above,
which is where the dim/hide rule and the colour now live.

Digital list, Settings, and About cards reserve only their normal help-bar
clearance, not a second navigation footer. Rust viewport calculations use the
same restored content height. Hub and CRT captions reserve their footer cue's
measured width even on a single-page screen, so names cannot collide with a
large page count; digital browse captions can use that width for their names.
CRT retains its three-slot count/name/position arrangement. Geometry is resolved
per output, not from the platform: HDMI and CRT in a dual-head session use
different placements.
`PageIndicator` in
`chrome.slint` places each chevron and the text at a fixed x off the element
before it rather than in a layout, so hiding the chevrons never shifts the
"N / M" text, and its `chevron-spacing` is a tighter gap between the two
chevrons than `item-spacing` between the pair and the text,
Gestalt proximity: the chevrons are one control, the text is a separate
readout, and the glyphs' own baked-in side bearing already makes an *equal*
gap read backwards. Detailed `BrowseList` layouts use this same cue for
single-item movement and omit the separate left-side total. The Settings card
uses it too, in item mode below its card. Pointer cues call Rust drivers;
Slint does not change screen selection or persisted scroll state itself.

### Navigation memory

A fresh forward visit starts at the first item and first page. Selecting a
category starts its Systems list at the top; selecting a system opens its
root, not the folder from an earlier visit. Favorites, Recently played,
Search, Settings and About follow the same fresh-entry rule: Search opens
with an empty query and no filters, and offers the recent searches instead. An explicit Hub folder
shortcut still opens its named folder.

Back is different: it restores the parent selection and viewport. Process
resume uses the existing saved screen, browse stacks, selections and scroll
positions rather than taking a fresh-entry path. Closing a modal, delivering
artwork, changing the view or refreshing a list never starts a new visit.
`navigation::EntryMode` makes intent explicit where entry paths are shared;
reset only after retaining the source so canceled loads cannot erase it.
The persisted schema is unchanged; legacy per-system memories remain readable
but no longer choose a fresh visit's destination.

### Hub pages and Go to…

Hub page changes follow navigation direction, including wraps and pages crossed
while arranging tiles. Every MiSTer presenter moves cached endpoint frames, in
every orientation; where one cannot (the vblank-latch presenter holding a
dynamic-resolution pair) HDMI cuts rather than repainting a large grid every
frame. Desktop uses the live page strip, as does the CRT head of a dual-head
pair and a CRT scene that was not granted a cached slide. Repeated input
interrupts obsolete motion; Reduce motion cuts immediately. Persistence records
the destination, never an animation phase.

Go to… opens on the letter the selection is in. The Go to… modal keeps letter
and count together as a centered group. One retained
focus ring travels between adjacent buckets and follows the selected surface's
press depth; opening, reflow, and nonadjacent jumps snap.

### Empty slots

A grid cell that is a deliberate structural placeholder (not a real item with
nothing on it) is a `GridCell` with `is-empty` set, and `PagedGridView` mounts
no `Tile` for it. The Hub pads its pages with them
(`zaparoo_app::hub::pad_to_page_size`).

An empty slot paints nothing, ever, not even a focus ring. Normal browsing
cannot land the cursor on one at all: `skip_empty_cells` on
`zaparoo_app::paged_grid::Grid` (which the Hub sets to `!move_armed()`, with
`PagedGridView`'s `skip-empty-cells` mirroring it for the pointer) makes every
cursor path, `move_selection`, `page_by`, and the per-cell mouse hover/click,
treat an empty cell as unreachable.
Left/Right still step past a blank within the same row, same as before; Up/Down
instead run a nearest-candidate search across every real tile on the whole
board, a same-column-only walk tunnels past nearby content on a freely
arranged Hub layout, landing on a distant aligned tile instead of a much
closer one a column over. See `nearest_vertical_candidate`'s doc comment in
`paged_grid.rs` for the weighting (borrowed from Android's `FocusFinder`, the
algorithm behind d-pad navigation on Android TV). The one place a blank IS
still a legitimate destination is a Move session (Hub Options → Move), which
needs to target one, or the reserve page `begin_move` in
`rust/frontend/src/hub.rs` pads in, to place a held tile there; Move disarms
`skip_empty_cells` for exactly that reason, and the held tile takes the
cell within the same synchronous call, so no frame ever actually paints an
empty cell under the cursor either way. A held tile wraps at the grid's
edges exactly as the cursor does, so Up from the first page carries it onto
the reserve page.

A held tile inserts, it does not swap. Landing on a tile shifts that tile and
the ones after it one cell toward where the held tile came from, in reading
order across rows and pages. The first empty cell on the way absorbs the
shift, so nothing past it moves and pages arranged around gaps stay as they
were. Landing on an empty cell shifts nothing. The cell the held tile left
stays empty unless the shift reaches it; a gap never closes by itself. The
rule is `HubLayout::insert_visible_item`.

This wasn't always the rule. An earlier version let the cursor rest on a gap
and drew an accent ring around it so it still read as "here." It didn't work:
every other focused thing in the app is a solid card with a ring wrapped
around it, and a ring drawn over a face-less cell has nothing to wrap,
it read as a stray rectangle floating on the background, not a cursor. WAI-ARIA's
own guidance points the same way (disabled/inert things are normally not
focusable at all), and the nearest real-world analogue, iOS 18's home-screen
gaps, only accepts a drop while you're actively rearranging, exactly the
Move-only rule here. Landing on a blank had exactly one other job: aiming
Add item at that specific gap. A ticked item now fills the first gap, and one
picked through Browse files… arrives with Move armed, so nothing needs the
cursor to ever rest on empty space outside a Move session.

### The Add item screen

Menu > Add item opens a checklist of everything the Hub can hold
(`ui/hub_items.slint`, `frontend::hub_items`, rules in
`zaparoo_app::hub_items`), whether or not it is on the Hub, so what the
frontend can do is on show in one place. Features, Collections, Categories
and More are `SectionHeader` groups of one browse list in the browse card,
beside the detail pane, or above it in portrait, as Detail pane side places
it.

- **A row ticks in place** (see "List panels"): the box is the feedback, and
  the tile is on or off the Hub at once. A tile taken off and put back in
  one visit returns to its own slot with its name and icon, while that slot
  is free.
- **The two rows under More open something** and carry a chevron in place of
  the box: Settings pages…, a second list on the same screen, and Browse
  files…, the file browser. Back from either returns to its row.
- **The pane says what the item is**: its icon, its name, one sentence, then
  whether it is on the Hub and, for a category, how many systems and games it
  holds.
- Pinned games, systems, folders and decks are not listed: they come from
  their own Options menus and leave the Hub from their tile's.

In `BrowseList` the box is `GridCell.check` (`RowCheck`), at the row's right
edge in the slot the chevron uses, sized as a list panel's. The sentence is
`BrowseDetailPane.description`, dim under the title. Both are empty on every
other browse list.

### The held tile in Move mode

A stationary tile held for a Move (Hub Options → Move) blinks out of existence
and back on a `Motion.held-blink-ms` cycle. While moving, it stays visible:
movement is already the cue. On arrival, a full visible interval starts before
blinking resumes, including when movement started in the hidden half-cycle.
Nothing is painted in that cell for
the instant it is off, focus ring included, and it returns exactly as it
was. No tint, no recolor, no lift, a hard on/off cut, implemented as
`opacity` toggling between exactly 0 and 1 so one binding takes the art,
the caption and the ring with it.

~0.77 Hz is well under WCAG's 3 Hz flash threshold, and one Hub tile is a
small fraction of the screen; rate and area are the safety factors here,
not the transition style. Under Reduce motion the tile simply stays on.
Freezing a disappear cue on "gone" would hide the very thing the user is
moving, and unlike a color there is no restable middle state for it, the
help bar's move-mode line carries the state for those users instead.

## Selection motion

Two cues exist and they are not interchangeable. A **grid tile** carries a
focus ring, because a tile is art and inverting it is not available. A
**vertical option list** (browse, Settings, menus, pickers) inverts the row
outright, and a ring on top of that is a second mark for one state. Lists
therefore have no ring; what moves is the fill itself.

### The travelling fill

`SelectionCursor` paints one rectangle and slides it. Each row of a list is
drawn twice: once in its resting colors, and once inverted inside a
`SelectionClip` bounded by the fill's current band. The inversion boundary
is the fill's own edge, so a row the fill is half over is half inverted.

This is not decoration, it is the only correct answer. `Theme.on-accent` is
near-black; a row whose text flips before the fill arrives is black on a
dark panel, and one the fill has left is black on nothing. A per-row
boolean cannot express a partial state, so a moving fill and per-row text
colors are mutually exclusive. Pick one.

The clip paints an opaque `selection-fill` rather than clipping alone,
because the resting copy underneath would otherwise composite through the
inverted glyphs and fringe every antialiased edge. It rounds only the
corners that are the fill's own ends, so two segments meeting at a row
boundary read as one bar.

### The activation flash

Accepting a row swaps the fill and its content for `Motion.press-ms` and
swaps back: the whole row flashes inverted, a hard cut both ways, nothing
moves. A text row is not a button, so it gets no depth cue, this is the
DOS-terminal-flash half of the [Two registers](#two-registers) language.

The flash lives on `SelectionCursor`, not on the row, because the thing it
has to invert is the cursor's one rectangle. An earlier version kept a
per-row selection bar owning the timer and, having no fill left to swap, drew a
thin `on-accent` stroke inside the selected row instead. That is a
different cue, and it read as no cue at all. The cursor now exposes
`flashing` plus the two colors the swap produces (`fill` and `content`),
each row's clipped copy paints from them, and there is one timer per list
instead of one per row.

A row whose control answers for itself does not flash: `flash-enabled` is
false while the selection is on a toggle, because the knob sliding is that
row's activation cue. The gate is on the cursor rather than on the row
precisely because the fill is shared, suppressing only the text would
leave the bar inverting under an unchanged label.

### What animates

Distance decides, never index adjacency. Index deltas are a model detail:
a group header occupies a row slot without being selectable, so two rows
that touch on screen are two indices apart. A change in row height is a
move, not a discontinuity; animate `y` and height together.

Duration scales with the distance travelled, non-linearly, floored at the
one-row hop and capped at 2.5x it. This follows Carbon, which scales
duration "to achieve better perceived consistency across all distances",
and keeps everything inside the 100 to 400ms band NN/g identifies as
usable. A single flat duration makes short moves sluggish or long ones a
smear; there is no value that serves both.

### What snaps

Three things, and only these:

- **A scope change.** Different page, different route, different windowed
  list. There is no spatial relationship to express.
- **A wrap.** Pressing right at the end of a row and landing at the start
  of the next, or the last tile wrapping to the first. tvOS is explicit
  that focus movement must follow the spatial layout; animating a
  right-press into a leftward sweep asserts a relationship that is false,
  and on a handheld at arm's length it is the most likely thing here to
  read as motion sickness.
- **A page turn.** The rows underneath are replaced, so there is nothing
  for the highlight to travel across.

Anything beyond `travel-limit` row heights is treated as a jump and snaps
too, which is what catches a wrap inside a short list where the pixel
distance alone would look harmless.

### Scrolling lists

A list that scrolls glides to its new position over `Motion.scroll-ms`,
shorter than a grid page turn because a list scrolls far more often; it
does not jump. A held key walks the browse lists and the context menu at
constant speed instead (`list_follow`). This covers the Settings card,
the list panel, the context menu, the media setup picker and the Online
list modal. The free-text bodies of Game info and About page over
`Motion.page-ms`. All
of the row lists share one mechanism: `ScrollOffset` with `reveal: true`,
over rows and their `SelectionCursor` hung off one translated parent. The
cursor is positioned against where the list will settle, so the highlight
rides in with the row it is on and the pair moves as one rigid piece. A
cursor that chased the moving offset instead lagged its row and grew and
shrank for the length of every scroll.

`reveal` is what lets a row that starts outside the clip slide into view.
Without it `ScrollOffset` snaps whenever the newly focused row is not
already visible, which is right for a list whose cursor does not travel
with its content and wrong for these.

What still snaps: a jump of more than one viewport (a wrap from the last
row to the first), a scope change, and everything when motion is off. A
drag tracks the finger exactly; only stepped moves glide.

**Edges.** A modal list keeps its `ScrollCue` arrows in a reserved band
above and below the rows, so its rows clip at row edges between them. The
Settings card has no arrows and clips against its own frame at the top and
one hairline above the hint rule at the bottom, so both edges are fixed and
rows leave under them. The card's lip above the first row scrolls away with the rows: once
scrolled, the band starts on a row top, flush with the frame, so no sliver
of the previous row hangs there. The bottom edge may cut a row; with the
rows gliding under it that reads as "more below". An earlier rule trimmed
the band back to the last whole row instead, which kept every row intact
but moved the bottom edge by a different amount at each scroll position,
because headers and rows are not the same height.

**One list, every modal.** A modal that lists rows is built from the same
parts as the list panel (`ListViewport`, `ListRow`): `SelectionCursor` with each row drawn a second
time inside `SelectionClip`, `ScrollCue` arrows in a reserved band with the
spent one dimmed, a `TapArea` per row routed through
`Overlays.pointer-choice`, its own `PressOwner` so Accept presses the
focused row and never a control under the modal, and the gliding scroll
above. The Online list modal first shipped with a hand-drawn highlight,
text triangles that vanished when spent, and no pointer or press cue; a
new list modal starts from the picker, not from a blank `Rectangle`.

**Long lists stay windowed.** The media setup picker can hold every system,
so Rust keeps publishing a window of rows around the cursor rather than the
whole list, plus a few slots either side of the viewport (`PICKER_OVERSCAN`)
so a held scroll that runs ahead of the glide still has rows to draw. Slots
past either end of the list are empty, which keeps the slot count, and so
the delegates, fixed. Short lists (pickers, the context menu, the Online
lists) publish every row and let the view window them.

### Row, Cover flow and Wheel

The games lists can also be browsed as moving art (Settings > Browsing >
Games layout). The Systems screen keeps the grid and the lists.

| Layout | Selected game | Its neighbors | Steps with |
|---|---|---|---|
| Row | Its cover, larger, in the middle | Dimmed covers side by side | Left and Right |
| Cover flow | Its cover facing you | Covers turned away, all with reflections | Left and Right |
| Wheel | Its logo at full strength, with its screenshot | Logos on the edge of a circle | Up and Down |

The other pair of directions turns a page. A held direction speeds through
the list and, after a while, jumps by letter with the fast-scroll rail, like
the lists do. The title and its details follow the selection. Reduce motion
cuts between games.

A game without a cover gets a plain card with its name, and a folder or deck
its icon above the name. On the wheel, a name stands in for a missing logo
(upright under the bitmap face, which cannot be turned), and the box art,
large over a dark blur of itself, for a missing screenshot.

Art with a shape of its own, an app's icon above all, is trimmed and set into
the middle of that same card with a margin round it, so it reads as one of the
covers. The card is made once, with the art, off the drawing thread
(`showcase/shelf.rs`): what is drawn is always an opaque picture, so see-through
art costs no frame anything.

In the row a cover appears at once in its own shape, coming up from dark, and
only the room around it eases to its width as its neighbors move over. Easing
the cover's own width instead squeezes the art, which reads as a card turning.

### Focus zoom on tiles

A focused grid tile scales to `Motion.focus-zoom` (104%) about its own
centre, and its ring scales with it so the two stay matched. Four rules
govern it.

**Not at the 240p tier.** A tile there grows by a pixel or two, which reads
as a jitter and not as a zoom, so a scene in the 240p sizing tier (the
240- and 288-line CRT modes, a 240p-class HDMI render) has no focus zoom.
Neither does the 480i CRT mode: its tile labels are bitmap text, which a zoom
would resample off the pixel grid. The rule is
`zaparoo_app::sizing::focus_zoom_percent`, pushed with every scene, so the
tier and the zoom never disagree.

**It is an addition, never the indicator.** WCAG 2.4.13 Focus Appearance
requires the focus indicator to carry a 3:1 contrast change over a minimum
area. A size change is neither, so the ring stays and the zoom sits on top
of it. Do not "simplify" the ring away because the zoom reads well.

**Small, because scale is the sensitive class.** Vestibular guidance
singles out zoom over translation: a scaling animation reads as the viewer
moving forward or backward in space, where a slide does not. Leanback ties
its zoom factor inversely to item size and reserves the large factors for
small items; our tiles are large and the screen is close, so 104% rather
than the 110% a TV app would use.

**Tiles only, never text.** Big Picture also scales the focused list row's
text. Scaling text changes its measured width, so a row that fits at rest
ellipsizes when focused, which is a content change on every focus move,
and our captions already run a marquee. The row fill already inverts the
whole row, which is the stronger cue anyway.

Grid clipping has to allow for it: `PagedGridView` widens its clip by the
growth and pushes the cell layer back in by the same amount, so a tile on
the grid's own edge is not trimmed on its outer side and no tile changes
size to make room.

The software renderer has no transform support, so where it draws (the
MiSTer build, HDMI and CRT alike, and the snapshot binary) `lib.rs` sets
`Motion.zoom-by-size` and `PagedGridView` grows the focused cell and its
ring by their real geometry about the same centre instead, as a cut: the
resting state matches the transform, the transition does not exist. Animated,
a growth of a few pixels moves in whole-pixel steps with the art resampled at
each one, and that read as a shimmer on a 960x540 HDMI render. The cell
covers the rectangle the transform would. The
card and its art are sized from the cell and grow with it; type, padding,
border and ring stroke keep their size, and the ring is laid out on the
grown cell so it keeps its gap to the card's edge. The growth, 2% of the
cell on each side, is smaller than every grid's gap, so a grown tile never
reaches its neighbour. The clip headroom and the context menu's scrim hole
follow `Motion.focus-zoom` on every renderer.

`Motion.focus-zoom` at 100% turns the growth off and everything that
reserves room for it reserves nothing, and no larger copy of the focused
tile's art is prepared. The 240p tier does that, and so does the `zoom`
name of the `ZAPAROO_MOTION` test switch on the MiSTer build
(`docs/slint-gotchas.md` → "Motion on the software renderer").

### Touch

Everything a finger can do is on the buttons too. `TapArea`
(`ui/touch.slint`) is the pointer area of a tile, a row and the art views:

| Finger | Tiles | Lists, menus and Settings | Row, Cover flow and Wheel |
|---|---|---|---|
| Tap | Opens | Opens | Opens, or moves to the one tapped |
| Hold | Options | Options, where the row has them | Options |
| Swipe | One page | Scrolls | Steps along, one for each stretch |

A press that became a hold or a swipe does nothing on release, so a swipe never
opens what it started on. Nor what it ends on: turning the page builds new tiles
under the finger, so a release counts only for the area that saw its press. Where
a hold has nothing to do (`holds: false`) a slow press is still a tap. A mouse
keeps its click, right click and wheel, and gets no hold or drag.

A list panel, a menu and Settings put a `SwipeArea` under their rows, and a grid
puts one under its tiles, so a swipe can start in the gap between two of them. A
browse list has a `Flickable` there instead. And a list never scrolls because a
row was pressed: pressing focuses, and a list that centers on its focus would
slide another row in under the finger before it lifts. A heading has a `TapArea`
too, for the swipe alone: one can scroll in under the finger, and the drag goes
on.

A browse list follows the finger exactly and carries on after a flick, then
eases onto whole rows. Under Reduce motion a flick does not carry on: the list
snaps to the nearest whole row. The selection stays where it is while it is on
screen and otherwise rides the edge it would have left by
(`browse_motion::pan`), so the buttons pick up from what is showing. The MiSTer
has no touch screen: `TouchInput.available` is off there, and it builds neither
the `SwipeArea`s nor the `Flickable`.

### Reduce motion

`Motion.enabled` gates all of it, with no exceptions and no partial
fallback. WCAG 2.3.3 requires interaction-triggered motion be disableable,
and `display::motion_enabled` also folds in framebuffer height, so native
1080p on MiSTer snaps without anyone opting in.

## Consistency rules

- A container is a panel or a card, and carries one containment signal, not
  two: a scrim replaces an outline. See "Surface containment".
- A directional cue goes through `ScrollCue` and dims to `Theme.cue-spent`
  when its direction is spent; it never disappears. See "Spent cues".
- A container's inset is `Sizing.surface-pad` on all four sides, and the same
  value again between the blocks stacked inside it.
- A line inside a surface goes through the shared `Divider`. See "Lines".
- Rounded square chooses `radius-md` or `radius-sm`; pill chooses half-height.
- Grid content and standalone commitment buttons use `PressableSurface`;
  vertical option lists (browse, Settings, menus, pickers) use the list's own
  `SelectionCursor`, and never a focus ring as well.
- Focus uses `Theme.accent`; an inverted row uses `Theme.selection-fill`.
- A scrolled Settings band starts on a row top and clips against the card's
  frame and one hairline above the hint rule. `band_extent` in `zaparoo_app::settings` owns that
  rule; see "Scrolling lists".
- Ordinary text chooses six-role ladder.
- Geometry comes from `Sizing` and `Layout` tokens (`pct-h()`, `pct-w()`,
  `pct-min()`, `stroke()`), never a hardcoded pixel size, and Slint snaps it
  to physical pixels.

## Integer-pixel drawing

Rules apply everywhere, not only CRT:

- static geometry lands on whole physical pixels; Slint's renderer snaps it,
  so do not round visual geometry by hand
- stroke widths are whole pixels (`Sizing.stroke()` and the stroke ladder)
- CRT text remains 8/16px
- user-visible centered text centers item, not a half-pixel glyph run

Rounding by hand is reserved for exact-pixel contracts (CRT calibration
guides, bitmap raster sizes, QR modules, the bitmap-font text grid below).
Document any exception beside code that needs it.

Text is the exception to the renderer snapping. The software renderer places
glyphs at quarter-pixel positions and blends the remainder into them, which
keeps proportional text evenly spaced but smears the 6x8 bitmap face across
two columns. Wherever that face is in use (`Sizing.pixel-grid`: CRT, and
MiSTer outputs under 400 px tall), every label must start on a whole pixel:

- `Sizing.pct-w`/`pct-h` already return whole pixels there, as
  `zaparoo_app::sizing`'s percentages always do
- other fractional geometry upstream of a label (a centered block, a width
  split between columns, a share of a panel) goes through `Sizing.snap`
- a `horizontal-alignment: center` label gets `width: Sizing.even(...)` and
  an explicit `x`, since the face's advances are even and Slint would center
  the narrower box by half a pixel; a width measured from the text itself is
  already even in this face and only needs rounding up to a whole pixel

The face is only sharp at its two sizes, 8 and 16 px, so a CRT label takes its
size from `Sizing`, which only hands out those two there, never from a
calculation of its own. At 480i it hands out 16 px alone, because 8 px there
is half the height it is on 240 lines and too small to read. The layout makes
room for it (`Inputs::interlaced_crt`) with no menu row, a two-row help bar
and a details pane half the width of the page.

Scripts the bitmap face lacks (Korean, Japanese, Chinese, Arabic, Hebrew,
Hindi) fall back to Noto, an outline font with fractional widths. That text is
antialiased wherever it starts, but a bitmap label placed from its width still
has to be snapped, such as the pills after a Korean one in a centered row.

`just crt-text-check` renders every CRT fixture at NTSC and PAL height, in 4:3
and 16:9, at 480i, with the help bar hidden, in Korean and Arabic, 336 px
wide, and at the smallest, largest and an odd screen margin. It fails on any
bitmap label that starts off the grid or is set at another size, and on any
fixture that does not render. `Sizing.snap` and `Sizing.even` are no-ops on HD
outputs.