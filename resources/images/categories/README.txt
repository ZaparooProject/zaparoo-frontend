Category logos for the Hub.

Filename matches the category name as emitted by upstream Zaparoo Core
(singular: Console.svg, Computer.svg, Handheld.svg, Arcade.svg,
Software.svg). The
frontend embeds these SVGs and rasterizes them at runtime under the
`categories/<Name>` glyph keys (rust/frontend/src/glyphs.rs).

Favorites.svg is the art for the Favorites entry.

Media.svg is bundled ahead of the Media screen (tracked in #21). The
"Media" category is currently filtered from the Hub via
HIDDEN_CATEGORIES in rust/frontend/src/lib.rs.

Other.svg is the icon for Core's synthesized "Other" category, which holds
launchables (launch-only virtual systems) and other uncategorized systems.

A category without a file here, which Core's config can declare, shows
icons/Shapes.svg.

Iconography: Handheld is from streamlinehq.com; Other and Software are from
lucide.dev; the rest are from iconoir.com. See LICENSES/ for upstream attribution.
