# Zaparoo Frontend Agent Guide

Zaparoo Frontend is a Rust and Slint frontend for Zaparoo Core. It runs on
desktop Linux and on MiSTer FPGA (ARM32, Linux framebuffer, software
rendering). The MiSTer target is the hard constraint: assume no GPU, process
kills without notice, and a small ARM CPU.

Keep this file focused on commands, traps, and rules that are hard to infer
from the tree. Use the docs for longer explanations.

## Commands

Run every workflow from the repo root with `just`. Do not `cd rust/` and run
raw cargo as the default path; the justfile carries the expected environment
(feature sets, the toolchain image, sccache).

| Task | Command |
|---|---|
| Desktop build | `just build` (`just build-release` for the release profile) |
| Desktop run | `just run` |
| Dev run against mock Core | `just run-dev` (starts and stops the mock itself) |
| Mock Core only | `just mock-core` |
| Full test gate | `just test` (workspace, the `mister` feature set, and the CRT text check) |
| Hosted seam check | `just hosted-check` (clippy and tests for the hosted library on the software renderer; builds for no host target) |
| Full lint gate | `just lint` (fmt, clippy for desktop, mister, and snapshot, deny, toolkit guard, translation template, notices, logo parity) |
| Format | `just fmt` (`just fix` applies clippy fixes first) |
| Regenerate the translation template | `just tr-extract` |
| Render the main screens offline | `just snapshots` (optional language, e.g. `just snapshots de`) |
| Check CRT labels sit on whole pixels | `just crt-text-check` (also part of `just test`) |
| MiSTer ARM32 static build | `just arm32` |
| Official MiSTer build with provenance | `just release` |
| MiSTer release bundle | `just release-zip vX.Y.Z` |
| Deploy to MiSTer | `just deploy-mister` |
| Portable x86_64 build (Steam Deck) | `just x86-portable` |
| Desktop tarball with license files | `just package-desktop` |
| Third-party notices | `just notices` |
| Embedded system logo sets | `just logos` (after editing `resources/images/systems*/`) |
| Isolated UI under Slint's MCP server | `just slint-ui` (`--help` lists commands) |
| Build or enter the toolchain image | `just toolchain-build`, `just toolchain-shell` |
| Remove `output/` and the cargo target directory | `just clean` |

`just --list` is the source of truth. The desktop recipes (`build`, `run`,
`run-dev`, `fmt`, `fix`, `snapshots`) run cargo on the host. `lint`, `test`,
`arm32`, `release`, `x86-portable`, `tr-extract`, and `notices` run inside the
pinned toolchain image (`Dockerfile.toolchain`) through
`scripts/toolchain.sh`, on Linux, macOS, and CI alike; each delegates to a
private `_` recipe. Container builds write to `rust/target/docker/`.

## Stack Facts

- Slint 1.18.0, pinned exactly (`=1.18.0`) with `slint-build` and
  `slint-tr-extractor` at the same version. Used under the paid Slint Software
  License.
- Rust workspace under `rust/`, edition 2021, MSRV and toolchain 1.97
  (`rust-toolchain.toml`).
- `rust/frontend` features: `desktop` (default: winit backend, FemtoVG
  renderer, gilrs gamepads), `mister` (custom `slint::platform`, `std` software
  renderer, own presenters), `hosted` (library only: an embedding host
  supplies the Slint backend, paths, logging and Core transport through
  `frontend::host`), `snapshot` (desktop plus the software renderer for the
  offline `snapshot` binary). Exactly one of `desktop`/`mister`/`hosted`;
  `desktop` and `mister` imply `standalone`, which the `frontend` binary
  requires. See `docs/architecture.md#hosted-library`.
- The MiSTer binary is a static `armv7-unknown-linux-musleabihf` build made
  in the toolchain image, landing in
  `rust/target/docker/armv7-unknown-linux-musleabihf/release/frontend`. Fonts,
  logos, glyphs, and translations are embedded; it ships as one file.
- macOS, including Apple Silicon, is a supported development host.
  Keep host recipes portable: the justfile finds Homebrew's keg-only rustup,
  and anything Linux-only belongs in the toolchain image.

## Always

- Keep comments and docs in American English.
- Use Slint enums for closed sets of UI states (active screen, settings page,
  browse mode, loading/empty/error state), not strings or integer tags. Export
  enums used at the Rust/Slint boundary and use the generated Rust types; map
  toolkit-free domain enums explicitly rather than converting them to strings.
  Model meaningful root/none states as variants, not empty-string sentinels,
  and choose defaults explicitly (Slint otherwise uses the first variant).
  Keep actual indices/counts numeric and text/open-ended IDs as strings. Convert
  persisted/API tokens at the boundary with explicit unknown-value handling;
  preserve existing serialized values and the persisted-schema approval rule.
  See `docs/slint-state-types.md` for the type inventory and boundary exceptions.
