# Architecture

## Module graph

```
rust/frontend/  [frontend library and binary; Slint UI]
  src/main.rs
  │   Thin binary entry calling frontend::run().
  src/lib.rs
  │   Application: config, logger, tokio runtime, Client + Store, persisted
  │   state, window and globals, language, background services, event loop.
  │
  ├── ui/*.slint  [compiled by build.rs through slint-build]
  │     app.slint        : root App component, exported globals (Shell, Overlays,
  │                        HubView, SystemsView, GamesView, ...), screens, modals
  │     chrome.slint     : header, status line, help bar, modal shell, cues
  │     tiles.slint      : Tile and the paged grid view
  │     browse_list.slint, settings.slint, setup.slint, game_info.slint,
  │     about.slint      : screen and modal views
  │     focus.slint      : FocusTarget, the scroll offset and selection cursor
  │     theme.slint      : Theme, Sizing, Layout, Motion globals
  │     labels.slint     : key-to-@tr vocabularies
  │     state_types.slint : enums shared with Rust
  │
  ├── src/host.rs        : hosted entry (host::run) and the Input seam
  ├── src/router.rs      : input dispatch and forward orchestration
  ├── src/navigation.rs, folder_motion.rs, route_motion.rs
  │                        deferred routes that keep the source until ready,
  │                        and the stepped-clock motion tests over them
  ├── src/{hub,systems,games,search,settings,about,update}.rs
  │                        per-screen drivers (update.rs hosts the Update
  │                        module's session; see "Update module")
  ├── src/music.rs       : the music player for Core's music slots (the
  │                        background slot, and an album or audio CD on the
  │                        primary slot, which opens it): the player and
  │                        library pages, commands to Core, the
  │                        once-a-second clock while music plays, and the
  │                        level visualizer's frame
  ├── src/music_layout.rs : its geometry, shared with the CRT mirror and
  │                        the snapshot tool
  ├── src/controllers.rs : Core's controllers and Bluetooth: the header's
  │                        controller battery glyphs, the Controls page's
  │                        Controllers row, the Controllers page it opens
  │                        (ui/controllers.slint: connected cards in fixed
  │                        slots, a search renewed while the page is open,
  │                        an append-only found list) and its Paired
  │                        controllers page
  ├── src/keyboard.rs    : on-screen keyboard state for one text field
  ├── src/sounds.rs      : menu sounds: the sound thread, the built-in set
  │                        and the user's files; sounds/triggers.rs reads
  │                        what a press did, sounds/device.rs is the
  │                        computer's audio output and mister/audio.rs the
  │                        MiSTer's
  ├── src/browse_filter.rs : the tags picker, for Games and Search, and a
  │                        system's saved tags
  ├── src/{game_info,media_setup,log_upload,launchers,card_write}.rs
  │                        modal drivers
  ├── src/context_page.rs : a page of the context menu: Manage and Write to
  │                        token from the menu's own rows, and the ones
  │                        Core is asked for: discs.rs,
  │                        title_versions.rs, similar.rs and
  │                        add_to_deck.rs
  ├── src/game_info_data.rs : Game Info's table and image order;
  │                        tags are grouped and named by
  │                        zaparoo_app::game_details and ui/tag_names.slint
  ├── src/manual.rs      : a game's manual as a page of Game Info: fetched
  │                        through `media.asset`, rendered a page at a time
  │                        by hayro on a worker thread, memory only
  ├── src/game_edit.rs   : Edit in Game Info: the game's fields, a checklist
  │                        and the code for the App, in the panel's place.
  │                        Saved through `media.meta.update`; text is typed
  │                        on the Rename screen and an image picked in the
  │                        file browser, which both come back to it
  ├── src/tag_utils.rs   : compact tag tokens for inline metadata
  ├── src/qr.rs          : QR matrix for the write and edit deep-links and
  │                        doc links
  ├── src/{input,actions,gamepad}.rs
  │                        key path, keyboard bindings, desktop gamepads
  ├── src/status.rs      : header status-line driver over the ladder
  ├── src/device_hud.rs  : header network, Bluetooth and battery glyphs
  │                        and the internet gate, from Core's device state
  ├── src/screensaver.rs : the screensaver's runtime: gathers art ahead of
  │                        the timeout, resolves the style (Random) when it
  │                        arms, steps it on a timer, tears it down on wake
  ├── src/screensaver_scene.rs : each style's scene, published through the
  │                        `Saver` global that ui/screensaver.slint paints
  ├── src/media_cache.rs : bounded in-memory cover cache (LRU, bytes cap)
  ├── src/showcase/ : Row, Cover flow and Wheel, which draw their own band of the
  │     screen (rules in zaparoo_app::showcase)
  ├── src/cpu.rs : which MiSTer core and priority each kind of thread gets
  ├── src/hub_covers.rs  : cold-boot cover path manifest: Hub tiles and the
  │                        browse page a game was launched from (MiSTer only)
  ├── src/power.rs       : the Hub menu's Restart, Shut down and Sleep, which
  │                        Core does to its device (`device.power.*`)
  ├── src/hub_refresh.rs : keeps pinned Hub games and folders on Core's current rows
  ├── src/customization.rs : user overrides from the customization folder
  ├── src/{theme,sizing,glyphs,system_logos,fonts}.rs
  │                        palette push, scene sizing, embedded art and fonts
  ├── src/display.rs     : output timing, framebuffer render size, CRT scene size
  ├── src/drs.rs         : heavy-phase signal for dynamic resolution scaling
  ├── src/frame_transition.rs : cached page transitions over endpoint frames
  ├── src/browse_motion.rs : scroll window for Slint's bounded list view
  ├── src/press_feedback.rs : hold the accepting control visible, then dispatch
  ├── src/view_model.rs  : republish models without resetting unchanged rows
  ├── src/state_types.rs : token boundaries for UI enums (disk and API text)
  ├── src/latch_protocol.rs : vblank-latch scanout packing, CRC and parsing
  ├── src/{steam,steam_host,gamescope}.rs
  │                        SteamOS: app identity, the runtime host, compositor
  │                        focus in a gamescope session
  ├── src/dual_head.rs   : HDMI state mirrored onto the CRT component
  ├── src/bin/snapshot.rs : offline software-rendered screen snapshots
  ├── assets/            : embedded system logo PNGs, grayscale (systems/, plus
  │                        a half-size copy in systems-half/ for small tiles)
  │                        and full color (systems-color/), from `just logos`
  └── src/mister/        [feature = "mister"]
        platform.rs      : custom slint::platform: frame loop, DRS, clock
        fb0.rs, fb_mapping.rs, ddr.rs, latch.rs : presenters and fb mapping
        transition.rs    : page-commit handoff to latch presentation
        input.rs, lease.rs, service.rs, video_mode.rs, tty.rs, uio.rs

rust/zaparoo-app/  [toolkit-free product rules]
  sizing, layouts, palette      : geometry and color, pinned by golden fixtures
  paged_grid, media_list, hub, systems, settings, letter_jump
                                  navigation, paging, menus, rows
  hub_items                       : the Add item checklist: its groups, its
                                    Settings pages and its headings
  options_menu                    : what an item's Options menu offers, in
                                    order, and what moves to its Manage and
                                    Edit tile pages
  keyboard, search, browse_filter : key layout and text editing, the Search
                                    screen's focus and count rules, tag filters
  saved_tags                      : a system's named sets of tags: which apply,
                                    saving, renaming and deleting
  form_list, system_picker        : cursor rules for sectioned lists, and the
                                    system list grouped by manufacturer
  music                           : the music player's controls, commands,
                                    clock, geometry and visualizer meter
  controllers                     : controller battery readings, the
                                    header's battery glyphs and low
                                    battery warning, names and their
                                    address tails, card slots, the
                                    pairing session and the Controllers
                                    page layout
  power                           : which power actions the Hub menu
                                    offers, and which ask first
  screensaver                     : style and Bouncing tokens, Random,
                                    the hide-logo switch, and every style's
                                    seeded simulation (bounce, spin, logo
                                    hops, cover wall, marquee, paddle clock,
                                    stars, flyby, polygons, snakes, Life,
                                    maze and its raycaster)
  input, status_line, action_error, buttons, clock, covers, customization,
  launchers, multi_disc, title_versions, suggestions, media_setup,
  log_upload, format, sounds
  (no Slint or other toolkit dependency; scripts/check-toolkit-free.sh)

rust/zaparoo-core/  [Core client and shared state]
  client.rs           : WebSocket JSON-RPC 2.0 (tokio-tungstenite)
  transport.rs        : Core endpoint: TCP, or a Unix socket with an API key
  remote_resource.rs  : RemoteResource<T>/ResourceStatus<T>
  store/              : Endpoint, Mutation, Tag, Store cache, and live
                        watch resources: media status (database, scraper,
                        primary slot), music media (the track and the
                        playlist on Core's background slot and native
                        audio on the primary slot, from `media`,
                        `media.active` and `playlists.changed`), the
                        `media.levels` subscription (on while a
                        visualizer is on screen, renewed per connection),
                        and the device (controllers and Bluetooth, from
                        `device.status`, `device.changed` and
                        `device.bluetooth.*`, read again on
                        `kiosk.state`)
  device.rs           : `device.*` wire types
  endpoints/          : CatalogEndpoint, MediaSearchEndpoint, RunMutation
  systems_catalog.rs  : CatalogData payload + by-category filter
  input_actions.rs    : action names + key-code bindings
  persist.rs          : atomic persisted UI state
  config.rs           : TOML config (frontend.toml)
  hub_layout.rs       : Hub's persisted [[hub.items]] layout schema
  controller_report.rs : Main_MiSTer input report watcher
  logger.rs           : tracing-subscriber: stderr + JSONL file sinks
  runtime.rs          : Runtime enum: what device the frontend runs on
  display_class.rs    : Viewing enum: how far away the screen we paint on is
  platform_paths.rs   : log/config/state/cache paths routed through runtime,
                        or under a host's HostPaths roots
  media_types.rs      : Core media types

rust/build-info/  : commit, date and channel baked in by build.rs (leaf crate)
rust/mock-core/   : mock Zaparoo Core for dev runs
```

