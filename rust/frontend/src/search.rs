// Zaparoo Frontend
// Copyright (c) 2026 Wizzo Pty Ltd and the Zaparoo Project contributors.
// SPDX-License-Identifier: LicenseRef-PolyForm-Noncommercial-1.0.0
//
// The Search screen driver: the query being typed, its system and tag
// filters, the pane of recent searches or live matches, and the routes in
// (the Hub tile, "Search here" on a browse screen) and out (results,
// back). The search
// itself is held in `persist.search`, so the results list and a cold
// start read the same one. Rules live in `zaparoo_app::search`.

use std::time::Duration;

use slint::{ComponentHandle, SharedString};
use zaparoo_app::keyboard::{Key, Layer, Layers};
use zaparoo_app::search::{self as rules, Count, Focus, Landing, Scope, Shape, Zone};
use zaparoo_core::endpoints::media_search::{MediaSearchEndpoint, SearchArgs};
use zaparoo_core::input_actions::actions;
use zaparoo_core::media_types::MediaSearchResult;
use zaparoo_core::remote_resource::ResourceStatus;

use crate::browse_filter::Target;
use crate::keyboard::{Flash, Keyboard, Press};
use crate::navigation::EntryMode;
use crate::router::{lock, menu_header, menu_row_keyed, menu_value, Ctx, ListContext, Shared};
use zaparoo_app::user_flags::Flag;

use crate::{App, SearchInput, SearchPane, SearchPaneRow, SearchScope, SearchView, SearchZone};

/// The held West button or Backspace key: delete, repeating while held.
pub(crate) const DELETE: &str = zaparoo_app::input::TEXT_DELETE;
/// A held Accept on a key that types or deletes.
const KEY: &str = zaparoo_app::input::TEXT_KEY;

/// One live match in the pane.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Preview {
    name: String,
    system: String,
    path: String,
}

#[derive(Debug)]
#[allow(
    clippy::struct_excessive_bools,
    reason = "independent facts about the preview and the route, not one state"
)]
pub struct Model {
    keyboard: Keyboard,
    focus: Focus,
    preview: Vec<Preview>,
    count: Option<Count>,
    searching: bool,
    failed: bool,
    /// Bumped per edit so a late preview cannot fill a newer search.
    seq: u64,
    task: crate::scoped_task::ScopedTask,
    /// First pane row on show.
    pane_top: usize,
    /// The key held down for its press cue.
    flash: Flash,
    /// The screen a scoped search opened on is still loaded behind it, so
    /// Back can return without refetching.
    source_intact: bool,
    /// The system changed: once its tag list lands, drop the tags it lacks.
    prune_pending: bool,
}

impl Default for Model {
    fn default() -> Self {
        Self {
            keyboard: Keyboard::new(Layers::Basic, rules::QUERY_MAX_CHARS),
            focus: Focus::default(),
            preview: Vec::new(),
            count: None,
            searching: false,
            failed: false,
            seq: 0,
            task: crate::scoped_task::ScopedTask::default(),
            pane_top: 0,
            flash: Flash::default(),
            source_intact: false,
            prune_pending: false,
        }
    }
}

/// What "Search here" limited the search to.
pub(crate) fn scope(shared: &Shared) -> Scope {
    let search = &shared.persist.search;
    if search.scoped {
        Scope::from_token(&search.scope_kind)
    } else {
        Scope::None
    }
}

/// The tags the user chose. A Hub tile's go to Core as written; the
/// picker's are held to what it can produce.
fn chosen_tags(shared: &Shared) -> Vec<String> {
    let search = &shared.persist.search;
    if as_written(shared) {
        rules::tile_list(&search.tags)
    } else {
        zaparoo_app::browse_filter::normalize(&search.tags)
    }
}

/// Whether the search's tags are a Hub tile's or a Game Info tag's, kept
/// as written, including the ones the tags picker has no category for.
pub(crate) fn as_written(shared: &Shared) -> bool {
    shared.persist.search.from_hub || crate::game_info::drilled(shared)
}

/// The search's tags as the Tags field and its picker see them: the
/// picker's, then, for a search kept as written, the ones it cannot show.
pub(crate) fn field_tags(shared: &Shared) -> Vec<String> {
    let tags = &shared.persist.search.tags;
    if as_written(shared) {
        rules::search_tags(tags)
    } else {
        zaparoo_app::browse_filter::normalize(tags)
    }
}

/// The search as Core's request, shared by the preview and the results so
/// both read one cached first page.
pub(crate) fn args(shared: &Shared) -> SearchArgs {
    args_with(shared, vertical(shared))
}

/// The search as the results' fill asked for it: the vertical decision is
/// the one the first page made, so later pages follow the same cursor.
pub(crate) fn fill_args(shared: &Shared) -> SearchArgs {
    args_with(shared, shared.games.vertical)
}

fn args_with(shared: &Shared, vertical: bool) -> SearchArgs {
    let search = &shared.persist.search;
    let chosen = chosen_tags(shared);
    let include_hidden = rules::includes_hidden(shared.show_hidden, &chosen);
    let mut tags = scope(shared).request_tags(chosen);
    // While the Hub is filtered by a deck, a search finds that deck's games.
    // A list's own search does not: the list on screen is not narrowed.
    if scope(shared).list().is_none() {
        tags = crate::deck_filter::request_tags(shared, tags);
    }
    SearchArgs {
        query: rules::query_text(&search.query).to_string(),
        systems: SearchArgs::systems(&search.systems),
        include_hidden,
        // The vertical pair, like the deck's tag, narrows a search that is
        // already one (`can_search` counts neither), across arcade systems
        // only.
        tags: crate::tate::request_tags(tags, vertical),
        path_prefix: search.scope_path.clone(),
        max_results: rules::PREVIEW_LIMIT,
        sort: rules::RESULT_SORT.to_string(),
    }
}

/// Whether the search applies the TATE vertical filter: its system scope
/// is arcade systems only.
pub(crate) fn vertical(shared: &Shared) -> bool {
    crate::tate::applies(shared, &SearchArgs::systems(&shared.persist.search.systems))
}

fn can_search(shared: &Shared) -> bool {
    let search = &shared.persist.search;
    rules::can_search(
        &search.query,
        &search.systems,
        &scope(shared).request_tags(chosen_tags(shared)),
        &search.scope_path,
    )
}

/// The system's name as every other screen words it.
fn system_name(shared: &Shared, system_id: &str) -> String {
    crate::systems::display_name(shared, system_id)
}

fn tag_labels(shared: &Shared, tags: &[String]) -> Vec<String> {
    tags.iter()
        .map(|tag| crate::browse_filter::search_tag_label(shared, tag))
        .collect()
}

