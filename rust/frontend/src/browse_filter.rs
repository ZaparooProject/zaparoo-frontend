// Zaparoo Frontend
// Copyright (c) 2026 Wizzo Pty Ltd and the Zaparoo Project contributors.
// SPDX-License-Identifier: LicenseRef-PolyForm-Noncommercial-1.0.0
//
// The tags picker: the "Tags" page of the Games View menu, and the Tags
// field of the Search screen. One form list swaps between a page of
// categories, each showing its chosen values, and a checklist of one
// category's values (a modal never opens another modal). A tick is kept as
// it is made and Back leaves; the owner refills once, when the picker closes. A
// browse filter is saved per system, a search's tags with the search. The
// category and value rules live in `zaparoo_app::browse_filter`.
//
// A system's page leads with its saved tags: named sets kept in
// `frontend.toml`, each applied with one press. Two more pages manage them,
// and the name keyboard (`rename.rs`) names them. Their rules live in
// `zaparoo_app::saved_tags`.

use slint::{ComponentHandle, ModelRc, VecModel};
use zaparoo_app::browse_filter::{self as rules, Category, FilterTag, Group};
use zaparoo_app::saved_tags::{self, SavedTags};
use zaparoo_core::client::ClientError;
use zaparoo_core::collections::{Deck, DecksParams};
use zaparoo_core::config::SavedTagsConfig;
use zaparoo_core::media_types::{MediaTagsParams, MediaTagsResult, TagInfo};

use crate::router::{
    lock, menu_action, menu_header, menu_row, menu_row_full, menu_row_keyed, menu_value, with_role,
    Ctx, ListContext, Shared,
};
use crate::App;

/// Rows the list picker shows at once: its viewport is 60% of the screen
/// height over 7% rows with a 1% gap (the list panel), whatever the
/// resolution.
const PICKER_ROWS: usize = 7;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum Load {
    #[default]
    Idle,
    Loading,
    Ready,
    Failed,
}

/// Whose tags the picker edits.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum Target {
    /// The browse filter of the system on screen.
    #[default]
    Browse,
    /// The search being edited; its systems may be empty (every system).
    Search,
}

/// The tag list for the picker's systems, and what the filter was when the
/// picker's owner opened.
#[derive(Debug, Default)]
pub struct Model {
    /// The categories page is waiting on the tags, and whether its row
    /// says so yet (`crate::cue`'s timing).
    row_wait: Option<crate::cue::LocalWait>,
    loading_row: bool,
    /// Bumped per fetch so a late answer cannot fill a newer one.
    seq: u64,
    target: Target,
    /// The systems `groups` was asked for; empty is every system.
    systems: Vec<String>,
    groups: Vec<Group>,
    load: Load,
    baseline: Vec<String>,
    /// The set the Delete dialog is asking about: its system and name.
    pending_delete: Option<(String, String)>,
}

/// The active filter for the system on screen, as `media.browse` tags.
pub(crate) fn active_tags(shared: &Shared) -> Vec<String> {
    rules::normalize(shared.persist.games.filter_for(&shared.games.system_id))
}

/// One system id as the list `media.tags` takes; none for an empty id.
fn one_system(system_id: &str) -> Vec<String> {
    Some(system_id)
        .filter(|id| !id.is_empty())
        .map(str::to_string)
        .into_iter()
        .collect()
}

fn target_systems(shared: &Shared) -> Vec<String> {
    match shared.filter.target {
        Target::Browse => one_system(&shared.games.system_id),
        Target::Search => shared.persist.search.systems.clone(),
    }
}

/// The tags the picker is editing.
fn picker_tags(shared: &Shared) -> Vec<String> {
    match shared.filter.target {
        Target::Browse => active_tags(shared),
        Target::Search => rules::normalize(&shared.persist.search.tags),
    }
}

/// Every tag the filter holds: the picker's, and for a search kept as
/// written the ones it cannot show. What Clear clears and what a change
/// is judged on.
fn held_tags(shared: &Shared) -> Vec<String> {
    match shared.filter.target {
        Target::Browse => active_tags(shared),
        Target::Search => crate::search::field_tags(shared),
    }
}

fn set_picker_tags(shared: &mut Shared, tags: Vec<String>) {
    match shared.filter.target {
        Target::Browse => {
            let system_id = shared.games.system_id.clone();
            shared.persist.games.set_filter(&system_id, tags);
        }
        // Tags the picker has no category for stay, as written.
        Target::Search => {
            shared.persist.search.tags = if crate::search::as_written(shared) {
                zaparoo_app::search::with_picked(&shared.persist.search.tags, tags)
            } else {
                tags
            };
        }
    }
}

/// Whether the active filter holds a user tag (Lists), which Core answers
/// with hidden games included.
pub(crate) fn shows_hidden(shared: &Shared) -> bool {
    zaparoo_app::search::includes_hidden(false, &active_tags(shared))
}

/// The groups loaded for `systems`; empty before they have loaded or
/// while they belong to other systems.
fn groups_for<'a>(shared: &'a Shared, systems: &[String]) -> &'a [Group] {
    if shared.filter.systems == systems {
        &shared.filter.groups
    } else {
        &[]
    }
}

/// The groups of the system on screen, for the browse filter's cue.
fn groups(shared: &Shared) -> &[Group] {
    groups_for(shared, &one_system(&shared.games.system_id))
}

/// The groups the picker is offering.
fn picker_groups(shared: &Shared) -> &[Group] {
    match shared.filter.target {
        Target::Browse => groups(shared),
        Target::Search => groups_for(shared, &shared.persist.search.systems),
    }
}