- Omit Slint bindings that merely repeat effective built-in defaults. An
  unconstrained `Rectangle` outside a layout already fills its parent; redundant
  `width: 100%` / `height: 100%` (or `parent.width` / `parent.height`) add noise.
  Check element type, inherited bindings, child/preferred-size constraints, and
  layout participation before removing bindings; do not bulk-delete matching
  values. Keep intentional overrides and explicit application-state defaults
  (including enums). Do not assume `Text`, `Image`, custom components, or `x`/`y`
  share Rectangle sizing defaults.
- Prefer Slint's built-in named constants and enums over equivalent magic
  literals: write `font-weight: FontWeight.medium` instead of `500`, and use
  named easing and property-enum values. Keep raw numbers for calculations and
  exact design tokens such as palette colors; keep serialized/API tokens at
  explicit boundaries.
- Let Slint snap ordinary geometry, images, and text to physical pixels. Do not
  wrap visual `x`/`y`/`width`/`height` expressions in
  `Math.round(... / 1px) * 1px` merely for sharpness; this duplicates the
  renderer and rounds at the wrong layer under fractional display scaling. Use
  natural geometry such as `(parent.width - self.width) / 2`. Keep rounding
  only for semantically discrete values or documented exact-pixel contracts
  such as CRT calibration guides, bitmap raster sizing, and QR modules.
  Bitmap-font text is one: the software renderer places glyphs at
  quarter-pixel positions, so under `Sizing.pixel-grid` labels start on whole
  pixels through `Sizing.snap`/`Sizing.even`, and `just crt-text-check`
  enforces it (`docs/style.md` → "Integer-pixel drawing").
- Take geometry from the `Sizing` and `Layout` globals (pushed from
  `zaparoo_app::sizing` and `zaparoo_app::layouts`), not hardcoded pixel sizes
  or element counts. The UI must run cleanly at 240p.
- Keep every `Layout` property pushed on every layout change. `Layout` holds
  the active screen family's grid table and list table, and `push_profile` in
  `rust/frontend/src/sizing.rs` writes both whatever the browse layout is, so
  a view never reads a `.slint` default or the last screen's value. A new
  `Layout` property gets its setter there, unconditionally. Where Rust solves
  a grid's cells and offsets, the view places them with the same insets and
  gaps Rust solved with (Settings and the Hub use `Sizing.hub-grid-*`).
- Turn pages on every paged grid through `rust/frontend/src/page_motion.rs`
  and draw them with `PageStrip` (`ui/tiles.slint`); build browse lists'
  row windows with `browse_motion::publish_list`. A new grid or list screen
  plugs into these instead of carrying its own copy, so motion stays the
  same everywhere. See `docs/slint-gotchas.md` → "One page turn".
- Put product rules (sizing, palette, grid navigation, menus, input timing,
  status ladders) in the toolkit-free `rust/zaparoo-app` crate with tests, and
  keep `rust/frontend` as the Slint adapter. `scripts/check-toolkit-free.sh`
  enforces the boundary.
- Follow `docs/content-style.md` for every user-visible string: menu
  ordering, capitalization, terminology, and the settings-page checklist.
- Wrap every user-visible string in `@tr()` with `{}` placeholders so
  translators can reorder values. Rust publishes stable keys and values; the
  `.slint` side composes the sentence. Run `just tr-extract` after any `@tr`
  edit. See `docs/translations.md`.
- Say what you draw. The screen reader says only what `SpokenWords`
  (`ui/app.slint`) words by hand, so a new screen, panel, icon, badge, state
  or fact on an old screen needs its words there in the same change.
  `rust/frontend/src/spoken_coverage.rs` fails for what is neither said nor
  listed in its `SILENT` with a reason; do not list something there to get past
  the test. It cannot see a sentence written straight into a view: put that in
  a function both the view and `SpokenWords` call. See
  `docs/content-style.md` → "Spoken text".
- After editing Rust or `.slint` files, run `just lint`. Run `just test` when
  the change can affect runtime behavior.