/// The results screen's title in two parts around the scope: the query in
/// quotes and the systems or folder, then the tags. A category or
/// favorites scope is named between them by the view, in the reader's
/// language; a category's systems are not listed, as the category names
/// them.
pub(crate) fn results_title_parts(shared: &Shared) -> (String, String) {
    let search = &shared.persist.search;
    let mut head = Vec::new();
    let query = rules::query_text(&search.query);
    if !query.is_empty() {
        head.push(format!("\u{201c}{query}\u{201d}"));
    }
    if scope(shared) != Scope::Category {
        head.extend(search.systems.iter().map(|id| system_name(shared, id)));
    }
    if !search.scope_name.is_empty() {
        head.push(search.scope_name.clone());
    }
    let tail = if as_written(shared) {
        tag_labels(shared, &rules::tile_list(&search.tags))
    } else {
        tag_labels(shared, &search.tags)
    };
    (head.join(" \u{b7} "), tail.join(" \u{b7} "))
}

/// The results screen's title without a category or favorites scope:
/// the query in quotes, then whatever narrows it. Empty when a search has
/// nothing to name, which the view words.
pub(crate) fn results_title(shared: &Shared) -> String {
    match results_title_parts(shared) {
        (head, tail) if head.is_empty() => tail,
        (head, tail) if tail.is_empty() => head,
        (head, tail) => format!("{head} \u{b7} {tail}"),
    }
}

/// The scope as the views name it.
pub(crate) fn view_scope(shared: &Shared) -> SearchScope {
    match scope(shared) {
        Scope::None => SearchScope::None,
        Scope::Browse if shared.persist.search.scope_path.is_empty() => SearchScope::System,
        Scope::Browse => SearchScope::Folder,
        Scope::Category => SearchScope::Category,
        Scope::List(_) | Scope::ListSystems(_) => SearchScope::List,
    }
}

/// The list a list scope searches, for the views to name; Favorites when
/// the scope is not a list's.
pub(crate) fn view_scope_list(shared: &Shared) -> crate::UserFlag {
    crate::router::user_flag(scope(shared).list().unwrap_or(Flag::Favorite))
}

/// Publish the results' title, and the parts the view composes it from
/// when the scope is one only the view can name.
pub(crate) fn publish_results_title(view: &crate::GamesView, shared: &Shared) {
    let (head, tail) = results_title_parts(shared);
    view.set_title(SharedString::from(results_title(shared)));
    view.set_title_head(SharedString::from(head));
    view.set_title_tail(SharedString::from(tail));
    view.set_search_scope(view_scope(shared));
    view.set_search_list(view_scope_list(shared));
    view.set_search_category(SharedString::from(
        shared.persist.search.scope_category.as_str(),
    ));
}

/// Whether the pane has room: not at 240p, and not on a rotated scene or
/// one narrower than 4:3, where the keyboard needs the whole width.
fn pane_collapsed(app: &App) -> bool {
    let sizing = app.global::<crate::Sizing>();
    sizing.get_tier_240()
        || sizing.get_swap_axes()
        || sizing.get_screen_width() < sizing.get_screen_height() * 1.3
}

/// What the pane lists: recent searches while there is nothing to search
/// on, matches once there is.
fn pane_kind(shared: &Shared) -> SearchPane {
    if can_search(shared) {
        SearchPane::Preview
    } else if shared.persist.search.scoped {
        SearchPane::None
    } else {
        SearchPane::Recents
    }
}

fn pane_rows(shared: &Shared) -> Vec<SearchPaneRow> {
    let row = |title: &str, detail: &str| SearchPaneRow {
        title: SharedString::from(title),
        detail: SharedString::from(detail),
    };
    match pane_kind(shared) {
        SearchPane::None => Vec::new(),
        SearchPane::Preview => shared
            .search
            .preview
            .iter()
            .map(|p| {
                // The system is worth naming only when several are searched.
                let detail = if shared.persist.search.systems.len() == 1 {
                    ""
                } else {
                    p.system.as_str()
                };
                row(&p.name, detail)
            })
            .collect(),
        SearchPane::Recents => shared
            .persist
            .search
            .recent
            .iter()
            .map(|recent| {
                let mut filters: Vec<String> = recent
                    .systems
                    .iter()
                    .map(|id| system_name(shared, id))
                    .collect();
                filters.extend(recent.tags.iter().map(|tag| {
                    let value = tag.split_once(':').map_or(tag.as_str(), |(_, v)| v);
                    zaparoo_app::browse_filter::display_label("", value)
                }));
                let filters = filters.join(" \u{b7} ");
                if recent.query.is_empty() {
                    row(&filters, "")
                } else {
                    row(&recent.query, &filters)
                }
            })
            .collect(),
    }
}

/// The recent searches end in a Clear row, one more stop past the rows.
fn pane_has_clear(shared: &Shared) -> bool {
    pane_kind(shared) == SearchPane::Recents && !shared.persist.search.recent.is_empty()
}

fn shape(app: &App, shared: &Shared) -> Shape {
    Shape {
        scoped: shared.persist.search.scoped,
        pane_rows: if pane_collapsed(app) {
            0
        } else {
            pane_rows(shared).len() + usize::from(pane_has_clear(shared))
        },
    }
}

fn zone(zone: Zone) -> SearchZone {
    match zone {
        Zone::System => SearchZone::System,
        Zone::Filter => SearchZone::Filter,
        Zone::Keys => SearchZone::Keys,
        Zone::Pane => SearchZone::Pane,
    }
}

/// Paint the screen from the model. Cheap enough to run on every press.
pub(crate) fn render(ctx: &Ctx, app: &App) {
    let collapsed = pane_collapsed(app);
    let mut shared = lock(&ctx.shared);
    let shape = shape(app, &shared);
    shared.search.focus = rules::settle(shared.search.focus, shape);
    let focus = shared.search.focus;
    // Keep the focused pane row inside the window; the Clear row sits
    // below the rows and scrolls nothing.
    let rows = pane_rows(&shared);
    let visible = usize::try_from(app.global::<SearchView>().get_pane_fit())
        .unwrap_or(1)
        .max(1);
    let on_clear = focus.zone == Zone::Pane && focus.pane_index >= rows.len();
    let listed = focus.pane_index.min(rows.len().saturating_sub(1));
    shared.search.pane_top = if focus.zone == Zone::Pane {
        rules::window_top(shared.search.pane_top, listed, rows.len(), visible)
    } else {
        0
    };
    let shared = &*shared;
    let search = &shared.persist.search;
    let model = &shared.search;
    let view = app.global::<SearchView>();
    let (before, at, after) = model.keyboard.display();
    view.set_before(before);
    view.set_at(at);
    view.set_after(after);
    view.set_scope(view_scope(shared));
    view.set_scope_list(view_scope_list(shared));
    view.set_scope_category(SharedString::from(search.scope_category.as_str()));
    view.set_system_name(SharedString::from(
        search
            .systems
            .iter()
            .map(|id| system_name(shared, id))
            .collect::<Vec<_>>()
            .join(", "),
    ));
    view.set_scope_name(SharedString::from(search.scope_name.as_str()));
    view.set_filter_text(SharedString::from(
        crate::browse_filter::search_summary(shared).unwrap_or_default(),
    ));
    view.set_filter_vertical(vertical(shared));
    view.set_filter_values(i32::try_from(field_tags(shared).len()).unwrap_or(0));
    crate::view_model::publish(&view.get_keys(), model.keyboard.cells(), |rows| {
        view.set_keys(rows);
    });
    view.set_key_rows(i32::try_from(model.keyboard.row_count()).unwrap_or(4));
    view.set_shift_active(model.keyboard.layer() == Layer::Upper);
    view.set_symbols_active(model.keyboard.layer() == Layer::Symbols);
    view.set_key_index(i32::try_from(model.keyboard.index()).unwrap_or(0));
    view.set_key_kind(model.keyboard.key_kind());
    view.set_pressed_key(model.flash.index());
    view.set_zone(zone(focus.zone));
    view.set_pane_index(i32::try_from(focus.pane_index).unwrap_or(0));
    view.set_pane_top(i32::try_from(model.pane_top).unwrap_or(0));
    view.set_pane_clear(pane_has_clear(shared));
    view.set_pane_on_clear(on_clear);
    view.set_pane(pane_kind(shared));
    crate::view_model::publish(&view.get_pane_rows(), rows, |rows| {
        view.set_pane_rows(rows);
    });
    view.set_pane_collapsed(collapsed);
    let (known, count, more) = match model.count {
        Some(Count::Exact(n)) => (true, n, false),
        Some(Count::AtLeast(n)) => (true, n, true),
        None => (false, 0, false),
    };
    view.set_count_known(known);
    view.set_count(i32::try_from(count).unwrap_or(i32::MAX));
    view.set_count_more(more);
    view.set_searching(model.searching);
    view.set_failed(model.failed);
    view.set_can_search(can_search(shared));
}

