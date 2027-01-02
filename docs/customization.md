# Customization

The frontend lets you personalize a few things without rebuilding: system
artwork, the Hub menu icons, the picture shown for games without art, the menu
sounds, and the display names of systems. Everything lives in one place and
falls back to the built-in defaults, so you only supply what you want to
change.

Files in the `custom/` folder are read **once at startup**. After adding,
changing, or removing files there, restart the frontend to pick them up. A
Hub tile's name and icon can also be set from the Hub itself (see "Renaming
a tile and changing its icon" below), and those apply at once.

## The `custom/` folder

Override images go in a single customization root with one subfolder per kind:

```text
<root>/
  systems/      # system artwork (the paged systems grid)
  hub/          # Hub menu icons (categories + actions)
  covers/       # what a game without art shows
  sounds/       # menu sounds, named in frontend.toml
```

The default root is:

- **MiSTer:** `/media/fat/zaparoo/custom/`
- **Desktop:** next to `frontend.toml` (e.g. `~/.config/zaparoo/custom/`)

No configuration is needed - just create the folders and drop files in. To put
the root somewhere else, set it in `frontend.toml`:

```toml
[custom]
dir = "/media/usb/zaparoo-art"
```

### Naming and formats

Name each file after the **id** of the thing it overrides, with any of these
extensions: `png`, `jpg`, `jpeg`, `webp`, `bmp`, `svg`. Matching is
**case-insensitive** (`snes.png` and `SNES.png` are equivalent), so use
whatever casing you like - just provide one file per id.

**System art** (`systems/`) is keyed by the Zaparoo system id - the same id
used by the bundled logos under `resources/images/systems/`:

```text
systems/snes.png
systems/genesis.svg
systems/turbografx16.png
```

**Hub icons** (`hub/`) are keyed by category id or action id:

| id          | Hub item             |
|-------------|----------------------|
| `arcade`    | Arcade category      |
| `computer`  | Computer category    |
| `console`   | Console category     |
| `handheld`  | Handheld category    |
| `software`  | Software category    |
| `resume`    | Resume Game          |
| `favorites` | Favorites            |
| `recents`   | Recently played      |
| `topplayed` | Top played           |
| `search`    | Search               |
| `settings`  | Settings             |

```text
hub/arcade.png
hub/favorites.svg
hub/settings.svg
```

A category declared in Core's config takes its own name as its id, so
`hub/racing.png` is the icon of a `Racing` category.

**Pictures for games without art** (`covers/`) replace the small icon a game,
movie or app shows when Core has no art for it. `default` is for every system,
and a file named after a system id is for that system and wins over it:

```text
covers/default.png
covers/snes.png
```

The picture fills the art area in its own colors, in grids, in the details
beside a list, on a game pinned to the Hub and in Core's pickers. Lists that
mix systems (Favorites, Recently played, search results and so on) show the
system's logo in their grids for a game without art. A system's own file
replaces that logo; `default` is used there only for a system without a logo.
Scripts that name no game, cards, decks, files and the Resume tile keep their
icons.

Any Hub tile (a built-in one, a specific system, a folder, a saved search,
or arbitrary ZapScript; see `[[hub.items]]` in `frontend.toml`) can set its
own `icon`, which takes one of four forms:

- A built-in icon, `icon = "icon:trophy"`, by its Lucide name from the
  set in `rust/zaparoo-app/src/data/icon_library.txt`. A name that is no
  longer in the set shows the tile's own icon.
- A system logo, `icon = "system:SNES"`, by the file name of any bundled
  logo, a regional one included (`system:SNES.jp`). It is drawn in the
  logo style chosen in Settings, as a system tile's is.
- A name, `icon = "name"`, matched against `hub/name.png` (or any of the
  extensions above) in this folder, the same way a built-in tile's id is.
- An absolute path, `icon = "/media/usb0/art/zelda.png"`, which is read from
  where it is. The file stays where it is; nothing is copied. A file that
  has moved, or a drive that is not mounted yet, shows the tile's own icon,
  and stays that way until the next restart.

