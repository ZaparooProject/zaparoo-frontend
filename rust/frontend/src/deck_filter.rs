// Zaparoo Frontend
// Copyright (c) 2026 Wizzo Pty Ltd and the Zaparoo Project contributors.
// SPDX-License-Identifier: LicenseRef-PolyForm-Noncommercial-1.0.0
//
// The Hub's deck filter: which deck is chosen (`persist.hub.deck_filter`,
// kept in `frontend.toml`) and what Core says is in it. The Hub, a
// category's systems and a system's games read it
// (`zaparoo_app::deck_filter` holds the rules), and so does Search. Lists
// that are not part of the library's own tree (Favorites, Recents), and a
// search of one, stay whole.

use std::time::Duration;

use slint::ComponentHandle;
use zaparoo_app::deck_filter::{self as rules, Scope};
use zaparoo_core::client::{Client, ClientError};
use zaparoo_core::endpoints::systems_tagged::{tagged_args, SystemsTaggedEndpoint};
use zaparoo_core::media_types::{SystemsParams, SystemsResult};
use zaparoo_core::remote_resource::ResourceStatus;
use zaparoo_core::store::{Endpoint, Tag};

use crate::router::{lock, Ctx, Shared};
use crate::App;

/// What the watch asks for: the deck, and whether arcade games are narrowed
/// to vertical ones.
type Key = (String, bool);

#[derive(Debug, Default)]
pub struct State {
    key: Option<Key>,
    /// Bumped per watch, so a late answer cannot land in a newer one.
    seq: u64,
    /// What the deck holds; `None` until Core answers. Nothing is hidden
    /// from the Hub before then.
    scope: Option<Scope>,
    /// Bumped whenever the scope comes back different, so a list knows it
    /// was asked for before the deck changed.
    revision: u64,
    /// Core answered or refused; a cold start waits for either.
    settled: bool,
    watch: crate::scoped_task::ScopedTask,
    /// The choice in progress: its cue, and the screen it was made on.
    choosing: Option<(crate::cue::Wait, crate::Screen)>,
    /// A cold-start restore waits for the scope.
    restore_waiting: bool,
}

/// How long to wait before each new try for the deck's items, when Core
/// answered its systems but not those.
const ITEM_RETRIES: [Duration; 4] = [
    Duration::from_secs(1),
    Duration::from_secs(3),
    Duration::from_secs(10),
    Duration::from_secs(30),
];

/// The chosen deck's id, or `None` with the filter off.
pub(crate) fn active(shared: &Shared) -> Option<&str> {
    Some(shared.persist.hub.deck_filter.as_str()).filter(|id| !id.is_empty())
}

/// What a Browse list is narrowed to: the chosen deck and which state of
/// it. `None` with the filter off.
pub(crate) fn narrowing(shared: &Shared) -> Option<(String, u64)> {
    active(shared).map(|id| (id.to_string(), shared.deck_filter.revision))
}

/// Whether `deck_id` is the chosen deck.
pub(crate) fn is_active(shared: &Shared, deck_id: &str) -> bool {
    active(shared).is_some_and(|id| id.eq_ignore_ascii_case(deck_id))
}

/// What the Hub and the Systems screen are narrowed to.
pub(crate) fn scope(shared: &Shared) -> Option<&Scope> {
    active(shared).and(shared.deck_filter.scope.as_ref())
}

/// `tags` with the chosen deck's after them.
pub(crate) fn request_tags(shared: &Shared, mut tags: Vec<String>) -> Vec<String> {
    tags.extend(active(shared).map(rules::tag));
    tags
}

/// Whether the browse list on screen, or about to fill, lists the deck's
/// games flat. Core leaves folders out of a tag filter, so a folder listing
/// would keep every folder with none of the deck's games in it.
pub(crate) fn flat_browse(shared: &Shared) -> bool {
    active(shared).is_some() && shared.games.mode == crate::GamesMode::Browse && !shared.games.live
}

/// Core has said what the deck holds, or there is nothing to ask.
pub(crate) fn settled(shared: &Shared) -> bool {
    active(shared).is_none() || shared.deck_filter.settled
}

/// Hold a cold-start restore until the scope is in, so no unfiltered screen
/// shows first. False when there is nothing to wait for.
pub(crate) fn hold_restore(ctx: &Ctx) -> bool {
    let mut shared = lock(&ctx.shared);
    let hold = !settled(&shared);
    shared.deck_filter.restore_waiting = hold;
    hold
}