/// Show the screen with the model as it stands.
fn show(ctx: &Ctx, app: &App, direction: i32) {
    {
        let mut shared = lock(&ctx.shared);
        shared.persist.active_screen = crate::Screen::Search.token().to_string();
        let query = shared.persist.search.query.clone();
        shared.search.keyboard.set_text(&query);
        shared.search.flash.clear();
    }
    crate::router::save_persist(&ctx.shared);
    crate::browse_filter::begin_for(ctx, app, Target::Search);
    render(ctx, app);
    crate::router::transition_to_screen(app, crate::Screen::Search, direction);
    refresh_preview(ctx, app, false);
}

fn reset_model(shared: &mut Shared) {
    shared.search.task.cancel();
    let seq = shared.search.seq.wrapping_add(1);
    shared.search = Model {
        seq,
        ..Model::default()
    };
}

/// The Hub's Search tile. A fresh visit starts empty; a restore keeps the
/// search a cold start found on disk.
pub fn enter(ctx: &Ctx, app: &App, entry: EntryMode) {
    {
        let mut shared = lock(&ctx.shared);
        reset_model(&mut shared);
        crate::game_info::forget_drill(&mut shared);
        if entry == EntryMode::Fresh {
            shared.persist.search.reset();
        }
    }
    show(ctx, app, 1);
}

/// What "Search here" on the screen on show limits the search to.
#[derive(Debug, Default)]
struct Here {
    scope: Scope,
    systems: Vec<String>,
    tags: Vec<String>,
    category: String,
    path: String,
    name: String,
}

/// Whether the list's open group, if any, is one a search can carry.
/// Unknown is games missing a tag, which a search cannot ask for, so
/// Search here is not offered there.
pub(crate) fn group_searchable(shared: &Shared) -> bool {
    shared
        .games
        .list_group
        .as_ref()
        .is_none_or(|group| group.untagged().is_empty())
}

fn here(shared: &Shared, screen: crate::Screen) -> Option<Here> {
    use crate::{GamesMode, Screen, SystemsMode};
    let games = &shared.games;
    match screen {
        // The system on screen and, inside a folder, that folder, with the
        // folder's filter carried over.
        Screen::Games if games.mode == GamesMode::Browse && !games.system_id.is_empty() => {
            let path = games.browse_path.clone();
            let in_folder =
                zaparoo_app::media_list::at_folder_level(shared.persist.games.path_stack.len())
                    && !path.is_empty();
            Some(Here {
                scope: Scope::Browse,
                systems: vec![games.system_id.clone()],
                tags: crate::browse_filter::active_tags(shared),
                name: if in_folder {
                    zaparoo_app::media_list::folder_name_for_path(&path)
                } else {
                    String::new()
                },
                path: if in_folder { path } else { String::new() },
                ..Here::default()
            })
        }
        Screen::Favorites if games.mode == GamesMode::Favorites && group_searchable(shared) => {
            Some(Here {
                scope: Scope::List(crate::user_lists::active(shared)),
                systems: Some(games.list_system.trim())
                    .filter(|id| !id.is_empty())
                    .map(str::to_string)
                    .into_iter()
                    .collect(),
                // A group's games keep its filter.
                tags: games
                    .list_group
                    .as_ref()
                    .map(|group| group.tags.clone())
                    .unwrap_or_default(),
                ..Here::default()
            })
        }
        Screen::Systems if shared.systems_model.mode == SystemsMode::Category => {
            let systems: Vec<String> = shared
                .systems_model
                .rows
                .iter()
                .map(|row| row.id.clone())
                .collect();
            (!systems.is_empty()).then(|| Here {
                scope: Scope::Category,
                systems,
                category: shared.systems_model.category.clone(),
                ..Here::default()
            })
        }
        Screen::FavoriteSystems | Screen::ListGroups => Some(Here {
            scope: Scope::ListSystems(crate::user_lists::active(shared)),
            ..Here::default()
        }),
        _ => None,
    }
}

/// "Search here…" from a browse screen's Menu: the same screen, limited
/// to what that screen shows.
pub(crate) fn enter_scoped(ctx: &Ctx, app: &App) {
    let screen = app.global::<crate::Shell>().get_active_screen();
    {
        let mut shared = lock(&ctx.shared);
        let Some(here) = here(&shared, screen) else {
            return;
        };
        reset_model(&mut shared);
        crate::game_info::forget_drill(&mut shared);
        shared.search.source_intact = true;
        let search = &mut shared.persist.search;
        search.reset();
        search.scoped = true;
        search.scope_kind = here.scope.token();
        search.systems = here.systems;
        search.tags = here.tags;
        search.scope_category = here.category;
        search.scope_path = here.path;
        search.scope_name = here.name;
    }
    match screen {
        crate::Screen::Systems | crate::Screen::FavoriteSystems => {
            crate::systems::persist_selection(ctx);
        }
        _ => crate::games::flush_persist(ctx),
    }
    show(ctx, app, 1);
}