- Keep user-visible state persistent, in the right file. MiSTer's wrapper can
  kill and relaunch the process at any time, and a power cycle wipes `/tmp`.
  - Where the user is (active screen, selection, scroll, focus, drafts, a
    browse filter) goes in `state.toml` through `zaparoo_core::persist`,
    restored before the first frame. On MiSTer it lives in `/tmp`: it
    survives a kill and relaunch, not a power cycle.
  - What the user chose (any setting, a list's sort or grouping, a layout,
    any option picked from a menu to keep, the Hub's deck filter) goes in `frontend.toml` through
    `zaparoo_core::config`: read in `merge_config_settings` at startup and
    saved when it changes. Never in `state.toml`. A browse filter is session state;
    a saved filter preset is a choice.
  - `SettingsState` is only a snapshot of `frontend.toml`'s settings, and it
    is saved in `state.toml`: a field added there alone works until the next
    power-off, then resets. A new setting also goes in `SettingsConfig` and
    `SettingsMirror` (`zaparoo_core::config`), `settings::mirror_of` and
    `merge_config_settings`, which
    `tests::every_setting_survives_a_lost_state_snapshot` in `lib.rs` checks.
    Save a changed setting with `settings::save`, never
    `router::save_persist`, which writes `state.toml` alone; no test catches
    that one.
  - A new `state.toml` key fails `persist::tests::state_file_keys_are_approved`
    until it is added to that allowlist; add it only if it is where the user
    is. See `docs/architecture.md` → "Where state lives".

## Ask First

- Before adding or changing a `Client` method in
  `rust/zaparoo-core/src/client.rs`, check the upstream API docs:
  <https://zaparoo.org/docs/core/api/>. Method names, params, and return types
  must match Core.
- Before changing sizing rules, their golden fixtures
  (`rust/zaparoo-app/tests/fixtures/`), or the persisted state schema
  (`rust/zaparoo-core/src/persist.rs`), confirm the migration/reset behavior.
- Before adding dependencies, bumping Slint, changing CI, or touching
  license/trademark text, confirm the intended policy.
- Before changing forward screen routing in `rust/frontend/src/router.rs`, see
  "Screens and routing" below.

## Never

- Do not animate properties that force a large dirty region on busy content:
  no translucent overlays fading over a grid, no fading or scaling of a parent
  that contains many tiles, no full-band slides at full resolution. On the
  software renderer the cost is dominated by *painted pixels per frame ×
  per-pixel cost*, not by the animated property: a fading rectangle over 15
  tiles repaints all 15 tiles every frame. Pick animations whose dirty region
  is small (page-dot pulse, focus-ring blink, single-tile move) and let the
  rest of the scene stay static. See `docs/slint-gotchas.md`.
- Do not paint a full-screen background or a translucent overlay over a screen
  body to cover a transition. The source screen stays visible until the
  destination is ready, and the loading cue is the header status line.
- Do not publish state with `tokio::sync::broadcast` when late subscribers need
  the current value. Use `tokio::sync::watch` for state and reserve broadcast
  for lossy events.
- Do not inline a `watch::Sender::borrow()` or any read guard in an `if let`,
  `match`, or `while let` scrutinee when the body writes to the same channel or
  lock. Bind the read in an inner scope first:
  `let next = { let cur = tx.borrow(); fsm.step(&cur) };`.
- Do not leave lint warnings, failing tests, a stale translation template, or
  untranslated user-facing text behind.
- Do not route from a `.slint` view or keep cross-screen state in one. Views
  forward input and render the globals Rust sets; see "Screens and routing".
- Do not persist Core metadata (cover art, scraped properties, descriptions,
  etc.) to disk or any user-visible cache. Zaparoo Core is the canonical store;
  the frontend caches in process memory only and re-fetches what it needs after
  a cold start. Any in-memory cache must enforce a strict bytes cap with LRU
  eviction: MiSTer has under 512 MB of shared system RAM and the frontend
  competes with Core, the FPGA wrapper, and the active core for it.
  **Scoped exception:** `rust/frontend/src/hub_covers.rs` persists a small
  path *list* (`hub_covers.toml` in the cache dir; never image bytes or
  metadata) mapping each Hub `zapscript` tile, the Resume tile, and the browse
  page a game was last launched from to the Core thumbnail path Core itself
  already wrote to its thumbnail cache (on MiSTer
  `/media/fat/zaparoo/images/thumbs/`), with the artwork type token a
  system or folder choice resolved it under, so those covers can seed the in-memory
  cache on a cold boot: before the first frame for the Hub, and while the rows
  load for a browse screen. The browse section is written when a launch starts
  or the frontend goes dormant, never while browsing. Bounded by
  `zaparoo_app::covers::MAX_HUB_ENTRIES` plus the Resume tile and
  `MAX_BROWSE_ENTRIES`, only where Core
  is colocated and its files are readable (MiSTer, and an embedding host that
  runs Core in the same app), and self-healing: a stale path just fails to open and falls
  through to a normal Core request.
  **Second scoped exception:** `rust/frontend/src/background.rs` keeps the
  user's *own* background image, prepared (cropped, blurred, scaled to the
  output, undimmed), in the temporary directory (`zaparoo-background/`, RAM
  on MiSTer), so a relaunch shows it before the first frame without decoding
  the wallpaper again. Never Core art, never the source file, at most two
  files keyed by the image's path, size, modification time, the output size
  and the blur, and self-healing: a stale or unreadable file is ignored. A
  folder's random pick is written beside them, so it changes per power
  cycle. Do not extend either carve-out to any other cache without
  discussing it first.
- Do not open a modal from a modal. A choice made inside a modal is a page of
  that modal's own panel (the setup panel in `ui/setup.slint` swaps between
  its form and its picker page; the context menu hosts its Manage, Write to
  token, disc, version and similar games pages); only an action-error alert (shown through the decision dialog) may
  sit above an open modal. See `docs/style.md` → "Modal depth".
