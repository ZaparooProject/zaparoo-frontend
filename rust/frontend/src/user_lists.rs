// Zaparoo Frontend
// Copyright (c) 2026 Wizzo Pty Ltd and the Zaparoo Project contributors.
// SPDX-License-Identifier: LicenseRef-PolyForm-Noncommercial-1.0.0
//
// The built-in lists' screens: Favorites, Liked, Play later and Disliked
// share the Favorites list screen and its systems screen, and this says
// which list is on them and where each keeps its state. Favorites keeps the
// sections and settings it had before the other lists (`persist.favorites`,
// `persist.favorite_systems`, `favorites_sort` in the config, the
// `favorites_grouping` setting); the others keep their places in
// `persist.lists` and their order and grouping in the config
// (`config_keys`), which survives a power cycle on `MiSTer`.

use slint::ComponentHandle;
use zaparoo_app::list_groups::ListGrouping;
use zaparoo_app::user_flags::Flag;
use zaparoo_app::user_lists::{self as rules, ListSort};
use zaparoo_core::collections::UserList;
use zaparoo_core::persist::{PersistedState, UserListState};

use crate::router::Shared;
use crate::App;

/// The list the list screens show.
pub(crate) fn active(shared: &Shared) -> Flag {
    Flag::from_tag_value(shared.persist.lists.active.trim()).unwrap_or(Flag::Favorite)
}

/// Put `flag` on the list screens and name it to the views.
pub(crate) fn set_active(shared: &mut Shared, app: &App, flag: Flag) {
    flag.tag_value()
        .clone_into(&mut shared.persist.lists.active);
    publish(app, flag);
}

/// Name the list to the views, which title and word the screens by it.
pub(crate) fn publish(app: &App, flag: Flag) {
    app.global::<crate::Shell>()
        .set_active_list(crate::router::user_flag(flag));
}

/// The Core client's name for a list.
pub(crate) const fn user_list(flag: Flag) -> UserList {
    match flag {
        Flag::Favorite => UserList::Favorite,
        Flag::Like => UserList::Liked,
        Flag::Dislike => UserList::Disliked,
        Flag::PlayLater => UserList::PlayLater,
    }
}

/// A list's `[settings]` keys for its order and its grouping; None for
/// Favorites, whose own keys predate the other lists.
pub(crate) const fn config_keys(flag: Flag) -> Option<(&'static str, &'static str)> {
    match flag {
        Flag::Favorite => None,
        Flag::Like => Some(("liked_sort", "liked_grouping")),
        Flag::Dislike => Some(("disliked_sort", "disliked_grouping")),
        Flag::PlayLater => Some(("play_later_sort", "play_later_grouping")),
    }
}

fn state(persist: &PersistedState, flag: Flag) -> Option<&UserListState> {
    match flag {
        Flag::Favorite => None,
        Flag::Like => Some(&persist.lists.liked),
        Flag::Dislike => Some(&persist.lists.disliked),
        Flag::PlayLater => Some(&persist.lists.play_later),
    }
}

fn state_mut(persist: &mut PersistedState, flag: Flag) -> Option<&mut UserListState> {
    match flag {
        Flag::Favorite => None,
        Flag::Like => Some(&mut persist.lists.liked),
        Flag::Dislike => Some(&mut persist.lists.disliked),
        Flag::PlayLater => Some(&mut persist.lists.play_later),
    }
}

/// A list's order.
pub(crate) fn sort(shared: &Shared, flag: Flag) -> ListSort {
    state(&shared.persist, flag).map_or_else(
        || rules::sort_for(flag, &shared.favorites_sort),
        |list| rules::sort_for(flag, &list.sort),
    )
}

/// The active list's order as Core's sort argument.
pub(crate) fn core_sort(shared: &Shared) -> Option<String> {
    sort(shared, active(shared)).core_sort().map(str::to_string)
}

/// Keep a list's new order. Favorites' lives in the config, which the
/// caller writes; true when it changed.
pub(crate) fn set_sort(shared: &mut Shared, flag: Flag, sort: ListSort) -> bool {
    if self::sort(shared, flag) == sort {
        return false;
    }
    match state_mut(&mut shared.persist, flag) {
        Some(list) => sort.token().clone_into(&mut list.sort),
        // The config keeps Core's default as no value, as it always has.
        None => {
            shared.favorites_sort = match sort {
                ListSort::Default => String::new(),
                ListSort::Name | ListSort::Added => sort.token().to_string(),
            };
        }
    }
    true
}

/// How a list is grouped: the plain list, the systems that hold it, or
/// its groups by a tag.
pub(crate) fn grouping(shared: &Shared, flag: Flag) -> ListGrouping {
    state(&shared.persist, flag).map_or_else(
        || rules::grouping(&shared.persist.settings.favorites_grouping),
        |list| rules::grouping(&list.grouping),
    )
}

/// Keep a list's new grouping; true when it changed. A new grouping
/// forgets the group the list was left on, which named a group of the old
/// one.
pub(crate) fn set_grouping(shared: &mut Shared, flag: Flag, grouping: ListGrouping) -> bool {
    if self::grouping(shared, flag) == grouping {
        return false;
    }
    let value = grouping.token();
    match state_mut(&mut shared.persist, flag) {
        Some(list) => value.clone_into(&mut list.grouping),
        None => value.clone_into(&mut shared.persist.settings.favorites_grouping),
    }
    reset_groups(&mut shared.persist, flag);
    true
}