/// A saved search's Hub tile: straight to its results, with no stop on the
/// Search screen. `path` limits it to a folder. The search is the tile's, so
/// it is not added to the recent searches, and Back returns to the Hub.
pub(crate) fn enter_saved(
    ctx: &Ctx,
    app: &App,
    query: &str,
    systems: &[String],
    tags: &[String],
    path: &str,
) {
    {
        let mut shared = lock(&ctx.shared);
        reset_model(&mut shared);
        crate::game_info::forget_drill(&mut shared);
        let search = &mut shared.persist.search;
        search.reset();
        search.from_hub = true;
        search.query = rules::query_text(query).to_string();
        search.systems = rules::tile_list(systems);
        search.tags = rules::tile_list(tags);
        if !path.is_empty() {
            search.scope_name = zaparoo_app::media_list::folder_name_for_path(path);
            search.scope_path = path.to_string();
        }
        let query = search.query.clone();
        shared.search.keyboard.set_text(&query);
        shared.search.keyboard.focus(Key::Submit);
        if !can_search(&shared) {
            return;
        }
    }
    // The tag list names the tags in the results' title once it lands.
    crate::browse_filter::begin_for(ctx, app, Target::Search);
    crate::games::enter_search(ctx, app, EntryMode::Fresh);
}

/// A tag from Game Info: the game's system searched for that tag, straight
/// to the results. Back returns to Game Info (`game_info::return_from_drill`).
pub(crate) fn enter_tag(ctx: &Ctx, app: &App, system: &str, tag: &str) {
    {
        let mut shared = lock(&ctx.shared);
        reset_model(&mut shared);
        let search = &mut shared.persist.search;
        search.reset();
        search.systems = rules::tile_list(&[system.to_string()]);
        search.tags = rules::tile_list(&[tag.to_string()]);
        shared.search.keyboard.focus(Key::Submit);
        if !can_search(&shared) {
            return;
        }
    }
    // The tag list names the tag in the results' title once it lands.
    crate::browse_filter::begin_for(ctx, app, Target::Search);
    crate::games::enter_search(ctx, app, EntryMode::Fresh);
}

/// The search on screen as a Hub tile would hold it: query, systems, tags
/// and folder limit. The vertical pair is the filter's, never the tile's.
fn tile_parts(shared: &Shared) -> (String, Vec<String>, Vec<String>, String) {
    let search = &shared.persist.search;
    (
        rules::query_text(&search.query).to_string(),
        search.systems.clone(),
        scope(shared).request_tags(chosen_tags(shared)),
        search.scope_path.clone(),
    )
}

/// Whether the search on screen already has a Hub tile, so the results'
/// Menu offers "Remove from Hub".
pub(crate) fn on_hub(shared: &Shared) -> bool {
    let (query, systems, tags, path) = tile_parts(shared);
    crate::hub::has_search(shared, &query, &systems, &tags, &path)
}

/// "Save to Hub" / "Remove from Hub" in the results' Menu: pin the search
/// on screen as a tile named by the results' title, or take its tile back
/// off. The title is read back from the view, which names a category or
/// the favorites in the reader's language.
pub(crate) fn toggle_hub(ctx: &Ctx, app: &App) {
    let name = app
        .global::<crate::GamesView>()
        .invoke_display_title()
        .to_string();
    let (query, systems, tags, path) = tile_parts(&lock(&ctx.shared));
    crate::hub::toggle_search(ctx, app, &query, &systems, &tags, &path, &name);
}

/// Cold start on the results screen: rebuild the search behind it, then
/// fill the results where they were left.
pub fn restore_results(ctx: &Ctx, app: &App) {
    {
        let mut shared = lock(&ctx.shared);
        reset_model(&mut shared);
        let query = shared.persist.search.query.clone();
        shared.search.keyboard.set_text(&query);
        shared.search.keyboard.focus(Key::Submit);
    }
    crate::games::enter_search(ctx, app, EntryMode::Restore);
}

/// Edit search on the results: the Search screen with the search as it
/// is. Back there leaves as the results would have: a tag search Game Info
/// opened goes back to Game Info, a Hub tile's to the Hub.
pub(crate) fn edit(ctx: &Ctx, app: &App) {
    crate::games::flush_persist(ctx);
    return_from_results(ctx, app);
}

/// Back from the results: the search as it was, focus on the Search key.
pub(crate) fn return_from_results(ctx: &Ctx, app: &App) {
    lock(&ctx.shared).search.keyboard.focus(Key::Submit);
    show(ctx, app, -1);
}

/// The source screen came back after a cancelled route into the results.
pub(crate) fn resume(ctx: &Ctx, app: &App) {
    render(ctx, app);
}

/// Whether typed text belongs to the query right now: the screen is up
/// with nothing over it.
pub(crate) fn owns_input(app: &App) -> bool {
    crate::input::text_owner(app) == Some(crate::input::TextOwner::Search)
}

/// The query changed: keep the persisted copy in step and refetch.
fn edited(ctx: &Ctx, app: &App) {
    {
        let mut shared = lock(&ctx.shared);
        let text = shared.search.keyboard.text().to_string();
        shared.persist.search.query = text;
    }
    render(ctx, app);
    refresh_preview(ctx, app, true);
}

/// A character from a physical keyboard. Focus moves to the Search key so
/// Enter runs the search.
pub(crate) fn type_char(ctx: &Ctx, app: &App, c: char) {
    let press = {
        let mut shared = lock(&ctx.shared);
        let press = shared.search.keyboard.insert(c);
        shared.search.focus.zone = Zone::Keys;
        shared.search.keyboard.focus(Key::Submit);
        press
    };
    if press == Press::Edited {
        edited(ctx, app);
    } else {
        render(ctx, app);
    }
}

fn apply_press(ctx: &Ctx, app: &App, press: Press) {
    match press {
        Press::Edited => edited(ctx, app),
        Press::Layer | Press::Moved | Press::None => render(ctx, app),
        Press::Submit => submit(ctx, app),
    }
}

/// Hold the pressed key down for the press cue, then lift it.
fn flash_key(ctx: &Ctx, app: &App) {
    let index = lock(&ctx.shared).search.keyboard.index();
    crate::input::flash_key(
        ctx,
        app,
        index,
        |shared| &mut shared.search.flash,
        |app| app.global::<SearchView>().set_pressed_key(-1),
    );
}

/// Run the search: record it and open the results.
fn submit(ctx: &Ctx, app: &App) {
    {
        let mut shared = lock(&ctx.shared);
        if !can_search(&shared) {
            drop(shared);
            render(ctx, app);
            return;
        }
        shared.search.task.cancel();
        shared.search.seq = shared.search.seq.wrapping_add(1);
        shared.search.source_intact = false;
        let query = rules::query_text(&shared.persist.search.query).to_string();
        shared.persist.search.query = query;
        shared.persist.search.remember();
    }
    render(ctx, app);
    crate::games::enter_search(ctx, app, EntryMode::Fresh);
}

/// Open the results focused on one previewed match.
fn open_match(ctx: &Ctx, app: &App, index: usize) {
    let path = {
        let mut shared = lock(&ctx.shared);
        let Some(path) = shared.search.preview.get(index).map(|p| p.path.clone()) else {
            return;
        };
        shared.search.task.cancel();
        shared.search.seq = shared.search.seq.wrapping_add(1);
        shared.search.source_intact = false;
        shared.persist.search.remember();
        path
    };
    crate::games::enter_search_at(ctx, app, &path);
}