## Key constraints

- **Software rendering on MiSTer.** No GPU. The MiSTer build drives Slint's
  software renderer from its own frame loop and presenters. Frame cost is
  painted area times per-pixel cost; see `docs/slint-gotchas.md`.
- **Resolution-agnostic layout.** The UI runs from 240p CRT output to 1080p.
  Geometry comes from the `Sizing` and `Layout` globals, which Rust pushes from
  `zaparoo_app::sizing` and `zaparoo_app::layouts` whenever the scene changes.
- **One static binary.** Fonts, glyph SVGs, logos, menu sounds and translation
  catalogs are embedded at build time. The MiSTer binary is a static musl build made in
  the toolchain image (`Dockerfile.toolchain`).
- **Core is the canonical store.** Covers and metadata live in process memory
  only, with a strict bytes cap. The one on-disk exception is the Hub cover
  path manifest (see `AGENTS.md`).

## Menu sounds

The frontend plays its own sounds on the machine it runs on. Core is never
asked to: it may be another machine, with several frontends connected.

- **What sounds** is decided by `zaparoo_app::sounds::for_press`. The router
  wraps every press in `sounds::during`, which compares what has focus before
  and after it. `sounds/triggers.rs` matches every `Screen` by name, so a new
  screen has to say what its focused item is. A new overlay goes in
  `overlay_focus`, in the order `route_action` hands out input.
- **Select plays with the push** a control makes, not 50 ms later when it
  lands. A toggle plays Switch on or off instead, once its row has changed.
- **Results that come later** are played where they land: Success in
  `cue::flash`, `games::change_flag` and the deck updates, Error in
  `router::show_action_error`. A failed launch stays silent because Core
  plays its own sound for it.
- **A held direction** ticks for 400 ms and then scrolls in silence.
- **One worker thread** does the loading, scaling and playing. It sleeps
  until a sound arrives, drops one that is over 100 ms late, and lets go of
  the output while a game runs.

Desktop and `kms` builds play through cpal, opened on the first sound and
closed after 3 seconds without one. The MiSTer has one audio queue,
`/dev/MrAudio`, which every program appends to and nothing mixes. With the
queue empty, sounds are written to it in small pieces. With Core's music in
it, they are added to the samples already queued, 15 ms ahead of the play
position, through `/dev/mem`. The driver does not say where the queue is, so
`mister/audio.rs` finds it by reading alone: it is the one block of memory
that changes exactly where the write position passes, three times running,
and, read in full, nowhere else.
The search starts when Core says its music is playing, and takes a second or
two. Until the queue has been found, nothing is written through `/dev/mem` and sounds
stay silent while music plays.