/// Set the chosen deck, or none. A screen on its way keeps the choice too:
/// going back to the one it left must not bring an older one back.
fn choose(shared: &mut Shared, deck_id: &str) {
    // The letters of a list fetched, or on their way, under the old choice.
    shared.letter_seq += 1;
    shared.letter_scope = None;
    shared.letter_buckets.clear();
    shared.persist.hub.deck_filter = deck_id.to_string();
    crate::navigation::update_source(|persist| persist.hub.deck_filter = deck_id.to_string());
}

/// The deck menus' row: filter the Hub by this deck, or stop.
pub(crate) fn toggle(ctx: &Ctx, app: &App, deck_id: &str) {
    if is_active(&lock(&ctx.shared), deck_id) {
        clear(ctx, app);
        return;
    }
    let source = app.global::<crate::Shell>().get_active_screen();
    let wait = crate::cue::begin(ctx, app, crate::AppCue::LoadingList, "", "");
    let superseded = {
        let mut shared = lock(&ctx.shared);
        choose(&mut shared, deck_id);
        shared.deck_filter.choosing.replace((wait, source))
    };
    if let Some((wait, _)) = superseded {
        crate::cue::end(ctx, app, wait);
    }
    save(ctx, app);
    restart(ctx, app);
}

/// The Hub's chip and Menu row: the chosen deck, by name.
pub(crate) fn menu_row(shared: &Shared) -> crate::MenuEntry {
    crate::router::menu_row_keyed("hub_deck_filter", "hub_deck_filter", &name(shared))
}

/// The chosen deck's name; empty until Core has listed the decks.
fn name(shared: &Shared) -> String {
    active(shared)
        .map(|id| crate::decks::name_of(shared, id))
        .unwrap_or_default()
}

/// What that chip opens: the list, titled as the chip is, that ends the
/// filter.
pub(crate) fn open_menu(ctx: &Ctx, app: &App) {
    let name = {
        let shared = lock(&ctx.shared);
        if active(&shared).is_none() {
            return;
        }
        name(&shared)
    };
    crate::router::present_list(
        ctx,
        app,
        crate::router::ListContext::HubPageMenu,
        "hub_deck_filter",
        vec![crate::router::menu_row("hub_filter_clear")],
    );
    app.global::<crate::Overlays>().set_list_arg(name.into());
}

/// Show the whole library again. From a deck's screen the user is taken to
/// the Hub, where the change is.
pub(crate) fn clear(ctx: &Ctx, app: &App) {
    drop_filter(ctx, app);
    if app.global::<crate::Shell>().get_active_screen() != crate::Screen::Hub {
        crate::router::go_home(ctx, app);
    }
}

/// Keep the choice in `frontend.toml`: `state.toml` is wiped when a `MiSTer`
/// is switched off.
fn save(ctx: &Ctx, app: &App) {
    if !crate::router::config_writable(ctx) {
        return;
    }
    let deck_id = lock(&ctx.shared).persist.hub.deck_filter.clone();
    if let Err(e) = zaparoo_core::config::save_deck_filter(&ctx.config_path, &deck_id) {
        tracing::warn!("saving the deck filter failed: {e}");
        crate::router::report_action_error(ctx, app, "setting", "");
    }
}

fn drop_filter(ctx: &Ctx, app: &App) {
    let choosing = {
        let mut shared = lock(&ctx.shared);
        choose(&mut shared, "");
        shared.deck_filter.choosing.take()
    };
    if let Some((wait, _)) = choosing {
        crate::cue::end(ctx, app, wait);
    }
    save(ctx, app);
    sync(ctx, app);
    refresh(ctx, app);
}

/// The deck list changed: a filter by a deck that is gone ends.
pub(crate) fn decks_listed(ctx: &Ctx, app: &App) {
    let gone = {
        let shared = lock(&ctx.shared);
        active(&shared).is_some_and(|id| {
            shared.decks.list.as_ref().is_some_and(|list| {
                !list
                    .iter()
                    .any(|deck| deck.deck_id.eq_ignore_ascii_case(id))
            })
        })
    };
    if gone {
        drop_filter(ctx, app);
        finish_waiting(ctx, app);
    }
}

/// Core's `decks.changed` for `deck_id`, or for any deck when empty.
pub(crate) fn deck_changed(ctx: &Ctx, app: &App, deck_id: &str) {
    let ours = {
        let shared = lock(&ctx.shared);
        active(&shared).is_some() && (deck_id.is_empty() || is_active(&shared, deck_id))
    };
    if ours {
        ctx.store.invalidate(&Tag::any(SystemsTaggedEndpoint::NAME));
        restart(ctx, app);
    }
}

/// Ask again, keeping what is shown until the answer is in.
fn restart(ctx: &Ctx, app: &App) {
    lock(&ctx.shared).deck_filter.key = None;
    sync(ctx, app);
}