/// A list's stored order and grouping, as the config keeps them; None for
/// Favorites.
pub(crate) fn stored_view(persist: &PersistedState, flag: Flag) -> Option<(String, String)> {
    state(persist, flag).map(|list| (list.sort.clone(), list.grouping.clone()))
}

/// The game focused on a list, and the first row its list layout shows.
pub(crate) fn games_focus(persist: &PersistedState, flag: Flag) -> (String, Option<usize>) {
    state(persist, flag).map_or_else(
        || {
            (
                persist.favorites.selected_path.clone(),
                persist.favorites.list_top,
            )
        },
        |list| (list.selected_path.clone(), list.list_top),
    )
}

pub(crate) fn set_games_path(persist: &mut PersistedState, flag: Flag, path: String) {
    match state_mut(persist, flag) {
        Some(list) => list.selected_path = path,
        None => persist.favorites.selected_path = path,
    }
}

pub(crate) fn set_games_top(persist: &mut PersistedState, flag: Flag, top: Option<usize>) {
    match state_mut(persist, flag) {
        Some(list) => list.list_top = top,
        None => persist.favorites.list_top = top,
    }
}

/// Forget where a list's games were left: a fresh entry starts at the top.
pub(crate) fn reset_games(persist: &mut PersistedState, flag: Flag) {
    set_games_path(persist, flag, String::new());
    set_games_top(persist, flag, None);
}

/// The system focused on a list's systems screen, and its list's top row.
pub(crate) fn systems_focus(persist: &PersistedState, flag: Flag) -> (String, Option<usize>) {
    state(persist, flag).map_or_else(
        || {
            (
                persist.favorite_systems.selected_path.clone(),
                persist.favorite_systems.list_top,
            )
        },
        |list| (list.system_id.clone(), list.systems_list_top),
    )
}

pub(crate) fn set_systems_path(persist: &mut PersistedState, flag: Flag, system_id: String) {
    match state_mut(persist, flag) {
        Some(list) => list.system_id = system_id,
        None => persist.favorite_systems.selected_path = system_id,
    }
}

pub(crate) fn set_systems_top(persist: &mut PersistedState, flag: Flag, top: Option<usize>) {
    match state_mut(persist, flag) {
        Some(list) => list.systems_list_top = top,
        None => persist.favorite_systems.list_top = top,
    }
}

pub(crate) fn reset_systems(persist: &mut PersistedState, flag: Flag) {
    set_systems_path(persist, flag, String::new());
    set_systems_top(persist, flag, None);
}

/// The group focused on a list's groups screen, which is also the group
/// its games were entered for, and that screen's list top.
pub(crate) fn groups_focus(persist: &PersistedState, flag: Flag) -> (String, Option<usize>) {
    state(persist, flag).map_or_else(
        || {
            (
                persist.favorite_groups.selected_group.clone(),
                persist.favorite_groups.list_top,
            )
        },
        |list| (list.group.clone(), list.groups_list_top),
    )
}

pub(crate) fn set_groups_key(persist: &mut PersistedState, flag: Flag, key: String) {
    match state_mut(persist, flag) {
        Some(list) => list.group = key,
        None => persist.favorite_groups.selected_group = key,
    }
}

pub(crate) fn set_groups_top(persist: &mut PersistedState, flag: Flag, top: Option<usize>) {
    match state_mut(persist, flag) {
        Some(list) => list.groups_list_top = top,
        None => persist.favorite_groups.list_top = top,
    }
}

pub(crate) fn reset_groups(persist: &mut PersistedState, flag: Flag) {
    set_groups_key(persist, flag, String::new());
    set_groups_top(persist, flag, None);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn favorites_keep_their_old_sections_and_the_others_their_own() {
        let mut persist = PersistedState::default();
        set_games_path(&mut persist, Flag::Favorite, "/fav.nes".into());
        set_games_path(&mut persist, Flag::Like, "/liked.nes".into());
        set_systems_path(&mut persist, Flag::PlayLater, "SNES".into());
        set_systems_top(&mut persist, Flag::Favorite, Some(2));
        assert_eq!(persist.favorites.selected_path, "/fav.nes");
        assert_eq!(persist.lists.liked.selected_path, "/liked.nes");
        assert_eq!(persist.lists.play_later.system_id, "SNES");
        assert_eq!(persist.favorite_systems.list_top, Some(2));
        assert_eq!(
            games_focus(&persist, Flag::Like),
            ("/liked.nes".to_string(), None)
        );
        reset_games(&mut persist, Flag::Like);
        assert_eq!(games_focus(&persist, Flag::Like), (String::new(), None));
        assert_eq!(persist.lists.disliked, UserListState::default());
        set_groups_key(&mut persist, Flag::Favorite, "publisher:capcom".into());
        set_groups_top(&mut persist, Flag::Dislike, Some(3));
        assert_eq!(persist.favorite_groups.selected_group, "publisher:capcom");
        assert_eq!(
            groups_focus(&persist, Flag::Dislike),
            (String::new(), Some(3))
        );
        reset_groups(&mut persist, Flag::Favorite);
        assert_eq!(
            groups_focus(&persist, Flag::Favorite),
            (String::new(), None)
        );
    }
}