/// Accept on a pane row.
fn accept_pane(ctx: &Ctx, app: &App, index: usize) {
    let kind = pane_kind(&lock(&ctx.shared));
    match kind {
        SearchPane::Preview => open_match(ctx, app, index),
        SearchPane::Recents => {
            let picked = {
                let mut shared = lock(&ctx.shared);
                let Some(recent) = shared.persist.search.recent.get(index).cloned() else {
                    // The stop past the last search is the Clear row.
                    shared.persist.search.recent.clear();
                    shared.search.focus = Focus::default();
                    drop(shared);
                    crate::router::save_persist(&ctx.shared);
                    render(ctx, app);
                    return;
                };
                let search = &mut shared.persist.search;
                search.query.clone_from(&recent.query);
                search.systems.clone_from(&recent.systems);
                search.tags.clone_from(&recent.tags);
                shared.search.keyboard.set_text(&recent.query);
                shared.search.focus = Focus::default();
                shared.search.keyboard.focus(Key::Submit);
                recent
            };
            tracing::debug!(query = %picked.query, "recent search picked");
            submit(ctx, app);
        }
        SearchPane::None => {}
    }
}

/// Accept on the Filter field: open the picker, where a category set to
/// Any drops its value and Clear filter drops them all.
fn open_filter(ctx: &Ctx, app: &App) {
    crate::browse_filter::begin_for(ctx, app, Target::Search);
    crate::browse_filter::open(ctx, app);
}

/// Systems used lately, most recent first: the recent searches' own, then
/// the ones last browsed.
fn recent_systems(shared: &Shared) -> Vec<String> {
    shared
        .persist
        .search
        .recent
        .iter()
        .flat_map(|r| r.systems.clone())
        .chain(
            shared
                .persist
                .games
                .system_focus
                .iter()
                .map(|f| f.system_id.clone()),
        )
        .filter(|id| !id.is_empty())
        .collect()
}

/// The games a search of the system can find: the deck's while the Hub is
/// filtered by one, which are already narrowed to vertical ones.
fn picker_count(shared: &Shared, system: &zaparoo_core::media_types::SystemInfo) -> Option<u32> {
    crate::deck_filter::scope(shared).map_or_else(
        || crate::tate::count(shared, &system.id, &system.category, system.media_count),
        |deck| Some(deck.count(&system.id)),
    )
}

/// The system picker: every system with games under its manufacturer,
/// behind All systems and the ones used lately.
fn open_system_picker(ctx: &Ctx, app: &App) {
    use zaparoo_app::system_picker::{self as picker, Row, Section};
    let (rows, index) = {
        let shared = lock(&ctx.shared);
        // The picker holds one system; a search across several focuses All.
        let current = match shared.persist.search.systems.as_slice() {
            [only] => only.clone(),
            _ => String::new(),
        };
        let systems: Vec<picker::System> = shared
            .systems
            .iter()
            .filter(|s| s.zap_script.trim().is_empty() && s.media_count != Some(0))
            .filter(|s| crate::deck_filter::scope(&shared).is_none_or(|d| d.has_system(&s.id)))
            .map(|s| picker::System {
                id: s.id.clone(),
                name: system_name(&shared, &s.id),
                manufacturer: s.manufacturer.clone().unwrap_or_default(),
                games: picker_count(&shared, s),
            })
            .collect();
        let mut rows = vec![menu_row_keyed("all", "search:all_systems", "")];
        let mut index = 0;
        for row in picker::rows(&systems, &recent_systems(&shared)) {
            rows.push(match row {
                Row::Header(Section::Recent) => menu_header("section:recent", ""),
                Row::Header(Section::Other) => menu_header("section:other", ""),
                Row::Header(Section::Manufacturer(name)) => menu_header("", &name),
                Row::System(system) => {
                    // Focus the system's own row, not its Recent copy.
                    if system.id == current {
                        index = rows.len();
                    }
                    menu_value(
                        &format!("sys:{}", system.id),
                        "",
                        &system.name,
                        &system.games.map(|n| n.to_string()).unwrap_or_default(),
                        "",
                    )
                }
            });
        }
        (rows, index)
    };
    crate::router::present_form_list(
        ctx,
        app,
        ListContext::SearchSystem,
        "title:search_system",
        rows,
        index,
    );
}

/// Vertical counts landed: an open system picker shows them in place,
/// keeping its focus.
pub(crate) fn refresh_system_counts(ctx: &Ctx, app: &App) {
    use slint::Model;
    let overlays = app.global::<crate::Overlays>();
    let shared = lock(&ctx.shared);
    if !overlays.get_list_open() || !matches!(shared.list_context, ListContext::SearchSystem) {
        return;
    }
    let entries = overlays.get_list_entries();
    for row in 0..entries.row_count() {
        let Some(mut entry) = entries.row_data(row) else {
            continue;
        };
        let Some(system) = entry
            .id
            .strip_prefix("sys:")
            .and_then(|id| shared.systems.iter().find(|s| s.id == id))
        else {
            continue;
        };
        let games = picker_count(&shared, system);
        let detail = SharedString::from(games.map(|n| n.to_string()).unwrap_or_default());
        if entry.detail != detail {
            entry.detail = detail;
            entries.set_row_data(row, entry);
        }
    }
}

/// A row of the system picker was chosen.
pub(crate) fn system_picked(ctx: &Ctx, app: &App, id: &str) {
    let changed = {
        let mut shared = lock(&ctx.shared);
        let next: Vec<String> = id
            .strip_prefix("sys:")
            .filter(|id| !id.is_empty())
            .map(str::to_string)
            .into_iter()
            .collect();
        let changed = shared.persist.search.systems != next;
        shared.persist.search.systems = next;
        shared.search.prune_pending = changed;
        changed
    };
    if !changed {
        return;
    }
    // The new system's tag list prunes the chips once it lands.
    crate::browse_filter::begin_for(ctx, app, Target::Search);
    render(ctx, app);
    refresh_preview(ctx, app, false);
}

/// The tag list for the search's system landed. It names the chosen tags;
/// after a change of system it also retires the ones that system lacks.
pub(crate) fn tags_loaded(ctx: &Ctx, app: &App) {
    let changed = {
        let mut shared = lock(&ctx.shared);
        let prune = std::mem::take(&mut shared.search.prune_pending);
        let pruned = match crate::browse_filter::search_groups(&shared) {
            Some(groups) if prune && as_written(&shared) => {
                rules::prune_written_tags(&shared.persist.search.tags, groups)
            }
            Some(groups) if prune => rules::prune_tags(&shared.persist.search.tags, groups),
            Some(_) => shared.persist.search.tags.clone(),
            None => {
                // Not this system's list yet; keep waiting for it.
                shared.search.prune_pending = prune;
                return;
            }
        };
        let changed = pruned != shared.persist.search.tags;
        shared.persist.search.tags = pruned;
        changed
    };
    if app.global::<crate::Shell>().get_active_screen() != crate::Screen::Search {
        return;
    }
    render(ctx, app);
    if changed {
        refresh_preview(ctx, app, false);
    }
}