## Screen reader

Settings > System > Accessibility > Screen reader reads the interface aloud. Three files share the work:

- **The words** come from `SpokenWords` in `app.slint` (with `SpeechLabels` in
  `speech.slint`), built from the same functions and labels the screens draw,
  so they are translated once. `words()` goes through the surfaces in the
  order the router hands out input and fills in one `SpokenLine`. It is idle
  while `Speech.on` is false.
- **What is news** is decided by `zaparoo_app::speech`: a title once per
  surface, the value alone when only the value changed, a row without its
  description on the way back from the list it opened, whether to cut in or
  wait, holding back while a direction is held, the loop cues, the button hint
  once per surface and run, and cleaning up names the voice would stumble on.
- **The voice** is `speech.rs`, one handle with three ways out: Flite
  (`kal16`, the `voice` feature, in `mister` and `kms` builds), the host's
  voice (`Input::configure_speaker`), or an `accessible-live-region` in
  `app.slint` that the desktop's own screen reader follows. Only the first two
  have a Settings page; the desktop's has its own.

Flite speaks English only, so the settings show only while the interface is in
English. Its pitch (`speechPitch`) moves the playback rate along with the
synthesizer's own pitch, in `tune`, which costs nothing. A second voice would
have to be as light: a smoother Flite voice and SVOX Pico were both timed on
MiSTer and left out for their load. Flite runs on its own thread, in pieces, at
most two seconds ahead of what is heard, and loads only while speech is on and
no game runs. Its audio goes to the sound thread in a queue of its own (`Mixer`
in `zaparoo_app::sounds`), so it can be cut off without cutting off menu
sounds, and turning menu sounds off does not silence it. On MiSTer the music
already in the queue is turned down in the same pass that adds the speech.

Holding both shoulders for two seconds turns it on or off anywhere
(`input.rs`). A PIN and a password are never in a `SpokenLine`, only how many
characters are in.

Words are written by hand for each screen, so the tests guard them:

- `spoken_coverage.rs` reads the `.slint` files and follows `SpokenWords`
  through every function it calls. It fails for a text, a closed state, an
  open panel, a fact of the focused item or a row's field that is never
  reached, until it is said or listed in `SILENT` with a reason. It fails for
  a reason no longer needed, and for a screen or panel missing from the lists
  below.
- `route_motion/speech.rs` opens every screen and panel and listens. Its
  `match` over `Screen` does not build without a new screen.

Neither sees a sentence written straight into a view, or judges the words.
`docs/content-style.md` ("Spoken text") has the rules for both.

## Hosted library

The `hosted` feature builds `rust/frontend` as a library another application
embeds. The host owns the process, the Slint backend and renderer, the
window lifecycle, process logging and the Core connection's endpoint; this
crate still owns all UI, navigation and input semantics.

- `host::run(&Options, ready)` runs the application on the host's already
  initialized Slint thread and calls `ready` with an `Input` for that window.
  When the event loop returns, the instance is gone and the host may start a
  new one.
- `Options::paths` (`HostPaths`) gives absolute config, data and cache roots,
  installed once per process; every path in `platform_paths` resolves under
  them.
- `Options::core_transport` is the Core endpoint: `Transport::tcp` (a
  WebSocket URL, optionally with an API key) or, on Unix, `Transport::unix`
  (a socket path and a required API key). `None` waits for the
  host; a hosted build never falls back to localhost. `Input::set_core_transport`
  replaces it at runtime; pending calls on the old session fail and nothing
  is replayed. API keys never appear in `Debug` output or config.
- `Options::log_upload` (`LogUploader`) posts the support bundle. The
  frontend builds the multipart body; the uploader sends one HTTPS POST and
  returns the response body. Without one, Settings > Upload log file is not
  offered. Standalone builds post with curl; on MiSTer curl is pointed at
  the downloader's CA bundle when it exists, because the stock bundle is
  too old to verify the upload service.
- `Options::sounds` (`SoundPlayer`) plays the menu sounds. It is called on the
  frontend's sound thread with one whole sound, 48 kHz stereo at the user's
  level, and should hand it to the host's own mixer and return. Without one,
  Settings > Appearance > Menu sounds is not offered.
- `Input::configure_speaker(Some(HostVoice))` offers a voice for the screen
  reader. `speak` gets a `Spoken` (text, language tag, speed, pitch, volume,
  and whether it cuts off what is being said or waits for its end) and `stop`
  ends everything at once; both are called on the UI thread and must return at
  once. Without one the menus are not spoken, and Settings > System >
  Accessibility and the first start's row are not there.
- `Input::action(Action, pressed)` takes semantic actions as raw press and
  release; duplicate suppression and hold-repeat stay in `input.rs`, so
  framework key repeat must not be forwarded. `Input::clear` drops held
  inputs on focus loss.
- `Input::core_phase(CorePhase)` shows the host's Core startup phase on the
  boot curtain until boot completes.
- `Input::activated` tells the frontend its window is showing again (the
  user returned from another app). It counts as activity: a screensaver
  that armed in the background is dismissed and the idle countdown
  restarts.
- `host::controller(name)` names the pad now driving the UI (`None`: none).
  It sets the help bar's glyphs and returns the actions for the pad's
  labelled A, B, X and Y buttons, so a host that reads buttons by label
  binds options and view to the faces the bar draws.
- `Input::deactivated` is the host hiding its window. The saver goes then, not
  on `Input::activated`: the last frame drawn is the first one shown when the
  window comes back.
- `host::trim_memory` drops every decoded cover when the system asks the
  app to use less memory. Tiles on screen keep their copy; anything else is
  fetched again when next shown, and screens re-resolve their art on the
  next activation. Safe from any thread.
- `host::install_perf(PerfHooks)` installs timing hooks once per process,
  before `run`. The frontend reports milestones as an event name plus
  `k=v` fields for the host to stamp with its own clock: first frame, the
  first Hub frame with every cover present (also `fully_drawn`), open press
  to first rows and to covered rows, launch press and reply, the first
  frame after `host::window_renewed` (the host gave the window a new
  surface), and a frame-time summary when a held scroll ends. Without hooks
  every mark is a no-op.