/// The search's tag groups once they have loaded for its systems; None
/// while another list, or none, is held.
pub(crate) fn search_groups(shared: &Shared) -> Option<&[Group]> {
    (shared.filter.target == Target::Search
        && shared.filter.load == Load::Ready
        && shared.filter.systems == shared.persist.search.systems)
        .then_some(shared.filter.groups.as_slice())
}

/// A search tag's display label: Core's when the list is loaded, otherwise
/// the raw value made readable.
pub(crate) fn search_tag_label(shared: &Shared, tag: &str) -> String {
    let value = rules::split_tag(tag).map_or(tag, |(_, value)| value);
    let label = search_groups(shared)
        .and_then(|groups| label_for(groups, tag))
        .unwrap_or_default();
    rules::display_label(&label, value)
}

/// The search's filter as one line ("Platformer +1"), counting the tags
/// the picker cannot show. None without one.
pub(crate) fn search_summary(shared: &Shared) -> Option<String> {
    let tags = crate::search::field_tags(shared);
    let label = search_tag_label(shared, tags.first()?);
    Some(match tags.len() - 1 {
        0 => label,
        extra => format!("{label} +{extra}"),
    })
}

fn label_for(groups: &[Group], tag: &str) -> Option<String> {
    let (tag_type, value) = rules::split_tag(tag)?;
    groups
        .iter()
        .filter(|g| g.category.tag_type() == tag_type)
        .flat_map(|g| g.values.iter())
        .find(|v| v.value == value)
        .map(|v| v.label.clone())
}

/// The header and View menu cue: the name the tags are saved under, or
/// "Platformer +1". None without a filter.
pub(crate) fn summary(shared: &Shared) -> Option<String> {
    let tags = active_tags(shared);
    if let Some(saved) = active_saved(shared) {
        return Some(saved.name.clone());
    }
    rules::summary(&tags, |tag| label_for(groups(shared), tag))
}

/// The View menu's filter rows: the page entry, and a way to drop an active
/// filter without opening it.
pub(crate) fn view_rows(shared: &Shared) -> Vec<crate::MenuEntry> {
    let mut rows = vec![menu_row_keyed(
        "filter",
        "filter",
        &summary(shared).unwrap_or_default(),
    )];
    if !active_tags(shared).is_empty() {
        rows.push(menu_row("filter_clear"));
    }
    rows
}

/// Called as the View menu opens: remember what the filter is now and
/// fetch the system's tags, so the pages are ready by the time they open.
pub(crate) fn begin(ctx: &Ctx, app: &App) {
    begin_for(ctx, app, Target::Browse);
}

/// The same for either owner. The Search screen calls it on entry and on a
/// change of system, so its chips can be labelled and pruned.
pub(crate) fn begin_for(ctx: &Ctx, app: &App, target: Target) {
    let (systems, seq) = {
        let mut shared = lock(&ctx.shared);
        let retarget = shared.filter.target != target;
        shared.filter.target = target;
        let systems = target_systems(&shared);
        shared.filter.baseline = held_tags(&shared);
        if retarget || shared.filter.systems != systems {
            shared.filter.groups.clear();
            shared.filter.systems.clone_from(&systems);
        }
        shared.filter.seq += 1;
        // A list from an earlier visit stays on screen while this refreshes.
        shared.filter.load = if shared.filter.groups.is_empty() {
            Load::Loading
        } else {
            Load::Ready
        };
        (systems, shared.filter.seq)
    };
    let client = ctx.store.client();
    let ctx2 = ctx.clone();
    let weak = app.as_weak();
    ctx.handle.spawn(async move {
        let outcome = client
            .media_tags(MediaTagsParams {
                systems,
                ..MediaTagsParams::default()
            })
            .await;
        // Core tags a deck's members by its id alone. Only a library that
        // has such tags asks for the names, and a Core too old to list
        // decks simply offers none.
        let has_decks = outcome.as_ref().is_ok_and(|result| {
            result
                .tags
                .iter()
                .any(|t| t.tag_type == "user" && rules::deck_id(&t.tag).is_some())
        });
        let decks = if has_decks {
            match client.decks(DecksParams::default()).await {
                Ok(result) => result.decks,
                Err(e) => {
                    tracing::warn!(error = %e.message, "decks failed");
                    Vec::new()
                }
            }
        } else {
            Vec::new()
        };
        let _ = weak.upgrade_in_event_loop(move |app| landed(&ctx2, &app, seq, outcome, &decks));
    });
}

/// Answer the tag fetch in flight with `(type, value, label, count)` tags,
/// for a test.
#[cfg(all(test, feature = "mister"))]
pub(crate) fn landed_for_test(ctx: &Ctx, app: &App, tags: &[(&str, &str, &str, i64)]) {
    let seq = lock(&ctx.shared).filter.seq;
    let tags: Vec<serde_json::Value> = tags
        .iter()
        .map(|(tag_type, tag, label, count)| {
            serde_json::json!({ "type": tag_type, "tag": tag, "label": label, "count": count })
        })
        .collect();
    let result = serde_json::from_value(serde_json::json!({ "tags": tags }));
    if let Ok(result) = result {
        landed(ctx, app, seq, Ok(result), &[]);
    }
}

/// A tag as the rules group it. A deck's membership tag takes the deck's
/// name as its label; Core matches deck ids without regard to case.
fn filter_tag(tag: &TagInfo, decks: &[Deck]) -> FilterTag {
    let deck_name = (tag.tag_type == "user")
        .then(|| rules::deck_id(&tag.tag))
        .flatten()
        .and_then(|id| decks.iter().find(|d| d.deck_id.eq_ignore_ascii_case(id)))
        .map(|d| d.name.trim())
        .filter(|name| !name.is_empty());
    FilterTag {
        tag_type: tag.tag_type.clone(),
        value: tag.tag.clone(),
        label: deck_name.map_or_else(|| tag.label.clone(), ToString::to_string),
        count: tag.count,
    }
}

