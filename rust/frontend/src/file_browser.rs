// Zaparoo Frontend
// Copyright (c) 2026 Wizzo Pty Ltd and the Zaparoo Project contributors.
// SPDX-License-Identifier: LicenseRef-PolyForm-Noncommercial-1.0.0
//
// The file browser driver: one folder at a time, as a list (`Mode::Plain`),
// as a grid of image previews (`Mode::Images`), or as Core's folders and
// launchable files with a row that picks the folder itself
// (`Mode::Folders`), with Places above every folder. The image and plain
// modes read the frontend's own disk; the folder mode asks Core
// (`media.browse` `live`), whose browse roots are its Places, so it only
// reaches what Core itself would launch from. A caller opens it with a
// `Purpose`, which decides what a pick does; the browser itself only walks
// folders. Folder reads run off the event loop and land under a ticket,
// and the folder on screen stays until the next one is ready.
// Paging, the list window, the fast-scroll rail, the selection debounce,
// the press cue and the cover fade are the games screens' own
// (`page_motion`, `browse_motion`, `press_feedback`, `cover_fade`), so the
// browser moves exactly as they do. Rules live in `zaparoo_app::file_browser`.

use slint::{ComponentHandle, ModelRc, SharedString, VecModel};
use zaparoo_app::file_browser::{self as rules, EntryKind, Mode, Place, PlaceKind, Platform, Up};
use zaparoo_app::game_edit::{Field, ImageKind};
use zaparoo_app::icon_library;
use zaparoo_app::media_list::{self as list_rules, SelectionPersist, StandIn};
use zaparoo_app::paged_grid::Grid;
use zaparoo_core::files_types::{
    FilesBrowseParams, FilesBrowseResult, FILES_PAGE_MAX, FILES_PURPOSE_IMAGE,
};
use zaparoo_core::input_actions::actions;
use zaparoo_core::media_types::{MediaBrowseParams, MediaBrowseResult};
use zaparoo_core::persist::{FileBrowserState, HubTarget};

use crate::browse_motion::Rapid;
use crate::customization::Art;
use crate::media_cache::{MediaCache, MediaKey};
use crate::page_motion::PageMotion;
use crate::router::{lock, Ctx, Shared};
use crate::sounds::paging;
use crate::{App, ContentState, FileBrowserInput, FileBrowserView, GridCell};

/// What a pick is for. A new caller adds a variant here, not a browser.
#[derive(Debug, Clone, PartialEq)]
pub enum Purpose {
    /// Change icon… on a Hub tile.
    HubIcon(HubTarget),
    /// Choose cover image… on a deck, by its id; the screen it was opened
    /// from is where the browser returns.
    DeckCover(String, crate::Screen),
    /// Add item > Browse…: a live folder tile for a folder, or a
    /// `zapscript` tile for a file, placed on the Hub cell
    /// `target.hub_index`.
    HubFolder(HubTarget),
    /// Settings > Appearance > Background image: an image, or a folder to
    /// pick one from.
    Background,
    /// Settings > Appearance > Logo image: one image.
    HeaderLogo,
    /// An image of the game Game Info shows, from its Edit page, where the
    /// browser returns. Nothing of it is saved: the saved screen stays the
    /// one behind Game Info.
    GameImage(ImageKind),
}

impl Purpose {
    /// Whether a relaunch comes back to a browser opened for this.
    fn restored(&self) -> bool {
        !matches!(self, Self::GameImage(_))
    }

