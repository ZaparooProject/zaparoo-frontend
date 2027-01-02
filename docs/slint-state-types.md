# Slint state types

Closed UI discriminants belong in `rust/frontend/ui/state_types.slint`.
`app.slint` re-exports host-facing enums so the generated setters, getters, and
callbacks take the same types as Rust routing code. Do not add string or integer
conversions merely to keep old routing comparisons working.

## Audit coverage

The audit covered every `.slint` file in `rust/frontend/ui`, Rust producers
and consumers, the snapshot binary, and the MiSTer dual-head mirror/tests.

| Area | Typed state |
| --- | --- |
| Routing | `Screen`: active screen, pending destination, route component, Rust route parameters, retained-source checks, mirror layout identity |
| Browse | `GamesMode`, `SystemsMode`, `ContentState`, `EmptyReason`: list source and ready/loading/empty/error cues, including the jump-to-letter picker's index, and why a system's list is empty (nothing in it, nothing matches the browse filter, no vertical games under the TATE filter; `zaparoo_app::tate::Empty`). The focused item's info line is the `InfoLineData` struct (`ui/info_line.slint`), typed fields from `zaparoo_app::info_line`, not an enum; its `PickSignal` says why a Recommended game is there (`zaparoo_app::suggestions::Signal`, `none` on every other screen) |
| Settings | `SettingsPage`, `RowKind`, `ControlKind`, `ActionStatus`, `DeviceValue`, `PairFailure`, `PairSearch`, `PadFill`: root/subpage (including the Controllers page inside Controls and its Paired controllers page), outgoing page, field controls (picker, toggle, tri-toggle, action, navigate, the read-only info row, and the focusable device row), job status, what a controller card or Bluetooth device row reads, why a pairing failed, the search's status line, and the charge a header pad glyph shows (in the `HeaderPad` struct); `zaparoo_app::controllers` keeps its own `Reading`, `DeviceState`, `PairError`, `Search` and `Fill` and `frontend::state_types` and `frontend::controllers` map them explicitly |
| Setup | `SetupKind`, `SetupPicker`, `ScopeKind`, `SetupAction`: job, picker, scope label (one system, a count of checked systems, a game, the picker's headings) and help action; Rust selection stores domain `Scope` with its ID payload, and a picker row's check is a `bool` beside its kind |
| Status | `StatusKind`, `AppCue`, `DisabledReason`, `BootStatus`: status ladder, transient launch cue and Hub add/remove confirmation, disabled Hub captions and the boot curtain line |
| Search | `KeyKind`, `SearchZone`, `SearchPane`, `SearchScope`: the focused key's kind, the focused field, what the side pane lists, and what "Search here" limited the search to (folder, system, category, favorites); Rust keeps domain `zaparoo_app::search::Scope` and its persisted token, and maps it explicitly |
| Menus | `MenuRole`, `ContextPage`: what a menu row is (an option, a header, a foot action, a row that opens a page or toggles a membership, a picker's current choice, or a setting switched in place), and which page the context menu is showing in place of its own rows (root, Write to token, the four Manage pages, Edit tile, discs, versions, similar games, Add to deck). Row ids stay strings: they are dynamic dispatch keys |
| Dialogs | `DialogKind`, `ErrorKind`, `DialogButton`: kinds and decisions, separate from text payloads; first-time setup ends on Start media update and progress stays in the header |
| Input | `PressOwner`, `ScrollAction`: delayed-accept ownership, overlay pointer dispatch and Details scroll commands |
| Display | `Orientation`, `VideoStandard`: UI selection; orientation stays typed through scene sizing and live backend updates. `CrtAdjust`: what the arrows change on the Screen position test pattern (position, width, margins) |
| Hub and grid tile size | `TileSize`: the page shape the Hub, and the system and game grids, lay out; `frontend.toml` keeps the `small`/`medium`/`large` tokens (`hub_tile_size`, `grid_tile_size`), mapped through `zaparoo_app::sizing::TileSize` (unknown reads as `medium`) |
| Add item | `RowCheck`: whether a browse row carries a checkbox and whether it is ticked (`none` on every other list) |
| Browsing | `PaneSide`: where the detailed list's detail pane sits on the screen as it is turned now; `frontend.toml` keeps a token per orientation, `detail_pane_side` (`right`/`left`) and `detail_pane_side_portrait` (`below`/`right`/`left`), mapped through `zaparoo_app::media_list::PaneSide::resolve` (unknown reads as `right` in landscape, `below` in portrait) |
| Start screen | `StartScreenMode` on `StartView.mode`: what shows in place of the Hub (the Hub itself, the card prompt, solid black). The persisted `start_screen` token is parsed by `zaparoo_app::start_screen::StartScreen` (unknown reads as `hub`) and mapped explicitly. The route is `Screen.start` |
| Header logo | `HeaderLogo` on `Brand.mode`: what the header and the screensaver show (the Zaparoo logo, the user's image, nothing). The persisted `header_logo` token is parsed by `zaparoo_app::branding::HeaderLogo` (unknown reads as `zaparoo`) and mapped explicitly; a custom image that fails to load publishes `zaparoo` |
| Screensaver | `ScreensaverStyle`, `SaverBouncing`, `SaverLook`: the style that plays and what Bouncing bounces (logo, clock, game cover), published on `Saver` once the run resolves Random (Random is never published; it maps to Bouncing), and what one sprite draws (image, block, clock). The persisted `screensaver_style`, `screensaver_bouncing`, `screensaver_games` and `screensaver_artwork` tokens are parsed by `zaparoo_app::screensaver` (unknown reads as the default) and mapped explicitly. The settings page is `SettingsPage.screensaver` |
| Log upload | `LogPhase`: uploading, done, failed |
| Game edit | `GameEditPage`, `GameEditItem`, `GameEditAction`: which page of Edit stands in Game Info's place, the field or heading a row is for, and what a row on the actions page does; `game_edit.rs` maps them from `zaparoo_app::game_edit` |
| Manual | `ManualState`, `ManualFit`: Game Info's manual page (closed, loading, ready, too large, failed) and whether a page fits the box's width or sits wholly inside it |
| Pairing | `PairPhase`: closed, starting, showing, paired, expired |
| Online | `OnlineLinkPhase`: the link panel's progress; `OnlineListKind`, `OnlineListStatus`: which list the Online modal shows (backups or activity) and whether it is ready, loading, failed, empty or working |
| Launcher preference | `LauncherPrefsPage`, `LauncherPrefsRowKind`: the modal's page (list, an entry's actions, what can be added) and what each row is (launcher, group, Add, Move, Remove) |
| Music | `MusicPage`, `MusicControl`, `PlaybackState`, `RepeatMode`, `MusicUnavailable`: the player's page (player, playlist, library), the transport controls in row order, what the background slot is doing, the open playlist's repeat mode, and why a control cannot act; `zaparoo_app::music` keeps its own `Control`, `Repeat`, `Playback` and `Unavailable` and `frontend::music` maps them explicitly. Core's `none`/`all`/`one` repeat spelling is decoded at the boundary, and the persisted page and control use the rules' own tokens |
| Readers and tokens | `InspectorState`, `CardWriteButton`: what the token inspector shows (no reader, waiting, a token read; `zaparoo_app::readers::Inspector` maps onto it explicitly), and the token write panel's buttons (`zaparoo_app::token_batch::Button`). The Readers pages are `SettingsPage` variants from `readers` to `ignored-systems`; driver ids, ports and reader ids stay strings: they are Core's open-ended ids |
| Profiles | `PinPage`, `PinError`: the PIN modal's page (digit entry, the admin picker) and why the last PIN was refused (incorrect, not an admin, Core failed). Profile ids and roles stay strings at the Core boundary; `zaparoo_app::settings::verified_admin` reads the role |
| Game picker | `PickerPane`, `PickerPurpose`: where the cursor is (the sources, a source's games, Search's keyboard) and who asked for the game (write a token, map a token, change a mapping), on `GamePickerView`; `zaparoo_app::game_picker::Pane` maps onto the pane explicitly. The route is `Screen.game-picker` |
| Core UI events | `CoreUiKind`, `CoreDownloadStage`: what Core's event puts on screen (none, picker, confirm, loader or notice in the header line, the download panel) and what a download is doing (downloading, extracting, a stage the frontend does not know); `zaparoo_app::core_ui::DownloadStage` maps onto it explicitly |
| RetroAchievements | `RaLoginStep`, `RaLoginStatus`: the login screen's field (username or password) and what the last login check came to; `zaparoo_app::retro_achievements::LoginOutcome` maps onto the status explicitly |
| First start | `FirstStartPage`, `FirstStartJob`: its page (setup, welcome, ready) and the work the last one reports (none, games, covers) |
| Screen reader | None of its own: `SpokenLine` carries display text from `SpokenWords`, and its control type comes from `ControlKind` |

UI-owned browse and dialog enums are reused directly by Rust. Toolkit-free
rules (`zaparoo-app`) retain their own enums; exhaustive `From` matches in
`rust/frontend/src/state_types.rs` project them into Slint types without
string round trips.

## Text and numeric boundaries

Not every repeated literal is state. These remain intentionally primitive:

- Display text, error detail, descriptions, versions, URLs, filenames, and paths.
- Core/system/scraper/media IDs, registry field IDs, setting values, and dynamic
  menu IDs. Generic registries and pickers carry data; they are not screen-state
  storage. Closed control kinds and page selections are typed separately.
- Translation/resource keys, including controller style directories and glyph
  filenames. The glyph resolver accepts resource names, not only today's files.
- Focus identity strings combining page/category/title and generation; card-write
  ticket keys. These identify changing content, not a finite list of modes.
- Raw keyboard text and Core input-action tokens at the input boundary.
- Numeric positions, indices, counts, geometry, progress, generations, palette
  preview indices, and signed pixel/page motion deltas used in arithmetic.
  Do not use numeric values as unrelated mode tags.
- Persisted/config/API tokens. Their existing spelling is unchanged. Decode at
  the boundary, handle unknown values explicitly, and do not change the disk
  schema to serialize generated enum ordinals or debug names.

`StateTokens` is only for vocabulary lookup and composite focus identity. Rust
`token()` methods likewise serve serialized/vocabulary/logging boundaries, not
routing. `TryFrom<&str>` rejects unknown tokens. Display seeding preserves the
existing horizontal/NTSC fallback; the shared error queue intentionally accepts
future kinds, which project to `ErrorKind::Generic` without losing queue context.

`SettingsPage::Root`, `PressOwner::None`, and `DialogKind::None` replace meaningful
empty-string sentinels. `Screen::None` represents an intentionally unmounted
screen (used by standalone overlay snapshots/tests); normal startup explicitly
selects Hub. The pending screen is meaningful only while `Shell.transitioning`
is true.
Defaults are explicit rather than depending on enum declaration order.

## Verification

- `just lint` and `just test` cover desktop and MiSTer builds, routing,
  settings categories, input ownership, software-rendered motion, and mirrors.
- Boundary tests cover legacy token round trips, unknown-token rejection,
  settings/error vocabulary coverage, defaults, display fallback without disk
  rewrites, and typed modal state copied to the CRT component.
- Optional snapshot binary: `just snapshots` exercises fixture adapters;
  it is not included by default-feature compilation.
- Run `just tr-extract` after moving translated strings: the generated POT
  tracks source locations even when message text is unchanged.