A tile's own `icon` wins over a `hub/<id>` file for a built-in tile, which
wins over the bundled icon.

### Hub tile entries

Each tile is one `[[hub.items]]` table in `frontend.toml`. "Add to Hub"
writes these for you; they can also be written by hand.

| `type`      | Keys                                                  |
|-------------|-------------------------------------------------------|
| `system`    | `id`: the system id                                   |
| `folder`    | `path`, `system`, and optionally `relative`; or `path` and `live = true` |
| `zapscript` | `script`, and optionally `relative`, `path`, `system` |
| `search`    | any of `query`, `systems`, `tags`, `path`             |

Any tile can also set `name` and `icon`, the built-in categories and actions
included. A `name` on a built-in tile replaces its translated word, so it
stays the same in every language; on Resume it leads the game's name
(`Continue: Zelda`).

```toml
[[hub.items]]
type = "zapscript"
relative = "NES/Zelda.nes"
script = "@NES/The Legend of Zelda"
path = "/media/fat/games/NES/Zelda.nes"
name = "The Legend of Zelda"
system = "NES"
```

A pinned game keeps every way Zaparoo Core identified it, and launches by
the first one Core can still resolve:

1. `relative`: the path under the system's games folder. It keeps working
   when the games move to another drive.
2. `script`: a ZapScript title launch. It keeps working when the file moves
   to a different folder.
3. `path`: the full path at the time the game was pinned.

`path` and `system` also select the tile's cover art. After Core rescans
your games, the frontend asks Core where each pinned game and folder is now
and updates `path` to match, so covers and folder tiles follow a move too.
A tile with only a `script` is launched exactly as written and is never
changed.

#### Live folders

A `folder` with `live = true` is read straight from disk instead of from
Zaparoo Core's media database, so it reaches folders the index never
walks: MiSTer main menu folders such as `_RA_Cores`, `_Chronological` or a
folder of your own `.mgl` files. It has no `system`. Opening it lists its
folders, then the files a launcher accepts; each file launches its own
path. Go to, Tags and Search here are not offered there, since they need
the media database.

**Add item… > Browse files…** on the Hub writes one for you. It asks Zaparoo
Core for its folders, so it reaches only what Core itself browses, and
opens on the SD card when Core lists it (its other folders, such as USB
drives, are the Places above it). Each folder lists its subfolders, then
the files a launcher accepts. The first row of every folder, **Add this
folder**, pins the folder on screen; picking a file pins a `zapscript`
tile that launches it. Inside a live folder, a subfolder's Options menu
has Add to Hub for another live folder, and a file's has Add to Hub for a
`zapscript` tile.

```toml
[[hub.items]]
type = "folder"
path = "/media/fat/_RA_Cores"
live = true
```

Live folders need a Zaparoo Core that supports live browsing. An older
Core shows them empty, and Browse… shows an error.

### Renaming a tile and changing its icon

A tile's Options menu has **Rename tile…** and **Change tile icon…** (on a game,
system or deck tile they are on its Edit tile page, with Move tile and
Remove from Hub). Both write the tile's `[[hub.items]]` entry for you.

- **Rename tile…** opens the name on the on-screen keyboard. Save keeps
  it; Back leaves it as it was. Saving an empty name, or the tile's own
  name, goes back to the tile's own name and removes `name` from the file.
  A script tile has no name of its own to go back to, so it cannot be
  saved empty.
- **Change tile icon…** opens the file browser on the folder of the tile's
  current icon, or `custom/hub/` the first time. Its Places start with
  **Icons**, the built-in set in eight folders, and **System logos**,
  every bundled logo under its system's name; picking one saves it as
  `icon:<name>` or `system:<logo>`. The rest of Places is the disk: it
  lists folders and images as previews, and picking an image saves its
  absolute path as `icon`. Back goes up a folder and, from the top of a
  drive or a built-in folder, to Places (the custom folder, the SD card,
  USB drives and network shares on MiSTer; Home and removable drives on a
  desktop). The Menu button has **Use default icon**, which removes
  `icon` from the file.