    /// The purpose a browser in `mode` was opened for: the mode is what
    /// the persisted state records.
    fn for_mode(mode: Mode, target: HubTarget) -> Self {
        match mode {
            Mode::Folders => Self::HubFolder(target),
            Mode::ImageOrFolder => Self::Background,
            // A deck's cover is restored by its saved deck id, never by its
            // mode alone.
            Mode::Plain | Mode::Images | Mode::CoreImages => Self::HubIcon(target),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum RowKind {
    Place(PlaceKind),
    /// "Add this folder": picks the folder on screen.
    PickFolder,
    Folder,
    File,
    /// The cap left this many entries out.
    More(usize),
    /// A folder of the built-in icons, by its id.
    IconFolder(&'static str),
    /// A built-in icon, by name.
    Icon(&'static str),
    /// An embedded system logo, by its stem.
    Logo(String),
    /// The embedding host's own image picker.
    HostPicker,
}

/// What Change icon… lists besides the disk: the built-in icons and system
/// logos, and an embedding host's own picker. Empty for every other
/// purpose, which reads the disk alone.
#[derive(Debug, Clone, Default)]
struct Library {
    /// The built-in set is listed, first among Places.
    on: bool,
    /// The host picker's row follows the built-in Places.
    host_picker: bool,
    /// A hosted build reads no disk for a tile icon: the host picker is its
    /// way to a file.
    no_disk: bool,
    /// System logos as `(stem, caption)`, in browse order.
    logos: std::sync::Arc<[(String, String)]>,
}

impl Library {
    /// Change icon…'s set, captioned with the system names on screen
    /// elsewhere.
    fn hub_icon(ctx: &Ctx, shared: &Shared) -> Self {
        let logos = crate::system_logos::EMBEDDED_LOGOS
            .iter()
            .map(|(stem, _)| *stem)
            .filter(|stem| icon_library::offers_logo(stem))
            .map(|stem| {
                let id = zaparoo_app::systems::logo_system_id(stem);
                (stem.to_string(), crate::systems::display_name(shared, id))
            })
            .collect();
        Self {
            on: true,
            host_picker: ctx.images.available(),
            no_disk: cfg!(feature = "hosted"),
            logos: icon_library::sorted_logos(logos).into(),
        }
    }

    /// Whether `dir` is a folder this browser can list: a built-in one
    /// when the set is on, else a folder on a disk it reads.
    fn lists(&self, dir: &str) -> bool {
        if icon_library::is_virtual(dir) {
            self.on && icon_library::is_folder(dir)
        } else {
            !self.no_disk && is_dir(dir)
        }
    }
}

/// What a read off the event loop needs.
struct Env {
    platform: Platform,
    custom_dir: String,
    mode: Mode,
    library: Library,
}

#[derive(Debug, Clone)]
struct Row {
    kind: RowKind,
    name: String,
    /// The absolute path; empty for the row that only reports.
    path: String,
    /// Core's launch text for a file it listed; empty otherwise.
    script: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Fill {
    #[default]
    Ready,
    Empty,
    Error,
}

#[derive(Debug)]
pub struct Model {
    purpose: Option<Purpose>,
    mode: Mode,
    places: Vec<Place>,
    /// The folder on screen; `None` for Places.
    dir: Option<String>,
    /// `Mode::CoreImages`: Core's `files.browse` roots as `(id, name)`,
    /// which turn a folder or file on screen back into what Core is asked.
    core_roots: Vec<(String, String)>,
    library: Library,
    rows: Vec<Row>,
    grid: Grid,
    list_top: usize,
    fill: Fill,
    /// The folder's letter buckets, for the rail and a long hold's steps.
    letters: rules::Letters,
    page: PageMotion,
    rapid: Rapid,
    persist: SelectionPersist,
    persist_seq: u64,
    press_seq: u64,
    activate_pulse: i32,
    release_pulse: i32,
    ticket: u64,
    task: crate::scoped_task::ScopedTask,
}

impl Default for Model {
    fn default() -> Self {
        Self {
            purpose: None,
            mode: Mode::default(),
            places: Vec::new(),
            dir: None,
            core_roots: Vec::new(),
            library: Library::default(),
            rows: Vec::new(),
            grid: Grid::new(1, 1),
            list_top: 0,
            fill: Fill::default(),
            letters: rules::Letters::default(),
            page: PageMotion::default(),
            rapid: Rapid::default(),
            persist: SelectionPersist::new(),
            persist_seq: 0,
            press_seq: 0,
            activate_pulse: 0,
            release_pulse: 0,
            ticket: 0,
            task: crate::scoped_task::ScopedTask::default(),
        }
    }
}

/// What a folder read hands back to the event loop.
struct Landing {
    places: Vec<Place>,
    /// `Mode::CoreImages`'s roots; empty for every other mode.
    core_roots: Vec<(String, String)>,
    dir: Option<String>,
    rows: Vec<Row>,
    letters: rules::Letters,
    fill: Fill,
}

fn platform(ctx: &Ctx) -> Platform {
    if ctx.is_mister {
        Platform::Mister
    } else if cfg!(target_os = "macos") {
        Platform::MacOs
    } else {
        Platform::Linux
    }
}

fn is_dir(path: &str) -> bool {
    std::fs::metadata(path).is_ok_and(|meta| meta.is_dir())
}

fn list_names(dir: &str) -> Vec<String> {
    std::fs::read_dir(dir)
        .map(|entries| {
            entries
                .filter_map(Result::ok)
                .filter(|entry| entry.path().is_dir())
                .filter_map(|entry| entry.file_name().into_string().ok())
                .collect()
        })
        .unwrap_or_default()
}

/// The Places this machine has. Blocking: every candidate is a stat.
fn read_places(platform: Platform, custom_dir: &str) -> Vec<Place> {
    let home = std::env::var("HOME").ok();
    let user = std::env::var("USER").ok();
    rules::places(
        platform,
        custom_dir,
        home.as_deref(),
        user.as_deref(),
        &is_dir,
        &list_names,
    )
}

/// The most names one read collects before the rest are only counted.
const READ_LIMIT: usize = 20_000;

/// One folder's rows. Blocking. Names that are not UTF-8 are skipped: a
/// path made from a lossy name would not open.
fn read_folder(dir: &str, mode: Mode) -> Result<(Vec<Row>, rules::Letters, Fill), std::io::Error> {
    let mut raw = Vec::new();
    let mut unread = 0usize;
    for entry in std::fs::read_dir(dir)? {
        let Ok(entry) = entry else {
            continue;
        };
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        if raw.len() >= READ_LIMIT {
            unread += 1;
            continue;
        }
        // A link is listed as what it points at.
        let is_dir = entry
            .file_type()
            .is_ok_and(|kind| kind.is_dir() || (kind.is_symlink() && entry.path().is_dir()));
        raw.push(rules::RawEntry { name, is_dir });
    }
    let listing = rules::listing(raw, mode, rules::LIST_CAP);
    let mut letters = rules::letters(&listing.entries);
    let mut rows = Vec::new();
    if mode.picks_folder() {
        rows.push(Row {
            kind: RowKind::PickFolder,
            name: String::new(),
            path: dir.to_string(),
            script: String::new(),
        });
        letters.leading += 1;
    }
    rows.extend(listing.entries.into_iter().map(|entry| Row {
        path: rules::join(dir, &entry.name),
        kind: match entry.kind {
            EntryKind::Folder => RowKind::Folder,
            EntryKind::File => RowKind::File,
        },
        name: entry.name,
        script: String::new(),
    }));
    let omitted = listing.omitted + unread;
    let fill = if rows.is_empty() && omitted == 0 {
        Fill::Empty
    } else {
        Fill::Ready
    };
    if omitted > 0 {
        rows.push(Row {
            kind: RowKind::More(omitted),
            name: String::new(),
            path: String::new(),
            script: String::new(),
        });
    }
    Ok((rows, letters, fill))
}

fn place_rows(places: &[Place]) -> Vec<Row> {
    places
        .iter()
        .map(|place| Row {
            kind: RowKind::Place(place.kind.clone()),
            name: String::new(),
            path: place.path.clone(),
            script: String::new(),
        })
        .collect()
}

/// Places with the host picker's row after the built-in ones.
fn library_place_rows(places: &[Place], library: &Library) -> Vec<Row> {
    let mut rows = place_rows(places);
    if library.host_picker {
        let at = rows
            .iter()
            .take_while(|row| {
                matches!(
                    row.kind,
                    RowKind::Place(PlaceKind::Icons | PlaceKind::SystemLogos)
                )
            })
            .count();
        rows.insert(
            at,
            Row {
                kind: RowKind::HostPicker,
                name: String::new(),
                path: String::new(),
                script: String::new(),
            },
        );
    }
    rows
}

/// One of the built-in folders, read from the binary: Icons' folders, a
/// folder's icons in the set's order, or the system logos by caption.
fn library_folder(places: Vec<Place>, dir: String, library: &Library) -> Landing {
    let row = |kind: RowKind, name: String, path: String| Row {
        kind,
        name,
        path,
        script: String::new(),
    };
    let mut letters = rules::Letters::default();
    let rows: Vec<Row> = if dir == icon_library::ICONS_ROOT {
        icon_library::folders()
            .iter()
            .map(|folder| {
                row(
                    RowKind::IconFolder(folder.id),
                    String::new(),
                    icon_library::folder_dir(folder.id),
                )
            })
            .collect()
    } else if dir == icon_library::LOGOS_ROOT {
        let entries: Vec<rules::Entry> = library
            .logos
            .iter()
            .map(|(_, caption)| rules::Entry {
                kind: EntryKind::File,
                name: caption.clone(),
            })
            .collect();
        letters = rules::letters(&entries);
        library
            .logos
            .iter()
            .map(|(stem, caption)| {
                row(
                    RowKind::Logo(stem.clone()),
                    caption.clone(),
                    icon_library::logo_path(stem),
                )
            })
            .collect()
    } else if let Some(folder) = icon_library::folder_id(&dir)
        .and_then(|id| icon_library::folders().iter().find(|f| f.id == id))
    {
        folder
            .icons
            .iter()
            .map(|name| {
                row(
                    RowKind::Icon(name),
                    String::new(),
                    icon_library::icon_path(folder.id, name),
                )
            })
            .collect()
    } else {
        return error_landing(places, Some(dir));
    };
    let fill = if rows.is_empty() {
        Fill::Empty
    } else {
        Fill::Ready
    };
    Landing {
        core_roots: Vec::new(),
        places,
        dir: Some(dir),
        rows,
        letters,
        fill,
    }
}

/// Read a folder, or Places for `None`, off the event loop. Places are
/// re-read every time: a drive can come and go while the browser is open.
fn read(env: &Env, dir: Option<String>) -> Landing {
    let library = &env.library;
    let mut places = if library.on {
        rules::library_places()
    } else {
        Vec::new()
    };
    if !library.no_disk {
        places.extend(read_places(env.platform, &env.custom_dir));
    }
    match dir {
        None => Landing {
            core_roots: Vec::new(),
            rows: library_place_rows(&places, library),
            places,
            dir: None,
            letters: rules::Letters::default(),
            fill: Fill::Ready,
        },
        Some(dir) if icon_library::is_virtual(&dir) => library_folder(places, dir, library),
        Some(dir) => match read_folder(&dir, env.mode) {
            Ok((rows, letters, fill)) => Landing {
                core_roots: Vec::new(),
                places,
                dir: Some(dir),
                rows,
                letters,
                fill,
            },
            Err(error) => {
                tracing::warn!("file browser: cannot read a folder: {error}");
                Landing {
                    core_roots: Vec::new(),
                    places,
                    dir: Some(dir),
                    rows: Vec::new(),
                    letters: rules::Letters::default(),
                    fill: Fill::Error,
                }
            }
        },
    }
}

fn places_landing(places: Vec<Place>) -> Landing {
    Landing {
        core_roots: Vec::new(),
        rows: place_rows(&places),
        places,
        dir: None,
        letters: rules::Letters::default(),
        fill: Fill::Ready,
    }
}

fn error_landing(places: Vec<Place>, dir: Option<String>) -> Landing {
    Landing {
        core_roots: Vec::new(),
        places,
        dir,
        rows: Vec::new(),
        letters: rules::Letters::default(),
        fill: Fill::Error,
    }
}

/// Core's browse roots as Places, in Core's order.
fn core_places(roots: &MediaBrowseResult) -> Vec<Place> {
    roots
        .entries
        .iter()
        .filter(|entry| entry.entry_type == "root" && !entry.path.is_empty())
        .map(|entry| rules::core_place(&entry.path, &entry.name))
        .collect()
}

/// One folder as Core listed it, over however many pages it took: the
/// pick row, Core's folders, then its launchable files, each in Core's
/// order and under its display name. Past `LIST_CAP` the rest are counted.
fn core_folder(places: Vec<Place>, dir: String, pages: &[MediaBrowseResult]) -> Landing {
    let mut entries = Vec::new();
    let mut rows = Vec::new();
    for entry in pages.iter().flat_map(|page| &page.entries) {
        if rows.len() >= rules::LIST_CAP {
            break;
        }
        let (kind, entry_kind) = match entry.entry_type.as_str() {
            "directory" => (RowKind::Folder, EntryKind::Folder),
            "media" if !entry.zap_script.trim().is_empty() => (RowKind::File, EntryKind::File),
            _ => continue,
        };
        entries.push(rules::Entry {
            kind: entry_kind,
            name: entry.name.clone(),
        });
        rows.push(Row {
            kind,
            name: entry.name.clone(),
            path: entry.path.clone(),
            script: entry.zap_script.clone(),
        });
    }
    let listed = pages.first().map_or(0, |page| {
        page.total_dirs.unwrap_or(0) as usize + page.total_files as usize
    });
    let omitted = listed.saturating_sub(rows.len());
    let mut letters = rules::letters(&entries);
    letters.leading += 1;
    rows.insert(
        0,
        Row {
            kind: RowKind::PickFolder,
            name: String::new(),
            path: dir.clone(),
            script: String::new(),
        },
    );
    if omitted > 0 {
        rows.push(Row {
            kind: RowKind::More(omitted),
            name: String::new(),
            path: String::new(),
            script: String::new(),
        });
    }
    Landing {
        core_roots: Vec::new(),
        places,
        dir: Some(dir),
        rows,
        letters,
        fill: Fill::Ready,
    }
}

/// Where a Core read goes once it has the roots.
#[derive(Debug, Clone)]
enum CoreDir {
    Places,
    /// The SD card when Core lists it as a root, else Places.
    Start,
    /// A folder; a failed read shows the error.
    Folder(String),
    /// A folder after a kill; a failed read shows Places.
    Restore(String),
}

/// The folder a Core read lists after the roots, and whether a failed read
/// falls back to Places. `None` lands on Places.
fn core_target(target: CoreDir, places: &[Place]) -> Option<(String, bool)> {
    match target {
        CoreDir::Places => None,
        CoreDir::Start => places
            .iter()
            .any(|place| place.path == rules::FOLDER_START)
            .then(|| (rules::FOLDER_START.to_string(), false)),
        CoreDir::Folder(dir) => Some((dir, false)),
        CoreDir::Restore(dir) => Some((dir, true)),
    }
}

/// Core's largest browse page.
const CORE_PAGE: u32 = 1000;

/// Every page of one live folder, up to the list cap.
async fn read_core_pages(
    client: &zaparoo_core::client::Client,
    dir: &str,
) -> Result<Vec<MediaBrowseResult>, zaparoo_core::client::ClientError> {
    let mut pages: Vec<MediaBrowseResult> = Vec::new();
    let mut cursor = None;
    loop {
        let page = client
            .media_browse(MediaBrowseParams {
                path: dir.to_string(),
                live: true,
                cursor: cursor.take(),
                max_results: Some(CORE_PAGE),
                ..MediaBrowseParams::default()
            })
            .await?;
        let next = page.next_cursor().filter(|_| page.has_next_page());
        pages.push(page);
        let read: usize = pages.iter().map(|page| page.entries.len()).sum();
        match next {
            Some(next) if read < rules::LIST_CAP => cursor = Some(next),
            _ => return Ok(pages),
        }
    }
}

/// The Hub's Browse… through Core: its roots every time, as a drive can
/// come and go, then the folder `target` asks for.
async fn read_core(
    client: std::sync::Arc<zaparoo_core::client::Client>,
    target: CoreDir,
) -> Landing {
    let roots = match client
        .media_browse(MediaBrowseParams {
            live: true,
            ..MediaBrowseParams::default()
        })
        .await
    {
        Ok(roots) => roots,
        Err(error) => {
            tracing::warn!("file browser: Core did not list its roots: {error}");
            return error_landing(Vec::new(), None);
        }
    };
    let places = core_places(&roots);
    let Some((dir, fallback)) = core_target(target, &places) else {
        return places_landing(places);
    };
    match read_core_pages(&client, &dir).await {
        Ok(pages) => core_folder(places, dir, &pages),
        Err(error) => {
            tracing::warn!("file browser: Core did not list a folder: {error}");
            if fallback {
                places_landing(places)
            } else {
                error_landing(places, Some(dir))
            }
        }
    }
}

/// Every page of one folder of image files, up to the list cap.
async fn read_core_image_pages(
    client: &zaparoo_core::client::Client,
    root_id: &str,
    under: &str,
) -> Result<Vec<FilesBrowseResult>, zaparoo_core::client::ClientError> {
    let mut pages: Vec<FilesBrowseResult> = Vec::new();
    let mut offset = 0u32;
    loop {
        let page = client
            .files_browse(FilesBrowseParams {
                purpose: FILES_PURPOSE_IMAGE.to_string(),
                root: root_id.to_string(),
                path: under.to_string(),
                offset: Some(offset),
                limit: Some(FILES_PAGE_MAX),
            })
            .await?;
        let read = page.entries.len();
        let total = page.total as usize;
        pages.push(page);
        offset = offset.saturating_add(u32::try_from(read).unwrap_or(u32::MAX));
        let listed: usize = pages.iter().map(|page| page.entries.len()).sum();
        if read == 0 || listed >= rules::LIST_CAP || offset as usize >= total {
            return Ok(pages);
        }
    }
}

/// Core's image roots as `(id, name)`, and as Places.
fn core_image_roots(listing: &FilesBrowseResult) -> (Vec<(String, String)>, Vec<Place>) {
    let roots: Vec<(String, String)> = listing
        .roots
        .iter()
        .filter(|root| !root.id.is_empty() && !root.name.is_empty())
        .map(|root| (root.id.clone(), root.name.clone()))
        .collect();
    let places = roots
        .iter()
        .map(|(_, name)| rules::core_place(name, ""))
        .collect();
    (roots, places)
}

/// One folder of image files as Core listed it (`files.browse`) over its
/// pages: folders, then image files, in Core's order, each at its path on
/// the Core host. Past `LIST_CAP` the rest are counted.
fn core_image_folder(
    roots: Vec<(String, String)>,
    places: Vec<Place>,
    dir: String,
    pages: &[FilesBrowseResult],
) -> Landing {
    let root_name = rules::split_root(&roots, &dir)
        .and_then(|(id, _)| roots.iter().find(|(root, _)| root == id))
        .map(|(_, name)| name.clone())
        .unwrap_or_default();
    let mut entries = Vec::new();
    let mut rows = Vec::new();
    for entry in pages.iter().flat_map(|page| &page.entries) {
        if rows.len() >= rules::LIST_CAP {
            break;
        }
        let (kind, entry_kind) = if entry.is_dir {
            (RowKind::Folder, EntryKind::Folder)
        } else {
            (RowKind::File, EntryKind::File)
        };
        entries.push(rules::Entry {
            kind: entry_kind,
            name: entry.name.clone(),
        });
        rows.push(Row {
            kind,
            name: entry.name.clone(),
            path: rules::root_dir(&root_name, &entry.path),
            script: String::new(),
        });
    }
    let total = pages.first().map_or(0, |page| page.total as usize);
    let letters = rules::letters(&entries);
    let omitted = total.saturating_sub(rows.len());
    let fill = if rows.is_empty() && omitted == 0 {
        Fill::Empty
    } else {
        Fill::Ready
    };
    if omitted > 0 {
        rows.push(Row {
            kind: RowKind::More(omitted),
            name: String::new(),
            path: String::new(),
            script: String::new(),
        });
    }
    Landing {
        places,
        core_roots: roots,
        dir: Some(dir),
        rows,
        letters,
        fill,
    }
}

/// A landing with Core's image roots kept, for the picks and previews.
fn with_core_roots(landing: Landing, roots: Vec<(String, String)>) -> Landing {
    Landing {
        core_roots: roots,
        ..landing
    }
}

/// A deck's cover through Core (`files.browse`): its image roots every
/// time, as a drive can come and go, then the folder `target` asks for.
async fn read_core_images(
    client: std::sync::Arc<zaparoo_core::client::Client>,
    target: CoreDir,
) -> Landing {
    let listing = match client
        .files_browse(FilesBrowseParams {
            purpose: FILES_PURPOSE_IMAGE.to_string(),
            ..FilesBrowseParams::default()
        })
        .await
    {
        Ok(listing) => listing,
        Err(error) => {
            tracing::warn!("file browser: Core did not list its image roots: {error}");
            return error_landing(Vec::new(), None);
        }
    };
    let (roots, places) = core_image_roots(&listing);
    let (dir, fallback) = match target {
        CoreDir::Places | CoreDir::Start => return with_core_roots(places_landing(places), roots),
        CoreDir::Folder(dir) => (dir, false),
        CoreDir::Restore(dir) => (dir, true),
    };
    let result = match rules::split_root(&roots, &dir) {
        Some((id, under)) => read_core_image_pages(&client, id, &under)
            .await
            .map_err(|error| error.to_string()),
        None => Err("the folder is under none of Core's roots".to_string()),
    };
    match result {
        Ok(pages) => core_image_folder(roots, places, dir, &pages),
        Err(error) => {
            tracing::warn!("file browser: Core did not list an image folder: {error}");
            if fallback {
                with_core_roots(places_landing(places), roots)
            } else {
                with_core_roots(error_landing(places, Some(dir)), roots)
            }
        }
    }
}

/// Where a fill puts focus once it lands.
#[derive(Debug, Clone)]
enum Seat {
    First,
    /// The entry with this path, as Back from a folder or a restore asks.
    Path(String),
}

/// A new fill's ticket and the browser's mode, with the route pending.
fn begin(ctx: &Ctx, app: &App) -> (u64, Mode) {
    let next = {
        let mut shared = lock(&ctx.shared);
        let model = &mut shared.file_browser;
        model.ticket = model.ticket.wrapping_add(1);
        (model.ticket, model.mode)
    };
    crate::router::begin_pending(app, crate::Screen::FileBrowser);
    next
}

/// Run `read` off the event loop and show what it finds. The folder on
/// screen stays, and takes nothing but Back, until the new one is ready.
fn start(ctx: &Ctx, app: &App, read: impl FnOnce(&Env) -> (Landing, Seat) + Send + 'static) {
    let (ticket, mode) = begin(ctx, app);
    let env = Env {
        platform: platform(ctx),
        custom_dir: crate::customization::root().to_string_lossy().into_owned(),
        mode,
        library: lock(&ctx.shared).file_browser.library.clone(),
    };
    let weak = app.as_weak();
    let ctx2 = ctx.clone();
    let task = ctx.handle.spawn(async move {
        let landing = tokio::task::spawn_blocking(move || read(&env)).await.ok();
        let _ = weak.upgrade_in_event_loop(move |app| {
            if let Some((landing, seat)) = landing {
                land(&ctx2, &app, ticket, landing, &seat);
            }
        });
    });
    lock(&ctx.shared).file_browser.task.replace(task);
}

/// Ask Core for `target` and show what it lists, as `start` does a disk
/// read.
fn start_core(ctx: &Ctx, app: &App, target: CoreDir, seat: Seat) {
    let (ticket, mode) = begin(ctx, app);
    let client = ctx.store.client();
    let weak = app.as_weak();
    let ctx2 = ctx.clone();
    let task = ctx.handle.spawn(async move {
        let landing = if mode == Mode::CoreImages {
            read_core_images(client, target).await
        } else {
            read_core(client, target).await
        };
        let _ = weak.upgrade_in_event_loop(move |app| {
            land(&ctx2, &app, ticket, landing, &seat);
        });
    });
    lock(&ctx.shared).file_browser.task.replace(task);
}

/// Fill `dir`, or Places for `None`.
fn fill(ctx: &Ctx, app: &App, dir: Option<String>, seat: Seat) {
    if matches!(
        lock(&ctx.shared).file_browser.mode,
        Mode::Folders | Mode::CoreImages
    ) {
        let target = dir.map_or(CoreDir::Places, CoreDir::Folder);
        start_core(ctx, app, target, seat);
        return;
    }
    start(ctx, app, move |env| (read(env, dir), seat));
}

fn land(ctx: &Ctx, app: &App, ticket: u64, landing: Landing, seat: &Seat) {
    let shell = app.global::<crate::Shell>();
    if !shell.get_transitioning() || shell.get_transition_target() != crate::Screen::FileBrowser {
        // Cancelled, or another route has the screen.
        return;
    }
    let opening = shell.get_active_screen() != crate::Screen::FileBrowser;
    let game_image = {
        let mut shared = lock(&ctx.shared);
        let model = &mut shared.file_browser;
        if model.ticket != ticket {
            return;
        }
        model.places = landing.places;
        model.core_roots = landing.core_roots;
        model.dir = landing.dir;
        model.rows = landing.rows;
        model.letters = landing.letters;
        model.fill = landing.fill;
        model.list_top = 0;
        model.page.expire();
        model.persist.discard();
        model.grid.set_item_count(model.rows.len());
        let index = match seat {
            Seat::First => 0,
            Seat::Path(path) => model
                .rows
                .iter()
                .position(|row| row.path == *path)
                .unwrap_or(0),
        };
        model.grid.set_current_index_immediate(index);
        let restored = model.purpose.as_ref().is_none_or(Purpose::restored);
        if restored {
            shared.persist.active_screen = crate::Screen::FileBrowser.token().to_string();
        }
        !restored
    };
    if opening && game_image {
        // Game Info stayed up until there was something to show in its
        // place.
        crate::game_info::go_away(ctx, app);
    }
    write_selection(&mut lock(&ctx.shared));
    crate::router::save_persist(&ctx.shared);
    shape(ctx, app);
    render(ctx, app);
    crate::router::transition_to_screen(app, crate::Screen::FileBrowser, 1);
}

/// Change icon… on a Hub tile: images, from the folder of the tile's
/// current icon or the custom folder.
pub(crate) fn open_hub_icon(ctx: &Ctx, app: &App, target: HubTarget, icon: &str) {
    let icon = icon.to_string();
    {
        let mut shared = lock(&ctx.shared);
        let library = Library::hub_icon(ctx, &shared);
        shared.file_browser = Model {
            purpose: Some(Purpose::HubIcon(target.clone())),
            mode: Mode::Images,
            library,
            ticket: shared.file_browser.ticket,
            ..Model::default()
        };
        shared.persist.file_browser = FileBrowserState {
            target,
            mode: Mode::Images.as_str().to_string(),
            dir: String::new(),
            selected: String::new(),
            deck_id: String::new(),
            header_logo: false,
        };
    }
    // Where it starts is decided off the event loop too: the icon's folder
    // may be on a drive that is slow to answer.
    start(ctx, app, move |env| {
        let dir = rules::start_dir(&icon, &env.custom_dir, &|dir| env.library.lists(dir));
        let seat = icon_library::browse_target(&icon).map_or(icon, |(_, path)| path);
        (read(env, dir), Seat::Path(seat))
    });
}

/// Add item > Browse…: Core's folders and launchable files under its
/// browse roots, starting on the SD card, for a tile that lands on Hub
/// cell `hub_index`.
pub(crate) fn open_hub_folder(ctx: &Ctx, app: &App, hub_index: u32) {
    let target = HubTarget {
        hub_index,
        identity: String::new(),
    };
    {
        let mut shared = lock(&ctx.shared);
        shared.file_browser = Model {
            purpose: Some(Purpose::HubFolder(target.clone())),
            mode: Mode::Folders,
            ticket: shared.file_browser.ticket,
            ..Model::default()
        };
        shared.persist.file_browser = FileBrowserState {
            target,
            mode: Mode::Folders.as_str().to_string(),
            ..FileBrowserState::default()
        };
    }
    start_core(ctx, app, CoreDir::Start, Seat::First);
}

/// Settings > Appearance > Background image: images and folders, from the
/// current image's folder or the custom folder.
pub(crate) fn open_background(ctx: &Ctx, app: &App) {
    let current = {
        let mut shared = lock(&ctx.shared);
        shared.file_browser = Model {
            purpose: Some(Purpose::Background),
            mode: Mode::ImageOrFolder,
            ticket: shared.file_browser.ticket,
            ..Model::default()
        };
        shared.persist.file_browser = FileBrowserState {
            mode: Mode::ImageOrFolder.as_str().to_string(),
            ..FileBrowserState::default()
        };
        shared.persist.settings.background_image.clone()
    };
    start(ctx, app, move |env| {
        let dir = crate::background::picker_start(&current, Some(env.custom_dir.clone().into()))
            .map(|dir| dir.to_string_lossy().into_owned())
            .filter(|dir| is_dir(dir));
        (read(env, dir), Seat::Path(current))
    });
}

/// Settings > Appearance > Logo image: images, from the current image's
/// folder or the custom folder.
pub(crate) fn open_header_logo(ctx: &Ctx, app: &App) {
    let current = {
        let mut shared = lock(&ctx.shared);
        shared.file_browser = Model {
            purpose: Some(Purpose::HeaderLogo),
            mode: Mode::Images,
            ticket: shared.file_browser.ticket,
            ..Model::default()
        };
        shared.persist.file_browser = FileBrowserState {
            mode: Mode::Images.as_str().to_string(),
            header_logo: true,
            ..FileBrowserState::default()
        };
        shared.persist.settings.header_logo_image.clone()
    };
    start(ctx, app, move |env| {
        let dir = crate::background::picker_start(&current, Some(env.custom_dir.clone().into()))
            .map(|dir| dir.to_string_lossy().into_owned())
            .filter(|dir| is_dir(dir));
        (read(env, dir), Seat::Path(current))
    });
}

/// Choose cover image… on a deck: Core's image files, from its roots
/// (`files.browse`), as Core reads the cover itself, wherever it runs.
pub(crate) fn open_deck_cover(ctx: &Ctx, app: &App, deck_id: &str, source: crate::Screen) {
    {
        let mut shared = lock(&ctx.shared);
        shared.file_browser = Model {
            purpose: Some(Purpose::DeckCover(deck_id.to_string(), source)),
            mode: Mode::CoreImages,
            ticket: shared.file_browser.ticket,
            ..Model::default()
        };
        shared.persist.file_browser = FileBrowserState {
            mode: Mode::CoreImages.as_str().to_string(),
            deck_id: deck_id.to_string(),
            ..FileBrowserState::default()
        };
    }
    start_core(ctx, app, CoreDir::Places, Seat::First);
}

/// An image for the game Game Info shows: Core's image files, as for a
/// deck's cover. Game Info stays up until they are listed.
pub(crate) fn open_game_image(ctx: &Ctx, app: &App, kind: ImageKind) {
    {
        let mut shared = lock(&ctx.shared);
        shared.file_browser = Model {
            purpose: Some(Purpose::GameImage(kind)),
            mode: Mode::CoreImages,
            ticket: shared.file_browser.ticket,
            ..Model::default()
        };
    }
    start_core(ctx, app, CoreDir::Places, Seat::First);
}

/// Back before the browser opened: what it was reading is not wanted.
pub(crate) fn call_off(ctx: &Ctx) {
    let mut shared = lock(&ctx.shared);
    let model = &mut shared.file_browser;
    model.task.cancel();
    model.ticket = model.ticket.wrapping_add(1);
    model.purpose = None;
}

/// Cold start on the browser: the same tile or deck, folder and entry. A
/// tile that moved restores the Hub; a folder that is gone restores Places.
/// A deck's cover returns to the Hub after, as the screen it was opened
/// from is not restored behind it.
pub(crate) fn restore(ctx: &Ctx, app: &App) {
    let saved = lock(&ctx.shared).persist.file_browser.clone();
    // A deck's cover is always picked through Core. One saved by an
    // earlier build read the local disk (`images`): it restores through
    // Core too, and a local folder Core does not hold falls back to Places.
    let mode = if saved.deck_id.is_empty() {
        Mode::parse(&saved.mode)
    } else {
        Mode::CoreImages
    };
    let purpose = if saved.header_logo {
        Purpose::HeaderLogo
    } else if saved.deck_id.is_empty() {
        Purpose::for_mode(mode, saved.target.clone())
    } else {
        Purpose::DeckCover(saved.deck_id.clone(), crate::Screen::Hub)
    };
    // A folder pick has no tile yet; its cell is only where the new one
    // lands. A deck's cover and the header logo have no tile at all.
    if saved.deck_id.is_empty()
        && !saved.header_logo
        && !matches!(mode, Mode::Folders | Mode::ImageOrFolder)
        && crate::hub::edit_target_matching(ctx, app, &saved.target).is_none()
    {
        lock(&ctx.shared).persist.active_screen = crate::Screen::Hub.token().to_string();
        crate::router::save_persist(&ctx.shared);
        return;
    }
    let dir = (!saved.dir.is_empty()).then_some(saved.dir.clone());
    {
        let mut shared = lock(&ctx.shared);
        let library = if matches!(purpose, Purpose::HubIcon(_)) {
            Library::hub_icon(ctx, &shared)
        } else {
            Library::default()
        };
        shared.file_browser = Model {
            purpose: Some(purpose),
            mode,
            library,
            ticket: shared.file_browser.ticket,
            ..Model::default()
        };
    }
    let seat = Seat::Path(match &dir {
        Some(dir) => rules::join(dir, &saved.selected),
        None => saved.selected.clone(),
    });
    if matches!(mode, Mode::Folders | Mode::CoreImages) {
        let target = dir.map_or(CoreDir::Places, CoreDir::Restore);
        start_core(ctx, app, target, seat);
        return;
    }
    start(ctx, app, move |env| {
        let dir = dir.filter(|dir| env.library.lists(dir));
        (read(env, dir), seat)
    });
}

/// What a restore needs to find the entry again: a Place's path, or a
/// name inside the folder on screen.
fn selection_key(model: &Model) -> String {
    model
        .rows
        .get(model.grid.current_index())
        .map(|row| match (&row.kind, &model.dir) {
            (RowKind::PickFolder, _) => String::new(),
            (RowKind::Place(_), _) | (_, None) => row.path.clone(),
            _ => rules::base_name(&row.path).to_string(),
        })
        .unwrap_or_default()
}

fn write_selection(shared: &mut Shared) {
    let model = &shared.file_browser;
    if !model.purpose.as_ref().is_none_or(Purpose::restored) {
        return;
    }
    let selected = selection_key(model);
    let dir = model.dir.clone().unwrap_or_default();
    let mode = model.mode.as_str().to_string();
    let state = &mut shared.persist.file_browser;
    state.dir = dir;
    state.selected = selected;
    state.mode = mode;
}

/// A move landed: write the selection once it rests, as the games screens
/// do (`PERSIST_DEBOUNCE_MS`).
fn schedule_persist(ctx: &Ctx) {
    let seq = {
        let mut shared = lock(&ctx.shared);
        let model = &mut shared.file_browser;
        let key = selection_key(model);
        if !model.persist.schedule(&key) {
            return;
        }
        model.persist_seq += 1;
        model.persist_seq
    };
    let ctx = ctx.clone();
    slint::Timer::single_shot(
        std::time::Duration::from_millis(list_rules::PERSIST_DEBOUNCE_MS),
        move || {
            if lock(&ctx.shared).file_browser.persist_seq == seq {
                flush_persist(&ctx);
            }
        },
    );
}

/// Commit a scheduled selection write now (Accept, Back, hold release).
fn flush_persist(ctx: &Ctx) {
    let pending = {
        let mut shared = lock(&ctx.shared);
        shared.file_browser.persist_seq += 1;
        let pending = shared.file_browser.persist.flush().is_some();
        if pending {
            write_selection(&mut shared);
        }
        pending
    };
    if pending {
        crate::router::save_persist(&ctx.shared);
    }
}

// ---------- Geometry and rendering ----------

fn rotated(ctx: &Ctx) -> bool {
    matches!(
        lock(&ctx.shared).persist.settings.orientation.as_str(),
        "cw" | "ccw"
    )
}

/// The games grid, with no Menu chip band.
fn grid_geometry(app: &App) -> crate::games::Geometry {
    let inputs = crate::router::output_scene(app).inputs();
    crate::games::grid_geometry_for(&inputs, crate::GamesMode::Favorites, 0)
}

/// Fit the grid to the scene: the games grid in images mode, a column of
/// list rows otherwise.
fn shape(ctx: &Ctx, app: &App) {
    let (columns, rows) = if lock(&ctx.shared).file_browser.mode.previews() {
        let geometry = grid_geometry(app);
        (
            usize::try_from(geometry.columns).unwrap_or(1),
            usize::try_from(geometry.rows).unwrap_or(1),
        )
    } else {
        (1, list_visible(ctx, app))
    };
    lock(&ctx.shared).file_browser.grid.set_shape(columns, rows);
}

fn list_geometry(ctx: &Ctx, app: &App) -> list_rules::ListGeometry {
    let inputs = crate::router::output_scene(app).inputs();
    let rotated = rotated(ctx);
    crate::games::list_geometry_for(&inputs, ctx.crt_enabled, rotated, 0)
}

fn list_visible(ctx: &Ctx, app: &App) -> usize {
    list_geometry(ctx, app).visible_rows.max(1)
}

/// The words for a row the view cannot take as a name: a Place, and the
/// count of entries left out.
fn row_name(app: &App, row: &Row, mode: Mode) -> String {
    let labels = app.global::<crate::Labels>();
    let place = |key: &str, name: &str| {
        labels
            .invoke_place(SharedString::from(key), SharedString::from(name))
            .to_string()
    };
    match &row.kind {
        RowKind::Place(kind) => match kind {
            PlaceKind::Custom => place("custom", ""),
            PlaceKind::SdCard => place("sd", ""),
            PlaceKind::Usb(n) => place("usb", &n.to_string()),
            PlaceKind::Network => place("network", ""),
            PlaceKind::Home => place("home", ""),
            PlaceKind::Drive(name) => name.clone(),
            PlaceKind::Root => place("root", ""),
            PlaceKind::Icons => place("icons", ""),
            PlaceKind::SystemLogos => place("logos", ""),
        },
        RowKind::HostPicker => place("device", ""),
        RowKind::IconFolder(id) => labels
            .invoke_icon_folder(SharedString::from(*id))
            .to_string(),
        RowKind::Icon(_) => String::new(),
        RowKind::More(n) => labels
            .invoke_more_not_shown(i32::try_from(*n).unwrap_or(i32::MAX))
            .to_string(),
        RowKind::PickFolder => labels
            .invoke_menu(
                SharedString::from(if mode == Mode::ImageOrFolder {
                    "file_use_folder"
                } else {
                    "file_add_folder"
                }),
                SharedString::new(),
            )
            .to_string(),
        RowKind::Folder | RowKind::File | RowKind::Logo(_) => row.name.clone(),
    }
}

/// The cover cache's key for an image file Core listed, sized for a grid
/// cell; `None` for a path under none of Core's roots.
fn core_image_key(roots: &[(String, String)], path: &str, art_size: u32) -> Option<MediaKey> {
    let (root, under) = rules::split_root(roots, path)?;
    let size = i32::try_from(art_size).unwrap_or(i32::MAX);
    Some(MediaKey::files_image(
        root,
        &under,
        art_size,
        zaparoo_app::covers::Fit::new(size, size),
    ))
}

/// The title of the folder on screen: a built-in folder by its name, any
/// other by its own.
fn dir_title(app: &App, dir: &str) -> String {
    let labels = app.global::<crate::Labels>();
    let place = |key: &str| {
        labels
            .invoke_place(SharedString::from(key), SharedString::new())
            .to_string()
    };
    if dir == icon_library::ICONS_ROOT {
        place("icons")
    } else if dir == icon_library::LOGOS_ROOT {
        place("logos")
    } else if let Some(id) = icon_library::folder_id(dir) {
        labels
            .invoke_icon_folder(SharedString::from(id))
            .to_string()
    } else {
        rules::base_name(dir).to_string()
    }
}

/// What a System logos tile's art is prepared to, in the user's logo
/// style, through the bounded logo cache the Hub paints from.
struct LogoArt<'a> {
    cache: &'a crate::system_logos::Logos,
    color: bool,
    bounds: zaparoo_app::logo_cache::Bounds,
}

impl LogoArt<'_> {
    fn key(&self, stem: &str) -> Option<crate::system_logos::Key> {
        let id = zaparoo_app::systems::logo_system_id(stem);
        self.cache.key(id, stem, self.color, self.bounds)
    }
}

/// What a browser tile gives its art: the games grid's tile, with its
/// caption below.
const TILE_ART: zaparoo_app::sizing::TileArt = zaparoo_app::sizing::TileArt {
    compact_padding: false,
    caption: true,
};

/// The bounds a logo tile's art is prepared to, as the Hub's: the whole
/// pixels of the art box where logos are painted one pixel for one, else
/// the cell the renderer fits it in.
fn logo_bounds(app: &App, geometry: &crate::games::Geometry) -> zaparoo_app::logo_cache::Bounds {
    let (width, height) = (geometry.fit.cell_width, geometry.fit.cell_height);
    if crate::system_logos::exact_art(app) {
        crate::system_logos::tile_bounds(app, width, height, 1.0, TILE_ART)
    } else {
        zaparoo_app::logo_cache::Bounds::new(width.max(1) as u32, height.max(1) as u32)
    }
}

/// What a grid cell needs from the caches: Core's images in
/// `Mode::CoreImages`, by their root, and the system logos.
struct Previews<'a> {
    media: &'a MediaCache,
    roots: &'a [(String, String)],
    logos: Option<LogoArt<'a>>,
}

fn show_stand_in(cell: &mut GridCell, stand_in: StandIn) {
    cell.glyph_key = stand_in.glyph().into();
    cell.stand_in = true;
}

fn cell_for(app: &App, row: &Row, mode: Mode, art_size: u32, previews: &Previews<'_>) -> GridCell {
    let mut cell = GridCell {
        name: SharedString::from(row_name(app, row, mode)),
        disabled: matches!(row.kind, RowKind::More(_)),
        ..Default::default()
    };
    match row.kind {
        // A list row has no art, so a Place names its path beside it and a
        // folder ends in a slash.
        RowKind::Place(_) => {
            cell.glyph_key = "icons/Folder".into();
            if mode.is_list() {
                cell.tags = SharedString::from(row.path.as_str());
            }
        }
        RowKind::PickFolder | RowKind::IconFolder(_) | RowKind::HostPicker => {
            cell.glyph_key = "icons/Folder".into();
        }
        RowKind::Folder => {
            cell.glyph_key = "icons/Folder".into();
            if mode.is_list() {
                cell.name = SharedString::from(format!("{}/", row.name));
            }
        }
        RowKind::File if mode == Mode::CoreImages => {
            // From Core through the cover cache, which asks for the page's
            // images and repaints as they land.
            let key = core_image_key(previews.roots, &row.path, art_size);
            match key.as_ref().and_then(|key| previews.media.get(key)) {
                Some(image) => {
                    cell.fetched = true;
                    cell.cover = slint::Image::from_rgba8(image.buffer);
                    cell.has_cover = true;
                }
                None if key.is_none_or(|key| previews.media.is_negative(&key)) => {
                    show_stand_in(&mut cell, StandIn::UnreadableImage);
                }
                None => {}
            }
        }
        RowKind::File if mode.previews() => {
            // Prepared off the event loop, so it lands like a cover: faded
            // in where the tile is on screen.
            cell.fetched = true;
            match crate::customization::path_image(&row.path, art_size) {
                Art::Ready(image) => {
                    cell.cover = image;
                    cell.has_cover = true;
                }
                // The file icon holds the preview's place until it lands.
                Art::Pending => show_stand_in(&mut cell, StandIn::File),
                Art::None => show_stand_in(&mut cell, StandIn::UnreadableImage),
            }
        }
        RowKind::File => show_stand_in(&mut cell, StandIn::File),
        RowKind::Icon(name) => cell.glyph_key = icon_library::glyph_key(name).into(),
        RowKind::Logo(ref stem) => {
            // Built in, so it cuts in as the Hub's logos do. A logo that
            // cannot be drawn leaves its caption alone.
            let pair = previews
                .logos
                .as_ref()
                .and_then(|art| art.key(stem))
                .and_then(|key| previews.logos.as_ref()?.cache.get(&key));
            if let Some(pair) = pair {
                (cell.cover, cell.cover_focus) = pair.images();
                cell.has_cover = true;
                cell.has_cover_focus = true;
                cell.cover_exact = true;
            }
        }
        RowKind::More(_) => {}
    }
    cell
}

/// Ask the logo cache for the System logos page on screen, and the pages
/// either side of it.
fn request_logos(model: &Model, art: &LogoArt<'_>, page: usize) {
    if model.dir.as_deref() != Some(icon_library::LOGOS_ROOT) {
        return;
    }
    let size = model.grid.page_size();
    let start = page * size;
    let key = |row: &Row| match &row.kind {
        RowKind::Logo(stem) => art.key(stem),
        _ => None,
    };
    let visible = model.rows.iter().skip(start).take(size).filter_map(key);
    let neighbors = [start.saturating_add(size), start.saturating_sub(size)]
        .into_iter()
        .filter(|first| *first != start)
        .flat_map(|first| model.rows.iter().skip(first).take(size))
        .filter_map(key);
    art.cache.request_window(visible, neighbors);
}

fn page_cells(
    app: &App,
    model: &Model,
    page: usize,
    art_size: u32,
    previews: &Previews<'_>,
) -> Vec<GridCell> {
    let size = model.grid.page_size();
    model
        .rows
        .iter()
        .skip(page * size)
        .take(size)
        .map(|row| cell_for(app, row, model.mode, art_size, previews))
        .collect()
}

/// The rail: the folder's letters with the current one, and the position.
fn publish_rail(view: &FileBrowserView<'_>, model: &Model) {
    let index = model.grid.current_index();
    let letters = &model.letters;
    let at = list_rules::letter_at(&letters.offsets, letters.leading, index);
    let labels: Vec<SharedString> = letters.labels.iter().map(SharedString::from).collect();
    let current = view.get_rail_letters();
    let same = slint::Model::row_count(&current) == labels.len()
        && labels
            .iter()
            .enumerate()
            .all(|(i, label)| slint::Model::row_data(&current, i).as_ref() == Some(label));
    view.set_rail_index(at.map_or(-1, |i| i32::try_from(i).unwrap_or(-1)));
    view.set_rail_letter(at.and_then(|i| labels.get(i).cloned()).unwrap_or_default());
    if !same {
        view.set_rail_letters(ModelRc::new(VecModel::from(labels)));
    }
    view.set_rail_fraction(list_rules::rail_fraction(index, model.rows.len()));
    // A folder's listing is whole: its total holds still.
    view.set_rail_visible(
        model.rapid.rail_visible && list_rules::rail_offered(Some(model.rows.len())),
    );
}

/// The images grid on the shared page-turn strip. While a page turns, the
/// destination goes to the incoming half of the strip and the page on show
/// stays as it was.
/// Ask the cover cache for the page's Core images, the ones it lacks.
fn request_core_images(media: &MediaCache, model: &Model, page: usize, art_size: u32) {
    if model.mode != Mode::CoreImages {
        return;
    }
    let size = model.grid.page_size();
    let keys: Vec<MediaKey> = model
        .rows
        .iter()
        .skip(page * size)
        .take(size)
        .filter(|row| row.kind == RowKind::File)
        .filter_map(|row| core_image_key(&model.core_roots, &row.path, art_size))
        .collect();
    if !keys.is_empty() {
        media.request_wanted(keys);
    }
}

fn publish_grid(ctx: &Ctx, app: &App, view: &FileBrowserView<'_>, model: &Model, logo_color: bool) {
    let media = &ctx.media;
    let current = model.grid.current_index();
    let focused = model.rows.get(current);
    let geometry = grid_geometry(app);
    let art_size = zaparoo_app::customization::artwork_size(
        geometry.fit.cell_width as f32,
        geometry.fit.cell_height as f32,
    );
    let page = model.grid.current_page();
    let start = page * model.grid.page_size();
    let previews = Previews {
        media,
        roots: &model.core_roots,
        logos: Some(LogoArt {
            cache: &ctx.logos,
            color: logo_color,
            bounds: logo_bounds(app, &geometry),
        }),
    };
    request_core_images(media, model, page, art_size);
    if let Some(art) = &previews.logos {
        request_logos(model, art, page);
    }
    let strip_sliding = model.page.sliding && !view.get_cached_transition();
    if strip_sliding {
        crate::view_model::publish_cells(
            &view.get_next_cells(),
            page_cells(app, model, page, art_size, &previews),
            |rows| view.set_next_cells(rows),
        );
    } else {
        let landed = crate::view_model::publish_cells(
            &view.get_cells(),
            page_cells(app, model, page, art_size, &previews),
            |rows| view.set_cells(rows),
        );
        let grid = crate::cover_fade::Grid {
            fit: &geometry.fit,
            insets: &geometry.insets,
            top: geometry.grid_y,
            columns: geometry.columns,
        };
        let selected = current.checked_sub(start);
        crate::cover_fade::request(app, &[crate::Screen::FileBrowser], &grid, &landed, selected);
        view.set_next_cells(ModelRc::new(VecModel::from(Vec::<GridCell>::new())));
    }
    view.set_selected_local(if strip_sliding {
        -1
    } else {
        i32::try_from(current.saturating_sub(start)).unwrap_or(0)
    });
    view.set_columns(geometry.columns);
    view.set_rows(geometry.rows);
    view.set_cell_width(geometry.fit.cell_width as f32);
    view.set_cell_height(geometry.fit.cell_height as f32);
    view.set_block_offset_x(geometry.fit.block_offset_x as f32);
    view.set_block_offset_y(geometry.fit.block_offset_y as f32);
    view.set_grid_y(geometry.grid_y as f32);
    view.set_grid_height(geometry.grid_height as f32);
    view.set_label_y(geometry.label_y as f32);
    view.set_label_height(geometry.label_height as f32);
    view.set_page(i32::try_from(page).unwrap_or(0));
    view.set_total_pages(i32::try_from(model.grid.total_page_count()).unwrap_or(1));
    view.set_has_pages_above(model.grid.has_pages_above());
    view.set_has_pages_below(model.grid.has_pages_below());
    view.set_label_name(SharedString::from(
        focused
            .map(|row| row_name(app, row, model.mode))
            .unwrap_or_default(),
    ));
    view.set_list_rows(ModelRc::new(VecModel::from(Vec::<GridCell>::new())));
}

pub(crate) fn render(ctx: &Ctx, app: &App) {
    let list_visible_rows = list_visible(ctx, app);
    let list_geometry = list_geometry(ctx, app);
    let mut shared = lock(&ctx.shared);
    let view = app.global::<FileBrowserView>();
    let shared_ref = &*shared;
    let model = &shared_ref.file_browser;
    view.set_mode(match model.mode {
        Mode::Plain | Mode::Folders => crate::FileBrowserMode::Plain,
        Mode::Images | Mode::ImageOrFolder | Mode::CoreImages => crate::FileBrowserMode::Images,
    });
    view.set_places(model.dir.is_none());
    view.set_title(SharedString::from(
        model
            .dir
            .as_deref()
            .map(|dir| dir_title(app, dir))
            .unwrap_or_default(),
    ));
    view.set_state(match model.fill {
        Fill::Ready => ContentState::Ready,
        Fill::Empty => ContentState::Empty,
        Fill::Error => ContentState::Error,
    });
    view.set_focus_ready(true);
    let current = model.grid.current_index();
    let count = model.rows.len();
    let focused = model.rows.get(current);
    view.set_focused_opens(matches!(
        focused.map(|row| &row.kind),
        Some(RowKind::Place(_) | RowKind::Folder | RowKind::IconFolder(_) | RowKind::HostPicker)
    ));
    view.set_focused_picks(matches!(
        focused.map(|row| &row.kind),
        Some(RowKind::File | RowKind::PickFolder | RowKind::Icon(_) | RowKind::Logo(_))
    ));
    view.set_has_menu(matches!(
        model.purpose,
        Some(Purpose::HubIcon(_) | Purpose::Background)
    ));
    view.set_count(i32::try_from(count).unwrap_or(i32::MAX));
    view.set_current_index(i32::try_from(current).unwrap_or(0));
    view.set_activate_pulse(model.activate_pulse);
    view.set_release_pulse(model.release_pulse);
    publish_rail(&view, model);

    if !model.mode.is_list() {
        let logo_color = shared_ref.persist.settings.system_logo_style == "color";
        publish_grid(ctx, app, &view, model, logo_color);
        return;
    }
    let visible = list_visible_rows;
    let paging = list_rules::list_paging(current, count, Some(count), true, visible, false);
    view.set_list_page(i32::try_from(paging.current_page).unwrap_or(0));
    view.set_list_total_pages(i32::try_from(paging.total_pages).unwrap_or(1));
    view.set_has_items_above(paging.has_items_above);
    view.set_has_items_below(paging.has_items_below);
    view.set_list_x(list_geometry.card_x as f32);
    view.set_list_y(list_geometry.card_y as f32);
    view.set_list_width(list_geometry.card_width as f32);
    view.set_list_height(list_geometry.card_height as f32);
    view.set_list_row_height(list_geometry.row_height as f32);
    view.set_label_y(list_geometry.card_y as f32 + list_geometry.card_height as f32);
    let top = crate::browse_motion::publish_list(
        &view,
        &shared_ref.input,
        current,
        count,
        visible,
        model.list_top,
        &model.rows,
        |row| {
            let previews = Previews {
                media: &ctx.media,
                roots: &model.core_roots,
                logos: None,
            };
            cell_for(app, row, Mode::Plain, 0, &previews)
        },
    );
    view.set_cells(ModelRc::new(VecModel::from(Vec::<GridCell>::new())));
    shared.file_browser.list_top = top;
}

/// Core images landed in the cover cache: repaint once if the deck cover
/// picker is on screen and one of them is on its page.
pub(crate) fn covers_landed(ctx: &Ctx, app: &App, keys: &[MediaKey]) {
    if app.global::<crate::Shell>().get_active_screen() != crate::Screen::FileBrowser {
        return;
    }
    let relevant = {
        let shared = lock(&ctx.shared);
        let model = &shared.file_browser;
        model.mode == Mode::CoreImages && keys.iter().any(MediaKey::is_files_image)
    };
    if relevant {
        render(ctx, app);
    }
}

/// System logos landed in their cache: repaint System logos unless its page
/// is turning.
pub(crate) fn logos_landed(ctx: &Ctx, app: &App) {
    let relevant = {
        let shared = lock(&ctx.shared);
        let model = &shared.file_browser;
        !model.page.sliding && model.dir.as_deref() == Some(icon_library::LOGOS_ROOT)
    };
    if relevant {
        render(ctx, app);
    }
}

/// Prepared previews landed while the browser is on screen.
pub(crate) fn images_landed(ctx: &Ctx, app: &App) {
    if !lock(&ctx.shared).file_browser.mode.is_list() {
        render(ctx, app);
    }
}

/// The browser's grid on the shared page turn.
pub(crate) struct FileBrowserScreen;

impl crate::page_motion::PagedScreen for FileBrowserScreen {
    type View<'a> = FileBrowserView<'a>;
    fn view(app: &App) -> FileBrowserView<'_> {
        app.global::<FileBrowserView>()
    }
    fn motion(shared: &mut Shared) -> &mut PageMotion {
        &mut shared.file_browser.page
    }
    fn render(ctx: &Ctx, app: &App) {
        render(ctx, app);
    }
    fn on_screen(app: &App) -> bool {
        app.global::<crate::Shell>().get_active_screen() == crate::Screen::FileBrowser
    }
    fn list_layout(app: &App) -> bool {
        app.global::<FileBrowserView>().get_mode() == crate::FileBrowserMode::Plain
    }
    /// A new folder replaces the rows a turn was showing.
    fn epoch(shared: &Shared) -> u64 {
        shared.file_browser.ticket
    }
}

pub(crate) fn interrupt_page(ctx: &Ctx, app: &App) {
    crate::page_motion::interrupt::<FileBrowserScreen>(ctx, app);
}

/// A held fast scroll: the rail comes up with it and lingers after it, as
/// on the games screens.
pub(crate) fn set_rapid(ctx: &Ctx, app: &App, active: bool) {
    let (changed, linger) = lock(&ctx.shared).file_browser.rapid.set(active);
    if let Some(seq) = linger {
        crate::browse_motion::linger_rail(
            ctx,
            app,
            seq,
            |shared| &mut shared.file_browser.rapid,
            |app| app.global::<FileBrowserView>().set_rail_visible(false),
        );
    }
    if changed {
        render(ctx, app);
    }
}

// ---------- Input ----------

/// A grid move or page turn, then the page's own turn if it changed.
fn grid_move(ctx: &Ctx, app: &App, d_col: i32, d_row: i32, page_delta: i32) {
    let (moved, from_page, to) = {
        let mut shared = lock(&ctx.shared);
        let model = &mut shared.file_browser;
        if model.page.sliding {
            return;
        }
        let from_page = model.grid.current_page();
        let moved = if page_delta != 0 {
            model.grid.page_by(page_delta)
        } else {
            model.grid.move_selection(d_col, d_row)
        };
        let grid = &model.grid;
        let to = (
            grid.current_page(),
            grid.page_direction().offset(),
            grid.current_index() - grid.current_page() * grid.page_size(),
        );
        (moved, from_page, to)
    };
    if !moved {
        return;
    }
    schedule_persist(ctx);
    let (to_page, direction, local) = to;
    if to_page == from_page {
        render(ctx, app);
    } else {
        crate::page_motion::turn::<FileBrowserScreen>(ctx, app, direction, local, true);
    }
}

/// A list move: a page step lands on the end before wrapping, and a held
/// one stops there.
fn list_move(ctx: &Ctx, app: &App, delta: i64) {
    let held = list_rules::is_page_move(delta) && crate::input::dispatching_repeat(ctx);
    let moved = {
        let mut shared = lock(&ctx.shared);
        let model = &mut shared.file_browser;
        let count = model.rows.len();
        match list_rules::linear_move(model.grid.current_index(), count, delta, false, held) {
            list_rules::LinearMove::To { index, .. } => {
                model.grid.set_current_index_immediate(index);
                true
            }
            list_rules::LinearMove::WrapToTail => {
                model
                    .grid
                    .set_current_index_immediate(count.saturating_sub(1));
                true
            }
            list_rules::LinearMove::FetchMore | list_rules::LinearMove::Stay { .. } => false,
        }
    };
    if moved {
        schedule_persist(ctx);
        render(ctx, app);
    }
}

/// A long hold's letter step: the next or previous letter of the folder.
/// False where there is no further letter, so the hold keeps paging.
fn letter_step(ctx: &Ctx, app: &App, forward: bool) -> bool {
    let target = {
        let shared = lock(&ctx.shared);
        let model = &shared.file_browser;
        let letters = &model.letters;
        let Some(bucket) = list_rules::letter_step(
            &letters.offsets,
            letters.leading,
            model.grid.current_index(),
            forward,
        ) else {
            return false;
        };
        letters.leading + letters.offsets[bucket] as usize
    };
    let (from_page, list) = {
        let mut shared = lock(&ctx.shared);
        let model = &mut shared.file_browser;
        let from_page = model.grid.current_page();
        model.grid.set_current_index_immediate(target);
        (from_page, model.mode.is_list())
    };
    schedule_persist(ctx);
    let (to_page, local) = {
        let shared = lock(&ctx.shared);
        let grid = &shared.file_browser.grid;
        (
            grid.current_page(),
            grid.current_index() - grid.current_page() * grid.page_size(),
        )
    };
    if !list && to_page != from_page {
        let direction = if to_page > from_page { 1 } else { -1 };
        crate::page_motion::turn::<FileBrowserScreen>(ctx, app, direction, local, true);
    } else {
        render(ctx, app);
    }
    true
}

/// A held page flip stops at the folder's ends, as on the games screens: a
/// tapped one wraps, but a held one wrapping sends the user away from the
/// end they were heading for.
fn at_rapid_edge(ctx: &Ctx, dir: i64) -> bool {
    let shared = lock(&ctx.shared);
    let grid = &shared.file_browser.grid;
    if dir < 0 {
        grid.current_page() == 0
    } else {
        grid.current_page() + 1 >= grid.total_page_count()
    }
}

/// Leave for the screen that opened the browser: the Hub, on the tile it
/// was opened for.
fn leave(ctx: &Ctx, app: &App) {
    let purpose = close(ctx);
    show_opener(ctx, app, purpose);
}

/// Drop what the browser holds; the saved screen is the Hub from here.
fn close(ctx: &Ctx) -> Option<Purpose> {
    flush_persist(ctx);
    let purpose = {
        let mut shared = lock(&ctx.shared);
        shared.file_browser.task.cancel();
        shared.file_browser.page.expire();
        let restored = shared
            .file_browser
            .purpose
            .as_ref()
            .is_none_or(Purpose::restored);
        if restored {
            shared.persist.active_screen = crate::Screen::Hub.token().to_string();
            shared.persist.file_browser = FileBrowserState::default();
        }
        shared.file_browser.rows.clear();
        shared.file_browser.purpose.take()
    };
    crate::router::save_persist(&ctx.shared);
    purpose
}

fn show_opener(ctx: &Ctx, app: &App, purpose: Option<Purpose>) {
    match purpose {
        Some(Purpose::HubIcon(target)) => crate::hub::return_to_tile(ctx, app, &target),
        Some(Purpose::DeckCover(_, crate::Screen::Decks)) => {
            crate::decks::return_to_decks(ctx, app);
        }
        Some(Purpose::DeckCover(_, crate::Screen::Deck)) => {
            crate::games::enter_deck(ctx, app, crate::navigation::EntryMode::Restore);
        }
        Some(purpose @ (Purpose::Background | Purpose::HeaderLogo)) => {
            let row = {
                let mut shared = lock(&ctx.shared);
                shared.persist.active_screen = "settings".to_string();
                if purpose == Purpose::HeaderLogo {
                    "headerLogoImage"
                } else if shared.persist.settings.background_image.is_empty() {
                    // No image: its row is gone, the picker stays.
                    "backgroundSource"
                } else {
                    "backgroundImage"
                }
            };
            crate::router::save_persist(&ctx.shared);
            crate::settings::show_return(ctx, app, crate::SettingsPage::Appearance, row);
        }
        Some(Purpose::GameImage(kind)) => {
            crate::game_edit::come_back(ctx, app, Field::Image(kind), None);
        }
        Some(Purpose::HubFolder(_) | Purpose::DeckCover(..)) | None => {
            crate::router::return_to_hub(ctx, app);
        }
    }
}

/// The host's own picker set the icon of the tile the browser is open for:
/// leave for the Hub as a pick in the browser does. False when the browser
/// is not on screen for that tile.
#[cfg(feature = "hosted")]
pub(crate) fn host_picked(ctx: &Ctx, app: &App, target: &HubTarget) -> bool {
    let open = app.global::<crate::Shell>().get_active_screen() == crate::Screen::FileBrowser
        && matches!(
            &lock(&ctx.shared).file_browser.purpose,
            Some(Purpose::HubIcon(open)) if open == target
        );
    if open {
        crate::router::forget_menu_return(ctx);
        leave(ctx, app);
    }
    open
}

/// The deck cover a picked image sets: its root's id and its path under
/// it, as `files.browse` named them. `None` for a path under no root.
fn browse_cover(
    roots: &[(String, String)],
    path: &str,
) -> Option<zaparoo_core::collections::DeckCover> {
    rules::split_root(roots, path).map(|(root, under)| {
        zaparoo_core::collections::DeckCover::Browse {
            root: root.to_string(),
            path: under,
        }
    })
}

fn pick(ctx: &Ctx, app: &App, row: &Row) {
    let path = row.path.as_str();
    let purpose = lock(&ctx.shared).file_browser.purpose.clone();
    match purpose {
        Some(Purpose::HubIcon(target)) => {
            // A built-in icon or logo is stored as its `icon:` or `system:`
            // value, never as the browser's path to it.
            let icon = icon_library::value_for_path(path).unwrap_or_else(|| path.to_string());
            crate::hub::set_tile_icon(ctx, app, &target, &icon);
        }
        Some(Purpose::HubFolder(target)) => {
            // The Hub takes the new tile and arms it for Move once it is
            // back on screen; leaving first keeps that order.
            crate::router::forget_menu_return(ctx);
            leave(ctx, app);
            if row.kind == RowKind::File {
                crate::hub::add_picked_file(
                    ctx,
                    app,
                    target.hub_index,
                    path,
                    &row.script,
                    &row.name,
                );
            } else {
                crate::hub::add_live_folder(ctx, app, target.hub_index, path);
            }
            return;
        }
        Some(Purpose::Background) => crate::settings::set_background_image(ctx, app, path),
        Some(Purpose::HeaderLogo) => crate::settings::set_header_logo_image(ctx, app, path),
        Some(Purpose::DeckCover(deck_id, _)) => {
            let cover = browse_cover(&lock(&ctx.shared).file_browser.core_roots, path);
            if let Some(cover) = cover {
                crate::decks::set_cover(ctx, app, &deck_id, cover);
            } else {
                tracing::warn!(
                    path,
                    "file browser: the image is under none of Core's roots"
                );
            }
        }
        Some(Purpose::GameImage(kind)) => {
            let image = {
                let shared = lock(&ctx.shared);
                rules::split_root(&shared.file_browser.core_roots, path)
                    .map(|(root, under)| (root.to_string(), under))
            };
            leave(ctx, app);
            if let Some((root, under)) = image {
                let change = crate::game_edit::Change::Image(kind, root, under);
                crate::game_edit::commit(ctx, app, change);
            }
            return;
        }
        None => {}
    }
    crate::router::forget_menu_return(ctx);
    leave(ctx, app);
}

fn back(ctx: &Ctx, app: &App) {
    flush_persist(ctx);
    let (dir, places) = {
        let shared = lock(&ctx.shared);
        (
            shared.file_browser.dir.clone(),
            shared.file_browser.places.clone(),
        )
    };
    let Some(dir) = dir else {
        let purpose = lock(&ctx.shared).file_browser.purpose.clone();
        if matches!(purpose, Some(Purpose::HubFolder(_))) {
            // Back onto Add item's own row, not the Hub under it.
            close(ctx);
            crate::hub_items::enter(ctx, app, crate::navigation::EntryMode::Restore);
            return;
        }
        leave(ctx, app);
        if matches!(purpose, Some(Purpose::Background | Purpose::HeaderLogo)) {
            // `leave` has already gone back to Settings.
        } else {
            crate::router::return_to_menu(ctx, app, zaparoo_app::options_menu::Opens::IconBrowser);
        }
        return;
    };
    let root = rules::place_for(&places, &dir).map_or("/", |place| place.path.as_str());
    match rules::up(&dir, root) {
        Up::Folder(parent) => fill(ctx, app, Some(parent), Seat::Path(dir)),
        Up::Places => {
            let place = rules::place_for(&places, &dir)
                .map(|place| place.path.clone())
                .unwrap_or_default();
            fill(ctx, app, None, Seat::Path(place));
        }
    }
}

/// Accept on the focused entry. The grid's tile is pushed by the router's
/// press cue before this runs; a list row flashes as a games row does.
fn accept(ctx: &Ctx, app: &App) {
    let (row, seq, list) = {
        let mut shared = lock(&ctx.shared);
        let model = &mut shared.file_browser;
        let Some(row) = model.rows.get(model.grid.current_index()).cloned() else {
            return;
        };
        if matches!(row.kind, RowKind::More(_)) {
            return;
        }
        model.press_seq += 1;
        let list = model.mode.is_list();
        if list {
            model.activate_pulse += 1;
        }
        (row, model.press_seq, list)
    };
    flush_persist(ctx);
    if list {
        render(ctx, app);
        let ctx2 = ctx.clone();
        let weak = app.as_weak();
        slint::Timer::single_shot(
            std::time::Duration::from_millis(crate::games::press_duration(app)),
            move || {
                {
                    let mut shared = lock(&ctx2.shared);
                    if shared.file_browser.press_seq != seq {
                        return;
                    }
                    shared.file_browser.release_pulse += 1;
                }
                if let Some(app) = weak.upgrade() {
                    if app.global::<crate::Shell>().get_active_screen()
                        == crate::Screen::FileBrowser
                    {
                        render(&ctx2, &app);
                    }
                }
            },
        );
    }
    match row.kind {
        RowKind::Place(_) | RowKind::Folder | RowKind::IconFolder(_) => {
            fill(ctx, app, Some(row.path), Seat::First);
        }
        RowKind::File | RowKind::PickFolder | RowKind::Icon(_) | RowKind::Logo(_) => {
            pick(ctx, app, &row);
        }
        RowKind::HostPicker => {
            let purpose = lock(&ctx.shared).file_browser.purpose.clone();
            if let Some(Purpose::HubIcon(target)) = purpose {
                crate::image_picker::request(ctx, app, target);
            }
        }
        RowKind::More(_) => {}
    }
}

fn open_menu(ctx: &Ctx, app: &App) {
    let purpose = lock(&ctx.shared).file_browser.purpose.clone();
    let entries = match purpose {
        Some(Purpose::HubIcon(_)) => vec![crate::router::menu_row("file_default_icon")],
        Some(Purpose::Background) => vec![crate::router::menu_row("file_no_background")],
        Some(
            Purpose::HubFolder(_)
            | Purpose::DeckCover(..)
            | Purpose::HeaderLogo
            | Purpose::GameImage(_),
        )
        | None => return,
    };
    crate::router::present_file_browser_menu(ctx, app, entries);
}

/// A row of the browser's Menu list.
pub(crate) fn menu_accept(ctx: &Ctx, app: &App, id: &str) {
    if id == "file_no_background" {
        crate::settings::set_background_image(ctx, app, "");
        crate::router::forget_menu_return(ctx);
        leave(ctx, app);
        return;
    }
    if id == "file_default_icon" {
        let purpose = lock(&ctx.shared).file_browser.purpose.clone();
        if let Some(Purpose::HubIcon(target)) = purpose {
            crate::hub::set_tile_icon(ctx, app, &target, "");
        }
        crate::router::forget_menu_return(ctx);
        leave(ctx, app);
    }
}

/// The browser's input, with the games screens' navigation: single steps,
/// a long hold paging and then stepping a letter at a time, and held page
/// flips that stop at the ends.
pub fn handle_action(ctx: &Ctx, app: &App, action: &str) {
    interrupt_page(ctx, app);
    let (list, ready) = {
        let shared = lock(&ctx.shared);
        let model = &shared.file_browser;
        (model.mode.is_list(), model.fill == Fill::Ready)
    };
    let list_page = i64::try_from(list_visible(ctx, app)).unwrap_or(10);
    match action {
        actions::LEFT | actions::RIGHT if ready => {
            let dir: i64 = if action == actions::LEFT { -1 } else { 1 };
            if list {
                list_move(ctx, app, dir * list_page);
            } else {
                grid_move(ctx, app, dir as i32, 0, 0);
            }
        }
        actions::UP | actions::DOWN if ready => {
            let dir: i64 = if action == actions::UP { -1 } else { 1 };
            if crate::input::letter_step(ctx) && letter_step(ctx, app, dir > 0) {
                return;
            }
            if crate::input::rapid_page(ctx) {
                if list {
                    list_move(ctx, app, dir * list_page);
                } else if !at_rapid_edge(ctx, dir) {
                    grid_move(ctx, app, 0, 0, dir as i32);
                }
                return;
            }
            if list {
                list_move(ctx, app, dir);
            } else {
                grid_move(ctx, app, 0, dir as i32, 0);
            }
        }
        actions::PAGE_PREV | actions::PAGE_NEXT if ready => {
            let dir: i64 = if action == actions::PAGE_PREV { -1 } else { 1 };
            if crate::input::letter_step(ctx) && letter_step(ctx, app, dir > 0) {
                return;
            }
            if list {
                list_move(ctx, app, dir * list_page);
            } else if !(crate::input::dispatching_repeat(ctx) && at_rapid_edge(ctx, dir)) {
                grid_move(ctx, app, 0, 0, dir as i32);
            }
        }
        actions::ACCEPT => accept(ctx, app),
        actions::PAGE_MENU => open_menu(ctx, app),
        actions::CANCEL => back(ctx, app),
        _ => {}
    }
}

impl Shared {
    /// A page turn is in flight on the browser, for route tests.
    #[cfg(all(test, feature = "mister"))]
    pub(crate) fn file_browser_sliding(&self) -> bool {
        self.file_browser.page.sliding
    }

    /// The browser's mode, for route tests.
    #[cfg(all(test, feature = "mister"))]
    pub(crate) fn file_browser_mode(&self) -> Mode {
        self.file_browser.mode
    }

    /// The paths of the rows on screen, for route tests.
    #[cfg(all(test, feature = "mister"))]
    pub(crate) fn file_browser_row_paths(&self) -> Vec<String> {
        self.file_browser
            .rows
            .iter()
            .map(|row| row.path.clone())
            .collect()
    }

    /// A fill started, as a folder read would, for route tests.
    #[cfg(all(test, feature = "mister"))]
    pub(crate) fn file_browser_bump_ticket(&mut self) {
        self.file_browser.ticket = self.file_browser.ticket.wrapping_add(1);
    }
}

/// Core's answer a route test cannot fetch on its undriven runtime: land
/// `roots` and, for a folder, its `page` (`None` as a failed read) as the
/// pending fill would.
#[cfg(all(test, feature = "mister"))]
pub(crate) fn land_core_now(
    ctx: &Ctx,
    app: &App,
    roots: &MediaBrowseResult,
    folder: Option<(&str, Option<&MediaBrowseResult>)>,
    select: &str,
) {
    let ticket = lock(&ctx.shared).file_browser.ticket;
    let places = core_places(roots);
    let landing = match folder {
        None => places_landing(places),
        Some((dir, Some(page))) => core_folder(places, dir.to_string(), std::slice::from_ref(page)),
        Some((dir, None)) => error_landing(places, Some(dir.to_string())),
    };
    land(ctx, app, ticket, landing, &Seat::Path(select.to_string()));
}

/// Core's image answers a route test cannot fetch: land `roots` and, for a
/// folder, its `page` (`None` as a failed read) as the pending fill would.
#[cfg(all(test, feature = "mister"))]
pub(crate) fn land_core_images_now(
    ctx: &Ctx,
    app: &App,
    roots: &FilesBrowseResult,
    folder: Option<(&str, Option<&FilesBrowseResult>)>,
    select: &str,
) {
    let ticket = lock(&ctx.shared).file_browser.ticket;
    let (core_roots, places) = core_image_roots(roots);
    let landing = match folder {
        None => with_core_roots(places_landing(places), core_roots),
        Some((dir, Some(page))) => core_image_folder(
            core_roots,
            places,
            dir.to_string(),
            std::slice::from_ref(page),
        ),
        Some((dir, None)) => {
            with_core_roots(error_landing(places, Some(dir.to_string())), core_roots)
        }
    };
    land(ctx, app, ticket, landing, &Seat::Path(select.to_string()));
}

/// The folder read a route test cannot run on its undriven runtime: read
/// `dir` now and land it as the pending fill would.
#[cfg(all(test, feature = "mister"))]
pub(crate) fn land_now(ctx: &Ctx, app: &App, dir: Option<&str>, select: &str) {
    let (ticket, env) = {
        let shared = lock(&ctx.shared);
        let env = Env {
            platform: platform(ctx),
            custom_dir: crate::customization::root().to_string_lossy().into_owned(),
            mode: shared.file_browser.mode,
            library: shared.file_browser.library.clone(),
        };
        (shared.file_browser.ticket, env)
    };
    let landing = read(&env, dir.map(str::to_string));
    land(ctx, app, ticket, landing, &Seat::Path(select.to_string()));
}

/// The scene changed size: refit the grid and repaint.
pub(crate) fn relayout(ctx: &Ctx, app: &App) {
    if app.global::<crate::Shell>().get_active_screen() == crate::Screen::FileBrowser {
        shape(ctx, app);
        render(ctx, app);
    }
}

fn pointer_allowed(ctx: &Ctx, app: &App) -> bool {
    let shell = app.global::<crate::Shell>();
    shell.get_active_screen() == crate::Screen::FileBrowser
        && !shell.get_transitioning()
        && !crate::input::modal_open(app)
        && lock(&ctx.shared).persist.settings.mouse_enabled
}

/// Move focus to the visible entry `local`; false when there is none.
fn point_at(ctx: &Ctx, app: &App, local: i32) -> bool {
    let Ok(local) = usize::try_from(local) else {
        return false;
    };
    // The list reports rows from the start of its published window, which
    // runs a page ahead of the rows on screen, as the games lists do.
    let list_base =
        usize::try_from(app.global::<FileBrowserView>().get_list_view_top()).unwrap_or(0);
    let mut shared = lock(&ctx.shared);
    let model = &mut shared.file_browser;
    let first = if model.mode.previews() {
        model.grid.current_page() * model.grid.page_size()
    } else {
        list_base
    };
    let index = first + local;
    if index >= model.rows.len() {
        return false;
    }
    model.grid.set_current_index_immediate(index);
    true
}

/// Wire the view's pointer callbacks.
pub fn bind(ctx: &Ctx, app: &App) {
    let input = app.global::<FileBrowserInput>();
    {
        let ctx = ctx.clone();
        let weak = app.as_weak();
        input.on_hovered(move |local| {
            let Some(app) = weak.upgrade() else {
                return;
            };
            if pointer_allowed(&ctx, &app) && point_at(&ctx, &app, local) {
                render(&ctx, &app);
            }
        });
    }
    {
        let ctx = ctx.clone();
        let weak = app.as_weak();
        input.on_clicked(move |local| {
            let Some(app) = weak.upgrade() else {
                return;
            };
            if pointer_allowed(&ctx, &app) && point_at(&ctx, &app, local) {
                render(&ctx, &app);
                // Through the router, so a click gets the press cue too.
                crate::router::handle_action(&ctx, &app, actions::ACCEPT);
            }
        });
    }
    let page = |ctx: Ctx, weak: slint::Weak<App>| {
        move |delta: i32| {
            let Some(app) = weak.upgrade() else {
                return;
            };
            if !pointer_allowed(&ctx, &app) {
                return;
            }
            let action = if delta > 0 {
                actions::PAGE_NEXT
            } else {
                actions::PAGE_PREV
            };
            handle_action(&ctx, &app, action);
        }
    };
    {
        let ctx = ctx.clone();
        let weak = app.as_weak();
        input.on_panned(move |top, shown| {
            let Some(app) = weak.upgrade() else {
                return;
            };
            if !pointer_allowed(&ctx, &app) {
                return;
            }
            crate::browse_motion::pan(
                &ctx,
                &app.global::<FileBrowserView>(),
                top,
                shown,
                |index| {
                    let current = lock(&ctx.shared).file_browser.grid.current_index();
                    let delta = index as i64 - current as i64;
                    if delta == 0 {
                        schedule_persist(&ctx);
                        render(&ctx, &app);
                    } else {
                        list_move(&ctx, &app, delta);
                    }
                },
            );
        });
    }
    input.on_wheel(paging(ctx, app, page(ctx.clone(), app.as_weak())));
    input.on_page_requested(paging(ctx, app, page(ctx.clone(), app.as_weak())));
}

#[cfg(test)]
#[allow(
    clippy::expect_used,
    reason = "tests should fail fast on a filesystem they just set up"
)]
mod tests {
    use super::*;