/// The filter changed in the picker.
pub(crate) fn tags_changed(ctx: &Ctx, app: &App) {
    render(ctx, app);
    refresh_preview(ctx, app, false);
}

/// Fetch the pane's matches for the search as it stands. `debounce` waits
/// out a burst of typing; a filter change fetches at once.
fn refresh_preview(ctx: &Ctx, app: &App, debounce: bool) {
    let (seq, searchable) = {
        let mut shared = lock(&ctx.shared);
        shared.search.task.cancel();
        shared.search.seq = shared.search.seq.wrapping_add(1);
        let searchable = can_search(&shared);
        shared.search.failed = false;
        shared.search.searching = searchable;
        if !searchable {
            shared.search.preview.clear();
            shared.search.count = None;
        }
        (shared.search.seq, searchable)
    };
    render(ctx, app);
    if !searchable {
        return;
    }
    let delay = if debounce {
        rules::PREVIEW_DEBOUNCE_MS
    } else {
        0
    };
    let ctx = ctx.clone();
    let weak = app.as_weak();
    slint::Timer::single_shot(Duration::from_millis(delay), move || {
        let Some(app) = weak.upgrade() else {
            return;
        };
        fetch_preview(&ctx, &app, seq);
    });
}

fn fetch_preview(ctx: &Ctx, app: &App, seq: u64) {
    let args = {
        let shared = lock(&ctx.shared);
        if shared.search.seq != seq {
            return;
        }
        args(&shared)
    };
    let resource = ctx.store.subscribe::<MediaSearchEndpoint>(args);
    let mut rx = resource.subscribe();
    let weak = app.as_weak();
    let ctx2 = ctx.clone();
    let task = ctx.handle.spawn(async move {
        loop {
            let snapshot = rx.borrow_and_update().clone();
            match snapshot {
                ResourceStatus::Ready(result) => {
                    let _ = weak.upgrade_in_event_loop(move |app| {
                        preview_landed(&ctx2, &app, seq, Ok(&result));
                    });
                    return;
                }
                ResourceStatus::Errored { message, .. } => {
                    let _ = weak.upgrade_in_event_loop(move |app| {
                        preview_landed(&ctx2, &app, seq, Err(&message));
                    });
                    return;
                }
                ResourceStatus::Idle | ResourceStatus::Loading => {}
            }
            if rx.changed().await.is_err() {
                return;
            }
        }
    });
    lock(&ctx.shared).search.task.replace(task);
}

/// Seat keyboard focus on a key, for a test.
#[cfg(all(test, feature = "mister"))]
pub(crate) fn focus_key_for_test(ctx: &Ctx, key: Key) {
    let mut shared = lock(&ctx.shared);
    shared.search.focus.zone = Zone::Keys;
    shared.search.keyboard.focus(key);
}

/// The ticket of the preview in flight, for a test to answer or outrun.
#[cfg(all(test, feature = "mister"))]
pub(crate) fn preview_seq(shared: &Shared) -> u64 {
    shared.search.seq
}

pub(crate) fn preview_landed(
    ctx: &Ctx,
    app: &App,
    seq: u64,
    outcome: Result<&MediaSearchResult, &str>,
) {
    {
        let mut shared = lock(&ctx.shared);
        if shared.search.seq != seq {
            return;
        }
        let model = &mut shared.search;
        model.searching = false;
        match outcome {
            Ok(result) => {
                let more = result.pagination.as_ref().is_some_and(|p| p.has_next_page);
                model.count = Some(rules::count(result.results.len(), more));
                // Core groups the search by title, so each row is one game
                // on one system and the count is of games.
                model.preview = result
                    .results
                    .iter()
                    .map(|item| Preview {
                        name: item.name.clone(),
                        system: item.system.name.clone(),
                        path: item.path.clone(),
                    })
                    .collect();
                model.failed = false;
            }
            Err(message) => {
                tracing::warn!(error = %message, "search preview failed");
                model.preview.clear();
                model.count = None;
                model.failed = true;
            }
        }
    }
    if app.global::<crate::Shell>().get_active_screen() == crate::Screen::Search {
        render(ctx, app);
    }
}

/// Back from a search over a list's systems or groups: to the level the
/// list is grouped at.
fn return_to_list(ctx: &Ctx, app: &App, list: Flag) {
    let by_tag = {
        let mut shared = lock(&ctx.shared);
        crate::user_lists::set_active(&mut shared, app, list);
        let by_tag = crate::user_lists::grouping(&shared, list).by_tag();
        shared.persist.active_screen = if by_tag {
            crate::Screen::ListGroups
        } else {
            crate::Screen::FavoriteSystems
        }
        .token()
        .to_string();
        by_tag
    };
    if by_tag {
        crate::games::enter_list_groups(ctx, app, list, EntryMode::Restore);
    } else {
        crate::systems::return_to_list(ctx, app);
    }
}

/// Back: to the screen a scoped search opened on, otherwise to the Hub.
fn leave(ctx: &Ctx, app: &App) {
    let (scope, intact, system, category) = {
        let mut shared = lock(&ctx.shared);
        shared.search.task.cancel();
        shared.search.seq = shared.search.seq.wrapping_add(1);
        if crate::game_info::drilled(&shared) {
            drop(shared);
            crate::game_info::return_from_drill(ctx, app);
            return;
        }
        let scope = scope(&shared);
        // A browse search covers the one system it was opened on, and a
        // favorites search at most one.
        let scope_system = shared
            .persist
            .search
            .systems
            .first()
            .cloned()
            .unwrap_or_default();
        let system = shared
            .systems
            .iter()
            .find(|s| s.id == scope_system)
            .cloned();
        let category = shared.persist.search.scope_category.clone();
        let games = &shared.games;
        let model = &shared.systems_model;
        let intact = shared.search.source_intact
            && match scope {
                Scope::Browse => {
                    games.mode == crate::GamesMode::Browse && games.system_id == scope_system
                }
                Scope::List(list) => {
                    games.mode == crate::GamesMode::Favorites
                        && crate::user_lists::active(&shared) == list
                        && games.list_system.trim() == scope_system
                }
                Scope::Category => {
                    model.mode == crate::SystemsMode::Category && model.category == category
                }
                Scope::ListSystems(_) | Scope::None => false,
            };
        (scope, intact, system, category)
    };
    let retained = |screen: crate::Screen| {
        lock(&ctx.shared).persist.active_screen = screen.token().to_string();
        crate::router::save_persist(&ctx.shared);
        crate::router::transition_to_screen(app, screen, -1);
    };
    match scope {
        Scope::Browse if intact => {
            retained(crate::Screen::Games);
            crate::games::render(ctx, app);
            return;
        }
        Scope::Browse => {
            if let Some(system) = system {
                crate::navigation::stage(ctx, app);
                crate::games::enter_restored(ctx, app, &system);
                return;
            }
        }
        Scope::List(_) if intact => {
            retained(crate::Screen::Favorites);
            crate::games::render(ctx, app);
            return;
        }
        Scope::List(list) => {
            crate::games::enter_list(ctx, app, list, EntryMode::Restore);
            return;
        }
        Scope::Category if !category.is_empty() => {
            if !intact {
                crate::systems::prepare_parent(ctx, app, &category);
            }
            retained(crate::Screen::Systems);
            crate::systems::render(ctx, app);
            return;
        }
        Scope::ListSystems(list) => {
            return_to_list(ctx, app, list);
            return;
        }
        Scope::Category | Scope::None => {}
    }
    lock(&ctx.shared).persist.active_screen = crate::Screen::Hub.token().to_string();
    crate::router::save_persist(&ctx.shared);
    crate::router::return_to_hub(ctx, app);
}