fn landed(
    ctx: &Ctx,
    app: &App,
    seq: u64,
    outcome: Result<MediaTagsResult, ClientError>,
    decks: &[Deck],
) {
    {
        let mut shared = lock(&ctx.shared);
        if shared.filter.seq != seq {
            return;
        }
        match outcome {
            Ok(result) => {
                let tags: Vec<FilterTag> =
                    result.tags.iter().map(|t| filter_tag(t, decks)).collect();
                shared.filter.groups = rules::group(&tags);
                shared.filter.load = Load::Ready;
            }
            Err(e) => {
                tracing::warn!(error = %e.message, "media.tags failed");
                if shared.filter.groups.is_empty() {
                    shared.filter.load = Load::Failed;
                }
            }
        }
    }
    // The categories page may be open on its loading row, which stays
    // out its hold if it only just appeared.
    let wait = lock(&ctx.shared).filter.row_wait.take();
    let ctx2 = ctx.clone();
    let finish = move |app: &App| {
        lock(&ctx2.shared).filter.loading_row = false;
        refresh_categories(&ctx2, app);
    };
    match wait {
        Some(wait) => crate::cue::end_local(app, wait, finish),
        None => finish(app),
    }
    let target = lock(&ctx.shared).filter.target;
    if target == Target::Search {
        crate::search::tags_loaded(ctx, app);
    }
}

/// The values ticked in `category`: the first as its display label, then
/// `+N` for the rest ("Shooter +1").
fn selected_label(shared: &Shared, category: Category) -> String {
    let tags = picker_tags(shared);
    let values = rules::selected_values(&tags, category);
    let Some(value) = values.first() else {
        return String::new();
    };
    let tag = format!("{}:{value}", category.tag_type());
    let label = rules::display_label(
        &label_for(picker_groups(shared), &tag).unwrap_or_default(),
        value,
    );
    match values.len() - 1 {
        0 => label,
        extra => format!("{label} +{extra}"),
    }
}

/// A category's row on the categories page.
fn category_row(category: Category) -> String {
    format!("cat:{}", category.id())
}

/// The categories page: the system's saved tags, the categories or why
/// there are none, and the actions at the foot. The saved tags need nothing
/// from Core, so they are there from the start.
fn category_rows(shared: &Shared) -> Vec<crate::MenuEntry> {
    let active = active_saved(shared).map(|saved| saved.name.as_str());
    let mut rows: Vec<crate::MenuEntry> = saved_sets(shared)
        .map(|saved| {
            let row = named_row(saved);
            if active == Some(saved.name.as_str()) {
                with_role(row, crate::MenuRole::Chosen)
            } else {
                row
            }
        })
        .collect();
    let any_saved = !rows.is_empty();
    if any_saved {
        rows.insert(0, menu_header("section:saved_tags", ""));
        rows.push(menu_header("section:choose_tags", ""));
    }
    rows.extend(choice_rows(shared));
    // The actions, set apart at the foot.
    let held = held_tags(shared);
    if shared.filter.target == Target::Browse {
        if !held.is_empty() && active.is_none() {
            rows.push(menu_action(SAVE_ROW));
        }
        if any_saved {
            rows.push(menu_action(MANAGE_ROW));
        }
    }
    if !held.is_empty() {
        rows.push(menu_action("filter_clear"));
    }
    let kiosk = crate::kiosk::now(shared);
    crate::kiosk::retain(kiosk, &mut rows);
    rows
}

/// The categories, or the one row that says why there are none.
fn choice_rows(shared: &Shared) -> Vec<crate::MenuEntry> {
    let groups = picker_groups(shared);
    if groups.is_empty() {
        let key = match shared.filter.load {
            Load::Failed => "filter:failed",
            // Blank until the wait is long enough to be worth a word.
            Load::Idle | Load::Loading if !shared.filter.loading_row => "filter:pending",
            Load::Idle | Load::Loading => "filter:loading",
            Load::Ready => "filter:none",
        };
        return vec![menu_row_full("none", key, "", false, "")];
    }
    groups
        .iter()
        .map(|g| {
            let id = g.category.id();
            let chosen = selected_label(shared, g.category);
            menu_value(
                &category_row(g.category),
                &format!("title:filter_cat:{id}"),
                "",
                &chosen,
                if chosen.is_empty() { "filter:any" } else { "" },
            )
        })
        .collect()
}

/// `Any`, chosen while nothing is ticked, then a checkbox for every value
/// of `category`; the second half of the pair is the index of the first
/// ticked value, or of `Any`. At Core's tag limit the unticked values are
/// shown but cannot be ticked.
fn value_rows(shared: &Shared, category: Category) -> (Vec<crate::MenuEntry>, usize) {
    let tags = picker_tags(shared);
    let ticked = rules::selected_values(&tags, category);
    let room = rules::has_room(&held_tags(shared));
    let any = menu_row_keyed("any", "filter:any", "");
    let mut rows = vec![if ticked.is_empty() {
        with_role(any, crate::MenuRole::Chosen)
    } else {
        any
    }];
    let mut index = None;
    if let Some(group) = picker_groups(shared)
        .iter()
        .find(|g| g.category == category)
    {
        for value in &group.values {
            let on = ticked.contains(&value.value.as_str());
            if on && index.is_none() {
                index = Some(rows.len());
            }
            let count = if value.count > 0 {
                value.count.to_string()
            } else {
                String::new()
            };
            let mut row = menu_value(&format!("v:{}", value.value), "", &value.label, &count, "");
            row.role = if on {
                crate::MenuRole::CheckOn
            } else {
                crate::MenuRole::CheckOff
            };
            if !on && !room {
                row.enabled = false;
                row.reason_key = "filter:limit".into();
            }
            rows.push(row);
        }
    }
    (rows, index.unwrap_or(0))
}