- Do not add `.git/` rerun-if triggers or `ZAPAROO_BUILD_*` provenance baking
  to `rust/frontend/build.rs`. Provenance lives in the `rust/build-info` leaf
  crate precisely so commits don't re-run the Slint compiler. See
  `docs/building.md` → "Build caching".
- Do not load assets from loose files at runtime. Fonts, logos, glyph SVGs,
  menu sounds and catalogs are embedded (`include_bytes!`, `include_str!`,
  `@image-url`, bundled translations). The only images read from disk are user
  overrides from the `custom/` folder, a Hub tile's `icon` when it is an
  absolute path, the background image and the header logo image (Settings >
  Appearance), the start screen's `insert_card_image`, the file browser's previews, and, on a colocated MiSTer, Core's
  own thumbnail files. The only sounds are the WAV files `[custom.sounds]`
  names, read once at startup. The user-chosen kinds go through the
  customization pipeline's limits and are never copied or cached to disk,
  except the prepared background bitmap described above.

## Build caching couplings

Full inventory and rationale: `docs/building.md` → "Build caching". The
update rules, in short:

- Bumping the Rust toolchain pin touches `rust-toolchain.toml` (repo root, so
  cargo invoked from `rust/` resolves it), `RUST_VERSION` in
  `Dockerfile.toolchain`, and `rust-version` in `rust/Cargo.toml`.
- Any `Dockerfile.toolchain` change bumps `scripts/toolchain/VERSION` in the
  same PR; CI publishes the new tag and fails a PR that skips the bump.
- Bumping Slint touches `slint` and `slint-build` in `rust/frontend/Cargo.toml`
  (plus `fontique` and `resvg`, which must match the versions Slint resolves,
  the exact `i-slint-core` pin that gives the MiSTer and hosted builds
  their image decoders, and the exact `i-slint-renderer-software` pin whose
  `experimental` feature lets the MiSTer presenters fill the background
  themselves; recheck that `TargetPixelBuffer` API on a bump),
  `SLINT_TR_EXTRACTOR_VERSION` in `Dockerfile.toolchain` (with a
  `scripts/toolchain/VERSION` bump), and the Slint exceptions in
  `rust/deny.toml`; then regenerate `just notices`.
- `RUSTC_WRAPPER` is sccache for host builds (set by the justfile). The
  toolchain container clears it, keeps its own target directory
  (`rust/target/docker/`), and builds without incremental state
  (`CARGO_INCREMENTAL=1` turns it back on). Worktrees share downloaded crates
  through `~/.cache/zaparoo-frontend/cargo`, never a target directory.

## Project Map

