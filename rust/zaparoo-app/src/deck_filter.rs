// Zaparoo Frontend
// Copyright (c) 2026 Wizzo Pty Ltd and the Zaparoo Project contributors.
// SPDX-License-Identifier: LicenseRef-PolyForm-Noncommercial-1.0.0
//
// The Hub's deck filter: while a deck is chosen, the Hub, a category's
// systems and a system's games show only what is in that deck. Core tags a
// deck's games `user:deck:<id>`, so its tagged `systems` answer says which
// systems hold them and how many; the deck's own items say which pinned
// games and folders do.

use std::collections::{HashMap, HashSet};

/// The Core tag every game of a deck carries.
#[must_use]
pub fn tag(deck_id: &str) -> String {
    format!("user:deck:{deck_id}")
}

/// A launch script narrowed to the deck's games.
#[must_use]
pub fn random_launch_text(script: &str, deck_id: &str) -> String {
    format!("{script}?tags={}", tag(deck_id))
}

/// What the chosen deck holds.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Scope {
    /// The deck's games per system id.
    counts: HashMap<String, u32>,
    /// The categories those systems are in, lowercase.
    categories: HashSet<String>,
    /// The deck's games as (lowercase system id, path); `None` when Core
    /// could not list them, which hides no pinned game or folder.
    games: Option<HashSet<(String, String)>>,
}

impl Scope {
    /// `systems` is (id, category, games in the deck), as Core answered the
    /// deck's tag; `games` is the (system id, path) of the deck's items.
    #[must_use]
    pub fn new<'a>(
        systems: impl IntoIterator<Item = (&'a str, &'a str, u32)>,
        games: Option<Vec<(String, String)>>,
    ) -> Self {
        let mut scope = Self {
            games: games.map(|games| {
                games
                    .into_iter()
                    .map(|(system, path)| (system.to_lowercase(), path))
                    .collect()
            }),
            ..Self::default()
        };
        for (id, category, count) in systems {
            if count == 0 {
                continue;
            }
            scope.counts.insert(id.to_string(), count);
            scope.categories.insert(category_key(category));
        }
        scope
    }

    /// The system's games in the deck.
    #[must_use]
    pub fn count(&self, system_id: &str) -> u32 {
        self.counts.get(system_id).copied().unwrap_or(0)
    }

    #[must_use]
    pub fn has_system(&self, system_id: &str) -> bool {
        self.count(system_id) > 0
    }

    #[must_use]
    pub fn has_category(&self, category: &str) -> bool {
        self.categories.contains(&category_key(category))
    }

    /// Whether Core listed the deck's games. Until it has, no pinned game or
    /// folder is hidden.
    #[must_use]
    pub fn knows_games(&self) -> bool {
        self.games.is_some()
    }

    /// Whether the deck holds the game at `path`. A multi-disc game is
    /// pinned as the folder of its discs, and a deck names one of them.
    #[must_use]
    pub fn has_game(&self, system_id: &str, path: &str) -> bool {
        self.games.as_ref().is_none_or(|games| {
            let system_id = system_id.to_lowercase();
            games.contains(&(system_id.clone(), path.to_string()))
                || games.iter().any(|(system, game)| {
                    *system == system_id && crate::multi_disc::folder_of(game) == Some(path)
                })
        })
    }

    /// Whether any of the deck's games is somewhere under `folder`.
    #[must_use]
    pub fn has_folder(&self, folder: &str) -> bool {
        let folder = folder.trim_end_matches('/');
        self.games.as_ref().is_none_or(|games| {
            games.iter().any(|(_, path)| {
                path.strip_prefix(folder)
                    .is_some_and(|rest| rest.starts_with('/'))
            })
        })
    }
}

/// A system without a category is filed under Other, as the catalog does.
fn category_key(category: &str) -> String {
    let category = category.trim();
    if category.is_empty() {
        return "other".to_string();
    }
    crate::hub::canonical_category(category).to_lowercase()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scope() -> Scope {
        Scope::new(
            [
                ("SNES", "Console", 2),
                ("Arcade", "Arcade", 0),
                ("Odd", "", 1),
            ],
            Some(vec![
                ("SNES".into(), "/games/SNES/RPG/a.sfc".into()),
                ("Odd".into(), "/games/Odd/b.bin".into()),
            ]),
        )
    }

    #[test]
    fn only_systems_and_categories_with_deck_games_are_in_scope() {
        let scope = scope();
        assert_eq!(scope.count("SNES"), 2);
        assert!(scope.has_system("SNES") && scope.has_system("Odd"));
        assert!(!scope.has_system("Arcade") && !scope.has_system("NES"));
        assert!(scope.has_category("Console") && scope.has_category("Consoles"));
        assert!(scope.has_category("Other"));
        assert!(!scope.has_category("Arcade") && !scope.has_category("Handheld"));
    }

    #[test]
    fn games_match_exactly_and_folders_by_whole_segments() {
        let scope = scope();
        assert!(scope.has_game("snes", "/games/SNES/RPG/a.sfc"));
        assert!(!scope.has_game("NES", "/games/SNES/RPG/a.sfc"));
        assert!(!scope.has_game("SNES", "/games/SNES/RPG/c.sfc"));
        assert!(scope.has_folder("/games/SNES") && scope.has_folder("/games/SNES/RPG/"));
        assert!(!scope.has_folder("/games/SNES/RP"));
        assert!(!scope.has_folder("/games/NES"));
    }

    #[test]
    fn a_multi_disc_game_is_its_folder() {
        let scope = Scope::new(
            [("PSX", "Console", 1)],
            Some(vec![("PSX".into(), "/g/PSX/Saga/Saga (Disc 2).chd".into())]),
        );
        assert!(scope.knows_games());
        assert!(scope.has_game("psx", "/g/PSX/Saga"));
        assert!(!scope.has_game("PSX", "/g/PSX") && !scope.has_game("Saturn", "/g/PSX/Saga"));
    }

    #[test]
    fn unknown_deck_items_hide_no_pinned_game() {
        let scope = Scope::new([("SNES", "Console", 1)], None);
        assert!(scope.has_game("NES", "/x") && scope.has_folder("/y"));
        assert!(!scope.has_system("NES"));
    }

    #[test]
    fn a_random_game_stays_in_the_deck() {
        assert_eq!(
            random_launch_text("**launch.random:SNES", "abc"),
            "**launch.random:SNES?tags=user:deck:abc"
        );
    }
}