    fn library(host_picker: bool) -> Library {
        Library {
            on: true,
            host_picker,
            no_disk: true,
            logos: vec![
                ("ThreeDO".to_string(), "3DO".to_string()),
                ("SNES".to_string(), "Super Nintendo".to_string()),
            ]
            .into(),
        }
    }

    #[test]
    fn change_icon_lists_the_built_in_set_ahead_of_the_host_picker() {
        let places = rules::library_places();
        let kinds: Vec<RowKind> = library_place_rows(&places, &library(true))
            .into_iter()
            .map(|row| row.kind)
            .collect();
        assert_eq!(
            kinds,
            [
                RowKind::Place(PlaceKind::Icons),
                RowKind::Place(PlaceKind::SystemLogos),
                RowKind::HostPicker
            ]
        );
        assert_eq!(library_place_rows(&places, &library(false)).len(), 2);
    }

    #[test]
    fn built_in_folders_list_without_the_disk() {
        let lib = library(false);
        let icons = library_folder(Vec::new(), "icons:".into(), &lib);
        assert_eq!(icons.rows.len(), icon_library::folders().len());
        assert_eq!(icons.rows[0].kind, RowKind::IconFolder("play"));
        assert_eq!(icons.rows[0].path, "icons:/play");

        let play = library_folder(Vec::new(), "icons:/play".into(), &lib);
        assert_eq!(play.fill, Fill::Ready);
        assert_eq!(play.rows[0].kind, RowKind::Icon("gamepad"));
        assert_eq!(
            icon_library::value_for_path(&play.rows[0].path).as_deref(),
            Some("icon:gamepad")
        );

        let logos = library_folder(Vec::new(), "logos:".into(), &lib);
        assert_eq!(logos.rows[1].kind, RowKind::Logo("SNES".into()));
        assert_eq!(logos.rows[1].name, "Super Nintendo");
        assert_eq!(logos.letters.labels, ["0-9", "S"]);
        assert_eq!(
            icon_library::value_for_path(&logos.rows[1].path).as_deref(),
            Some("system:SNES")
        );

        let gone = library_folder(Vec::new(), "icons:/gone".into(), &lib);
        assert_eq!(gone.fill, Fill::Error);
        assert!(lib.lists("icons:/play") && !lib.lists("icons:/gone"));
        assert!(!lib.lists("/"), "a hosted icon browse reads no disk");
        assert!(!Library::default().lists("icons:"));
    }