| Path | Purpose |
|---|---|
| `rust/frontend/src/main.rs` | Thin binary entry calling `frontend::run()` |
| `rust/frontend/src/lib.rs` | Application wiring: config, logger, tokio runtime, `Client`/`Store`, persisted state, window, language, services |
| `rust/frontend/src/host.rs` | Hosted entry (`host::run`) and the `Input` seam an embedding host drives |
| `rust/frontend/src/router.rs` | All forward orchestration and the single input dispatch (`dispatch_action`) |
| `rust/frontend/src/page_motion.rs`, `browse_motion.rs` | The page turn every paged grid shares; the browse lists' row window, glide and fast-scroll rail |
| `rust/frontend/src/navigation.rs`, `folder_motion.rs`, `route_motion.rs` | Deferred routes that keep the source until the destination is ready; motion tests on a stepped clock |
| `rust/frontend/src/{hub,systems,games,settings,about,credits}.rs` | Per-screen drivers (Credits reads the embedded `LICENSE.txt` through `zaparoo_app::credits`) |
| `rust/frontend/src/browse_filter.rs` | The tags picker of Games and Search, and a system's saved tags (`[[saved_tags]]` in `frontend.toml`; rules in `zaparoo_app::{browse_filter,saved_tags}`). A tag filter lists games flat through Core's `recursive`, decided once in `games::browse_filter` |
| `rust/frontend/src/{rename,file_browser}.rs` | Rename tile (shared keyboard, which also names decks and saved tags) and the reusable file browser with its image-preview mode |
| `rust/frontend/src/{music,music_layout}.rs` | The music player for Core's music slots, background and native audio on primary (player and library pages, the once-a-second clock while music plays, the level visualizer) and its geometry, shared with the CRT mirror and snapshots |
| `rust/frontend/src/{launcher_prefs,retro_achievements,ra_login}.rs` | Core's global launcher preference modal; `MiSTer_RA`'s cfg and install check; the RetroAchievements login screen (masked password, checked with RetroAchievements before saving) |
| `rust/frontend/src/{first_start,device_setup,cover_sources}.rs` | The first start on every platform (a checklist of language, screen reader, games and covers, then the page that asks for the games when there are none, then one to leave from); Settings > Set up Zaparoo; the covers panel and its sources |
| `rust/frontend/src/speech.rs`, `ui/speech.slint` | The screen reader: the built-in voice (Flite, `mister` and `kms`), a host's voice, or a live region for the desktop's own screen reader. `SpokenWords` in `app.slint` words every screen and overlay (a new one adds its arm there), rules in `zaparoo_app::speech`. See `docs/architecture.md` → "Screen reader" |
| `rust/frontend/src/{game_info,media_setup,log_upload,launchers,card_write,qr}.rs` | Modal drivers |
| `rust/frontend/src/core_settings.rs` | The Settings rows that are Core's own: Readers and its pages, Profiles, System's pairing and security rows, Library's preferred game versions; the admin gate's page and row rules (`zaparoo_app::settings::gated_page`/`gated_row`) |
| `rust/frontend/src/{pin,token_inspector,mappings,blank_token}.rs` | The PIN panel (`ui/pin.slint`: the admin gate and switching to a profile with a PIN, a switch card through `profiles.verify` with `scan`); Read a token, which holds `settings.zapscript.hold` on its own connection while open; the Mappings page; the blank-token panel in the decision dialog |
| `rust/frontend/src/game_picker.rs` | "Choose a game" (`ui/game_picker.slint`): a root screen that hands one game back to its caller (blank token, Map to a game, Change game), two panes or one by `zaparoo_app::game_picker::two_panes`, never restored |
| `rust/frontend/src/profile_picker.rs` | "Who is playing?" (`ui/profile_picker.slint`): the root screen a fresh start opens on with Settings > Profiles > Choose profile at startup on, before the saved screen restores; rules in `zaparoo_app::profile_picker`, never restored |
| `rust/frontend/src/start_screen.rs` | The start screen (`ui/start_screen.slint`, Settings > Appearance > Start screen): a card prompt, the user's `[custom] insert_card_image` or solid black in place of the Hub at startup, after a game and under the kiosk lock; rules in `zaparoo_app::start_screen` |
| `rust/frontend/src/game_edit.rs` | Edit in Game Info (`ui/game_edit.slint`): the game's name, tags and images through `media.meta.update`, pages of the same panel; typing on the Rename screen and image picking in the file browser, neither ever restored; the QR code that opens the App's editor; rules in `zaparoo_app::game_edit` |
| `rust/frontend/src/manual.rs` | A game's manual as a page of Game Info: `media.asset` chunks, hayro rendering on a worker thread, pages in memory only |
| `rust/frontend/src/controllers.rs` | Core's controllers and Bluetooth (`device.status`, `device.changed`, `device.bluetooth.*`): the header's controller battery glyphs (one low-battery warning glyph at 240p and on CRT), the Controls page's Controllers row, and the Controllers page it opens (`ui/controllers.slint`: connected cards in fixed slots, a search renewed while the page is open, an append-only found list, the cursor moved only by input) and its Paired controllers page (Forget), pages of the same panel |
| `rust/frontend/src/power.rs` | The Hub menu's Restart, Shut down and Sleep (`device.power.*`), each shown only where `capabilities.actions` says `supported`; rules in `zaparoo_app::power` |
| `rust/frontend/src/core_ui.rs` | Core's UI events (`ui`, `ui.changed`, `ui.respond`): the picker panel, confirmations in the decision dialog, loaders and notices in the header line. See `docs/architecture.md` → "Core UI events" |
| `rust/frontend/src/decks.rs` | Decks: the Decks screen (games grid in its `decks` mode), the Deck screen (games grid in its `deck` mode), deck menus, Move, covers and the session deck list |
| `rust/frontend/src/deck_filter.rs` | The Hub's deck filter: the chosen deck (`persist.hub.deck_filter`, kept in `frontend.toml`), what Core says it holds, and which tiles, systems and games stay (rules in `zaparoo_app::deck_filter`). A system's games then list flat through Core's `recursive`, like a tag filter (`games::browse_filter`) |
| `rust/frontend/src/{context_page,discs,title_versions,similar}.rs` | Context-menu pages: the shared page (Manage and Write to token included), a multi-disc game's discs, a game's versions (`media.versions`, or a search result's title), Similar games (`media.similar`) |
| `rust/frontend/src/{input,actions,gamepad,keyboard}.rs` | Key path: duplicate guard, swaps, hold-repeat, the text field owner; keyboard bindings; desktop gamepads; the on-screen keyboard's shared state and buttons |
| `rust/frontend/src/sounds.rs`, `sounds/`, `mister/audio.rs` | Menu sounds: the sound thread and the user's files; `triggers.rs` compares focus around each press (a new screen or overlay adds its focus there); cpal and MiSTer outputs. See `docs/architecture.md` → "Menu sounds" |
| `rust/frontend/src/{media_cache,hub_covers,customization}.rs` | Bounded in-memory cover cache, cold-boot cover manifest, user overrides |
| `rust/frontend/src/stand_in.rs` | What an item without art shows: the user's `custom/covers/` image, the system logo or a stand-in icon (rules in `zaparoo_app::media_list`) |
| `rust/frontend/src/background.rs` | The screen background: the user's image or the focused game's art, prepared off the event loop (rules in `zaparoo_app::background`) and published through the `Backdrop` global and to the presenters' page slides |
| `rust/frontend/src/showcase/`, `cpu.rs` | Row, Cover flow and Wheel: the games layouts that draw their own band of the screen, live in the MiSTer presenters and as a picture elsewhere (rules in `zaparoo_app::showcase`); which core and priority each kind of thread gets. See `docs/slint-gotchas.md` → "Row, Cover flow and Wheel draw themselves" |
| `rust/frontend/src/hub_items.rs` | Add item (`ui/hub_items.slint`): the checklist of what the Hub can hold, its Settings pages, and the way into Browse files (rules in `zaparoo_app::hub_items`) |
| `rust/frontend/src/hub_refresh.rs` | Refreshes pinned Hub tiles' stored identifiers from Core after a catalog load or rescan |
| `rust/frontend/src/{theme,sizing,glyphs,system_logos,fonts}.rs` | Palette push, scene sizing adapter, embedded art and fonts |
| `rust/frontend/src/mister/` | MiSTer platform: fb0, DDR and vblank-latch presenters, evdev input, lease, service kick |
| `rust/frontend/src/dual_head.rs` | Projects the HDMI component's state onto the CRT component |
| `rust/frontend/src/bin/snapshot.rs` | Offline software-rendered screen snapshots |
| `rust/frontend/ui/` | `.slint` views: `app.slint` (root, globals, modals), `chrome.slint`, `tiles.slint`, `browse_list.slint`, `settings.slint`, `hub_items.slint`, `credits.slint`, `setup.slint`, `game_info.slint`, `game_edit.slint`, `about.slint`, `keyboard.slint`, `search.slint`, `rename.slint`, `file_browser.slint`, `music.slint`, `controllers.slint`, `list_panel.slint` (the list panel every list modal is built from), `game_picker.slint`, `profile_picker.slint`, `start_screen.slint`, `pin.slint`, `focus.slint`, `theme.slint`, `labels.slint`, `tag_names.slint` (tag and value names, from the Zaparoo App), `state_types.slint` |
| `rust/frontend/assets/` | Embedded system logo PNGs: grayscale `systems/`, its half-size copy `systems-half/` for small tiles, and full-color `systems-color/`, generated by `just logos` |
| `rust/frontend/translations/` | Canonical gettext catalogs, bundled by `build.rs` |
| `rust/zaparoo-app/` | Toolkit-free product rules with golden fixtures |
| `rust/zaparoo-core/src/client.rs` | WebSocket JSON-RPC client for Zaparoo Core |
| `rust/zaparoo-core/src/store/` | Endpoint cache, tags, mutations, invalidation |
| `rust/zaparoo-core/src/persist.rs` | Atomic persisted UI state |
| `rust/zaparoo-core/src/platform_paths.rs` | Config, log, state, and cache paths per runtime |
| `rust/mock-core/` | Mock Zaparoo Core for dev runs |
| `rust/build-info/` | Build provenance leaf crate |
| `resources/` | Fonts, glyph SVGs, logos, system logo sources, menu sounds and their generator |

## Screens and routing

The frontend has root screens (Hub, Add item, Systems, Favorite systems, Games,
Favorites, Recents, Top played and its systems, Recommended, Decks,
Deck, Search,
Search results, Rename, File browser, Music, Game picker, Profile picker, Start screen,
Settings, About,
Credits) plus modals. The `.slint` views are
**pure views**: every key press is forwarded to Rust, `router::dispatch_action`
maps it to an action, and Rust mutates the globals the views render. All
forward orchestration lives in `rust/frontend/src/router.rs` and the
per-screen drivers it calls.

When adding a new screen or routing path, follow this contract:

1. **One dispatch, one priority order.** `dispatch_action` decides ownership
   top-down: screensaver, CRT calibration, decision dialogs, boot curtain,
   modals, then the transition gate, then the active screen's driver. Add a
   new surface at its place in that ladder; do not add a second input gate.
2. **Forward routes are deferred.** `router::begin_pending` marks the
   transition, keeps the source screen visible and interactive only for
   Cancel, and shows the loading cue in the status line after 300 ms. The
   driver fills the destination, then `router::transition_to_screen` commits
   the complete route in one turn. `navigation.rs` retains the one source
   (moved, not copied) so Cancel restores it and persistence stays on the
   coherent source until the destination is ready.
3. **Back is a driver decision.** Each driver owns its peer-up logic
   (e.g. Games returning to Systems or to the Hub it was entered from, which
   is persisted per screen).
4. **No stale tickets.** Async fills carry a sequence or ticket; a completion
   whose ticket no longer matches is dropped. Never apply a late response to
   whatever screen happens to be active.
5. **Persisted state is per screen.** New screen selection state goes in its
   own section of `zaparoo_core::persist::PersistedState`; drivers write it on
   directional moves (selection persist is debounced 250 ms and flushed on
   Accept, Back and hold release).

6. **It speaks.** Give the screen its arm in `SpokenWords` and its entries in
   `route_motion/speech.rs`, at the same place in the input order.
7. **A cold start shows the curtain, then the restored screen.** Nothing
   else is ever painted in between. The one exception is a fresh start with
   Settings > Profiles > Choose profile at startup on: the curtain lifts onto
   the profile picker, and the saved screen comes after the pick as a
   forward route. A restore fills its target under the
   boot curtain and `router::transition_to_screen` lifts it through
   `router::finish_restore`, the only place the curtain comes down. A new
   restore target must not publish a parent or source screen first, and a
   new way for a restore to end must call `finish_restore`. See
   `docs/architecture.md` → "Cold-start restore".

The class of bug this layout prevents: a stale pending flag or callback from
screen A firing during screen B's fill and routing somewhere the user did not
ask to go.

## Runtime Notes

- `Runtime` answers where the frontend binary is running. Core's own
  platform (the `platform` field of its `version` RPC) answers where Zaparoo
  Core is running. Do not collapse them: a colocated check keys off
  `Runtime`, never off what Core reports.
- Desktop config: `~/.config/zaparoo/frontend.toml`.
- Desktop state: `~/.config/zaparoo/state.toml`.
- Desktop log: `~/.local/share/zaparoo/logs/frontend.log`.
- MiSTer config: `/media/fat/zaparoo/frontend.toml`.
- MiSTer state/log: `/tmp/zaparoo/state.toml`, `/tmp/zaparoo/frontend.log`.
- `ZAPAROO_CORE_ENDPOINT` overrides `[core] endpoint`; `ZAPAROO_STATE_FILE`
  redirects state for tests and ad-hoc runs.
- `ZAPAROO_MOTION` is a test switch for the MiSTer build, which runs the
  same motion as the GPU build. It is a comma-separated list of effects to
  turn back off for one run, so each can be measured on a device against
  the cut it replaced: `zoom` (focused tile growth), `cover-fade` (cover
  art fading in as it lands), `rail` (fast-scroll rail fade and glide),
  `slides` (cached page slides on the native CRT and fb0 presenters; the
  vblank-latch presenter keeps its own), `clock` (the fixed-step animation
  clock; wall time instead). Unset or empty leaves everything on; unknown
  names are logged and ignored. `zaparoo_app::motion_test` parses it, `lib.rs` reads it once.
  See `docs/slint-gotchas.md` → "Motion on the software renderer".
- `Runtime` has three values: `Mister`, `SteamOs`, `Desktop`. SteamOS is a
  desktop-Linux runtime and answers `is_desktop()`, so `platform_paths.rs`
  stays a two-way `is_mister()` split; the variant only changes defaults for
  a device that presents like a console. It starts fullscreen.
  `ZAPAROO_RUNTIME_OVERRIDE=steamos|mister|desktop` forces detection for
  off-device work.
- `Runtime` answers what the machine is; `display_class::Viewing` answers
  how far away the person is from the screen we are painting on, which is
  what layout density actually wants. It is a property of the *output*, so
  it is re-read on every scene change rather than cached: a docked Steam
  Deck is `Seated` and an undocked one is `Handheld`, same binary. Only a
  `SteamOs` runtime can be `Handheld` at all, because a laptop also drives
  a built-in panel and a 13-inch screen at desk distance subtend more
  than twice the angle a Deck does. The `device` interface profile follows
  this, not the runtime; `ZAPAROO_VIEWING_OVERRIDE=handheld|seated` forces
  it. Never derive it from reported DPI: inside a gamescope session the
  game's Xwayland output is a hardcoded 100x150mm whatever is connected.
- `[video] fullscreen` is tri-state on purpose. An absent key lets the
  runtime decide; only an explicit `false` puts a Deck back in a window.
  `--fullscreen` and `--windowed` override it for one run.
- RetroAchievements on MiSTer goes through odelot's `MiSTer_RA`, which
  reads `/media/fat/retroachievements.cfg` (plaintext login, `key=value`).
  `retro_achievements.rs` writes that file in place, never through a
  temporary file and a rename: Core can bind-mount a per-profile copy over
  the path, and a rename would replace the mount instead of the profile's
  file. MiSTer.ini's `[RA_*] main=MiSTer_RA` section is only read, never
  written; installing is Update All's job. The login screen is never
  restored after a kill, and neither is the Game picker; a gated Settings
  page comes back as its parent's row (`docs/architecture.md` →
  "Cold-start restore").
