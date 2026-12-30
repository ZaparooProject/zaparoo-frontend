// Zaparoo Frontend
// Copyright (c) 2026 Wizzo Pty Ltd and the Zaparoo Project contributors.
// SPDX-License-Identifier: LicenseRef-PolyForm-Noncommercial-1.0.0

//! The setup page of a device whose host owns its folders and apps: what
//! each row says, what it wants the user to do, and which emulator to
//! suggest for a system that has games and nothing to play them.
//!
//! The page opens by itself on a device with no folder and no games, and
//! stays in Settings as the one place that says what is wrong.

use std::collections::BTreeMap;

/// How a row stands. `Attention` is the only one that is a problem.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Tone {
    /// Something to do that nothing is waiting on.
    #[default]
    Todo,
    /// Left out by choice; nothing is wrong.
    Optional,
    Ready,
    /// A job is running for it.
    Busy,
    /// It worked, or should, and does not.
    Attention,
    /// It has to wait for another row.
    Waiting,
}

/// One folder the user gave the host. `id` is the host's own number for it;
/// no path or platform handle comes with it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Folder {
    pub id: u32,
    pub name: String,
    /// It can be opened right now: false with its card out.
    pub readable: bool,
}

/// What the Game folder row says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FolderStatus {
    /// Nothing chosen yet.
    None,
    /// The host has not said yet.
    Unknown,
    /// The host held a folder, or games came from one, and it is gone
    /// without the user having removed it.
    Lost,
    /// This one cannot be opened.
    Unreadable(String),
    /// The library is being read; percent done, when Core knows it.
    Scanning(Option<u8>),
    /// One folder, by name.
    One(String),
    Many(usize),
}

/// What `folder_status` goes by.
#[derive(Debug, Clone, Copy, Default)]
pub struct FolderFacts<'a> {
    /// `None` until the host has said what it holds.
    pub folders: Option<&'a [Folder]>,
    /// Games that came out of folders.
    pub games: u32,
    /// An index run is going, and how far it is when Core knows.
    pub scanning: Option<Option<u8>>,
    /// The user gave folders back and their games have yet to go.
    pub given_back: bool,
    /// The host lost a folder the user did not remove.
    pub revoked: bool,
}

pub fn folder_status(facts: &FolderFacts<'_>) -> FolderStatus {
    let Some(folders) = facts.folders else {
        return FolderStatus::Unknown;
    };
    if let Some(folder) = folders.iter().find(|folder| !folder.readable) {
        return FolderStatus::Unreadable(folder.name.clone());
    }
    if facts.revoked {
        return FolderStatus::Lost;
    }
    match (folders, facts.scanning) {
        ([], Some(percent)) if facts.games > 0 => FolderStatus::Scanning(percent),
        ([], None) if facts.games > 0 && !facts.given_back => FolderStatus::Lost,
        ([], _) => FolderStatus::None,
        (_, Some(percent)) => FolderStatus::Scanning(percent),
        ([only], None) => FolderStatus::One(only.name.clone()),
        (many, None) => FolderStatus::Many(many.len()),
    }
}

impl FolderStatus {
    pub fn tone(&self) -> Tone {
        match self {
            Self::Unknown => Tone::Waiting,
            Self::None => Tone::Todo,
            Self::Lost | Self::Unreadable(_) => Tone::Attention,
            Self::Scanning(_) => Tone::Busy,
            Self::One(_) | Self::Many(_) => Tone::Ready,
        }
    }
}

/// Percent of a job done, when its total is known.
pub fn percent(step: i32, total: i32) -> Option<u8> {
    if total <= 0 {
        return None;
    }
    u8::try_from((i64::from(step.clamp(0, total)) * 100) / i64::from(total)).ok()
}

/// One launcher as Core lists it.
#[derive(Debug, Clone, Copy)]
pub struct Launcher<'a> {
    pub system_id: &'a str,
    /// The app it starts; Core names it as the launcher's first group.
    pub app: &'a str,
    pub available: bool,
    /// `None` is "installed, not checked any further", `Some(false)` "not
    /// there": the app, or the one core of it this launcher needs.
    pub detected: Option<bool>,
    /// The official page to get the app from. Only an app the user installs
    /// has one, which is what makes it an emulator here.
    pub download_url: Option<&'a str>,
}

