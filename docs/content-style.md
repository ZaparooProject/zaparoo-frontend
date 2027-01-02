# Content Style

`docs/style.md` covers pixels and color. This file covers words: what a
menu entry says, what order it appears in, and which term wins when two
words mean the same thing. It exists because the app outgrew its original
design faster than its wording conventions did — menus grew one entry at a
time, each reasonable on its own, and the result drifted into inconsistent
order, case, and vocabulary. Follow this file when adding or renaming any
user-visible string; don't re-derive these rules from nearby code, which
may itself predate them.

## Menu ordering

Order every `ContextMenu` ("Options") and list panel ("Menu") entry
list, and every Menu chip row, by this priority, top to bottom:

1. The primary action — what most users came to this menu to do (usually
   `Launch game` / `Launch system`) — **unless Accept on the anchor
   already does it**. A game tile launches on Accept, so its menu omits
   `Launch game` rather than spending the top row on a duplicate the user
   has already walked past; `Details` becomes that menu's first entry. A
   system tile navigates *into* the system on Accept, so `Launch system`
   is not a duplicate and stays first. Apply the test to the anchor, not
   to the verb.
2. Frequent secondary actions (details, Add to deck, write a token,
   Choose disc).
3. Organizational actions (Move, Add to Hub, Hide).
4. Long-running maintenance actions (Update media database, Update
   metadata) — always last. These start a background job the user waits
   on; they are never what most people open the menu to do.