/// Watch the chosen deck, or stop. Called once the catalog is in and
/// whenever the choice or the vertical filter changes.
pub(crate) fn sync(ctx: &Ctx, app: &App) {
    let (deck_id, vertical, seq) = {
        let mut shared = lock(&ctx.shared);
        let wanted = active(&shared).map(|id| (id.to_string(), crate::tate::active(&shared)));
        let state = &mut shared.deck_filter;
        if wanted.is_some() && wanted == state.key {
            return;
        }
        state.seq += 1;
        state.key.clone_from(&wanted);
        let Some((deck_id, vertical)) = wanted else {
            state.watch.cancel();
            state.scope = None;
            state.settled = false;
            return;
        };
        (deck_id, vertical, state.seq)
    };
    let args = tagged_args(vec![rules::tag(&deck_id)]);
    let resource = ctx.store.subscribe::<SystemsTaggedEndpoint>(args);
    let mut rx = resource.subscribe();
    let client = ctx.store.client();
    let weak = app.as_weak();
    let ctx2 = ctx.clone();
    let task = ctx.handle.spawn(async move {
        // The resource lives as long as the watch, so an index that
        // finishes refetches it in place.
        let _resource = resource;
        let mut retries = ITEM_RETRIES.iter();
        loop {
            let snapshot = rx.borrow_and_update().clone();
            let outcome = match snapshot {
                ResourceStatus::Ready(result) => {
                    Some(fetch_scope(&client, &deck_id, vertical, &result).await)
                }
                ResourceStatus::Errored { message, .. } => Some(Err(message)),
                ResourceStatus::Idle | ResourceStatus::Loading => None,
            };
            let retry = match &outcome {
                Some(Ok(scope)) if scope.knows_games() => {
                    retries = ITEM_RETRIES.iter();
                    None
                }
                Some(Ok(_)) => retries.next(),
                _ => None,
            };
            if let Some(outcome) = outcome {
                let ctx3 = ctx2.clone();
                let _ = weak.upgrade_in_event_loop(move |app| landed(&ctx3, &app, seq, outcome));
            }
            // The systems stay narrowed meanwhile. A new choice replaces the
            // watch, and its retries with it.
            let changed = match retry {
                Some(wait) => match tokio::time::timeout(*wait, rx.changed()).await {
                    Ok(changed) => changed,
                    Err(_) => continue,
                },
                None => rx.changed().await,
            };
            if changed.is_err() {
                return;
            }
        }
    });
    lock(&ctx.shared).deck_filter.watch.replace(task);
}

/// The rest of the scope once Core has counted the deck's systems: the
/// deck's items, and the vertical counts while that filter is on.
async fn fetch_scope(
    client: &Client,
    deck_id: &str,
    vertical: bool,
    result: &SystemsResult,
) -> Result<Scope, String> {
    let mut systems = crate::systems::catalog_systems(&result.systems);
    if vertical {
        let narrowed = client
            .systems(SystemsParams {
                tags: crate::tate::request_tags(vec![rules::tag(deck_id)], true),
                ..SystemsParams::default()
            })
            .await
            .map_err(|e: ClientError| e.message)?;
        systems = zaparoo_app::tate::narrow_list(systems, &crate::tate::counts_of(&narrowed));
    }
    let games = match client.deck_get(deck_id).await {
        Ok(deck) => Some(
            deck.items
                .into_iter()
                .filter_map(|item| item.media)
                .map(|media| (media.system, media.path))
                .collect(),
        ),
        Err(e) => {
            tracing::warn!("deck filter: decks.get failed: {}", e.message);
            None
        }
    };
    Ok(Scope::new(
        systems.iter().map(|system| {
            (
                system.id.as_str(),
                system.category.as_str(),
                system.media_count.unwrap_or(0),
            )
        }),
        games,
    ))
}

fn landed(ctx: &Ctx, app: &App, seq: u64, outcome: Result<Scope, String>) {
    let (failed, changed, choosing) = {
        let mut shared = lock(&ctx.shared);
        let state = &mut shared.deck_filter;
        if state.seq != seq {
            return;
        }
        state.settled = true;
        let choosing = state.choosing.take();
        match outcome {
            Ok(scope) => {
                let changed = state.scope.as_ref() != Some(&scope);
                state.scope = Some(scope);
                state.revision += u64::from(changed);
                (false, changed, choosing)
            }
            Err(message) => {
                tracing::warn!("deck filter: {message}");
                (true, false, choosing)
            }
        }
    };
    if let Some((wait, source)) = choosing {
        crate::cue::end(ctx, app, wait);
        if failed {
            // The user asked for it just now: say so, and leave the
            // library whole rather than half filtered.
            let name = name(&lock(&ctx.shared));
            drop_filter(ctx, app);
            crate::router::report_action_error(ctx, app, "deck_list", &name);
            return;
        }
        refresh(ctx, app);
        let shell = app.global::<crate::Shell>();
        if source != crate::Screen::Hub
            && shell.get_active_screen() == source
            && !shell.get_transitioning()
        {
            crate::router::go_home(ctx, app);
        }
        return;
    }
    if changed {
        refresh(ctx, app);
    }
    finish_waiting(ctx, app);
}

