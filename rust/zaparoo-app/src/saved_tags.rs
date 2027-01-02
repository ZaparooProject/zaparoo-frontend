// Zaparoo Frontend
// Copyright (c) 2026 Wizzo Pty Ltd and the Zaparoo Project contributors.
// SPDX-License-Identifier: LicenseRef-PolyForm-Noncommercial-1.0.0

//! Saved tags: a named set of the tags picker's choices, kept for the
//! systems it names. A system lists its own sets, a name is used once in a
//! system whatever its case, and saving under a name that is taken replaces
//! that set.
//!
//! A set written by hand can name several systems. A change made from one
//! of them is that system's alone: the others keep the set as it was.

use crate::browse_filter;

/// The longest name the keyboard takes for a set.
pub const NAME_MAX_CHARS: usize = 40;

/// One saved set, as `frontend.toml` holds it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SavedTags {
    pub name: String,
    pub systems: Vec<String>,
    pub tags: Vec<String>,
}

impl SavedTags {
    fn covers(&self, system: &str) -> bool {
        self.systems
            .iter()
            .any(|id| id.eq_ignore_ascii_case(system))
    }

    fn is_named(&self, name: &str) -> bool {
        same_name(&self.name, name)
    }
}

fn same_name(a: &str, b: &str) -> bool {
    a.trim().to_lowercase() == b.trim().to_lowercase()
}

/// Whether two lists hold the same tags, in any order.
fn same_tags(a: &[String], b: &[String]) -> bool {
    a.len() == b.len() && a.iter().all(|tag| b.contains(tag))
}

/// The sets of a file that can be used, in its order, and why each of the
/// others cannot. The picker must be able to show every tag of a set:
/// applying only some of them would list games the set was meant to leave
/// out.
pub fn usable(entries: Vec<SavedTags>) -> (Vec<SavedTags>, Vec<String>) {
    let mut kept: Vec<SavedTags> = Vec::new();
    let mut skips = Vec::new();
    for (index, entry) in entries.into_iter().enumerate() {
        let name = entry.name.trim();
        let label = if name.is_empty() {
            format!("entry {}", index + 1)
        } else {
            format!("\"{name}\"")
        };
        let problem = if name.is_empty() {
            Some("missing name")
        } else if entry.systems.is_empty() {
            Some("missing systems")
        } else if entry.tags.is_empty() {
            Some("missing tags")
        } else if !same_tags(&entry.tags, &browse_filter::normalize(&entry.tags)) {
            Some("has tags the Tags page cannot show")
        } else if kept
            .iter()
            .any(|k| k.is_named(name) && entry.systems.iter().any(|id| k.covers(id)))
        {
            Some("duplicate name")
        } else {
            None
        };
        match problem {
            Some(problem) => skips.push(format!("saved tags {label}: {problem}")),
            None => kept.push(entry),
        }
    }
    (kept, skips)
}

/// The sets `system` lists, in file order.
pub fn of_system<'a>(
    list: &'a [SavedTags],
    system: &'a str,
) -> impl Iterator<Item = &'a SavedTags> {
    list.iter().filter(move |entry| entry.covers(system))
}

/// `system`'s set called `name`.
pub fn find<'a>(list: &'a [SavedTags], system: &'a str, name: &str) -> Option<&'a SavedTags> {
    of_system(list, system).find(|entry| entry.is_named(name))
}

/// `system`'s set that holds exactly `tags`, in any order.
pub fn matching<'a>(
    list: &'a [SavedTags],
    system: &'a str,
    tags: &[String],
) -> Option<&'a SavedTags> {
    if tags.is_empty() {
        return None;
    }
    of_system(list, system).find(|entry| same_tags(&entry.tags, tags))
}

/// Take `system` out of the set at `index`: the set goes when it was its
/// only system.
fn drop_system(list: &mut Vec<SavedTags>, index: usize, system: &str) {
    list[index]
        .systems
        .retain(|id| !id.eq_ignore_ascii_case(system));
    if list[index].systems.is_empty() {
        list.remove(index);
    }
}

/// Write `system`'s set `name` holding `tags`, in the place of the one
/// called `old` when there is one. Any other set of that name makes way. A
/// set that is already so stays as it is, shared with other systems or not.
fn write(
    list: &[SavedTags],
    system: &str,
    old: &str,
    name: &str,
    tags: &[String],
) -> Vec<SavedTags> {
    let mut next = list.to_vec();
    let entry = SavedTags {
        name: name.trim().to_string(),
        systems: vec![system.to_string()],
        tags: tags.to_vec(),
    };
    let at = next
        .iter()
        .position(|e| e.covers(system) && e.is_named(old));
    let place = match at {
        Some(index) if next[index].name == entry.name && same_tags(&next[index].tags, tags) => {
            index
        }
        Some(index) => {
            let count = next.len();
            drop_system(&mut next, index, system);
            // After what the other systems keep, or where the set was.
            let place = if next.len() == count {
                index + 1
            } else {
                index
            };
            next.insert(place, entry);
            place
        }
        None => {
            next.push(entry);
            next.len() - 1
        }
    };
    // From the end, so that dropping one leaves the places still to come.
    for index in (0..next.len()).rev() {
        if index != place && next[index].covers(system) && next[index].is_named(name) {
            drop_system(&mut next, index, system);
        }
    }
    next
}