- `Input::configure_folder_picker` and `configure_launcher_scan` register
  optional host actions, absent until configured. A launcher scan alone
  adds "Detect launchers" to Settings > Library; a folder picker adds the
  setup page below, which holds both. The host reports progress with
  `folder_picker_status` and `launcher_scan_status`: ordered snapshots of a state and a count, where a stale revision is
  ignored and no path or platform handle crosses the seam. A drop in saved
  folders shows as revoked access until access returns or the user acts. A
  finished launcher scan makes the frontend ask Core to refresh its
  launcher list. `request_folder_picker` and `request_launcher_scan` trigger
  the same guarded request as the rows. Configuration and status live with
  the window, so a host configures them again for every new window.
- A host with a folder picker gets **Set up Zaparoo**, a tile of its own in
  Settings, for the folders, emulators, covers, playtime access and home
  screen of a device whose platform grants each one. What is wrong leads
  the page, in the order it had when it opened, and the tile's badge
  counts what is newly wrong there until then. On the first
  start (`first_start.rs`, `Screen.first-start`) such a host asks for a folder
  where the others offer to find the games, and its page to leave from has
  these choices as rows. It waits until the host has said through
  `folder_list` what it holds. `folder_list`
  gives each folder's name, whether it opens right now (a card may be out)
  and a number of the host's choosing; `configure_folder_removal` gets that
  number back. A saved or removed folder asks Core for one index run by
  itself, once Core is reachable and the device unlocked, and, unless covers
  are off, for the covers of what it brings. Both are asked for with `queue`,
  so Core runs them in that order behind whatever it is doing; that they are
  owed is saved, so a restart does not forget them. A folder chosen again takes the
  old one's place. `configure_home_screen` and
  `home_screen_status` offer the platform's home app role the same way as
  playtime access. Emulators come from Core's launcher list: one with a
  `downloadUrl` is an app the user installs, and a system with games and
  nothing available to play them is offered the closest one, unless that one
  is there and only has to be set up. The rules are
  `zaparoo_app::device_setup`; `device_setup.rs` fills the rows.
- Update metadata, on Settings > Library, in the system, category and game
  menus and on the setup page's Covers row, opens the covers panel
  (`cover_sources.rs`, rules in `zaparoo_app::cover_sources`): the likely
  source first, other sources a page further, and `media_setup`'s form with
  every choice behind "More options". A source that needs an account signs
  in on the way, on the RetroAchievements login screen (`ra_login.rs`), with
  Core checking and keeping the login.
- Games and covers show while Core is still working. The store refetches its
  lists during an index, and the frontend asks again for covers it was told
  a game does not have during a metadata run, both paced by
  `zaparoo_core::store::Paced`: two seconds in, then half as often each time.