/// Core's answer for the chosen deck, for tests without a Core.
#[cfg(all(test, feature = "mister"))]
pub(crate) fn land(ctx: &Ctx, app: &App, scope: Scope) {
    let seq = lock(&ctx.shared).deck_filter.seq;
    landed(ctx, app, seq, Ok(scope));
}

/// Carry on a cold start that waited for the scope.
fn finish_waiting(ctx: &Ctx, app: &App) {
    let held = std::mem::take(&mut lock(&ctx.shared).deck_filter.restore_waiting);
    if held && crate::router::restoring(app) {
        crate::restore_screens(ctx, app);
    } else {
        crate::hub::finish_start(ctx, app);
    }
}

/// Redraw what the filter narrows, on screen or kept for Back.
fn refresh(ctx: &Ctx, app: &App) {
    crate::hub::rebuild_keeping_focus(ctx, app);
    if crate::navigation::active() {
        // The route owns the lists. A Browse fill on its way, or the list
        // a cancel goes back to, sees that the filter changed and refills.
        return;
    }
    if lock(&ctx.shared).systems_model.mode == crate::SystemsMode::Category {
        if app.global::<crate::Shell>().get_active_screen() == crate::Screen::Systems {
            crate::systems::reproject(ctx, app);
        } else {
            let _ = crate::systems::reproject_rows(ctx, app);
        }
    }
    let browsing = {
        let shared = lock(&ctx.shared);
        shared.games.mode == crate::GamesMode::Browse && !shared.games.live
    };
    if browsing && !crate::router::restoring(app) {
        crate::games::refresh_visibility(ctx, app);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use zaparoo_core::media_types::SystemInfo;

    fn shared() -> Shared {
        let mut shared = Shared::new(
            zaparoo_core::persist::PersistedState::default(),
            false,
            vec![],
            vec![],
            String::new(),
            std::path::PathBuf::new(),
        );
        shared.systems = [("SNES", "Console"), ("NES", "Console"), ("CPS", "Arcade")]
            .into_iter()
            .map(|(id, category)| SystemInfo {
                id: id.into(),
                name: id.into(),
                category: category.into(),
                media_count: Some(40),
                ..SystemInfo::default()
            })
            .collect();
        shared
    }

    fn systems(shared: &Shared, category: &str) -> Vec<(String, Option<u32>)> {
        crate::systems::project(shared, category)
            .into_iter()
            .map(|row| (row.id, row.media_count))
            .collect()
    }

    #[test]
    fn a_chosen_deck_narrows_systems_and_requests_until_it_is_cleared() {
        let mut shared = shared();
        shared.games.mode = crate::GamesMode::Browse;
        assert_eq!(systems(&shared, "Console").len(), 2);
        assert!(settled(&shared) && !flat_browse(&shared));
        assert!(request_tags(&shared, Vec::new()).is_empty());

        shared.persist.hub.deck_filter = "abc".into();
        // Until Core answers, nothing is hidden and a cold start waits.
        assert!(!settled(&shared));
        assert_eq!(systems(&shared, "Console").len(), 2);

        shared.deck_filter.settled = true;
        shared.deck_filter.scope = Some(Scope::new([("SNES", "Console", 3)], Some(vec![])));
        assert_eq!(systems(&shared, "Console"), [("SNES".to_string(), Some(3))]);
        assert!(systems(&shared, "Arcade").is_empty());
        assert!(settled(&shared) && flat_browse(&shared) && is_active(&shared, "ABC"));
        assert_eq!(
            request_tags(&shared, vec!["genre:rpg".into()]),
            ["genre:rpg", "user:deck:abc"]
        );

        // The Hub names the deck once Core has listed it.
        let row = menu_row(&shared);
        assert_eq!(
            (row.label_key.as_str(), row.label.as_str()),
            ("hub_deck_filter", "")
        );
        shared.decks.list = Some(vec![zaparoo_core::collections::Deck {
            deck_id: "abc".into(),
            name: "RPGs".into(),
            ..Default::default()
        }]);
        assert_eq!(menu_row(&shared).label, "RPGs");

        // A folder read from disk is not part of the library.
        shared.games.live = true;
        assert!(!flat_browse(&shared));

        shared.persist.hub.deck_filter.clear();
        assert_eq!(systems(&shared, "Console").len(), 2);
    }
}