fn present(
    ctx: &Ctx,
    app: &App,
    context: ListContext,
    title: &str,
    rows: Vec<crate::MenuEntry>,
    index: usize,
) {
    crate::router::present_form_list(ctx, app, context, title, rows, index);
}

/// Redraw the categories page's rows where it is the page on screen. The
/// focus stays on its row, as the categories land above the foot.
fn refresh_categories(ctx: &Ctx, app: &App) {
    let on_categories = matches!(
        lock(&ctx.shared).list_context,
        ListContext::FilterCategories
    );
    let overlays = app.global::<crate::Overlays>();
    if on_categories && overlays.get_list_open() {
        let focused = usize::try_from(overlays.get_list_index())
            .ok()
            .and_then(|index| slint::Model::row_data(&overlays.get_list_entries(), index))
            .map(|row| row.id);
        let rows = category_rows(&lock(&ctx.shared));
        let index = rows
            .iter()
            .position(|row| Some(&row.id) == focused.as_ref())
            .unwrap_or_else(|| first_row(&rows));
        overlays.set_list_entries(ModelRc::new(VecModel::from(rows)));
        overlays.set_list_index(i32::try_from(index).unwrap_or(0));
    }
}

/// The first row that is not a header.
fn first_row(rows: &[crate::MenuEntry]) -> usize {
    rows.iter()
        .position(|row| row.role != crate::MenuRole::Header)
        .unwrap_or(0)
}

/// Start the loading row's wait when the page opens on tags still in
/// flight: the row is blank, then says "Loading tags…" if it lasts.
fn arm_loading_row(ctx: &Ctx, app: &App) {
    let stale = {
        let mut shared = lock(&ctx.shared);
        let waiting = shared.filter.groups.is_empty()
            && matches!(shared.filter.load, Load::Idle | Load::Loading);
        if !waiting {
            return;
        }
        shared.filter.loading_row = false;
        shared.filter.row_wait.take()
    };
    if let Some(stale) = stale {
        crate::cue::abandon_local(stale);
    }
    let ctx2 = ctx.clone();
    let wait = crate::cue::begin_local(app, move |app| {
        {
            let mut shared = lock(&ctx2.shared);
            if !matches!(shared.filter.load, Load::Idle | Load::Loading) {
                return;
            }
            shared.filter.loading_row = true;
        }
        refresh_categories(&ctx2, app);
    });
    lock(&ctx.shared).filter.row_wait = Some(wait);
}

/// The categories page, with the row `focus` pre-selected (the page just
/// left). Otherwise the saved tags in use, then the first row.
fn present_categories(ctx: &Ctx, app: &App, focus: Option<&str>) {
    arm_loading_row(ctx, app);
    let (rows, index) = {
        let shared = lock(&ctx.shared);
        let rows = category_rows(&shared);
        let index = focus
            .and_then(|id| rows.iter().position(|row| row.id == id))
            .or_else(|| {
                rows.iter()
                    .position(|row| row.role == crate::MenuRole::Chosen)
            })
            .unwrap_or_else(|| first_row(&rows));
        (rows, index)
    };
    present(
        ctx,
        app,
        ListContext::FilterCategories,
        "title:filter",
        rows,
        index,
    );
}

fn present_values(ctx: &Ctx, app: &App, category: Category) {
    let (rows, index) = value_rows(&lock(&ctx.shared), category);
    present(
        ctx,
        app,
        ListContext::FilterValues(category),
        &format!("title:filter_cat:{}", category.id()),
        rows,
        index,
    );
}

/// The View menu's Filter row, or the Search screen's Tags field.
pub(crate) fn open(ctx: &Ctx, app: &App) {
    present_categories(ctx, app, None);
}

/// Tick `value` in `category`, or untick it; false when there was no
/// room to tick it.
fn toggle_value(ctx: &Ctx, category: Category, value: &str) -> bool {
    let mut shared = lock(&ctx.shared);
    let tags = picker_tags(&shared);
    let ticked = rules::selected_values(&tags, category).contains(&value);
    if !ticked && !rules::has_room(&held_tags(&shared)) {
        return false;
    }
    let order = picker_groups(&shared)
        .iter()
        .find(|g| g.category == category)
        .map_or(&[][..], |g| g.values.as_slice());
    let next = rules::toggle(&tags, category, value, order);
    set_picker_tags(&mut shared, next);
    true
}

fn clear_category(ctx: &Ctx, category: Category) {
    let mut shared = lock(&ctx.shared);
    let next = rules::clear_category(&picker_tags(&shared), category);
    set_picker_tags(&mut shared, next);
}

/// Redraw the values page's rows in place, the focus where it was.
fn refresh_values(ctx: &Ctx, app: &App, category: Category) {
    let (rows, _) = value_rows(&lock(&ctx.shared), category);
    app.global::<crate::Overlays>()
        .set_list_entries(ModelRc::new(VecModel::from(rows)));
}

/// Clear filter drops every tag, the ones the picker cannot show too.
fn clear_selection(ctx: &Ctx) {
    let mut shared = lock(&ctx.shared);
    match shared.filter.target {
        Target::Browse => set_picker_tags(&mut shared, Vec::new()),
        Target::Search => shared.persist.search.tags.clear(),
    }
}

/// The View menu's Clear tags row: the list closes with the menu.
pub(crate) fn clear(ctx: &Ctx, app: &App) {
    clear_selection(ctx);
    apply(ctx, app);
}