impl Launcher<'_> {
    fn installed(&self) -> bool {
        self.available || self.detected != Some(false)
    }

    /// Whether a game would start with it, as far as anyone has checked.
    fn plays(&self) -> bool {
        self.available && self.detected != Some(false)
    }
}

/// How an installed app stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppState {
    Ready,
    /// It has cores nobody has looked for yet.
    NeedsScan,
    /// It is installed and not ready to start games: its own first run, or
    /// its storage access.
    NeedsSetup,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct App {
    pub name: String,
    pub state: AppState,
    /// Systems with games that it plays.
    pub systems: Vec<String>,
}

/// What would let a system's games start.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Fix {
    /// The app is installed, without the part this system needs.
    AddCore {
        app: String,
    },
    Install {
        app: String,
        url: String,
    },
}

/// A system with games and nothing that plays them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Missing {
    pub system: String,
    pub games: u32,
    pub fix: Fix,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Emulators {
    pub apps: Vec<App>,
    pub missing: Vec<Missing>,
}

/// One system of the library.
#[derive(Debug, Clone, Copy)]
pub struct System<'a> {
    pub id: &'a str,
    pub name: &'a str,
    pub games: u32,
}

/// Systems Core fills without a game folder, or with things that are not
/// games: installed apps and music.
pub const NOT_GAMES: [&str; 3] = ["Android", "Application", "Audio"];

/// Games that came out of the user's folders.
pub fn folder_games(systems: &[System<'_>]) -> u32 {
    systems
        .iter()
        .filter(|s| !NOT_GAMES.contains(&s.id))
        .fold(0, |sum, s| sum.saturating_add(s.games))
}

/// Which apps are installed and which systems are left without one. A
/// system Core lists no emulator for is left out: there is nothing to
/// suggest, and what plays it (Core's own music, an Android app) needs none.
pub fn emulators(launchers: &[Launcher<'_>], systems: &[System<'_>]) -> Emulators {
    let known: Vec<&Launcher<'_>> = launchers
        .iter()
        .filter(|l| l.download_url.is_some() && !l.app.is_empty())
        .collect();
    let mut by_app: BTreeMap<&str, Vec<&Launcher<'_>>> = BTreeMap::new();
    for launcher in &known {
        by_app.entry(launcher.app).or_default().push(launcher);
    }
    let with_games = || systems.iter().filter(|s| s.games > 0);

    let apps = by_app
        .iter()
        .filter(|(_, all)| all.iter().any(|l| l.installed()))
        .map(|(name, all)| App {
            name: (*name).to_string(),
            state: if all.iter().any(|l| l.available && l.detected.is_none()) {
                AppState::NeedsScan
            } else if all.iter().any(|l| l.available) {
                AppState::Ready
            } else {
                AppState::NeedsSetup
            },
            systems: with_games()
                .filter(|s| all.iter().any(|l| l.system_id == s.id && l.plays()))
                .map(|s| s.name.to_string())
                .collect(),
        })
        .collect();

    let missing = with_games()
        .filter_map(|system| {
            let mut offers: Vec<&&Launcher<'_>> =
                known.iter().filter(|l| l.system_id == system.id).collect();
            // Anything at all that plays it will do, a custom launcher too.
            if launchers
                .iter()
                .any(|l| l.system_id == system.id && l.plays())
            {
                return None;
            }
            // An installed app comes first, then the one made for the fewest
            // systems: a standalone emulator before one of RetroArch's cores.
            offers.sort_by_key(|l| {
                let app = &by_app[l.app];
                (!app.iter().any(|l| l.installed()), app.len(), l.app)
            });
            let best = offers.first()?;
            // One that is there and not set up says so on its own row, and
            // so does one whose cores nobody has looked for.
            if offers.iter().any(|l| l.detected != Some(false)) {
                return None;
            }
            let app = best.app.to_string();
            let fix = if by_app[best.app].iter().any(|l| l.installed()) {
                Fix::AddCore { app }
            } else {
                Fix::Install {
                    app,
                    url: best.download_url?.to_string(),
                }
            };
            Some(Missing {
                system: system.name.to_string(),
                games: system.games,
                fix,
            })
        })
        .collect();
    Emulators { apps, missing }
}

/// What the Emulators row says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EmulatorStatus {
    /// Core has not listed its launchers yet.
    Unknown,
    /// None of the emulators Core knows is installed; `needed` when that
    /// leaves games unplayable.
    NoneFound {
        needed: bool,
    },
    /// This app has one more step.
    Finish(String),
    /// This system has nothing to play it: no emulator, or, with `core`,
    /// one that lacks the part for it.
    MissingFor {
        system: String,
        core: bool,
    },
    MissingForMany(usize),
    /// How many are ready.
    Found(usize),
}