/// Whether Accept on the focused key should repeat while held: a key that
/// types or deletes, never Search or a layer key.
pub(crate) fn key_repeats(ctx: &Ctx) -> bool {
    let shared = lock(&ctx.shared);
    shared.search.focus.zone == Zone::Keys && shared.search.keyboard.key_repeats()
}

pub fn handle_action(ctx: &Ctx, app: &App, action: &str) {
    match action {
        actions::UP | actions::DOWN | actions::LEFT | actions::RIGHT => {
            let mut shared = lock(&ctx.shared);
            let shape = shape(app, &shared);
            let focus = rules::settle(shared.search.focus, shape);
            shared.search.focus = if focus.zone == Zone::Keys {
                match shared.search.keyboard.step(action, shape.keys_wrap()) {
                    Some(edge) => {
                        let unit = shared.search.keyboard.unit();
                        rules::leave_keys(focus, edge, unit, shape)
                    }
                    None => focus,
                }
            } else {
                let (next, landing) = rules::step(focus, action, shape);
                match landing {
                    Landing::Unchanged => {}
                    Landing::TopRow => shared.search.keyboard.enter_row(false),
                    Landing::BottomRow => shared.search.keyboard.enter_row(true),
                    Landing::RowStart => shared.search.keyboard.row_start(),
                }
                next
            };
            drop(shared);
            render(ctx, app);
        }
        actions::ACCEPT => {
            let focus = lock(&ctx.shared).search.focus;
            match focus.zone {
                Zone::Keys => {
                    let press = lock(&ctx.shared).search.keyboard.press();
                    flash_key(ctx, app);
                    apply_press(ctx, app, press);
                }
                Zone::System => open_system_picker(ctx, app),
                Zone::Filter => open_filter(ctx, app),
                Zone::Pane => accept_pane(ctx, app, focus.pane_index),
            }
        }
        // A held Accept on a key that types or deletes; West deletes and
        // North spaces from anywhere on the screen, so a typo is one press
        // away whichever key has focus.
        KEY
        | DELETE
        | actions::PAGE_MENU
        | actions::CONTEXT_MENU
        | actions::PAGE_PREV
        | actions::PAGE_NEXT => {
            if action == KEY {
                // Mark the key pressed first, so the paint that follows the
                // edit shows it down.
                flash_key(ctx, app);
            }
            let held = crate::input::repeat_held_ms(ctx);
            let press = lock(&ctx.shared).search.keyboard.text_action(action, held);
            if let Some(press) = press {
                apply_press(ctx, app, press);
            }
        }
        actions::CANCEL => leave(ctx, app),
        _ => {}
    }
}

fn pointer_allowed(ctx: &Ctx, app: &App) -> bool {
    owns_input(app) && lock(&ctx.shared).persist.settings.mouse_enabled
}

/// Move focus to what the pointer is over; false when it names nothing.
fn point_at(ctx: &Ctx, app: &App, at: SearchZone, index: i32) -> bool {
    let Ok(index) = usize::try_from(index) else {
        return false;
    };
    let mut shared = lock(&ctx.shared);
    let shape = shape(app, &shared);
    let ok = match at {
        SearchZone::Keys => shared.search.keyboard.set_index(index),
        SearchZone::System => !shape.scoped,
        SearchZone::Filter => true,
        SearchZone::Pane => index < shape.pane_rows,
    };
    if !ok {
        return false;
    }
    let focus = &mut shared.search.focus;
    match at {
        SearchZone::Keys => focus.zone = Zone::Keys,
        SearchZone::System => focus.zone = Zone::System,
        SearchZone::Filter => focus.zone = Zone::Filter,
        SearchZone::Pane => {
            focus.zone = Zone::Pane;
            focus.pane_index = index;
        }
    }
    true
}