/// Refill the owner when the filter differs from the one the picker opened
/// with. One refill however many picks were made.
pub(crate) fn apply(ctx: &Ctx, app: &App) {
    let (changed, target) = {
        let mut shared = lock(&ctx.shared);
        let now = held_tags(&shared);
        let changed = now != shared.filter.baseline;
        shared.filter.baseline = now;
        (changed, shared.filter.target)
    };
    if !changed {
        return;
    }
    match target {
        Target::Browse => crate::games::refilter(ctx, app),
        Target::Search => crate::search::tags_changed(ctx, app),
    }
}

/// Accept on a filter page. The panel stays open and swaps pages.
pub(crate) fn accept(ctx: &Ctx, app: &App, context: &ListContext, id: &str) {
    match context {
        ListContext::FilterCategories => {
            if id == "filter_clear" {
                clear_selection(ctx);
                close(ctx, app);
            } else if id == SAVE_ROW {
                name_tags(ctx, app, crate::rename::TagsName::Save, "");
            } else if id == MANAGE_ROW {
                present_saved(ctx, app, None);
            } else if let Some(name) = id.strip_prefix(SAVED_PREFIX) {
                use_saved(ctx, name);
                close(ctx, app);
            } else if let Some(category) = id.strip_prefix("cat:").and_then(Category::from_id) {
                present_values(ctx, app, category);
            }
        }
        // A value ticks or unticks where it is; Any clears the category
        // and goes back to the categories.
        ListContext::FilterValues(category) => {
            if id == "any" {
                clear_category(ctx, *category);
                present_categories(ctx, app, Some(&category_row(*category)));
            } else if let Some(value) = id.strip_prefix("v:") {
                if toggle_value(ctx, *category, value) {
                    refresh_values(ctx, app, *category);
                }
            }
        }
        ListContext::SavedTags => {
            if let Some(name) = id.strip_prefix(SAVED_PREFIX) {
                present_saved_entry(ctx, app, name);
            }
        }
        ListContext::SavedTagsEntry(name) => saved_action(ctx, app, name, id),
        _ => {}
    }
}

/// Back on a picker page: from a category's values or the saved tags to the
/// categories, from one saved set to the list of them, from the categories
/// out of the picker, keeping what was picked. `close_all` (the View
/// button) leaves from any page.
pub(crate) fn back(ctx: &Ctx, app: &App, context: &ListContext, close_all: bool) {
    match context {
        ListContext::FilterValues(category) if !close_all => {
            present_categories(ctx, app, Some(&category_row(*category)));
        }
        ListContext::SavedTags if !close_all => present_categories(ctx, app, Some(MANAGE_ROW)),
        ListContext::SavedTagsEntry(name) if !close_all => present_saved(ctx, app, Some(name)),
        _ => close(ctx, app),
    }
}

fn close(ctx: &Ctx, app: &App) {
    app.global::<crate::Overlays>().set_list_open(false);
    apply(ctx, app);
}

/// "Save tags…" at the foot of the categories page.
const SAVE_ROW: &str = "tags_save";
/// "Manage saved tags" beside it.
const MANAGE_ROW: &str = "tags_manage";
/// Leads the id of a saved set's row; its name follows.
const SAVED_PREFIX: &str = "saved:";

/// The saved tags the picker offers: the system's on screen, and none on
/// the Search screen, whose searches are saved to the Hub.
fn saved_sets(shared: &Shared) -> impl Iterator<Item = &SavedTags> {
    let list = match shared.filter.target {
        Target::Browse => shared.saved_tags.as_slice(),
        Target::Search => &[],
    };
    saved_tags::of_system(list, &shared.games.system_id)
}

/// The saved set the system's filter is, if it is one.
fn active_saved(shared: &Shared) -> Option<&SavedTags> {
    saved_tags::matching(
        &shared.saved_tags,
        &shared.games.system_id,
        &active_tags(shared),
    )
}

/// A saved set's row, by the name the user gave it.
fn named_row(saved: &SavedTags) -> crate::MenuEntry {
    menu_row_keyed(
        &format!("{SAVED_PREFIX}{}", saved.name),
        "name:saved_tags",
        &saved.name,
    )
}

/// Make the saved set `name` the system's filter.
fn use_saved(ctx: &Ctx, name: &str) {
    let mut shared = lock(&ctx.shared);
    let tags = saved_tags::find(&shared.saved_tags, &shared.games.system_id, name)
        .map(|saved| rules::normalize(&saved.tags));
    if let Some(tags) = tags {
        set_picker_tags(&mut shared, tags);
    }
}

/// "Manage saved tags": the system's sets, with `focus` pre-selected.
fn present_saved(ctx: &Ctx, app: &App, focus: Option<&str>) {
    let (rows, index) = {
        let shared = lock(&ctx.shared);
        let rows: Vec<crate::MenuEntry> = saved_sets(&shared)
            .map(|saved| with_role(named_row(saved), crate::MenuRole::Submenu))
            .collect();
        let index = focus
            .and_then(|name| rows.iter().position(|row| row.label == name))
            .unwrap_or(0);
        (rows, index)
    };
    present(
        ctx,
        app,
        ListContext::SavedTags,
        "title:saved_tags",
        rows,
        index,
    );
}

/// What can be done with the saved set `name`.
fn present_saved_entry(ctx: &Ctx, app: &App, name: &str) {
    let on_hub = {
        let shared = lock(&ctx.shared);
        let system = one_system(&shared.games.system_id);
        let Some(saved) = saved_tags::find(&shared.saved_tags, &shared.games.system_id, name)
        else {
            return;
        };
        crate::hub::has_search(&shared, "", &system, &saved.tags, "")
    };
    let hub_key = if on_hub { "hub:remove" } else { "add_to_hub" };
    present(
        ctx,
        app,
        ListContext::SavedTagsEntry(name.to_string()),
        "name:saved_tags",
        vec![
            menu_row("saved_rename"),
            menu_row_keyed("saved_hub", hub_key, ""),
            menu_row("saved_delete"),
        ],
        0,
    );
    app.global::<crate::Overlays>().set_list_arg(name.into());
}