    /// A scratch folder for one test, removed on the way out.
    struct Scratch(std::path::PathBuf);

    impl Scratch {
        fn new(name: &str) -> Self {
            let path =
                std::env::temp_dir().join(format!("zaparoo-browser-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&path);
            std::fs::create_dir_all(&path).expect("scratch dir");
            Self(path)
        }

        fn path(&self) -> String {
            self.0.to_string_lossy().into_owned()
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn a_picked_core_image_sets_a_browse_cover_by_its_root() {
        use zaparoo_core::collections::DeckCover;
        let roots = vec![
            ("r1".to_string(), "/media/fat".to_string()),
            ("r2".to_string(), "/media/fat/zaparoo/images".to_string()),
        ];
        assert_eq!(
            browse_cover(&roots, "/media/fat/zaparoo/images/decks/a.png"),
            Some(DeckCover::Browse {
                root: "r2".into(),
                path: "decks/a.png".into(),
            })
        );
        assert_eq!(
            browse_cover(&roots, "/media/fat/covers/b.jpg"),
            Some(DeckCover::Browse {
                root: "r1".into(),
                path: "covers/b.jpg".into(),
            })
        );
        assert_eq!(browse_cover(&roots, "/elsewhere/c.png"), None);
    }

    #[test]
    fn a_folder_lists_its_images_folders_first() {
        let dir = Scratch::new("images");
        std::fs::create_dir(dir.0.join("art")).expect("dir");
        std::fs::write(dir.0.join("b.png"), b"x").expect("file");
        std::fs::write(dir.0.join("notes.txt"), b"x").expect("file");
        std::fs::write(dir.0.join(".hidden.png"), b"x").expect("file");
        let path = dir.path();
        let (rows, _, fill) = read_folder(&path, Mode::Images).expect("read");
        assert_eq!(fill, Fill::Ready);
        let names: Vec<&str> = rows.iter().map(|row| row.name.as_str()).collect();
        assert_eq!(names, ["art", "b.png"]);
        assert_eq!(rows[0].kind, RowKind::Folder);
        assert_eq!(rows[1].path, rules::join(&path, "b.png"));
        let (plain, _, _) = read_folder(&path, Mode::Plain).expect("read");
        assert_eq!(plain.len(), 3);
        assert!(read_folder("/nonexistent-zaparoo-dir", Mode::Plain).is_err());
    }

    #[test]
    fn an_empty_folder_reads_as_empty() {
        let dir = Scratch::new("empty");
        let (rows, _, fill) = read_folder(&dir.path(), Mode::Images).expect("read");
        assert!(rows.is_empty());
        assert_eq!(fill, Fill::Empty);
    }

    #[test]
    fn places_read_as_rows_that_open_their_path() {
        let rows = place_rows(&[Place {
            kind: PlaceKind::Root,
            path: "/".into(),
        }]);
        assert_eq!(rows[0].kind, RowKind::Place(PlaceKind::Root));
        assert_eq!(rows[0].path, "/");
    }

    fn entry(kind: &str, path: &str, script: &str) -> zaparoo_core::media_types::BrowseEntry {
        zaparoo_core::media_types::BrowseEntry {
            name: rules::base_name(path).to_string(),
            path: path.into(),
            entry_type: kind.into(),
            zap_script: script.into(),
            ..Default::default()
        }
    }

    #[test]
    fn a_core_read_starts_on_the_sd_card_only_when_core_lists_it() {
        let roots = MediaBrowseResult {
            entries: vec![
                entry("root", "/media/usb0", ""),
                entry("directory", "/media/usb0/x", ""),
            ],
            ..Default::default()
        };
        let places = core_places(&roots);
        assert_eq!(places.len(), 1, "only roots");
        assert_eq!(places[0].kind, PlaceKind::Usb(0));
        assert_eq!(core_target(CoreDir::Start, &places), None);
        let fat = vec![rules::core_place("/media/fat", "fat")];
        assert_eq!(
            core_target(CoreDir::Start, &fat),
            Some(("/media/fat".into(), false))
        );
        assert_eq!(
            core_target(CoreDir::Restore("/media/fat/a".into()), &fat),
            Some(("/media/fat/a".into(), true))
        );
        assert_eq!(core_target(CoreDir::Places, &fat), None);
    }

    #[test]
    fn a_core_folder_lists_its_folders_then_launchable_files_and_counts_the_rest() {
        let page = MediaBrowseResult {
            entries: vec![
                entry("directory", "/media/fat/_Arcade", ""),
                entry("media", "/media/fat/menu", "**launch:/media/fat/menu.rbf"),
                entry("media", "/media/fat/broken", ""),
            ],
            total_files: 5,
            total_dirs: Some(1),
            ..Default::default()
        };
        let landing = core_folder(Vec::new(), "/media/fat".into(), &[page]);
        let kinds: Vec<RowKind> = landing.rows.iter().map(|row| row.kind.clone()).collect();
        assert_eq!(
            kinds,
            [
                RowKind::PickFolder,
                RowKind::Folder,
                RowKind::File,
                RowKind::More(4)
            ]
        );
        assert_eq!(landing.rows[2].script, "**launch:/media/fat/menu.rbf");
        assert_eq!(landing.letters.leading, 2, "the pick row and the folder");
        assert_eq!(landing.fill, Fill::Ready);
    }
}
