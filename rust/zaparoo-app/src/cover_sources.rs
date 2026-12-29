// Zaparoo Frontend
// Copyright (c) 2026 Wizzo Pty Ltd and the Zaparoo Project contributors.
// SPDX-License-Identifier: LicenseRef-PolyForm-Noncommercial-1.0.0

//! The covers panel: what it offers for the games it was opened on. One row
//! does the likely thing, the next leads to another source, and the last to
//! the form with every choice (`media_setup`).

/// Free, covers every system and needs no account, so it goes first.
pub const LIBRETRO: &str = "libretro-thumbnails";
pub const SCREENSCRAPER: &str = "screenscraper";
pub const STEAMGRIDDB: &str = "steamgriddb";

/// The sources named to the user, in the order they are suggested. The rest
/// are a page further.
pub const SUGGESTED: [&str; 3] = [LIBRETRO, SCREENSCRAPER, STEAMGRIDDB];

/// What a suggested source is called here. Core's own names say which
/// scraper it is ("libretro thumbnails"), and the rest keep theirs.
pub fn name(source: &str) -> Option<&'static str> {
    match source {
        LIBRETRO => Some("Libretro"),
        SCREENSCRAPER => Some("ScreenScraper"),
        STEAMGRIDDB => Some("SteamGridDB"),
        _ => None,
    }
}

/// What the setting that holds the source says when the user wants none.
pub const OFF: &str = "off";

/// The service whose login a source needs, by Core's name for it.
pub fn provider(source: &str) -> Option<&'static str> {
    match source {
        SCREENSCRAPER => Some("screenscraper"),
        STEAMGRIDDB => Some("steamgriddb"),
        _ => None,
    }
}

/// How a source stands with the user's accounts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Account {
    NotNeeded,
    /// A free one, which Core does not have yet.
    Needed,
    SignedIn,
}

/// One source Core offers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Source {
    pub id: String,
    pub name: String,
    /// Empty when it covers every system.
    pub systems: Vec<String>,
    pub account: Account,
}

impl Source {
    fn covers(&self, systems: &[String]) -> bool {
        self.systems.is_empty()
            || systems.is_empty()
            || systems.iter().any(|id| self.systems.contains(id))
    }
}

/// What the panel goes by.
#[derive(Debug, Clone, Copy)]
pub struct Offer<'a> {
    pub sources: &'a [Source],
    /// The systems it was opened on; empty for the whole library.
    pub systems: &'a [String],
    /// The source used last, or empty.
    pub used: &'a str,
    /// Games without a cover, when Core could say.
    pub missing: Option<u32>,
    /// A run is going.
    pub running: bool,
}

/// A row of the panel. The first is the suggestion.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Row<'a> {
    /// Nothing was fetched for these games before.
    Get(&'a Source),
    /// A source not used yet, for the games the last one did not have.
    Try(&'a Source),
    /// The last one again.
    Again(&'a Source),
    Stop,
    /// The list of sources.
    Other,
    /// The form with every choice.
    More,
}

impl<'a> Offer<'a> {
    fn usable(&self) -> impl Iterator<Item = &'a Source> + use<'a, '_> {
        let systems = self.systems;
        self.sources.iter().filter(move |s| s.covers(systems))
    }

    /// The suggested sources that can be used here, in their order.
    pub fn suggested(&self) -> Vec<&'a Source> {
        SUGGESTED
            .iter()
            .filter_map(|id| self.usable().find(|s| s.id == *id))
            .collect()
    }

    /// Whether there is a source beyond the suggested ones.
    pub fn has_others(&self) -> bool {
        self.usable().any(|s| !SUGGESTED.contains(&s.id.as_str()))
    }

    /// Every source that can be used here, for the page behind them.
    pub fn all(&self) -> Vec<&'a Source> {
        self.usable().collect()
    }

    pub fn rows(&self) -> Vec<Row<'a>> {
        let used = self.usable().find(|s| s.id == self.used);
        let suggested = self.suggested();
        let mut rows = Vec::new();
        if self.running {
            rows.push(Row::Stop);
        } else if let Some(used) = used.filter(|_| self.systems.is_empty()) {
            let next = suggested.iter().find(|s| s.id != used.id);
            if let (Some(next), true) = (next, self.missing != Some(0)) {
                rows.push(Row::Try(next));
            }
            rows.push(Row::Again(used));
        } else if let Some(first) = used
            .or_else(|| suggested.first().copied())
            .or_else(|| self.usable().next())
        {
            rows.push(Row::Get(first));
        }
        if self.usable().count() > 1 {
            rows.push(Row::Other);
        }
        rows.push(Row::More);
        rows
    }
}