/// Wire the view's pointer callbacks.
pub fn bind(ctx: &Ctx, app: &App) {
    let input = app.global::<SearchInput>();
    {
        let ctx = ctx.clone();
        let weak = app.as_weak();
        input.on_hovered(move |at, index| {
            let Some(app) = weak.upgrade() else {
                return;
            };
            if pointer_allowed(&ctx, &app) && point_at(&ctx, &app, at, index) {
                render(&ctx, &app);
            }
        });
    }
    {
        let ctx = ctx.clone();
        let weak = app.as_weak();
        input.on_layout_changed(move || {
            let Some(app) = weak.upgrade() else {
                return;
            };
            if app.global::<crate::Shell>().get_active_screen() == crate::Screen::Search {
                render(&ctx, &app);
            }
        });
    }
    let ctx = ctx.clone();
    let weak = app.as_weak();
    input.on_clicked(move |at, index| {
        let Some(app) = weak.upgrade() else {
            return;
        };
        if pointer_allowed(&ctx, &app) && point_at(&ctx, &app, at, index) {
            crate::router::handle_action(&ctx, &app, actions::ACCEPT);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use zaparoo_core::persist::{PersistedState, RecentSearch};

    fn shared() -> Shared {
        crate::clear_host_locale();
        Shared::new(
            PersistedState::default(),
            false,
            vec![],
            vec![],
            String::new(),
            zaparoo_app::systems::SystemSort::default(),
            std::path::PathBuf::new(),
        )
    }

    #[test]
    fn the_request_trims_the_query_and_carries_every_filter() {
        let mut shared = shared();
        let search = &mut shared.persist.search;
        search.query = "  mario kart ".into();
        search.systems = vec!["SNES".into()];
        search.tags = vec!["year:1992".into(), "bogus:x".into(), "genre:racing".into()];
        search.scope_path = "/roms/SNES/Racing".into();
        let args = args(&shared);
        assert_eq!(args.query, "mario kart");
        assert_eq!(args.systems, ["SNES"]);
        assert_eq!(args.tags, ["genre:racing", "year:1992"]);
        assert_eq!(args.path_prefix, "/roms/SNES/Racing");
        assert_eq!(args.max_results, rules::PREVIEW_LIMIT);
        assert_eq!(args.sort, "name-asc");
        assert!(!args.include_hidden);
        shared.show_hidden = true;
        assert!(super::args(&shared).include_hidden);
    }

    #[test]
    fn the_vertical_pair_stays_out_of_hub_tiles_and_follows_the_fill() {
        let mut shared = shared();
        shared.systems = vec![zaparoo_core::media_types::SystemInfo {
            id: "MAME".into(),
            category: "Arcade".into(),
            ..Default::default()
        }];
        shared.persist.settings.orientation = "cw".into();
        let search = &mut shared.persist.search;
        search.query = "pac".into();
        search.systems = vec!["MAME".into()];
        search.tags = vec!["genre:maze".into()];
        let pair = ["~search:tate:cw", "~search:tate:ccw"];
        assert!(pair
            .iter()
            .all(|tag| args(&shared).tags.iter().any(|t| t == tag)));
        // A Hub tile keeps the search the user wrote.
        assert_eq!(tile_parts(&shared).2, ["genre:maze"]);
        // Later pages ask as the first page did.
        shared.games.vertical = false;
        assert_eq!(fill_args(&shared).tags, ["genre:maze"]);
        shared.games.vertical = true;
        assert_eq!(fill_args(&shared).tags, args(&shared).tags);
    }

    #[test]
    fn a_deck_filter_narrows_every_search_but_a_lists_own() {
        let mut shared = shared();
        shared.persist.hub.deck_filter = "abc".into();
        // The deck alone is nothing to search for.
        assert!(!can_search(&shared));
        shared.persist.search.query = "mario".into();
        shared.persist.search.tags = vec!["genre:platform".into()];
        assert_eq!(args(&shared).tags, ["genre:platform", "user:deck:abc"]);
        assert_eq!(fill_args(&shared).tags, args(&shared).tags);
        // A Hub tile keeps the search the user wrote.
        assert_eq!(tile_parts(&shared).2, ["genre:platform"]);
        shared.persist.search.scoped = true;
        for scope in [Scope::Browse, Scope::Category] {
            shared.persist.search.scope_kind = scope.token();
            assert!(args(&shared).tags.contains(&"user:deck:abc".to_string()));
        }
        for scope in [
            Scope::List(Flag::Favorite),
            Scope::ListSystems(Flag::Favorite),
        ] {
            shared.persist.search.scope_kind = scope.token();
            assert!(!args(&shared).tags.contains(&"user:deck:abc".to_string()));
        }
        shared.persist.search.scoped = false;
        shared.persist.hub.deck_filter.clear();
        assert_eq!(args(&shared).tags, ["genre:platform"]);
    }

    #[test]
    fn a_hub_tiles_search_sends_its_systems_and_tags_as_written() {
        let mut shared = shared();
        let search = &mut shared.persist.search;
        search.from_hub = true;
        search.systems = vec!["SNES".into(), "NES".into()];
        search.tags = vec![
            "genre:rpg".into(),
            "genre:action".into(),
            "bogus:x".into(),
            " ".into(),
        ];
        let args = args(&shared);
        // One ordered set, so the same systems are one cached page.
        assert_eq!(args.systems, ["NES", "SNES"]);
        assert_eq!(args.tags, ["genre:rpg", "genre:action", "bogus:x"]);
        assert_eq!(
            results_title(&shared),
            "SNES \u{b7} NES \u{b7} rpg \u{b7} action \u{b7} x"
        );
    }

    #[test]
    fn the_pane_lists_recents_until_there_is_something_to_search_on() {
        let mut shared = shared();
        assert_eq!(pane_kind(&shared), SearchPane::Recents);
        assert!(pane_rows(&shared).is_empty());

        shared.persist.search.recent = vec![
            RecentSearch {
                query: "zelda".into(),
                systems: vec!["SNES".into()],
                tags: vec!["genre:action-rpg".into()],
            },
            RecentSearch {
                query: String::new(),
                systems: Vec::new(),
                tags: vec!["year:1994".into()],
            },
        ];
        let rows = pane_rows(&shared);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].title, "zelda");
        assert_eq!(rows[0].detail, "SNES \u{b7} action-rpg");
        // A search with no query is named by its filters.
        assert_eq!(rows[1].title, "1994");
        // The Clear row is a stop of its own under the rows.
        assert!(pane_has_clear(&shared));

        shared.persist.search.query = "m".into();
        assert_eq!(pane_kind(&shared), SearchPane::Preview);
        shared.search.preview = vec![Preview {
            name: "Mario Kart 64".into(),
            system: "Nintendo 64".into(),
            path: "/roms/n64/mk64.z64".into(),
        }];
        let rows = pane_rows(&shared);
        assert!(!pane_has_clear(&shared));
        assert_eq!(rows[0].title, "Mario Kart 64");
        assert_eq!(rows[0].detail, "Nintendo 64");
        // One system searched: naming it on every row says nothing.
        shared.persist.search.systems = vec!["N64".into()];
        assert_eq!(pane_rows(&shared)[0].detail, "");
        // Several searched: each row says which one it is from.
        shared.persist.search.systems.push("SNES".into());
        assert_eq!(pane_rows(&shared)[0].detail, "Nintendo 64");
    }

    #[test]
    fn recent_systems_come_from_searches_first_then_browsing() {
        let mut shared = shared();
        shared.persist.search.recent = vec![
            RecentSearch {
                query: "zelda".into(),
                systems: vec!["SNES".into()],
                tags: Vec::new(),
            },
            RecentSearch {
                query: "mario".into(),
                ..RecentSearch::default()
            },
        ];
        shared.persist.games.system_focus = vec![zaparoo_core::persist::SystemFocus {
            system_id: "Genesis".into(),
            ..Default::default()
        }];
        // A search of every system names none.
        assert_eq!(recent_systems(&shared), ["SNES", "Genesis"]);
    }

    #[test]
    fn a_folder_search_with_nothing_typed_has_no_recents() {
        let mut shared = shared();
        shared.persist.search.scoped = true;
        shared.persist.search.recent = vec![RecentSearch {
            query: "zelda".into(),
            ..RecentSearch::default()
        }];
        assert_eq!(pane_kind(&shared), SearchPane::None);
        assert!(pane_rows(&shared).is_empty());
        // At a system's top level the system alone is enough to search on.
        shared.persist.search.systems = vec!["SNES".into()];
        assert_eq!(pane_kind(&shared), SearchPane::Preview);
    }

    #[test]
    fn the_results_title_names_the_query_then_what_narrows_it() {
        let mut shared = shared();
        assert_eq!(results_title(&shared), "");
        let search = &mut shared.persist.search;
        search.query = " mario ".into();
        search.systems = vec!["SNES".into()];
        search.scope_name = "Racing".into();
        search.tags = vec!["genre:racing".into()];
        assert_eq!(
            results_title(&shared),
            "\u{201c}mario\u{201d} \u{b7} SNES \u{b7} Racing \u{b7} racing"
        );
    }
}