/// A pick on a saved set's page. Each leaves the picker.
fn saved_action(ctx: &Ctx, app: &App, name: &str, id: &str) {
    match id {
        "saved_rename" => {
            let old = name.to_string();
            name_tags(ctx, app, crate::rename::TagsName::Rename(old), name);
        }
        // The same tile a search of the system for these tags makes.
        "saved_hub" => {
            close(ctx, app);
            let saved = {
                let shared = lock(&ctx.shared);
                let system = shared.games.system_id.clone();
                saved_tags::find(&shared.saved_tags, &system, name)
                    .map(|saved| (one_system(&system), saved.clone()))
            };
            if let Some((system, saved)) = saved {
                crate::hub::toggle_search(ctx, app, "", &system, &saved.tags, "", &saved.name);
            }
        }
        "saved_delete" => {
            close(ctx, app);
            {
                let mut shared = lock(&ctx.shared);
                let system = shared.games.system_id.clone();
                shared.filter.pending_delete = Some((system, name.to_string()));
            }
            crate::router::open_dialog(
                app,
                crate::DialogKind::DeleteTags,
                name,
                "",
                &[crate::DialogButton::No, crate::DialogButton::Yes],
                0,
            );
        }
        _ => {}
    }
}

/// The Delete saved tags dialog closed. The filter stays as it is: only its
/// name is gone.
pub(crate) fn delete_answered(ctx: &Ctx, app: &App, confirmed: bool) {
    let pending = lock(&ctx.shared).filter.pending_delete.take();
    let Some((system, name)) = pending.filter(|_| confirmed) else {
        return;
    };
    let next = saved_tags::delete(&lock(&ctx.shared).saved_tags, &system, &name);
    store_saved(ctx, app, next);
    crate::games::render(ctx, app);
}

/// Name the tags on the keyboard. What was ticked is applied when it
/// closes, so no list loads behind it.
fn name_tags(ctx: &Ctx, app: &App, what: crate::rename::TagsName, initial: &str) {
    app.global::<crate::Overlays>().set_list_open(false);
    let system = lock(&ctx.shared).games.system_id.clone();
    crate::rename::open_tags_name(ctx, app, &system, what, initial);
}

/// Save on the name keyboard: keep `system`'s tags as `name`, or give the
/// saved set its new one. False when the file could not be written.
pub(crate) fn named(
    ctx: &Ctx,
    app: &App,
    system: &str,
    what: &crate::rename::TagsName,
    name: &str,
) -> bool {
    let next = {
        let shared = lock(&ctx.shared);
        match what {
            crate::rename::TagsName::Save => {
                let tags = rules::normalize(shared.persist.games.filter_for(system));
                saved_tags::save(&shared.saved_tags, system, name, &tags)
            }
            crate::rename::TagsName::Rename(old) => {
                saved_tags::rename(&shared.saved_tags, system, old, name)
            }
        }
    };
    store_saved(ctx, app, next)
}

/// Whether there is still something for the keyboard to name after a
/// relaunch.
pub(crate) fn can_name(shared: &Shared, system: &str, what: &crate::rename::TagsName) -> bool {
    match what {
        crate::rename::TagsName::Save => {
            !rules::normalize(shared.persist.games.filter_for(system)).is_empty()
        }
        crate::rename::TagsName::Rename(old) => {
            saved_tags::find(&shared.saved_tags, system, old).is_some()
        }
    }
}

/// Write the saved tags to `frontend.toml`, and use them once they are
/// there. None, or the list as it is, changes nothing. False when they could
/// not be written.
fn store_saved(ctx: &Ctx, app: &App, next: Option<Vec<SavedTags>>) -> bool {
    let Some(next) = next else {
        return true;
    };
    let before = lock(&ctx.shared).saved_tags.clone();
    if next == before {
        return true;
    }
    let saved = if crate::router::config_writable(ctx) {
        zaparoo_core::config::save_saved_tags(
            &ctx.config_path,
            &to_config(&before),
            &to_config(&next),
        )
    } else {
        Err("the config file did not load".to_string())
    };
    if let Err(e) = saved {
        tracing::warn!("could not save the saved tags: {e}");
        crate::router::report_action_error(ctx, app, "setting", "");
        return false;
    }
    lock(&ctx.shared).saved_tags = next;
    true
}

fn to_config(list: &[SavedTags]) -> Vec<SavedTagsConfig> {
    list.iter()
        .map(|saved| SavedTagsConfig {
            name: saved.name.clone(),
            systems: saved.systems.clone(),
            tags: saved.tags.clone(),
        })
        .collect()
}

/// The `[[saved_tags]]` entries that can be used; the rest are logged.
pub(crate) fn saved_from_config(entries: Vec<SavedTagsConfig>) -> Vec<SavedTags> {
    let entries = entries
        .into_iter()
        .map(|entry| SavedTags {
            name: entry.name,
            systems: entry.systems,
            tags: entry.tags,
        })
        .collect();
    let (list, skips) = saved_tags::usable(entries);
    for skip in skips {
        tracing::warn!("{skip}; skipped");
    }
    list
}

/// Left and Right, or the shoulder buttons, page a long list of values.
pub(crate) fn page(app: &App, forward: bool) {
    let overlays = app.global::<crate::Overlays>();
    let len = slint::Model::row_count(&overlays.get_list_entries());
    let index = usize::try_from(overlays.get_list_index()).unwrap_or(0);
    let next = rules::page_step(index, len, PICKER_ROWS, forward);
    overlays.set_list_index(i32::try_from(next).unwrap_or(0));
}