- Debug logging is enabled with `[logging] debug = true` or `ZAPAROO_DEBUG=1`.
- The header's network, Bluetooth and battery glyphs, and the Hub's
  internet gate, come from Core's `device.status` and `device.changed`
  (`device_hud.rs`), never from a probe of the frontend's own machine:
  Core may run on another one. Core reads the MiSTer battery board itself.
- The desktop build pins `SLINT_SCALE_FACTOR=1` before the window exists.
  Sizing keys off the real framebuffer (that is what the resolution tiers
  are), so a compositor-derived scale factor is a bug here, not a feature:
  a Steam Deck reports 2.17, which turns a 1280x800 output into a 591x369
  logical scene, drops the whole UI into the 240p tier, and upscales every
  rasterized glyph. Setting the variable yourself still overrides it.
- `/tmp/zaparoo_launcher_input.json` is Main_MiSTer's alt-launcher input
  report (written on every button press; source is
  `support/zaparoo/launcher_input_metadata.cpp` in the `Main_MiSTer` repo).
  `zaparoo_core::controller_report` polls it, and `apply_buttons` in
  `lib.rs` feeds it through `zaparoo_app::buttons::resolve`, which drives the
  help bar's icon style and accept/cancel positions.
  `ZAPAROO_INPUT_REPORT_FILE` redirects it and forces the watcher on
  off-MiSTer, mirroring `ZAPAROO_STATE_FILE`. Off MiSTer the `gamepad` module
  (gilrs, `desktop` feature only) fills the same `controller_report` channel
  from the connected pad, and publishes the keyboard style again on the next
  real key press. One producer owns the channel: the watcher wins where it
  runs. Button-style ids stay the neutral `style_a`/`style_b`/`style_c`/
  `style_d`/`style_e` letters, never a controller maker's name. Any other
  persisted value (the legacy `a`/`b`/`c`/`d` and the older
  `nintendo`/`xbox`/`sony` included) resolves as `auto`.