/// Games without a cover: only those out of the user's folders, as an app or
/// a track has none to miss. `None` when Core did not count.
pub fn missing(systems: &[(&str, u32, Option<u32>)]) -> Option<u32> {
    systems
        .iter()
        .filter(|(id, games, _)| *games > 0 && !crate::device_setup::NOT_GAMES.contains(id))
        .try_fold(0u32, |sum, (_, games, covers)| {
            Some(sum.saturating_add(games.saturating_sub((*covers)?)))
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn source(id: &str, systems: &[&str], account: Account) -> Source {
        Source {
            id: id.into(),
            name: id.into(),
            systems: systems.iter().map(|s| (*s).to_string()).collect(),
            account,
        }
    }

    fn core() -> Vec<Source> {
        vec![
            source("gamelist.xml", &[], Account::NotNeeded),
            source(LIBRETRO, &["NES", "SNES"], Account::NotNeeded),
            source(SCREENSCRAPER, &["NES", "SNES", "PSX"], Account::Needed),
            source(STEAMGRIDDB, &["NES"], Account::Needed),
        ]
    }

    fn names(rows: &[Row<'_>]) -> Vec<String> {
        rows.iter()
            .map(|row| match row {
                Row::Get(s) => format!("get {}", s.id),
                Row::Try(s) => format!("try {}", s.id),
                Row::Again(s) => format!("again {}", s.id),
                Row::Stop => "stop".into(),
                Row::Other => "other".into(),
                Row::More => "more".into(),
            })
            .collect()
    }

    fn offer<'a>(sources: &'a [Source], used: &'a str, missing: Option<u32>) -> Offer<'a> {
        Offer {
            sources,
            systems: &[],
            used,
            missing,
            running: false,
        }
    }

    #[test]
    fn every_suggested_source_has_a_name_of_its_own() {
        assert!(SUGGESTED.iter().all(|id| name(id).is_some()));
        assert_eq!(name("gamelist.xml"), None);
    }

    #[test]
    fn a_first_look_suggests_the_source_without_an_account() {
        let core = core();
        assert_eq!(
            names(&offer(&core, "", Some(40)).rows()),
            ["get libretro-thumbnails", "other", "more"]
        );
    }

    #[test]
    fn games_left_over_go_to_a_source_not_tried() {
        let core = core();
        assert_eq!(
            names(&offer(&core, LIBRETRO, Some(40)).rows()),
            [
                "try screenscraper",
                "again libretro-thumbnails",
                "other",
                "more"
            ]
        );
        assert_eq!(
            names(&offer(&core, SCREENSCRAPER, None).rows())[0],
            "try libretro-thumbnails",
            "an older Core does not count, and may still have games to fill"
        );
        assert_eq!(
            names(&offer(&core, LIBRETRO, Some(0)).rows())[0],
            "again libretro-thumbnails",
            "nothing is missing, so nothing else is worth trying"
        );
    }

    #[test]
    fn a_running_job_can_be_stopped() {
        let core = core();
        let running = Offer {
            running: true,
            ..offer(&core, LIBRETRO, None)
        };
        assert_eq!(names(&running.rows()), ["stop", "other", "more"]);
    }

    #[test]
    fn one_system_is_offered_a_source_that_has_it() {
        let core = core();
        let psx = ["PSX".to_string()];
        let on_psx = Offer {
            systems: &psx,
            ..offer(&core, LIBRETRO, None)
        };
        assert_eq!(
            names(&on_psx.rows()),
            ["get screenscraper", "other", "more"]
        );
        assert!(on_psx.has_others());
        let nes = ["NES".to_string()];
        let on_nes = Offer {
            systems: &nes,
            ..offer(&core, STEAMGRIDDB, None)
        };
        assert_eq!(
            names(&on_nes.rows())[0],
            "get steamgriddb",
            "the one the user chose last is asked again"
        );
    }

    #[test]
    fn a_core_with_one_source_has_no_other_to_offer() {
        let only = [source("gamelist.xml", &[], Account::NotNeeded)];
        assert_eq!(
            names(&offer(&only, "", None).rows()),
            ["get gamelist.xml", "more"]
        );
        assert_eq!(names(&offer(&[], "", None).rows()), ["more"]);
    }

    #[test]
    fn only_games_can_miss_a_cover() {
        assert_eq!(
            missing(&[
                ("NES", 10, Some(7)),
                ("Audio", 500, Some(0)),
                ("PSX", 4, Some(5)),
                ("SNES", 0, None)
            ]),
            Some(3)
        );
        assert_eq!(missing(&[("NES", 10, None)]), None);
    }
}