#[cfg(test)]
mod tests {
    use super::*;
    use zaparoo_app::browse_filter::FilterValue;

    fn value(value: &str, label: &str, count: i64) -> FilterValue {
        FilterValue {
            value: value.into(),
            label: label.into(),
            count,
        }
    }

    fn shared_with(groups: Vec<Group>, filter: &[&str]) -> Shared {
        let mut shared = Shared::new(
            zaparoo_core::persist::PersistedState::default(),
            false,
            vec![],
            vec![],
            String::new(),
            zaparoo_app::systems::SystemSort::default(),
            std::path::PathBuf::new(),
        );
        shared.games.system_id = "NES".into();
        shared.filter.systems = vec!["NES".into()];
        shared.filter.groups = groups;
        shared.filter.load = Load::Ready;
        shared
            .persist
            .games
            .set_filter("NES", filter.iter().map(|s| (*s).to_string()).collect());
        shared
    }

    fn genre_group() -> Group {
        Group {
            category: Category::Genre,
            values: vec![value("action", "Action", 90), value("rpg", "rpg", 0)],
        }
    }

    fn ids(rows: &[crate::MenuEntry]) -> Vec<String> {
        rows.iter().map(|r| r.id.to_string()).collect()
    }

    #[test]
    fn category_rows_show_the_choice_and_offer_clear_only_when_active() {
        let idle = shared_with(vec![genre_group()], &[]);
        let rows = category_rows(&idle);
        assert_eq!(ids(&rows), ["cat:genre"]);
        // Nothing chosen reads "Any", which is the view's word to translate.
        assert_eq!(
            (rows[0].detail.as_str(), rows[0].detail_key.as_str()),
            ("", "filter:any")
        );

        let active = shared_with(vec![genre_group()], &["genre:rpg"]);
        let rows = category_rows(&active);
        assert_eq!(ids(&rows), ["cat:genre", "tags_save", "filter_clear"]);
        assert_eq!(
            (rows[0].detail.as_str(), rows[0].detail_key.as_str()),
            ("rpg", "")
        );
        assert_eq!(rows[0].label_key, "title:filter_cat:genre");
        // The actions are set apart from the categories, not among them.
        assert_eq!(rows[0].role, crate::MenuRole::Option);
        assert_eq!(rows[1].role, crate::MenuRole::Action);
        assert_eq!(rows[2].role, crate::MenuRole::Action);
    }

    #[test]
    fn category_rows_say_why_there_is_nothing_to_pick() {
        // A wait says nothing until it has lasted long enough to be one.
        for (load, said, key) in [
            (Load::Loading, false, "filter:pending"),
            (Load::Loading, true, "filter:loading"),
            (Load::Failed, false, "filter:failed"),
            (Load::Ready, false, "filter:none"),
        ] {
            let mut shared = shared_with(Vec::new(), &[]);
            shared.filter.load = load;
            shared.filter.loading_row = said;
            let rows = category_rows(&shared);
            assert_eq!(rows.len(), 1);
            assert_eq!(rows[0].label_key, key);
            assert!(!rows[0].enabled);
        }
    }

    #[test]
    fn value_rows_are_a_checklist_after_any_and_focus_the_first_tick() {
        let shared = shared_with(vec![genre_group()], &["genre:rpg"]);
        let (rows, index) = value_rows(&shared, Category::Genre);
        assert_eq!(ids(&rows), ["any", "v:action", "v:rpg"]);
        assert_eq!(index, 2);
        assert_eq!(rows[1].detail, "90");
        assert_eq!(rows[2].detail, "");
        let roles: Vec<_> = rows.iter().map(|r| r.role).collect();
        assert_eq!(
            roles,
            [
                crate::MenuRole::Option,
                crate::MenuRole::CheckOff,
                crate::MenuRole::CheckOn
            ]
        );

        let idle = shared_with(vec![genre_group()], &[]);
        let (rows, index) = value_rows(&idle, Category::Genre);
        assert_eq!(index, 0);
        // Nothing ticked: Any is the choice.
        assert_eq!(rows[0].role, crate::MenuRole::Chosen);

        let both = shared_with(vec![genre_group()], &["~genre:action", "~genre:rpg"]);
        let (rows, index) = value_rows(&both, Category::Genre);
        assert_eq!(index, 1);
        assert!(rows[1..].iter().all(|r| r.role == crate::MenuRole::CheckOn));
        assert_eq!(category_rows(&both)[0].detail, "Action +1");
    }

    #[test]
    fn at_the_tag_limit_only_ticked_values_stay_pickable() {
        let years: Vec<String> = (0..rules::MAX_TAGS)
            .map(|n| format!("~year:{}", 1950 + n))
            .collect();
        let years: Vec<&str> = years.iter().map(String::as_str).collect();
        let mut filter = years.clone();
        filter.truncate(rules::MAX_TAGS - 1);
        let mut groups = vec![genre_group()];
        groups.push(Group {
            category: Category::Year,
            values: vec![value("1950", "", 1)],
        });
        let shared = shared_with(groups.clone(), &filter);
        assert!(value_rows(&shared, Category::Genre).0[1].enabled);
        let full = shared_with(groups, &years);
        let (rows, _) = value_rows(&full, Category::Genre);
        assert!(!rows[1].enabled);
        assert_eq!(rows[1].reason_key, "filter:limit");
        let (rows, _) = value_rows(&full, Category::Year);
        assert!(rows[1].enabled);
    }