Options is a quick menu, not an item's control center. On an item with
more than a handful of actions, groups 3 and 4 move to one **Manage**
page (`Manage game`, `Manage system`, `Manage category`), the last row of
Options, and the two ways of writing a token share one `Write to token`
row. Within Manage the same order holds: configuration (`Change
launcher`), then organization, then maintenance last. `Choose disc`,
`Choose version` and `Similar games` stay on Options, since they are what
the user opened the menu for. A game's root rows read `Details`, `Add to
deck`, `Choose disc` or `Choose version`, `Similar games`, `Write to
token`, then `Manage game`. `Similar games` is offered on every game Core
can address and asks Core only when chosen; when Core finds nothing the
row reads `No similar games found` in place. A similar game's row is
just its name; A opens its details, which offer `Play` and say under the
art the strongest thing it shares with this one (`Same series`, `Same
genre`), or nothing when Core gave no reason the interface words. A
recommended game's details say why it was picked the same way. A menu whose organizational actions number two or
three keeps them on Options (a folder, a launch-only system, a built-in
Hub tile): a Manage page is for overflow, not for uniformity. The rules
and their tests are `rust/zaparoo-app/src/options_menu.rs`.

The same item shows the same menu wherever it appears. A row is offered
because the item has the data and capability for it, never because of the
screen: a game reads the same in Games, Favorites, Search results,
Recently played, and on its Hub tile. Omit a row only when what it needs
is not known (history Core can no longer resolve has no collections to
toggle) or a shared gate applies (a running media job removes the
maintenance rows and nothing else). Do not guess missing state to paint
an identical menu. A context may scope an action when the scope is the
point and the label says so: Favorite systems offers `Random favorite
game` in place of `Random game`, not beside it.

A game's built-in collections are not rows. Favorite, Like, Dislike and
Play later sit in a strip of four icon-only toggles above a game's
Options rows, in that order, filled while on. The menu still opens on its
first row; Up from it reaches the strip, Left and Right move along it,
and Down returns to the rows. The strip has no text of its own: the help
bar names what A does on the focused button (`Add to favorites`, `Remove
like`, `Play later`, `Remove from Play later`). It shows only where the
game's flags are known, by the same rule as any other row. Decks are the
`Add to deck` row, after `Details`: a page that checks each deck the user
can change where it holds the game, toggles in place, dims a full deck,
and ends with `New deck…`.

A deck's Options (on the Decks screen and its Hub tile) leads with `Play
deck`, since Accept opens the deck rather than playing it; then `Filter
Hub by deck` (`Clear deck filter` on the deck the Hub is filtered by), and
`Add to Hub` (or, on its Hub tile, the `Edit tile` page). While it
filters, the Hub's Menu names the deck (`Deck: RPGs`), and that opens a
list with `Clear deck filter`. A deck the user can
change keeps its edits on a `Manage deck` page: `Rename deck…`, `Choose
cover image…` (Core's image folders, through `files.browse`),
`Remove cover`, then `Delete deck`, which asks first. A saved or locked deck has no edit rows at all.
The Deck screen's Menu carries the same rows. On the Deck screen, Accept
plays the deck from the focused item; an item of a deck the user can
change adds `Use as deck cover` (a game), `Move in deck` and `Remove from deck`,
which are its place in the deck and so lead its organization: on its
Manage page when it has one, on Options otherwise. `Remove from deck`
asks nothing; the item can be added back from the game's own menu.

Favorites, Liked, Play later and Disliked are one kind of screen and read
alike: the same Menu chips in the same order (`Sort`, `Group by`, the
random game, `Search here`, then `More`), with only the list's name
changing. `Sort` offers `Default`, `A-Z` and `Recently added`; Play
later opens on `Recently added`, since it is a queue, and the others on
`Default`. Say `Recently added` for when a game joined a list and
`Recently played` only for play history; never shorten either to
`Recent`.

A category's systems have their own `Sort`: `A-Z`, `Release date` (oldest
year first; the month and day are not compared), `Manufacturer` and `Most
games`. One choice covers every category and both layouts. A system
without the value comes last, and ties read A to Z. Favorite systems stays
A to Z and Top played keeps its ranking.

`Group by` offers `None`, `System`, `Publisher`, `Developer`, `Genre`
and `Year`, in that order. Grouping by a tag opens the list on its
groups, each named by its value with its game count in the info line
(`12 games`); a game can sit in several. Games without the tag gather
under `Unknown`, always last. A group's games are titled `{list} ·
{group}`.

`Recommended` is Core's queue of games the active profile may want next,
in Core's order. It has no Menu: the order is Core's. The focused game's
info line says why it is there in place of its tags (`Because you played
{game}`, `Like {game}, a favorite`, `Because you liked {game}`, `Like
{game} in your decks`, `In Play later`).

`Top played` is the games Core has the most play time for, most first.
Its Menu has `Group by` only (the same choices as Favorites); it
has no sort, since the ranking is the point. The focused game's total
play time shows in its info line beside the clock icon, in hours and
minutes (`12h 5m`, `3h`, `45m`, `<1m`). Say `Top played`, never `Most
played` or `Top games`.

A tile carries only the Favorite heart. Everything else about the focused
item is in its info line, in a fixed order: the name, the collection icons
(Favorite, Like, Dislike, Play later, only the ones set, in the strip's
order), the versions count, the play time, a deck's owner (`By {owner}`)
with its lock, the hidden mark, then the tags, dim. The icons carry these
facts without words; do not add `Locked`, `Hidden` or a collection name
beside them. See `docs/style.md` → "Tiles and the info line".

Every Options row names the thing it acts on, so a row reads the same
wherever it appears. A Hub tile's own rows always read, in this order,
`Rename tile…`, `Change tile icon…`, `Move tile`, `Remove from Hub`, on
every kind of tile: a shortcut, a category, a built-in action and Resume
alike, since taking any of them off is the same act and Add item brings
any of them back. Never word one tile's removal `Hide`. The item's rows
name the item: `Hide game`, `Hide system` and `Hide folder` (and their
`Unhide`), in a list and on a tile alike; a deck item's move is `Move in
deck`. On a tile that stands
for an item with Options of its own (a game, including Resume, a system
Accept browses into, a deck), those rows are one `Edit tile` page, its
row just before the item's Manage row, and the item's Manage page keeps
only the item's own rows. The tile and the item it opens never share one
page: on a system tile that page ran to eight rows of four different
kinds. A tile that is only itself (a category, a built-in action, a
script or saved search, a launch-only system, an unresolved shortcut)
keeps its rows on Options, followed by the item's own `Hide system` where
there is one.

A destructive or permanent action is never first, and sits with the
other organizational actions rather than at the very bottom next to
maintenance — permanence and slowness are different kinds of "be careful
here" and shouldn't be conflated into one junk-drawer tail. Taking a
shortcut off the Hub is `Remove from Hub`, not `Delete`: nothing on disk
changes, and `Delete` reads as deleting the game.

This mirrors both established guidance and this app's own constraints:
GNOME's HIG says order items "by importance, task order, or expected
frequency of use"; Nielsen Norman Group's contextual-menu guidelines say
to "list commands in frequency-of-use order." On a six-button controller
(see `docs/quickstart.md` → "Controllers") every extra row is an extra
press, so getting the top of the list right matters more here than on a
mouse-driven desktop menu.

## Menu size

There is no fixed entry cap. `ContextMenu` navigation wraps, so the last
entry is one press up from the first, and the panel scrolls its rows to keep
the selection reachable when it can't fit every row. Ordering matters more
than length: put the primary action first so the common case stays a single
press.

Judge a menu by whether it still fits without scrolling at 240p, not by a
row count. Scrolling hides entries, and a hidden entry is an undiscoverable
one. Four to six rows on Options is the range to aim for on an item with
many actions; past that, the Manage page (and on a Hub tile, the Edit
tile page) is where the rest belong. A page
of the menu is one level deep: a row on a page acts, it never opens
another page. A task that needs more than that is a screen.

## Written for the player

- **Say what happened, then what to do next.** An error names the thing
  that failed in the player's words and, when there is one, the step that
  fixes it: "Could not find or open this game."
- **Never reuse API wording.** A field, state or error name from Core
  (`resolve`, `revoke`, `grant`, `entry point`, `poller`, `seal`) is not
  copy. Word what it means for the person holding the controller.
- **Never guess a cause.** When Core gives a reason, show that reason.
  When it gives none, say "Try again." and stop, instead of listing things
  that might be wrong.
- **Leave out what the player cannot act on.** A detail about how Zaparoo
  or the device works inside belongs in the log.
- **Check what a setting does before describing it.** Read the code the
  setting reaches, not its id.

## Capitalization

**Sentence case** for every user-visible label: menu entries, settings
rows, page titles, button-help text. Capitalize only the first word and
proper nouns.

- Right: `Show hidden items`, `Update media database`, `Write to NFC
  token`
- Wrong: `Show Hidden Items`, `Recently Played`, `Settings & Utilities`

Proper nouns keep their casing regardless of position: **Hub**,
**Zaparoo**, **Core**, **NFC**, **QR**, and preset/system names (Dracula,
Nord, SNES, N64, …).

## Verb form

Per GNOME's HIG: commands are verbs, settings are adjectives or nouns.

- Commands: `Launch`, `Write`, `Add`, `Update`, `Move`, `Hide`, `Remove`.
- Settings: `Reduce motion`, `Debug logging`, `Mouse support` — not
  `Reduce the motion` or `Enable debug logging`.

## Ellipsis

Use the real ellipsis character (U+2026, `…`), never three ASCII periods.
Add it only when the action needs more input or confirmation before it
runs (GNOME's rule) — never on a row that just opens a subpage or a plain
list.

- Right: `Saving…` (an in-progress action), `Screen position` (no
  ellipsis — Accept jumps straight into calibration, no further input
  needed before that starts)
- Wrong: `Go to...` (ASCII dots), an ellipsis on `Change launcher` (opens
  a list, doesn't need pre-filled input)

## Punctuation

- **No em dashes (—) in any user-visible string.** A colon covers both a
  reason clause (why something stopped: `Core error: %1`, `Finding
  games paused: game running`) and a live detail of an ongoing action
  (`Finding games: %1`, `Sort: %1`): one joiner, not two, and it renders
  cleanly at the 6×8 bitmap tier where a dash and a hyphen are already
  close to indistinguishable. Round 8 shipped the reason-clause/live-detail
  split as a dedicated em dash vs. colon rule; round 9 collapsed it back to
  a single rule rather than carry the distinction on a character that
  can't render at every tier. See `docs/style.md` → "Header status line"
  for the surviving reasoning about *when* each half of a status line
  changes, independent of which punctuation joins it.
- No trailing periods on labels, headings, or menu entries. Body/prose
  sentences (error messages, About text) do end with periods.
- Use an ASCII hyphen only inside a prose sentence, never as a list
  separator and never as a stand-in for the banned em dash.

## Terminology glossary

One term per concept, matching the vocabulary Zaparoo's own docs
(zaparoo.org) use. Never mix the left and right columns.

| Use this | Not this | Meaning |
|---|---|---|
| **token** | card, tag | Anything a user scans or writes: an NFC card or tag, a QR code, a barcode. **Card** is kept for an object that is always one: the switch and admin cards, and the start screen's "Insert game card", which asks for the thing in the player's hand |
| **tags** | filter, attributes | The values a game is labelled with (genre, year, region…). Category names are sentence case and translated; the values are Core's own text, shown as written and never recased |
| **saved tags** | saved filter, preset | A named set of a system's tags, kept on its Tags page ("Save tags…", "Manage saved tags"). A search kept on the Hub is a **saved search** |
| **collection** | list | Any of the user's own groupings of games: the built-in ones (Favorites, Liked, Play later) and decks. A deck is one kind of collection, so say "deck" for a deck and "collection" only for the whole set |
| **game** | file, entry, item | A piece of launchable media |
| **system** | platform, console (in labels) | An emulated/native platform, e.g. SNES, Genesis |
| **launcher** | core, emulator (in labels) | The program that runs a game on a system |
| **Hub** | home, main menu | The frontend's root screen |
| **Core** | server, backend | The Zaparoo Core service this frontend talks to — never used for an FPGA/emulator core, which is a **launcher** |
| **media database** | library, index (as a noun) | The scanned catalog of games; "Update media database" is always spelled out, never bare "Update" |
| **Update metadata** | Scrape metadata, Get metadata, Import metadata | Filling in artwork and details for games already found. One label at every entry point (Settings > Library, and the system/category/game context menus). The verb deliberately does not name the mechanism: today's sources import scrapes already on disk, future ones may fetch, and only the setup modal's own button resolves that ("Start import"). "Scrape" named the wrong mechanism; "Get" read wrong for the re-runs that make up most uses |
| **App** | phone, mobile app | The companion Zaparoo App used to scan a QR code and write a token |
| **music** | audio | What the background slot plays. Core's system id `Audio` is never shown; the Settings tile and the player say "Background music" |
| **track** | song, file, item | One piece of music in the player or the library |
| **playlist** | queue | The tracks open on the background slot, in play order, named as Core names them |
| **Automatic** | Auto | The default/no-preference picker choice, spelled out everywhere it appears (resolution, language, region, clock, artwork) |

`Update` (bare, capitalized, as a Hub tile) is reserved for the app/
firmware updater. It is never used for the media-database scan, which is
always the full phrase above.

The setup page (**Set up Zaparoo**) speaks to someone who has not met these
terms yet, so it has two of its own. **Emulator** is the app a user installs
from elsewhere, and only that: one app holds several launchers, and what
starts a game is still a launcher everywhere else. RetroArch's **core** keeps
RetroArch's name for it there, lower case. **Covers** is what its row and
the panel behind Update metadata fetch, by the name of the source they come
from.

## Length budget

Menu and settings-row labels should read comfortably at the 240p tier
(see `docs/style.md` → "Resolution tiers"). `ContextMenu.panel-width`
tracks the single widest entry in the open menu, so one long label widens
the whole panel. Treat anything near the length of `Show original
filenames` as a signal to either shorten the label or move the
explanation into a Settings description line (see `docs/style.md` →
"Section headings" and this file's checklist below) rather than
lengthening a menu row further.

## Adding a menu entry — checklist

1. Where does it fall in the ordering rule above — primary, frequent,
   organizational, or maintenance?
2. Which glossary term applies? Don't introduce a new synonym.
3. Does the menu still fit without scrolling at 240p? If not, consider
   consolidating rather than relying on the scroll.
4. Is it wrapped in `@tr()` (or routed through a key-to-`@tr` vocabulary in
   `ui/labels.slint`)? Three menu strings once shipped untranslated; see
   `docs/translations.md`.
5. Sentence case, no trailing period, ellipsis only if it needs more
   input first.

## Adding a setting — checklist

1. Which Settings tile does it belong to **by what the user is trying to
   do**, not by which Rust module or `.slint` file implements it? The root
   categories and their rows are registered in
   `rust/zaparoo-app/src/settings.rs`. Library is getting games in and
   keeping the media database current; Browsing is how the browse screens
   lay out and label what they list; Appearance is how the whole interface
   looks; Display is the output it draws on. Anything that needs a Zaparoo
   Online account goes on the Online page, and anything `MiSTer_RA` reads
   on the RetroAchievements page. Background music is the one tile that
   opens a screen of its own instead of a page of rows; a music setting
   goes in the player's Menu.
2. Where does it sit on its page? A row the user comes to the page to
   *do* (an action, or a way into a page of its own) leads; preferences
   follow; a group header gathers a run of rows about one thing. Identity
   rows (version, credits) close the About page.
3. Does it need a "restart required" or "takes effect next launch"
   description line? If the setting doesn't apply live, say so in the
   description — don't let the restart-confirm modal be the first the
   user hears of it. End it with the same sentence every such row uses:
   `Restarts the frontend.`
4. Is the row's own label enough, or does it need a description to avoid
   ambiguity? Prefer a short label plus a description over a long,
   over-explained label. A description renders in the shared hint band at
   the bottom of the settings card (see `docs/style.md` → "Settings hint
   band"), not on the row itself — write to a **two-line budget**: it wraps
   and elides past that, and the band's width is the card's own width
   minus its side padding, narrower again at the 240p tier. English source
   descriptions must stay at or below 64 characters; hardware measurement
   puts the 240p cutoff at roughly 66, leaving a small wrapping margin. A
   test in `rust/frontend/src/settings.rs` enforces it. Start a
   description with a third-person verb (`Shows…`, `Sets…`, `Turns…`), not
   a noun phrase or an instruction.
5. Sentence case, and reuse an existing picker's value vocabulary
   (`Automatic`, not a new synonym) wherever the same concept recurs.
6. What does it say aloud? A new screen, panel or control needs spoken text as
   well as drawn text, which is the next section.

## Spoken text

Nothing speaks by itself: what a person sees is said only once `SpokenWords`
(`ui/app.slint`) words it. This goes for a new fact on an old screen as much as
for a new screen.

- **A new screen or panel** gets an arm in `SpokenWords`, at its place in the
  input order, and an entry in `route_motion/speech.rs` (`seed` and `SCREENS`
  for a screen, `panels()` for a panel).
- **A new fact, icon, badge or state** goes into the arm of the screen that
  shows it, with a test that hears it when it is more than one property read.
- **Text that is always on a screen**, such as an instruction or an empty
  list's line, goes in a function that both the view and `SpokenWords` call.
  Written straight into the view, no test can see that it is silent.
- **Anything left out on purpose** is listed in `SILENT`
  (`spoken_coverage.rs`) with the reason a listener does not need it. Being
  hard to word is not a reason.

`spoken_coverage.rs` fails for a property or a row's field that is drawn and
neither said nor listed there.

- Reuse the function or label that draws the text. Do not write a second
  sentence that says the same thing.
- Fill the parts in, and let `zaparoo_app::speech` put them in order: title,
  body, name, control type, value, position, description. Name what has the
  focus first; explain last.
- Say the control type for settings and buttons, never for each game.
- Say a state that is only drawn: a favorite's heart, a check mark, a dimmed
  row, a badge.
- Say a code one character at a time (`spelled`), and text being typed through
  `typed`.
- Never put a PIN or a password in a `SpokenLine`. Say how many characters are
  in.
- End a notice of something under way with an ellipsis (`Loading games…`). The
  built-in voice drops one that is over before its turn comes.
- Progress is not read step by step. Its start and its end are news.
- A symbol or an abbreviation that is clear to the eye may not be to the ear:
  listen to it, and add the word to `readable` if the voice gets it wrong.