- `Input::configure_image_picker` registers the host's own image picker
  for Change tile icon… on a Hub tile, which opens the same file browser
  on every build: a hosted one lists the built-in icons and system logos
  and no disk, and a registered picker adds a Device images row to its
  Places that runs it. A pick through it leaves the browser for the Hub.
  The host answers with `image_picker_result`: an ordered
  revision and `Picked(path)`, `Cancelled`, `Denied` or `Failed`, where a
  stale revision or an answer with no request open is ignored. Unlike the
  Hub's Browse…, a path crosses this seam: it must be absolute and readable
  by the frontend, and it becomes the tile's `icon` as written, so making
  the file readable (a copy into the host's own storage, say) is the
  host's. `request_image_picker` runs it for the focused Hub tile, and
  `image_picker_pending` is a diagnostic.
- `Input::configure_playtime_access` offers a handoff to the system
  setting that lets the host measure foreground playtime exactly; it adds
  "Verify playtime…" to Settings > Library, or Playtime to the setup page.
  `playtime_access_status`
  reports whether it is granted, which the row shows. Granting stays the
  user's action in system settings.
- `Input::system_bar_shown` tells the frontend the host's own status bar
  is drawn over the top of the window, as when an edge swipe reveals a
  hidden system bar. The header fades out of its way while it is shown,
  and fades back when the host reports it hidden.
- `Input::navigation_events`, `indexed_system_count`, `core_connected`,
  `folder_picker_pending`, `folder_permission_count` and
  `folder_permission_revoked` are read-only diagnostics for host tests; they
  carry no behavior.

A hosted build compiles out what the host owns: process-global logging,
command-line arguments, process restart, the Steam session host and
gamescope focus claims. `just hosted-check` runs clippy and the library
tests for the hosted feature set on the software renderer; it does not
compile for any particular host target.

## Update module

The Update screen (firmware and core updates through the Downloader) belongs
to a separately owned module, `zaparoo-update`, whose source is private. The
public repository carries only its interface and a stand-in, and official
builds compile the real thing in.

```
rust/zaparoo-update-api/   toolkit-free contract: ViewState, Input, Effect,
                           Event, the row and enum types (plain data, no deps)
rust/zaparoo-update/       public stub: is_updater_available() is false,
                           UpdateSession does nothing, ui/update.slint is empty
rust/private/zaparoo-update/   gitignored checkout of the private repo
rust/frontend/ui/update_view.slint   the UpdateView global and its enums
rust/frontend/src/update.rs          the adapter
```

- **One crate identity.** `rust/zaparoo-update/build.rs` looks for
  `rust/private/zaparoo-update`. When `src/imp/mod.rs` and `ui/update.slint`
  are there, it compiles `src/imp/**` into the stub crate as its `imp`
  module (`#[path]` through a generated file) and publishes the private
  `ui/` and `translations/` directories through cargo metadata
  (`DEP_ZAPAROO_UPDATE_UI_DIR`, `DEP_ZAPAROO_UPDATE_TRANSLATIONS_DIR`).
  Otherwise it publishes its own empty screen. `Cargo.lock`, `cargo metadata`,
  `cargo deny` and every workspace command are identical either way. The
  private crate may therefore use only the dependencies the stub lists
  (`tokio`, `tracing`, `libc`, `zaparoo-update-api`) and module-relative paths,
  and is linted under this workspace's lint table.
- **Who owns what.** The module owns the update run (the updater tool, the
  DLP1 event stream, cancellation) and the screen's whole state machine:
  page, focus, filter, collapse, timers. It publishes a `ViewState`.
  `update.rs` maps that onto `UpdateView` and applies row deltas to one
  `VecModel`; the private `update.slint` only renders the global and forwards
  taps. Every sentence is composed in `.slint` from enums and ids with
  `@tr()`; the module never sends prose.
- **Effects.** `LeaveToHub`, `ConfirmStop` (the "Stop update?" decision
  dialog, `DialogKind::UpdateStop`), `CloseStopConfirm` and `Reboot` come back
  through the same sink as state. The router owns dialogs and routing, and the
  adapter answers with `Input::StopConfirmed`, `StopDeclined` or
  `RebootFailed`.
- **Build.** `build.rs` maps `@zaparoo-update` (the module's `ui/`) and
  `@zaparoo-ui` (this crate's `ui/`) as Slint library paths, so the private
  screen imports `Theme`, `Sizing` and the components with
  `@zaparoo-ui/...` and shares the one set of globals. It also merges the
  module's `translations/<lang>/LC_MESSAGES/frontend.po` into the bundled
  catalogs; the frontend's entry wins on a duplicate msgid.
- **Availability.** The Hub tile shows only when `update::available()`: the
  module is built in, the device has an updater tool
  (`ZAPAROO_UPDATE_TOOL`, `/media/fat/Scripts/update.sh`, then
  `downloader.sh`), and the build is not `hosted`. The screen is not restored
  after a restart: a killed run cannot resume, and the screensaver stays off
  while a run is active.

## Rust → Slint data flow

1. `zaparoo-core` owns the Core connection. `Store` caches endpoint results and
   publishes them through `tokio::sync::watch` channels.
2. Drivers in `rust/frontend/src/` subscribe on the tokio runtime, project the
   data with the rules in `zaparoo-app`, and hand the result to the UI thread
   with `upgrade_in_event_loop`.
3. On the UI thread, drivers write Slint globals and models (`VecModel`), and
   the `.slint` views render them. Rust publishes stable keys and values; the
   views turn keys into translated text.
4. Input flows the other way: the root view forwards every key event to Rust,
   `input.rs` applies the duplicate guard, swaps and hold-repeat, and
   `router::dispatch_action` routes the action to whichever surface owns input.
5. State that must survive a kill is written through
   `zaparoo_core::persist::save` (atomic write) from the drivers, and loaded
   before the first frame. See "Where state lives" for which file it belongs
   in.

### Where state lives

Two files, chosen by what the value is, not by which screen owns it:

| | `state.toml` (`zaparoo_core::persist`) | `frontend.toml` (`zaparoo_core::config`) |
|---|---|---|
| Holds | Where the user is: active screen, selection, scroll, focus, drafts, recent searches, a browse filter, the image type the detailed list was stepped to | What the user chose: settings, a list's sort and grouping, layouts, the Hub's deck filter, anything picked from a menu to keep |
| On MiSTer | `/tmp/zaparoo/state.toml`: survives a kill and relaunch, wiped by a power cycle | `/media/fat/zaparoo/frontend.toml` on the SD card |
| Read | Before the first frame | At startup by `merge_config_settings`, which overrides the state snapshot |
| Written | By the drivers, debounced | When the choice changes, through a format-preserving edit |

A choice saved to `state.toml` works through every relaunch and is lost at
the next power-off on MiSTer, which looks like a bug only some users hit.
`persist::tests::state_file_keys_are_approved` keeps an allowlist of every
`state.toml` key, so a new one fails the tests until someone decides which
kind it is. The `settings` section is the one exception: it is a snapshot of
`frontend.toml`'s settings that the config overrides at startup. Its own test
is `every_setting_survives_a_lost_state_snapshot` in `lib.rs`: it lists every
field, so a new setting does not compile until it is added there, and fails
until the config writes it and reads it back. Change a setting through
`settings::save`, which writes both files; `router::save_persist` writes
`state.toml` alone. A browse filter is session state; a saved filter preset
would be a choice.

### Navigation state

Forward routes are deferred. `router::begin_pending` marks the transition and
keeps the source screen visible; after 300 ms the header status line shows the
loading cue. The destination driver fills its model, and
`router::transition_to_screen` commits the whole route in one turn.
`navigation.rs` holds the one retained source (moved, not copied) so Cancel can
restore it and persistence stays on the coherent source until the destination
is ready. While a transition is pending, only Cancel is accepted.

Async fills carry tickets; a completion whose ticket no longer matches is
dropped. Per-screen selection state lives in its own section of
`PersistedState`, written on directional moves with a 250 ms debounce and
flushed on Accept, Back, and hold release.

### Cold-start restore

The wrapper can kill and relaunch the frontend at any time, so every start
restores the saved screen. The rule is that a start shows the boot curtain and
then the restored screen, with nothing in between: no parent screen, no Hub, no
half-filled list.

- The curtain is seeded before the first frame for every Core-dependent start
  (`boot_curtain_for` in `lib.rs`). Settings and About need no Core and paint
  final from the first frame. A first start, with no state file, has nothing to
  restore and paints its Hub optimistically instead.
- The first start has an order of its own, on every platform: a
  checklist (`first_start::open_setup`, from the first frame and without Core)
  of the language, the screen reader, whose row opens its Settings page, where
  the games are (a folder to choose on a host that has them to give, Core's own
  search elsewhere) and the covers; the commercial notice, the Core version warning, then the page that
  asks for the games, when none are indexed and the checklist did not look. The first page shows until the notice
  is accepted, so nothing is saved to say it was seen and an install that has
  accepted it never sees it. The Hub stays the saved screen under both pages,
  and the start screen and the kiosk lock come before them.
- `restore_screens` runs when the first catalog arrives and fills the target
  under the curtain. The Hub stays the (hidden) active screen until the target
  commits; a restored Games screen fills its category with
  `systems::prepare_parent`, which does not show it or name it the saved screen.
  `navigation::stage` retains no source under the curtain.
- `router::finish_restore` is the only place the curtain lifts.
  `router::transition_to_screen` calls it, so the commit of the restored screen
  and the lift are the same turn. The other exits call it too: a missing
  category or system, a catalog error, Cancel and the 15 second bound
  (`router::abandon_restore`, which retires the fill and lands on the parent),
  and Core staying unreachable for that same bound (`give_up_boot_restore`).
- A Hub start also waits for the Resume tile's answer (`hub::resume_settled`),
  under the same bound.
- With Settings > Profiles > Choose profile at startup on, a fresh start opens
  on "Who is playing?" (`profile_picker.rs`) before anything is restored. A
  fresh start is a power-on on MiSTer (no saved state, which lives in `/tmp`),
  every process start on desktop and SteamOS, and `host::Options::fresh_start`
  when hosted. The curtain is held for it even where the saved screen would
  paint without Core. On the first catalog, `profile_picker::begin` asks Core
  for `profiles`, `profiles.active`, `kiosk` and `settings` under the curtain;
  the picker's commit lifts it. With no profile to pick, a kiosk lock that
  keeps the active profile, or a kiosk state Core could not report (a Core
  without the method reads as unlocked), the start goes on as if the setting
  were off. A launch policy that could not be read hides Shared profile. A
  `kiosk.state` or `profiles.active` notification newer than the fetch wins
  over its reply. A
  pick switches through the PIN panel's flows (`pin::switch_then`,
  `pin::leave_then`); once Core has switched, or on Back, the saved screen
  restores as a forward route from the picker (`restore_target`), or the Hub
  shows. Core staying unreachable, a catalog error and Cancel under the
  curtain drop the picker for that start (`profile_picker::retire`): a saved
  Settings, About or Credits still comes back, otherwise the Hub shows.
- The saved screen keeps naming the restore target until it commits, so a kill
  mid-restore comes back to the same place. Startup notices open only after the
  curtain lifts.
- With Settings > Appearance > Start screen on Insert card or Blank, the start
  screen (`start_screen.rs`, rules in `zaparoo_app::start_screen`) is what
  every start opens on, whatever was saved (`StartScreen::opens_on`). It is
  seeded before the first frame and needs no curtain; the catalog and the Hub
  load behind it. Settings, About and Credits still restore on a relaunch, so a
  language or resolution change comes back to them. A desktop keeps its state
  between sessions, so there only the frontend's own restart
  (`ZAPAROO_RESTARTED`) counts as one. The profile picker still comes first. On a fresh start its prompt is held back until a connected reader has
  stayed empty for 1.5 seconds, or for 15 seconds at most: a token resting on a
  reader (`token` in Core's `readers`) is about to launch. Only a reader with a
  `path` counts as empty, since Core always lists the external drive reader, and
  another reader turning up restarts the wait. Startup notices wait
  until the user goes on to the Hub. Going dormant for a game saves it as the
  screen to restore, and waking enters it.
- Add item comes back on the page and row it was left on
  (`persist.hub_items`); its file browser comes back as itself.
- Some places are never restored as they were. The RetroAchievements login
  screen comes back as Settings. The Game picker ("Choose a game") never writes
  itself as the saved screen, so a kill while it is open comes back to the
  screen that opened it. The keyboard and the file browser don't either while
  they type or pick one of a game's details for Game Info, so a kill there
  comes back to the screen behind Game Info, without the draft. The profile
  picker is never the saved screen either. Settings keeps only the Readers, Profiles and System
  pages' row (`persist.settings_page`); a page under one of them, gated ones
  included (Mappings, a reader, a profile's edit page), is kept as the row on
  that page that opens it, so an admin unlock, which lives in memory only, is
  never restored. Any other Settings page comes back at the Settings root.

### Editing a game's details

Core keeps what the user sets by hand and sends no notification for it, so
the frontend refreshes itself after its own edit (`game_edit::changed`): the
stored lists, the detail pane, the covers when an image changed, and the open
panel, from the answer to `media.meta.update`. An edit made in the App while
its code is on screen is found by reading `media.meta` again when the code
closes. So are the values Core imports again after a reset, when that import
ends: until then a reset field can be empty.

The code opens `https://zaparoo.app/edit#d=<device>&m=<media id>`. A game
without a media ID, such as a Hub tile's, is `s=<system>&p=<path>` instead.
Everything is behind the `#`, so a device without the App never sends it to
the website. `d` is Core's device ID (`device.endpoints`), left out when Core
does not give it, and the App then uses the device it is on.

### Core UI events

Core asks its clients to show small interactions of its own: a picker (the
items of a deck or playlist a card opened), a confirmation (the launch guard),
a loader and a notice. It publishes the whole current state with `ui` and
`ui.changed`, and the first `ui.respond` from any client wins. A loader whose
work reports progress (a RomM game or a URL being downloaded, then unpacked)
carries a `progress` object, which `ui.updated` replaces as the work goes on. On `MiSTer`,
while Main_MiSTer reports the frontend active in
`/tmp/zaparoo/frontend_status.json`, Core shows none of them through its own
menu widget: this frontend is the only renderer, and an event raised during a
game makes Core return to the menu so the frontend starts and shows it.

`rust/frontend/src/core_ui.rs` owns them; the rules (revision order, the line a
loader or notice shows, picker focus, a download's stage and amounts) are in
`zaparoo_app::core_ui`.

- **State.** The event is Core's, never persisted. The frontend asks for it on
  every connect and keeps only the newest revision; a connect starts the order
  over, since a restarted Core counts from zero again. `ui.updated` is not a
  state change: it replaces the listed event with the same id, leaves the
  revision alone, and is dropped for any other event, as it may arrive after
  its event closed. Nothing shows under the
  boot curtain or while the frontend is dormant: `router::finish_restore` and
  the return from dormancy present whatever is still open.
- **Surfaces.** A picker is its own panel (`CoreUiView`, `CorePickerModal`),
  with the focused game's cover beside the list when choices carry `media`.
  A picker Core answers itself (one with `expiresAt`, such as playlist
  auto-advance's "Up next") counts down under its list in the Settings hint
  band's shape ("7s left"), from Core's deadline rather than from when the
  event arrived, and takes each new deadline Core sends; one that waits for
  a choice has no countdown. A
  confirmation is the decision dialog (`DialogKind::CoreConfirm`); while
  another dialog is up it waits, and takes the dialog when that one closes. A
  loader with progress is the download panel (`CoreDownloadModal`): the game,
  the music player's progress row (the amount done, the header's
  `ProgressTrack`, the total) and a Cancel that sends `dismiss`, shown only
  while Core marks the loader dismissible. Any other loader or notice takes
  the header status line
  (`zaparoo_app::status_line::CoreLine`), below link trouble and above a
  background task, for as long as Core keeps it open. Nothing paints over the
  screen for them.
- **Input.** In `router::dispatch_action` the picker and the download panel
  sit right after the decision dialog, so they are above every modal and
  screen but take no input while a dialog is over them. The download panel
  takes Accept and Back as its Cancel, and nothing else. An event that wants an answer wakes the
  screensaver.
- **Closing.** Answering closes the surface at once and remembers the event,
  so a late state still listing it does not reopen it. When Core no longer
  lists the event on screen (another client answered, it timed out, it was
  replaced), the surface closes without an answer.

### Kiosk lock

Core enforces the kiosk lock: while `kiosk` reports `locked`, the frontend's
connection may call only a fixed list of methods. The frontend follows the
lock so it never offers what Core would refuse or what leads out of
Zaparoo. The rules are in `zaparoo_app::kiosk`, the adapter in
`rust/frontend/src/kiosk.rs`.

- **State.** The lock is Core's, never persisted here. The frontend asks for
  `kiosk` on every connect and follows `kiosk.state`; a notification newer
  than the reply wins. `locked` closes everything below, `unlocked` (an
  admin's temporary unlock, ending at `unlockUntil`) and `off` close nothing.
- **First frame.** Core can take seconds to answer after a power-on. On
  MiSTer it keeps Main's own kiosk switch on while the device is locked, and
  Main saves it (`zaparoo_settings.bin`), so a start with the switch on is
  locked from its first frame (`kiosk::seed_locked`) and offers no unlock.
  Core's first answer replaces that, whatever it is, and a Core without
  kiosk mode reads as off. The switch can also be on by itself, from Main's
  OSD page: such a start opens up as soon as Core answers. A saved
  Settings, About or Credits waits for that answer under the curtain, and
  the Hub shows if it never comes.
- **Closed while locked.** Settings, About, Credits, Add item, Rename, the
  file browser, Update, the RetroAchievements login and the Game picker; Quit,
  the device's power (Restart, Shut down, Sleep), Hub layout edits (Add item,
  Move, Remove, Change icon, Add to Hub), deck
  edits, changes to saved tags, card writing, the collection flags and the
  music settings rows.
  Every list a menu shows goes through `kiosk::retain`, and every entry
  point checks the lock as well, so a stale binding or hotkey cannot reach
  one. Switch profile opens the profile picker in place of Settings, and
  only while Core lets the profile change.
- **Locking.** A change to `locked` closes whatever was open over the
  screen and routes a screen the lock closes to the Hub (`kiosk::enforce`).
  Under the boot curtain it waits for the restore to finish. A cold-start
  restore of a closed screen lands on the Hub, and the saved screen keeps
  its value for a start on an unlocked device.
- **Start screen.** With a start screen set in place of the Hub, a lock
  closes every screen but that one, and the profile picker of a start
  (`start_screen::closes`), and `router::return_to_hub` lands on it. Its
  presses do nothing until Core has answered `kiosk` (`kiosk::is_known`), so a
  locked device cannot be entered in its first seconds. The Menu button opens
  the same unlock as the Hub's More, and a successful unlock goes on to the Hub.
- **Capabilities.** While locked, Core answers `notPermitted` for every
  action in `device.status`, so `DeviceResource` reads it again on each
  `kiosk.state`. Controller pairing and the Hub's power rows depend on it.
- **Unlock.** With `deviceUnlock` on, the Hub's More holds only "Unlock…",
  which opens the PIN panel for an admin (`pin::unlock_device`, then
  `kiosk.unlock`). Without it, More is hidden. While unlocked, "Lock now"
  leads More and sends `kiosk.lock`.
- **Header.** A padlock after the profile name while locked; while
  unlocked, an open padlock and the minutes left, counted down like the
  playtime readout. At 240p only the padlock shows.
- **Refused launches.** `kiosk.launch.refused` opens one action-error alert
  (`ErrorKind::KioskRefused`), never while dormant. The failed `run` that
  follows a refusal from this frontend (category `blocked`) is the same
  refusal and opens nothing more.
- **Idle reset.** `media.stopped` with reason `idle` (Core's idle reset)
  routes to the Hub, or the start screen where one is set, so the next
  player starts there. On MiSTer the
  running core has replaced the frontend by then, so a start also compares
  `lastIdleReset` in Core's first `kiosk` answer with when `state.toml`
  was last saved (`persist::saved_at`, read before anything saves): a
  newer reset lands the start on the Hub and saves `hub`.

### TATE vertical filter

While the screen is rotated (`orientation` `cw` or `ccw`) and Settings >
Display > Vertical games only is on (`[settings] vertical_games_only` in
`frontend.toml`, default on), lists of arcade systems ask Core for vertical
games only: the request gains `~search:tate:cw ~search:tate:ccw`, which Core
ORs within the `search` type and ANDs with the browse filter. The rules are
in `zaparoo_app::tate`, the adapter in `rust/frontend/src/tate.rs`.

- **Scope.** The filter applies only when every system a request covers is
  in the Arcade category: a system's Games browse, Favorites, Liked and Play
  later scoped to one arcade system, and a search scoped to arcade systems.
  A list that mixes systems (Recently played, Top played, Recommended,
  Decks, an all-systems list or search) stays unfiltered, since one request
  cannot say "non-arcade, or arcade and vertical".
- **One decision per fill.** The games driver decides once when a fill
  starts (`GamesModel.vertical`), and every later page, positional fetch
  and letter index of that fill reads the same answer through
  `games::browse_filter`, so a list never mixes filtered and unfiltered pages.
- **Visible.** The filter line counts Vertical as its first value
  ("Vertical", "Vertical +1"), in the header strip, the CRT footer and the
  Search screen's tags field. An arcade system with no vertical games (a
  library Core has not scraped) shows an empty list with its own reason,
  `EmptyReason::NoVertical`; there is no fallback to the unfiltered list.
- **Counts.** While the filter is on, `tate::sync` watches a tagged
  `systems` request (`SystemsTaggedEndpoint`) for each arcade system's
  vertical count, used by the Systems screen and Search's system picker;
  Favorite systems asks with its list tag alongside. Turning the setting or
  the orientation reloads the lists on screen and behind Settings.

## Tag filters and saved tags

A tag filter on a system or folder asks Core for one flat list of the
matching games from that folder down, one row a game
(`media.browse` and `media.browse.index` with `recursive`).
`games::browse_filter` decides it once for the first page, the restore by
path, every later page and the letters, and it is part of the browse cache
key. The deck the Hub is filtered by adds its `user:deck:` tag to the same
request, with or without a tag filter, and a list asked for before the deck
changed is asked for again. The vertical filter on its own keeps the folders, and a live folder is
never filtered. A Core too old to know the option ignores it and answers with
folders and the folder's own matches, which the list shows as they come.

The active filter of each system is where the user is, so it lives in
`state.toml`. A saved set of tags is what the user chose, so it lives in
`frontend.toml` as `[[saved_tags]]` (`zaparoo_core::config::SavedTagsConfig`).
Which entries a system lists, when one is in use and what saving over a name
does are `zaparoo_app::saved_tags`. `save_saved_tags` edits only the entries
that changed and leaves one it could not use as the user wrote it. The name
keyboard is the rename screen; its `RenameState.purpose` carries the system
and, for a rename, the old name, so a relaunch comes back to the draft.

## Runtime vs Platform

The frontend tracks two separate facts. Do not collapse them; that is how old
runtime/platform bugs come back.

| Concept | Source of truth | Question answered |
|---|---|---|
| **Runtime** | `zaparoo_core::runtime::current()` (filesystem-cached) | What device is the **frontend binary** running on? |
| **Platform** | Core's `version` RPC (`platform` field) | What OS/device is **Zaparoo Core** running on? Not consumed today; every colocation check keys off Runtime. |
| **Viewing** | `zaparoo_core::display_class::current()` (re-read, never cached) | How far away is the person from the screen we are **painting on right now**? |

`Runtime == Mister` does **not** imply `Platform == Mister`. The frontend
can run on a desktop while talking to Core on a MiSTer on the network,
or vice-versa.

Runtime has three values: `Mister` (the `/media/fat` marker), `SteamOs`
(`ID` or `ID_LIKE` in `/etc/os-release`), and `Desktop`. SteamOS is a
desktop-Linux runtime and answers `is_desktop()`; it shares the XDG paths,
the windowing system and the rendering backend, so `platform_paths.rs`
stays a two-way `is_mister()` split. The variant exists only to change
defaults for a device that presents like a console: it comes up fullscreen.
Set `ZAPAROO_RUNTIME_OVERRIDE=steamos` to develop that behavior off a Deck.

### Viewing class

Layout density wants to know how far away the person is, and nothing
reports that. Every platform that solves it assumes a distance per device
class and bakes it into a design unit: UWP's effective pixels fold density
and an assumed distance together so a control subtends a constant angle
from a phone to a Surface Hub, Android TV assumes 3 m and ships a fixed
12-column grid at both 1080p and 4K, and tvOS designs at 1920x1080 and
renders 4K at 2x. None of them measure anything, and neither do we.

`display_class::Viewing` is `Handheld` or `Seated`, and it is a property of
the **output**, not of the machine, so it is re-read on every scene change
instead of cached. A docked Steam Deck is `Seated` and an undocked one is
`Handheld` from the same process. Detection reads `/sys/class/drm`: an
external connector that is both `connected` and `enabled` wins, otherwise a
lit internal panel (`eDP`/`LVDS`/`DSI`/`DPI`) means handheld. `enabled` is
the load-bearing word, because a cable in a dock with the display asleep is
not the screen the user is looking at.

Only a `SteamOs` runtime can be `Handheld` at all. A laptop also drives a
built-in panel, and a 13-inch screen at desk distance subtends more than
twice the angle a Deck does, so treating every internal panel as handheld
would hand the roomier layout to the screen that least needs it.

The angular arithmetic the two classes rest on, written down so the call
stays falsifiable:

| Screen | Width | Distance | Subtends |
|---|---|---|---|
| Steam Deck panel | 151 mm | ~400 mm | ~21° |
| 52 inch TV | 1150 mm | ~3000 mm | ~22° |
| 24 inch monitor | 530 mm | ~600 mm | ~48° |

Note what that says: a handheld at arm's length and a TV across the room
subtend nearly the same angle, so angular size alone does **not** separate
them, and a desk monitor is far wider than either. The split is an
ergonomic call, not a derivation. What the angle does give you is a floor:
ISO 9241 wants characters subtending 20-22 arcminutes and treats ~16 as the
minimum, so it can say when a choice is wrong even though it cannot say
which choice is best. Column counts above that floor are a product
decision, which is why Android TV ships "12 columns of 52dp" as a literal.

`ZAPAROO_VIEWING_OVERRIDE=handheld|seated` forces the class for off-device
work. Never derive it from reported DPI: inside a gamescope session the
game's Xwayland output is a hardcoded 100x150mm whatever is really
connected, which is why the desktop build pins `SLINT_SCALE_FACTOR=1`.

### When to use which

- **Runtime gate**: use this when the frontend's host device changes the
  behavior. Read `runtime::current()`. Prefer runtime gating for behavior.
- **Cargo feature `mister`** (`#[cfg(feature = "mister")]`): use this only
  for code that cannot compile into desktop binaries: the custom Slint
  platform, presenters, evdev input, and similar. Everything else compiles
  into both builds and branches on `Runtime`.
- **Platform gate**: use this when a feature depends on what Core supports.
  Subscribe to `platform::subscribe()` and treat `None` as unknown; do not
  enable platform-specific behavior until the first `version` RPC completes.
  Route the decision through Rust and expose the result to the view as a
  property. The frontend does not start `platform::spawn_fetcher` today, so
  wire that up in `lib.rs` before relying on this gate.

**Never gate runtime behavior on `Platform`, never gate Core
assumptions on `Runtime`.** They are independent.

The Settings > RetroAchievements tile is a runtime gate:
`retro_achievements::available()` reads `Runtime`, because it edits files
on the card of the machine the frontend runs on (odelot's `MiSTer_RA` and
its `/media/fat/retroachievements.cfg`), whatever Core reports. Hosted
builds never show it.