An embedding host reads no disk for an icon: its Places are Icons and
System logos, and, when it runs its own image picker, a **Device images**
row that opens it.

#### Saved searches

A `search` tile opens the results of a search. "Save to Hub" in the Search
results' Menu writes one for the search on screen; Back from results
opened this way returns to the Hub.

```toml
[[hub.items]]
type = "search"
name = "SNES and Genesis RPGs"
query = "final"
systems = ["SNES", "Genesis"]
tags = ["genre:rpg", "year:1994"]
icon = "rpgs"
```

- `query`: the text to match in names. Leave it out to list everything the
  other keys allow.
- `systems`: the system ids to search. Leave it out to search every system.
  A tile can name several, as one saved from a category's "Search here…"
  does; the Search screen's System field picks one.
- `tags`: `type:value` tags a game must carry. They are sent to Zaparoo Core
  exactly as written, so a tile can also use tags the tags picker does not
  offer. A search saved from the favorites carries `user:favorite`.
- `path`: limits the search to one folder, as "Search here…" does. It is
  the full path, so it has to be edited by hand if the games move to another
  drive.

A tile needs at least one of the four. Without an `icon` it shows the Search
glyph.

### Rendered as-is (no tinting)

The bundled system logos default to tintable SVGs that match the active theme.
Settings → Appearance → System logos can switch bundled system art to the
full-color logo set; a system the color set does not cover shows its grayscale
logo un-tinted. Hub icons remain theme-tinted. **Your override images are not
tinted** - they are shown exactly as they are on disk, in full color. If you
want an image that tracks the theme colors, supply a monochrome SVG drawn in
the theme's terms; otherwise expect your PNG/JPG to appear unchanged.

### Loading and memory limits

Artwork discovery, file reads, decoding, and resizing run in the background.
Built-in art remains visible until an override is ready. A game without art is
the exception: while its `covers/` picture is being prepared the slot is blank.
Original files are never changed; prepared images keep their colors and aspect ratio.

Preparation is serial, with at most 32 queued requests and a 16 MiB in-memory
LRU cache, shared with the file browser's image previews and the icons named
by an absolute path. Bitmaps must fit an 8 MiB file limit, an 8192-pixel source-edge limit,
and the decoder's 32 MiB allocation budget. Output follows the displayed size,
capped at 1024 pixels per edge. Small bitmaps are not enlarged during preparation.

SVG files are limited to 256 KiB and must be self-contained vector artwork:
files with referenced/embedded images or filter graphs are skipped rather than
bypassing the decode-memory limits. Paths, gradients, clipping, and masks
remain supported. Discovery retains up to 512 files per namespace within a
shared index budget of 1536 files and 1.5 MiB. Invalid or over-budget files
are skipped: the next choice is used, and built-in art after that.

## Header logo

Settings → Appearance → Logo replaces the Zaparoo logo in the top bar with
an image of your own, or removes it. It needs a Zaparoo Online account with
Zaparoo Pro or a Zaparoo Warp subscription.

- **Logo**: Zaparoo (the default), Custom image, or None. With None the
  status line takes the logo's space. Choosing None also switches the
  screensaver's Bouncing choice from Logo to Clock; any other screensaver
  choice is left alone.
- **Logo image** (shown for Custom image) opens the file browser to pick one
  image. It keeps its aspect and fits inside the Zaparoo logo's box, so the
  header's layout does not change; the screensaver's Bouncing: Logo
  bounces it too. The same
  formats and limits as `custom/` artwork apply. An image that is missing or
  cannot be read shows the Zaparoo logo.

About and the desktop's dormant screen always show the Zaparoo logo.