impl Emulators {
    pub fn status(&self) -> EmulatorStatus {
        if self.apps.is_empty() {
            return EmulatorStatus::NoneFound {
                needed: !self.missing.is_empty(),
            };
        }
        if let Some(app) = self.apps.iter().find(|a| a.state != AppState::Ready) {
            return EmulatorStatus::Finish(app.name.clone());
        }
        match self.missing.as_slice() {
            [] => EmulatorStatus::Found(self.apps.len()),
            [one] => EmulatorStatus::MissingFor {
                system: one.system.clone(),
                core: matches!(one.fix, Fix::AddCore { .. }),
            },
            many => EmulatorStatus::MissingForMany(many.len()),
        }
    }
}

impl EmulatorStatus {
    pub fn tone(&self) -> Tone {
        match self {
            Self::Unknown => Tone::Waiting,
            Self::NoneFound { needed: false } => Tone::Todo,
            Self::Found(_) => Tone::Ready,
            _ => Tone::Attention,
        }
    }
}

/// What the Box art row says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArtStatus {
    /// There are no games to find art for.
    Waiting,
    /// The user wants none.
    Off,
    /// They follow once Core is done with another job.
    Queued,
    Offer,
    Running(Option<u8>),
    Failed,
    /// The source is down, or had nothing to give at all.
    Unavailable,
    /// The run ended without a cover for any game: names nobody knows, or
    /// a source that had nothing to give just then.
    NothingFound,
    /// Games with a cover.
    Done(u32),
}

/// How the last or current box art run stands.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ArtRun {
    #[default]
    None,
    Off,
    /// It waits for its turn.
    Queued,
    Running {
        step: i32,
        steps: i32,
    },
    Failed,
    Unavailable,
    /// It ran to its end since Core started.
    Finished,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct ArtJob {
    pub games: u32,
    pub run: ArtRun,
    /// Games with a cover, as last counted.
    pub covered: u32,
}

pub fn art_status(job: &ArtJob) -> ArtStatus {
    match job.run {
        ArtRun::Off => ArtStatus::Off,
        ArtRun::Running { step, steps } => ArtStatus::Running(percent(step, steps)),
        ArtRun::Queued => ArtStatus::Queued,
        _ if job.games == 0 => ArtStatus::Waiting,
        ArtRun::Unavailable => ArtStatus::Unavailable,
        ArtRun::Failed => ArtStatus::Failed,
        _ if job.covered > 0 => ArtStatus::Done(job.covered),
        ArtRun::Finished => ArtStatus::NothingFound,
        ArtRun::None => ArtStatus::Offer,
    }
}

impl ArtStatus {
    pub fn tone(self) -> Tone {
        match self {
            Self::Waiting | Self::Queued => Tone::Waiting,
            Self::Offer | Self::NothingFound | Self::Off => Tone::Optional,
            Self::Running(_) => Tone::Busy,
            Self::Failed | Self::Unavailable => Tone::Attention,
            Self::Done(_) => Tone::Ready,
        }
    }
}

/// Playtime access: `was_on` remembers that it had been given, so losing it
/// reads as a fault and never having given it does not.
pub fn playtime_tone(granted: bool, was_on: bool) -> Tone {
    match (granted, was_on) {
        (true, _) => Tone::Ready,
        (false, true) => Tone::Attention,
        (false, false) => Tone::Optional,
    }
}