    #[test]
    fn groups_of_another_system_are_ignored() {
        let mut shared = shared_with(vec![genre_group()], &["genre:action"]);
        shared.games.system_id = "SNES".into();
        shared
            .persist
            .games
            .set_filter("SNES", vec!["genre:rpg".into()]);
        assert!(groups(&shared).is_empty());
        // Without its tag list the cue falls back to the raw value.
        assert_eq!(summary(&shared).as_deref(), Some("rpg"));
    }

    #[test]
    fn browse_requests_carry_only_this_systems_clean_filter() {
        let mut shared = shared_with(Vec::new(), &["region:us", "bogus:x", "genre:rpg"]);
        shared
            .persist
            .games
            .set_filter("SNES", vec!["year:1994".into()]);
        assert_eq!(active_tags(&shared), ["genre:rpg", "region:us"]);
        shared.games.system_id = "SNES".into();
        assert_eq!(active_tags(&shared), ["year:1994"]);
        shared.games.system_id = "Genesis".into();
        assert!(active_tags(&shared).is_empty());
        // Flat lists clear the system id, so they never inherit a filter.
        shared.games.system_id.clear();
        assert!(active_tags(&shared).is_empty());
    }

    #[test]
    fn a_written_search_with_only_an_extra_tag_offers_clear_and_clears_it() {
        let mut shared = shared_with(vec![genre_group()], &[]);
        shared.filter.target = Target::Search;
        shared.persist.search.from_hub = true;
        shared.persist.search.systems = vec!["NES".into()];
        shared.persist.search.tags = vec!["series:Resident Evil".into()];
        assert!(picker_tags(&shared).is_empty());
        assert!(ids(&category_rows(&shared)).contains(&"filter_clear".to_string()));
        // Clear empties it, and the change is one `apply` sees.
        let before = held_tags(&shared);
        shared.persist.search.tags.clear();
        assert_ne!(held_tags(&shared), before);
    }

    #[test]
    fn the_search_target_edits_the_searchs_own_tags_and_system() {
        let mut shared = shared_with(vec![genre_group()], &["genre:action"]);
        shared.filter.target = Target::Search;
        // The groups on hand belong to NES; the search covers every system.
        assert!(picker_groups(&shared).is_empty());
        assert!(search_groups(&shared).is_none());
        assert_eq!(
            search_tag_label(&shared, "genre:run-and-gun"),
            "run-and-gun"
        );

        shared.persist.search.systems = vec!["NES".into()];
        assert_eq!(picker_groups(&shared).len(), 1);
        assert!(search_groups(&shared).is_some());
        assert_eq!(search_tag_label(&shared, "genre:rpg"), "rpg");

        set_picker_tags(&mut shared, vec!["genre:rpg".into()]);
        assert_eq!(picker_tags(&shared), ["genre:rpg"]);
        assert_eq!(shared.persist.search.tags, ["genre:rpg"]);
        // The browse filter of the same system is untouched.
        assert_eq!(active_tags(&shared), ["genre:action"]);
        let rows = category_rows(&shared);
        assert_eq!(ids(&rows), ["cat:genre", "filter_clear"]);
        assert_eq!(rows[0].detail, "rpg");
    }

    #[test]
    fn a_deck_tag_takes_the_decks_name_however_its_id_is_cased() {
        let tag = |tag_type: &str, value: &str| -> TagInfo {
            serde_json::from_value(serde_json::json!({ "type": tag_type, "tag": value }))
                .unwrap_or_else(|_| unreachable!("a fixed tag deserialises"))
        };
        let decks = vec![
            Deck {
                deck_id: "0K3V9X2RQ7BM".into(),
                name: " Couch co-op ".into(),
                item_count: 8,
                ..Deck::default()
            },
            Deck {
                deck_id: "blank".into(),
                name: "  ".into(),
                item_count: 1,
                ..Deck::default()
            },
        ];
        let named = filter_tag(&tag("user", "deck:0k3v9x2rq7bm"), &decks);
        assert_eq!(named.label, "Couch co-op");
        // A deck with no name, or one the list does not hold, stays
        // unnamed, and the rules leave it out.
        assert_eq!(filter_tag(&tag("user", "deck:blank"), &decks).label, "");
        assert_eq!(filter_tag(&tag("user", "deck:gone"), &decks).label, "");
        // Only a deck tag is looked up.
        assert_eq!(
            filter_tag(&tag("genre", "deck:0k3v9x2rq7bm"), &decks).label,
            ""
        );
        let groups = rules::group(&[
            named,
            filter_tag(&tag("user", "deck:gone"), &decks),
            filter_tag(&tag("user", "favorite"), &decks),
        ]);
        let labels: Vec<&str> = groups[0].values.iter().map(|v| v.label.as_str()).collect();
        assert_eq!(labels, ["Favorites", "Couch co-op"]);
    }

    #[test]
    fn only_a_lists_filter_keeps_hidden_games_in_view() {
        let plain = shared_with(Vec::new(), &["genre:rpg"]);
        assert!(!shows_hidden(&plain));
        let lists = shared_with(Vec::new(), &["genre:rpg", "user:favorite"]);
        assert!(shows_hidden(&lists));
        let either = shared_with(Vec::new(), &["~user:favorite", "~user:liked"]);
        assert!(shows_hidden(&either));
    }

    #[test]
    fn summary_uses_core_labels_once_loaded() {
        let shared = shared_with(
            vec![Group {
                category: Category::Genre,
                values: vec![value("action:platformer", "Platform games", 3)],
            }],
            &["genre:action:platformer", "year:1994"],
        );
        assert_eq!(summary(&shared).as_deref(), Some("Platform games +1"));
        assert_eq!(view_rows(&shared).len(), 2);
    }
}