- `[input.keyboard]` bindings in `frontend.toml` are stored as Qt key codes;
  that is a persisted format, kept for existing installs.
  `actions.rs` maps Slint key events onto those codes.

## MiSTer Deploy

`just deploy-mister` reads `MISTER_IP` (and optional `MISTER_PW`) from `.env`,
builds the ARM32 binary in the toolchain image (`just arm32`), uploads it to
`/media/fat/zaparoo/frontend.new`, verifies the size, keeps the previous
binary as `frontend.bak`, clears `/tmp/zaparoo/frontend.log`, and SIGKILLs the
running frontend so `MiSTer_Zaparoo` respawns it. `--skip-build` reuses the
last build.

`/media/fat/zaparoo/MiSTer_Zaparoo` is the integration binary shipped with
MiSTer. It starts our `frontend`; do not replace that flow with a new wrapper
script.

## Release

A MiSTer release bundles three independently versioned components: the
**frontend** (this repo), the **`MiSTer_Zaparoo`** host wrapper (`Main_MiSTer`),
and the **`menu_zaparoo.rbf`** menu core (`Menu_MiSTer`). The analog video path
depends on all three matching. Full checklist: `docs/building.md` → "Cutting a
release". Key points:

- The version lives in one place: `version` in `rust/Cargo.toml`
  (`[workspace.package]`). Bump it and regenerate `rust/Cargo.lock`
  (`cargo update --workspace`). About and the log upload read
  `CARGO_PKG_VERSION`; do not hardcode it.