pub fn home_tone(held: bool) -> Tone {
    if held {
        Tone::Ready
    } else {
        Tone::Optional
    }
}

/// One thing wrong on the page. `row` is the row that shows it, `key` tells
/// it from another problem of the same row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Problem {
    pub row: &'static str,
    pub key: String,
}

/// Everything wrong on the page. A device with no folder was never set up,
/// which is not a fault, and one still unnamed has nothing to say yet.
pub fn problems(
    folder: &FolderStatus,
    emulators: &Emulators,
    art: ArtStatus,
    playtime: Tone,
) -> Vec<Problem> {
    let mut found = Vec::new();
    let mut add = |row: &'static str, what: &str| {
        found.push(Problem {
            row,
            key: format!("{row}:{what}"),
        });
    };
    match folder {
        FolderStatus::None | FolderStatus::Unknown => return found,
        FolderStatus::Lost => add("folder", ""),
        FolderStatus::Unreadable(name) => add("folder", name),
        FolderStatus::Scanning(_) | FolderStatus::One(_) | FolderStatus::Many(_) => {}
    }
    if emulators.status().tone() == Tone::Attention {
        for app in &emulators.apps {
            if app.state != AppState::Ready {
                add("emulator", &app.name);
            }
        }
        for missing in &emulators.missing {
            add("emulator", &missing.system);
        }
    }
    if art.tone() == Tone::Attention {
        add("art", "");
    }
    if playtime == Tone::Attention {
        add("playtime", "");
    }
    found
}

/// The rows that have something wrong, which the page starts with.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[allow(
    clippy::struct_excessive_bools,
    reason = "one flag per row of the page"
)]
pub struct Leading {
    pub folder: bool,
    pub emulator: bool,
    pub art: bool,
    pub playtime: bool,
}

pub fn leading(problems: &[Problem]) -> Leading {
    let has = |row: &str| problems.iter().any(|problem| problem.row == row);
    Leading {
        folder: has("folder"),
        emulator: has("emulator"),
        art: has("art"),
        playtime: has("playtime"),
    }
}

/// How many rows have something wrong the user has not seen yet.
pub fn waiting(problems: &[Problem], seen: &[String]) -> usize {
    let mut rows: Vec<&str> = problems
        .iter()
        .filter(|problem| !seen.contains(&problem.key))
        .map(|problem| problem.row)
        .collect();
    rows.dedup();
    rows.len()
}

/// What is left of the seen problems: one that went away counts as new when
/// it comes back. A failed download that waits to run again has
/// not gone away.
pub fn still_seen(problems: &[Problem], art: ArtStatus, seen: &[String]) -> Vec<String> {
    seen.iter()
        .filter(|key| {
            problems.iter().any(|problem| problem.key == **key)
                || (art == ArtStatus::Queued && key.starts_with("art:"))
        })
        .cloned()
        .collect()
}

/// Whether a start with no games opens on the page: the host has folders to
/// give, and has said the user gave it none.
pub fn opens_first(can_pick_folder: bool, no_folders: bool) -> bool {
    can_pick_folder && no_folders
}

#[cfg(test)]
mod tests {
    use super::*;

    const RA: &str = "https://retroarch.example/";

    fn folder(name: &str, readable: bool) -> Folder {
        Folder {
            id: 1,
            name: name.to_string(),
            readable,
        }
    }