/// `list` with `tags` saved for `system` as `name`, over the set that had
/// the name. None when there is nothing to save.
pub fn save(
    list: &[SavedTags],
    system: &str,
    name: &str,
    tags: &[String],
) -> Option<Vec<SavedTags>> {
    (!system.is_empty() && !name.trim().is_empty() && !tags.is_empty())
        .then(|| write(list, system, name, name, tags))
}

/// `list` with `system`'s set `old` called `name`. None when there is no
/// such set, or no name.
pub fn rename(list: &[SavedTags], system: &str, old: &str, name: &str) -> Option<Vec<SavedTags>> {
    if name.trim().is_empty() {
        return None;
    }
    let tags = find(list, system, old)?.tags.clone();
    Some(write(list, system, old, name, &tags))
}

/// `list` without `system`'s set `name`. None when there is no such set.
pub fn delete(list: &[SavedTags], system: &str, name: &str) -> Option<Vec<SavedTags>> {
    let index = list
        .iter()
        .position(|e| e.covers(system) && e.is_named(name))?;
    let mut next = list.to_vec();
    drop_system(&mut next, index, system);
    Some(next)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strings(values: &[&str]) -> Vec<String> {
        values.iter().map(|v| (*v).to_string()).collect()
    }

    fn set(name: &str, systems: &[&str], tags: &[&str]) -> SavedTags {
        SavedTags {
            name: name.into(),
            systems: strings(systems),
            tags: strings(tags),
        }
    }

    fn names(list: &[SavedTags], system: &str) -> Vec<String> {
        of_system(list, system).map(|e| e.name.clone()).collect()
    }

    #[test]
    fn a_system_lists_its_own_sets_and_finds_the_active_one() {
        let list = [
            set("Shmups", &["Arcade"], &["genre:shmup", "players:1"]),
            set("RPGs", &["SNES", "Genesis"], &["genre:rpg"]),
        ];
        assert_eq!(names(&list, "Arcade"), ["Shmups"]);
        assert_eq!(names(&list, "genesis"), ["RPGs"]);
        assert!(names(&list, "NES").is_empty());

        let active = matching(&list, "Arcade", &strings(&["players:1", "genre:shmup"]));
        assert_eq!(active.map(|e| e.name.as_str()), Some("Shmups"));
        assert_eq!(matching(&list, "Arcade", &strings(&["genre:shmup"])), None);
        assert_eq!(matching(&list, "SNES", &strings(&["genre:shmup"])), None);
        assert_eq!(matching(&list, "Arcade", &[]), None);
    }

    #[test]
    fn entries_that_cannot_work_are_skipped_with_a_reason() {
        let (kept, skips) = usable(vec![
            set("Shmups", &["Arcade"], &["players:1", "genre:shmup"]),
            set(" ", &["Arcade"], &["genre:rpg"]),
            set("Nowhere", &[], &["genre:rpg"]),
            set("Empty", &["Arcade"], &[]),
            set("Series", &["Arcade"], &["genre:rpg", "franchise:mario"]),
            set("shmups", &["SNES", "arcade"], &["genre:rpg"]),
            set("Shmups", &["SNES"], &["genre:shmup"]),
        ]);
        assert_eq!(names(&kept, "Arcade"), ["Shmups"]);
        assert_eq!(names(&kept, "SNES"), ["Shmups"]);
        assert_eq!(
            skips,
            [
                "saved tags entry 2: missing name",
                "saved tags \"Nowhere\": missing systems",
                "saved tags \"Empty\": missing tags",
                "saved tags \"Series\": has tags the Tags page cannot show",
                "saved tags \"shmups\": duplicate name",
            ]
        );
    }

    #[test]
    fn saving_adds_a_set_or_replaces_the_one_with_its_name() {
        let list = save(&[], "Arcade", " Shmups ", &strings(&["genre:shmup"])).unwrap_or_default();
        assert_eq!(list, [set("Shmups", &["Arcade"], &["genre:shmup"])]);
        let list =
            save(&list, "Arcade", "Fighters", &strings(&["genre:fighting"])).unwrap_or_default();
        let list = save(
            &list,
            "Arcade",
            "SHMUPS",
            &strings(&["genre:shmup", "players:2"]),
        )
        .unwrap_or_default();
        assert_eq!(
            list,
            [
                set("SHMUPS", &["Arcade"], &["genre:shmup", "players:2"]),
                set("Fighters", &["Arcade"], &["genre:fighting"]),
            ]
        );
        // The same name in another system is another set.
        let list = save(&list, "SNES", "Shmups", &strings(&["genre:shmup"])).unwrap_or_default();
        assert_eq!(list.len(), 3);

        assert_eq!(save(&list, "Arcade", "  ", &strings(&["genre:rpg"])), None);
        assert_eq!(save(&list, "Arcade", "RPGs", &[]), None);
        assert_eq!(save(&list, "", "RPGs", &strings(&["genre:rpg"])), None);
    }

    #[test]
    fn renaming_keeps_the_place_and_takes_over_a_used_name() {
        let list = [
            set("A", &["Arcade"], &["genre:rpg"]),
            set("B", &["Arcade"], &["genre:shmup"]),
            set("C", &["Arcade"], &["genre:puzzle"]),
        ];
        let renamed = rename(&list, "Arcade", "a", "Role-playing").unwrap_or_default();
        assert_eq!(names(&renamed, "Arcade"), ["Role-playing", "B", "C"]);
        let recased = rename(&list, "Arcade", "B", "b").unwrap_or_default();
        assert_eq!(names(&recased, "Arcade"), ["A", "b", "C"]);
        let over = rename(&list, "Arcade", "C", "A").unwrap_or_default();
        assert_eq!(
            over,
            [
                set("B", &["Arcade"], &["genre:shmup"]),
                set("A", &["Arcade"], &["genre:puzzle"]),
            ]
        );
        assert_eq!(rename(&list, "Arcade", "Z", "Y"), None);
        assert_eq!(rename(&list, "SNES", "A", "Y"), None);
        assert_eq!(rename(&list, "Arcade", "A", " "), None);
    }

    #[test]
    fn a_change_from_one_system_leaves_the_others_their_set() {
        let list = [set("RPGs", &["SNES", "Genesis"], &["genre:rpg"])];
        assert_eq!(
            rename(&list, "SNES", "RPGs", "Long ones").unwrap_or_default(),
            [
                set("RPGs", &["Genesis"], &["genre:rpg"]),
                set("Long ones", &["SNES"], &["genre:rpg"]),
            ]
        );
        assert_eq!(
            save(&list, "SNES", "RPGs", &strings(&["genre:action"])).unwrap_or_default(),
            [
                set("RPGs", &["Genesis"], &["genre:rpg"]),
                set("RPGs", &["SNES"], &["genre:action"]),
            ]
        );
        assert_eq!(
            delete(&list, "SNES", "rpgs").unwrap_or_default(),
            [set("RPGs", &["Genesis"], &["genre:rpg"])]
        );
    }

    #[test]
    fn a_system_listed_twice_counts_once() {
        let list = [set("RPGs", &["Arcade", "arcade"], &["genre:rpg"])];
        assert_eq!(
            rename(&list, "Arcade", "RPGs", "Long ones").unwrap_or_default(),
            [set("Long ones", &["Arcade"], &["genre:rpg"])]
        );
        let list = [set("RPGs", &["Arcade", "SNES", "arcade"], &["genre:rpg"])];
        assert_eq!(
            rename(&list, "Arcade", "RPGs", "Long ones").unwrap_or_default(),
            [
                set("RPGs", &["SNES"], &["genre:rpg"]),
                set("Long ones", &["Arcade"], &["genre:rpg"]),
            ]
        );
    }

    #[test]
    fn a_name_taken_from_a_set_with_the_same_tags_is_used_once() {
        let list = [
            set("A", &["Arcade"], &["genre:rpg"]),
            set("B", &["Arcade"], &["genre:rpg"]),
        ];
        for (old, name) in [("B", "A"), ("A", "B")] {
            assert_eq!(
                rename(&list, "Arcade", old, name).unwrap_or_default(),
                [set(name, &["Arcade"], &["genre:rpg"])]
            );
        }
    }

    #[test]
    fn saving_what_is_already_there_changes_nothing() {
        let list = [set(
            "RPGs",
            &["SNES", "Genesis"],
            &["genre:rpg", "players:1"],
        )];
        assert_eq!(
            rename(&list, "SNES", "RPGs", " RPGs ").unwrap_or_default(),
            list
        );
        assert_eq!(
            save(&list, "SNES", "RPGs", &strings(&["players:1", "genre:rpg"])).unwrap_or_default(),
            list
        );
    }

    #[test]
    fn deleting_the_last_system_drops_the_set() {
        let list = [set("RPGs", &["SNES"], &["genre:rpg"])];
        assert_eq!(delete(&list, "SNES", "RPGs"), Some(Vec::new()));
        assert_eq!(delete(&list, "SNES", "Other"), None);
    }
}