- `scripts/package-mister-release.sh` fails when the tag does not match the
  workspace version, and fails when `rust/frontend/LICENSE.txt` is missing.
  Run `just notices` after dependency, `COPYING` or `LICENSES/` changes.
- The release workflow auto-resolves the latest `Main_MiSTer` and `Menu_MiSTer`
  releases; override with the `menu_tag` workflow input or
  `MENU_MISTER_TAG` / `MAIN_MISTER_TAG` when running the packaging script.
- After publishing, update the downloader DB in `Zaparoo_MiSTer` (`db.json` and
  its distributed zip(s)).

## Further Reading

- `docs/architecture.md`: module graph, data flow, runtime/platform split
- `docs/building.md`: requirements, builds, caching, deploy, release checklist
- `docs/slint-gotchas.md`: software-renderer costs, motion rules, Slint traps
- `docs/slint-state-types.md`: typed UI state inventory and boundary rules
- `docs/style.md`: corner-radius token, tile aspect, pill vs. sharp shapes
- `docs/content-style.md`: menu ordering, wording, and terminology rules
- `docs/customization.md`: user overrides: `custom/` image folder, `[custom.system_names]`
- `docs/translations.md`: `@tr()` pipeline and locale resolution
- `rust/frontend/translations/README.md`: catalog maintenance steps
- `LICENSES/`: asset attribution sources; `rust/frontend/LICENSE.txt`: the
  generated license file the bundles ship and Credits shows