    fn launcher<'a>(
        system_id: &'a str,
        app: &'a str,
        available: bool,
        detected: Option<bool>,
    ) -> Launcher<'a> {
        Launcher {
            system_id,
            app,
            available,
            detected,
            download_url: Some(RA),
        }
    }

    fn system<'a>(id: &'a str, name: &'a str, games: u32) -> System<'a> {
        System { id, name, games }
    }

    #[test]
    fn the_folder_row_leads_with_what_is_wrong() {
        let status = |folders: &[Folder], games, scanning| {
            folder_status(&FolderFacts {
                folders: Some(folders),
                games,
                scanning,
                ..FolderFacts::default()
            })
        };
        assert_eq!(status(&[], 0, None), FolderStatus::None);
        assert_eq!(status(&[], 40, None), FolderStatus::Lost);
        assert_eq!(
            status(&[], 40, Some(None)),
            FolderStatus::Scanning(None),
            "a removed folder's games are on their way out"
        );
        let roms = [folder("ROMs", true)];
        assert_eq!(
            status(&roms, 40, None),
            FolderStatus::One("ROMs".to_string())
        );
        assert_eq!(
            status(&roms, 0, Some(Some(42))),
            FolderStatus::Scanning(Some(42))
        );
        let both = [folder("ROMs", true), folder("Card", false)];
        assert_eq!(
            status(&both, 40, Some(None)),
            FolderStatus::Unreadable("Card".to_string()),
            "a missing card matters more than a running scan"
        );
        assert_eq!(status(&both, 40, None).tone(), Tone::Attention);
        assert_eq!(FolderStatus::None.tone(), Tone::Todo);
    }

    #[test]
    fn only_access_the_user_did_not_give_up_is_lost() {
        let roms = [folder("ROMs", true)];
        let facts = FolderFacts {
            folders: Some(&[]),
            games: 40,
            ..FolderFacts::default()
        };
        assert_eq!(
            folder_status(&FolderFacts {
                given_back: true,
                ..facts
            }),
            FolderStatus::None,
            "the user removed it"
        );
        assert_eq!(
            folder_status(&FolderFacts {
                folders: None,
                ..facts
            }),
            FolderStatus::Unknown,
            "the host has not answered"
        );
        assert_eq!(FolderStatus::Unknown.tone(), Tone::Waiting);
        assert_eq!(
            folder_status(&FolderFacts {
                folders: Some(&roms),
                revoked: true,
                ..facts
            }),
            FolderStatus::Lost,
            "one of two is gone"
        );
    }

    #[test]
    fn a_core_that_is_there_is_not_offered_again() {
        // RetroArch has the core and lost its storage access.
        let found = emulators(
            &[launcher("SNES", "RetroArch", false, Some(true))],
            &[system("SNES", "Super Nintendo", 3)],
        );
        assert_eq!(found.apps[0].state, AppState::NeedsSetup);
        assert_eq!(found.missing, []);
        // Nor when another of its cores for the system is missing.
        for (first, second) in [(false, true), (true, false)] {
            let found = emulators(
                &[
                    launcher("SNES", "RetroArch", false, Some(first)),
                    launcher("SNES", "RetroArch", false, Some(second)),
                ],
                &[system("SNES", "Super Nintendo", 3)],
            );
            assert_eq!(found.missing, []);
        }
    }

    #[test]
    fn a_library_that_plays_needs_no_attention() {
        let own = Launcher {
            download_url: None,
            ..launcher("PSX", "", true, None)
        };
        let found = emulators(
            &[own, launcher("PSX", "DuckStation", false, Some(false))],
            &[system("PSX", "PlayStation", 5)],
        );
        assert_eq!(found.missing, []);
        assert_eq!(found.status(), EmulatorStatus::NoneFound { needed: false });
        assert_eq!(found.status().tone(), Tone::Todo);
    }

    #[test]
    fn percent_needs_a_total_and_stays_in_range() {
        assert_eq!(percent(3, 0), None);
        assert_eq!(percent(-1, 10), Some(0));
        assert_eq!(percent(5, 10), Some(50));
        assert_eq!(percent(20, 10), Some(100));
    }

    #[test]
    fn an_installed_app_says_what_it_still_needs() {
        let found = emulators(
            &[
                launcher("SNES", "RetroArch", true, None),
                launcher("PSX", "DuckStation", true, Some(true)),
                launcher("PS2", "ARMSX2", false, None),
                launcher("PSP", "PPSSPP", false, Some(false)),
            ],
            &[
                system("SNES", "Super Nintendo", 3),
                system("PSX", "PlayStation", 2),
            ],
        );
        let states: Vec<(&str, AppState)> = found
            .apps
            .iter()
            .map(|a| (a.name.as_str(), a.state))
            .collect();
        assert_eq!(
            states,
            [
                ("ARMSX2", AppState::NeedsSetup),
                ("DuckStation", AppState::Ready),
                ("RetroArch", AppState::NeedsScan),
            ],
            "PPSSPP is not installed"
        );
        assert_eq!(found.apps[1].systems, ["PlayStation"]);
        assert_eq!(found.status(), EmulatorStatus::Finish("ARMSX2".to_string()));
    }

    #[test]
    fn a_system_without_an_emulator_gets_the_closest_one() {
        let launchers = [
            launcher("PSP", "RetroArch", false, Some(false)),
            launcher("Dreamcast", "RetroArch", false, Some(false)),
            launcher("PSP", "PPSSPP", false, Some(false)),
        ];
        let library = [
            system("PSP", "PSP", 118),
            system("Dreamcast", "Dreamcast", 89),
            system("SNES", "Super Nintendo", 0),
        ];
        let none = emulators(&launchers, &library);
        assert_eq!(none.status(), EmulatorStatus::NoneFound { needed: true });
        assert_eq!(none.status().tone(), Tone::Attention);
        let fixes: Vec<(&str, &Fix)> = none
            .missing
            .iter()
            .map(|m| (m.system.as_str(), &m.fix))
            .collect();
        assert_eq!(
            fixes[0],
            (
                "PSP",
                &Fix::Install {
                    app: "PPSSPP".to_string(),
                    url: RA.to_string()
                }
            ),
            "a standalone emulator before a RetroArch core"
        );
        assert!(matches!(fixes[1].1, Fix::Install { app, .. } if app == "RetroArch"));
        assert_eq!(fixes.len(), 2, "a system without games is nobody's problem");

        // RetroArch is there, scanned, and has no Dreamcast core.
        let mut scanned = launchers.to_vec();
        scanned.push(launcher("SNES", "RetroArch", true, Some(true)));
        scanned.push(launcher("PSP", "PPSSPP", true, Some(true)));
        let some = emulators(&scanned, &library);
        assert_eq!(
            some.missing,
            [Missing {
                system: "Dreamcast".to_string(),
                games: 89,
                fix: Fix::AddCore {
                    app: "RetroArch".to_string()
                },
            }]
        );
        assert_eq!(
            some.status(),
            EmulatorStatus::MissingFor {
                system: "Dreamcast".to_string(),
                core: true,
            }
        );
    }

    #[test]
    fn a_system_that_needs_no_emulator_is_not_missing_one() {
        let music = Launcher {
            system_id: "Audio",
            app: "",
            available: true,
            detected: None,
            download_url: None,
        };
        let found = emulators(
            &[music, launcher("PSX", "DuckStation", true, Some(true))],
            &[
                system("Audio", "Audio", 233),
                system("Unlisted", "Unlisted", 5),
            ],
        );
        assert!(found.missing.is_empty());
        assert_eq!(found.status(), EmulatorStatus::Found(1));
        // A launcher of the user's own plays a system as well as any.
        let custom = Launcher {
            system_id: "PSX",
            app: "",
            available: true,
            detected: None,
            download_url: None,
        };
        let own = emulators(
            &[custom, launcher("PSX", "DuckStation", false, Some(false))],
            &[system("PSX", "PlayStation", 5)],
        );
        assert!(own.missing.is_empty());
    }

    #[test]
    fn an_unscanned_core_is_not_called_missing() {
        let found = emulators(
            &[launcher("Dreamcast", "RetroArch", true, None)],
            &[system("Dreamcast", "Dreamcast", 89)],
        );
        assert!(found.missing.is_empty());
        assert_eq!(
            found.status(),
            EmulatorStatus::Finish("RetroArch".to_string())
        );
    }

    #[test]
    fn only_games_from_folders_count() {
        let systems = [
            system("SNES", "Super Nintendo", 4),
            system("Android", "Android", 20),
            system("Application", "Apps", 9),
            system("Audio", "Audio", 200),
            system("NES", "NES", 2),
        ];
        assert_eq!(folder_games(&systems), 6);
    }

    #[test]
    fn box_art_waits_for_games_and_reports_its_run() {
        let status = |games, run, covered| {
            art_status(&ArtJob {
                games,
                run,
                covered,
            })
        };
        assert_eq!(status(0, ArtRun::None, 0), ArtStatus::Waiting);
        assert_eq!(status(0, ArtRun::Finished, 3), ArtStatus::Waiting);
        assert_eq!(status(10, ArtRun::Queued, 0), ArtStatus::Queued);
        assert_eq!(
            status(0, ArtRun::Queued, 0),
            ArtStatus::Queued,
            "asked for before the first scan has found anything"
        );
        assert_eq!(status(10, ArtRun::Off, 4), ArtStatus::Off);
        assert_eq!(status(10, ArtRun::Unavailable, 4), ArtStatus::Unavailable);
        assert_eq!(status(10, ArtRun::None, 0), ArtStatus::Offer);
        let running = ArtRun::Running { step: 1, steps: 4 };
        assert_eq!(status(10, running, 3), ArtStatus::Running(Some(25)));
        assert_eq!(status(10, ArtRun::Failed, 3), ArtStatus::Failed);
        assert_eq!(status(10, ArtRun::None, 3), ArtStatus::Done(3));
        assert_eq!(status(10, ArtRun::Finished, 3), ArtStatus::Done(3));
        assert_eq!(status(10, ArtRun::Finished, 0), ArtStatus::NothingFound);
    }

    #[test]
    fn only_a_fault_is_a_problem() {
        assert_eq!(playtime_tone(false, false), Tone::Optional);
        assert_eq!(playtime_tone(false, true), Tone::Attention);
        assert_eq!(playtime_tone(true, false), Tone::Ready);
        assert_eq!(home_tone(false), Tone::Optional);
        let none = Emulators::default();
        let one = FolderStatus::One("ROMs".to_string());
        let quiet = problems(&one, &none, ArtStatus::Offer, Tone::Optional);
        assert_eq!(quiet, []);
        let found = problems(&one, &none, ArtStatus::Failed, Tone::Attention);
        assert_eq!(waiting(&found, &[]), 2);
        for unset in [FolderStatus::None, FolderStatus::Unknown] {
            let found = problems(&unset, &none, ArtStatus::Failed, Tone::Attention);
            assert_eq!(found, [], "never set up is not broken");
        }
    }

    #[test]
    fn a_problem_is_new_until_seen_and_again_after_it_was_gone() {
        let play = |systems: &[&str]| Emulators {
            apps: vec![App {
                name: "RetroArch".to_string(),
                state: AppState::Ready,
                systems: Vec::new(),
            }],
            missing: systems
                .iter()
                .map(|name| Missing {
                    system: (*name).to_string(),
                    games: 3,
                    fix: Fix::AddCore {
                        app: "RetroArch".to_string(),
                    },
                })
                .collect(),
        };
        let one = FolderStatus::One("ROMs".to_string());
        let found =
            |systems: &[&str]| problems(&one, &play(systems), ArtStatus::Offer, Tone::Ready);
        let both = found(&["Neo Geo Pocket", "Saturn"]);
        assert_eq!(waiting(&both, &[]), 1, "one row, however many systems");
        let seen: Vec<String> = both.iter().map(|p| p.key.clone()).collect();
        assert_eq!(waiting(&both, &seen), 0);
        assert_eq!(waiting(&found(&["Saturn"]), &seen), 0, "one of them fixed");
        assert_eq!(
            waiting(&found(&["Saturn", "Dreamcast"]), &seen),
            1,
            "a new one"
        );
        let left = still_seen(&found(&["Saturn"]), ArtStatus::Offer, &seen);
        assert_eq!(waiting(&both, &left), 1, "the fixed one came back");

        let art = |status| problems(&one, &play(&[]), status, Tone::Ready);
        let failed = art(ArtStatus::Failed);
        let seen = vec![failed[0].key.clone()];
        let blocked = still_seen(&art(ArtStatus::Queued), ArtStatus::Queued, &seen);
        assert_eq!(waiting(&failed, &blocked), 0, "the same failure");
        let again = ArtStatus::Running(None);
        let again = still_seen(&art(again), again, &seen);
        assert_eq!(waiting(&failed, &again), 1, "a new attempt failed too");
    }

    #[test]
    fn only_a_host_with_a_picker_opens_on_the_page() {
        assert!(opens_first(true, true));
        assert!(!opens_first(true, false));
        assert!(!opens_first(false, true));
    }
}