The setting applies as saved at every start, with nothing to wait for. It
goes back to the Zaparoo logo only when Core reports a completed Online
check (Core's `online.status`) for an account without the feature; being
offline, a failed check, or a Core too old to answer changes nothing. The
rows stay on the page, dimmed, while the account is known not to have it.

```toml
[settings]
header_logo = "custom"                        # zaparoo, custom, none
header_logo_image = "/media/fat/zaparoo/custom/logo.png"
```

## Start screen

Settings → Appearance → Start screen chooses what shows at startup and after
a game, for a device that should feel like a console:

- **Hub** (the default).
- **Insert card**: a card icon and "Insert game card" in the color scheme's
  colors, and nothing else.
- **Blank**: solid black in every color scheme. The screensaver does not
  start over it.

Any button opens the Hub, and Back on the Hub returns. While Core's kiosk
lock is on, buttons do nothing, except the Menu button, which asks an admin
for the unlock PIN if the lock allows unlocking on the device. A token that
does not start, or a Core that cannot be reached, is still reported in a line
near the bottom.

A game whose card is already on the reader at power-on starts without the
prompt showing first. The prompt appears once a reader is found empty, or
after 15 seconds.

To show an image of your own in place of the icon and the text, name it in
`frontend.toml`. There is no row for it in Settings:

```toml
[settings]
start_screen = "insert-card"   # hub, insert-card, blank

[custom]
insert_card_image = "/media/fat/zaparoo/insert-card.png"
```

The whole image is shown, as large as fits, on the color scheme's background.
The file format and size limits of `custom/` artwork apply, but it is drawn
at the screen's own resolution. An image that is missing or cannot be read
shows the icon and the text.

## Screensaver

Settings → Appearance → Screensaver sets when the screensaver starts and
what it shows.

- **Start after**: how long without input before it starts, or never.
- **Style**: Random (the default), Bouncing, Spinning logo, System logos,
  Cover wall, Artwork slideshow, Game names, Paddle clock, Starfield,
  Flyby, Polygons, Snakes, Life, or Maze. Random picks a style each time
  the screensaver starts and never plays the same one twice in a row.
- **Bouncing** (shown for Bouncing and Random): what bounces around the
  screen: the logo, the clock, or a game's cover.
- **Games** (shown for the styles that draw game art, and Random): Whole
  library (the default) asks Core for games picked at random from the
  whole library; Played games draws from recently and most played games,
  topped up from the library when there are few.
- **Artwork** (shown for Artwork slideshow): what the slideshow shows:
  Mixed (the default: screenshots, title screens, fan art and box art),
  or only screenshots, title screens, box art, fan art, or marquees.

The styles draw only the Zaparoo logo, the built-in system logos and the
art Core already has. System logos are limited to systems with games.
A style that needs covers (Cover wall wants at least eight, Bouncing:
Game cover one) and Artwork slideshow (one picture ready when it starts)
play Bouncing: Logo when there are not enough. Random skips those styles
instead. Art is gathered shortly before the screensaver starts and kept in
memory only, like every other cover.

Artwork slideshow shows one picture at a time, fitted to the screen, for
15 seconds, with the game's system logo and name in a bottom corner that
alternates sides on each picture. The cuts and the moving caption spread
the wear, but a still picture held for 15 seconds protects a screen prone
to burn-in less than a moving style; Bouncing: Logo gives the most
protection.

```toml
[settings]
screensaver_timeout = "300"        # seconds: 60, 120, 300, 600, 900,
                                   # 1800, or "off"
screensaver_style = "random"       # random, bouncing, spinning-logo,
                                   # system-logos, cover-wall, slideshow,
                                   # recent-games, paddle-clock, starfield,
                                   # flyby, polygons, snakes, life, maze
screensaver_bouncing = "clock"     # logo, clock, recent-game
screensaver_games = "library"      # library, played
screensaver_artwork = "mixed"      # mixed, screenshot, titleshot, boxart,
                                   # fanart, marquee
```

An unknown value reads as the default (`random`, `logo`).

## Background

Settings → Appearance → Background sets what shows behind every screen.

- **Background image**: None (the default) or Custom image. Choosing
  Custom image opens the file browser; choosing None removes the image.
- **Image** (shown once one is set) opens the file browser. Pick an image,
  or a folder with "Use this folder" to show a random image from it, chosen
  once per power cycle. The browser's Menu has "No background image".
  Supported formats are PNG, JPEG, WebP and BMP, within the same limits as
  `custom/` artwork (8 MB per file, 8192 px per edge). An image that is
  missing or cannot be read leaves the scheme's solid background.
- **Game background** shows the focused item's art behind game lists
  (Games, Favorites, Recents, Top played, the collections, Decks and
  Search results): Off, Screenshot, Fan art, Title screen or Box art. A
  game shows art of exactly that type; a folder or a deck shows its own
  art. An item without it shows the background image, or the solid color.
  The art changes once focus rests, never while a direction is held, and
  Core has to have the type scraped.
- **Blur** softens the image, 0 to 100% (50% by default).
- **Dimming** darkens it. The middle step, Readable, works out for each
  image the darkening that keeps text at 4.5:1 over its brightest parts.
  Each step to the right is darker; each step to the left lighter, down to
  none at all.
- **Card style**: Glass shows the background through each screen's main
  card (the browse lists, the Settings page, About, the music player and the
  file browser), darkened further under it; Solid keeps the card.

The help bar keeps a darker band over the image. Blur, Dimming and Card
style show only while an image can show.

Precedence: the focused item's art, then the background image, then the
scheme's solid background. The settings are stored in `[settings]` in
`frontend.toml`:

```toml
[settings]
background_image = "/media/fat/Wallpapers"   # a file or a folder
game_background = "screenshot"               # off, screenshot, fanart, titleshot, boxart
background_blur = 50                         # 0 to 100
background_dim = 0                           # -6 (none) to 3; 0 is Readable
background_list_style = "glass"              # glass or solid
```

The prepared image (never the file itself) is kept in the temporary
directory so a relaunch shows it at once; on MiSTer that is RAM, cleared on
reboot.

## Color scheme

Choose a preset live under Settings → Appearance → Color scheme. There are 19
built-in presets — Zaparoo Dark, Zaparoo Light, and Classic Purple, plus
popular editor/terminal palettes (Nord, Dracula, Synthwave '84, Gruvbox,
Everforest, Solarized Dark, Rosé Pine, Oxocarbon), a couple of light-register
alternatives (Flexoki Paper, Solarized Light), and retro/console-inspired
ones (Amber Phosphor, Green Phosphor, Neo Geo, NES, Virtual Boy, Game Boy) —
each shown with a 3-color swatch preview in the picker. Selection is stored
as `[settings] color_scheme` in `frontend.toml`:

```toml
[settings]
color_scheme = "zaparoo-dark" # or "nord", "dracula", "amber-phosphor", ...
```

See `ids()` in `rust/zaparoo-app/src/palette.rs` for every available id.
Unknown values fall back to `zaparoo-dark`. Presets recolor built-in tinted
artwork; custom and full-color artwork remains unchanged.

### Your own color schemes

Add `[[themes]]` entries to `frontend.toml`, each with a name and three
`#RRGGBB` colors. They appear in the picker after the presets, under their
names:

```toml
[[themes]]
name = "Midnight"
primary = "#120a1f"   # the background
accent = "#b06cff"    # focus and highlights
text = "#f2eefb"
```

Every other color is derived from these three the way the presets' are.
The accent is kept readable against the background; the text color is used
exactly as written, however low its contrast. A scheme is saved as
`color_scheme = "custom:Midnight"`; if the entry is removed or renamed, the
default scheme is used. An entry with a missing field, an invalid color or a
repeated name is skipped and noted in the log.

## Saved tags

A system's Tags page can save the chosen tags under a name and apply them
again with one press. "Save tags…" on that page writes them to
`frontend.toml`, and "Manage saved tags" renames and deletes them or adds
them to the Hub as a [saved search](#saved-searches). They can also be
written by hand:

```toml
[[saved_tags]]
name = "Shmups"
systems = ["Arcade"]
tags = ["genre:shmup", "players:1"]

[[saved_tags]]
name = "Sports and racing"
systems = ["SNES", "Genesis"]
tags = ["~genre:sports", "~genre:racing"]
```

- `name`: shown on the Tags page and, while the tags are in use, in place of
  them. A name is used once per system, whatever its case. Saving under a
  name that is taken replaces those tags.
- `systems`: the ids of the systems that list it. A change made from one of
  several systems is that system's alone; the others keep the tags as they
  were.
- `tags`: tags of the kinds the Tags page lists, as `type:value`. Two or more
  of one type each start with `~` and match any of them; different types must
  all match.

An entry is skipped and noted in the log when a key is missing, empty or of
the wrong type, when an earlier entry for one of its systems has its name, or
when it holds a tag of a kind the Tags page does not list. It stays in the
file.

In kiosk mode saved tags can be used but not changed.

## Menu sounds

Settings > Appearance > Menu sounds sets how loud the interface's own sounds
are: Off, Quiet, Normal (the default) or Loud. It is saved as `menu_sounds`
under `[settings]`. The sounds play on the machine the frontend runs on, not
on the one that runs Zaparoo Core.

To replace any of them, add a `[custom.sounds]` table to `frontend.toml`:

```toml
[custom.sounds]
move = "tick.wav"                    # a file in custom/sounds/
select = "/media/usb/sounds/ok.wav"  # or a full path
back = "none"                        # no sound for this one
```

| key          | plays when                                                  |
|--------------|-------------------------------------------------------------|
| `move`       | the selection moves                                         |
| `select`     | something is chosen, or a menu opens                        |
| `back`       | a screen, page or menu is left                              |
| `switch_on`  | a setting is turned on                                      |
| `switch_off` | a setting is turned off                                     |
| `success`    | a favorite, deck or Hub item is added, or a token is written |
| `error`      | an action fails                                             |

A sound you leave out keeps the built-in one. Files are 16-bit WAV, mono or
stereo, up to 2 seconds long, at a sample rate from 8 to 192 kHz; 48 kHz is
played as it is. A file that cannot be used is noted in the log and the built-in sound
plays instead. The table and its files are read once at startup.

## System display names

To rename a system for display (for example `SNES` to `Super Nintendo`, or to
fix capitalization), add a `[custom.system_names]` table to `frontend.toml`
keyed by system id:

```toml
[custom.system_names]
snes = "Super Nintendo"
psx = "PlayStation"
genesis = "Mega Drive"
```

The key is the system id (same as the `systems/` image filenames) and the
value is the name to show. The key match is forgiving about case and
punctuation (`snes`, `SNES`, and `S.N.E.S` all resolve to the same entry). An
override here takes priority over the built-in regional names and the name
reported by Zaparoo Core.

### MiSTer names.txt

On MiSTer, Settings > Language > MiSTer names.txt (off by default, saved as
`mister_names` under `[settings]`) uses the system names from
`/media/fat/names.txt`, the file MiSTer's own menu uses to rename cores. The
file is read once at startup, or when the setting is turned on; edits to it
show after the frontend restarts.

Each `key: name` line names the system whose id matches the key, with the
same forgiving match as `[custom.system_names]`. MiSTer keys are core names,
so a key only applies where the core name matches a system id: `SNES:`
renames SNES, but `Gameboy:` renames only Game Boy and leaves Game Boy Color
on its usual name, and a core name that differs from its system id (such as
`MegaDrive:` for Genesis) matches nothing. Any system without a matching
line, or every system when the file is missing, keeps its usual name.

Names are chosen in this order: `[custom.system_names]`, then names.txt
when the setting is on, then the built-in regional names, then the name
reported by Zaparoo Core. The Region setting still picks the regional logos.

## Config file locations

- **MiSTer:** `/media/fat/zaparoo/frontend.toml`
- **Desktop:** `~/.config/zaparoo/frontend.toml`

Save the file as UTF-8. A file in another encoding still loads, with any
character that is not valid UTF-8 replaced by `�`; the next time the frontend
saves a setting it rewrites the file as UTF-8 and keeps the original beside it
as `frontend.toml.bak`.

A file that is not valid TOML, or that gives a key the wrong type of value
(except inside a `[[saved_tags]]` entry, which is skipped on its own), is not
loaded at all. The frontend starts on its defaults, shows an alert naming
the file, and writes nothing to it until it is fixed or removed and the
frontend is restarted. The log names the line.
