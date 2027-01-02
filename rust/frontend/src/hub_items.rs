// Zaparoo Frontend
// Copyright (c) 2026 Wizzo Pty Ltd and the Zaparoo Project contributors.
// SPDX-License-Identifier: LicenseRef-PolyForm-Noncommercial-1.0.0
//
// The Add item screen's driver, opened from the Hub's Menu: everything the
// Hub can hold as a checklist, ticked where it is on the Hub, beside the
// focused item's detail pane. Accept puts the item on the Hub or takes it
// off, in place; the Settings pages are a second list of the same screen,
// and Browse files… hands over to the file browser. Rows and their order
// live in `zaparoo_app::hub_items`, the layout edits in
// `zaparoo_core::hub_layout`.

use std::collections::HashMap;
use std::sync::Arc;

use slint::{ComponentHandle, ModelRc, SharedString, VecModel};
use zaparoo_app::form_list;
use zaparoo_app::hub::{Kind, Live};
use zaparoo_app::hub_items::{self as rules, Entry, Item, Page, Row};
use zaparoo_app::media_list::{self as list_rules, SelectionPersist};
use zaparoo_core::hub_layout::HubItem;
use zaparoo_core::input_actions::actions;

use crate::navigation::EntryMode;
use crate::router::{lock, Ctx, Shared};
use crate::sounds::paging;
use crate::{App, DetailRow, GridCell, HubItemsInput, HubItemsView, Labels, RowCheck};

#[derive(Debug, Default)]
pub(crate) struct Model {
    page: Page,
    rows: Vec<Row>,
    index: usize,
    list_top: usize,
    /// Tiles taken off during this visit, by row, with the cell each left:
    /// ticking one again puts it back with its own name and icon.
    removed: HashMap<String, (usize, HubItem)>,
    persist: SelectionPersist,
    persist_seq: u64,
}

impl Model {
    pub(crate) fn focused(&self) -> Option<&Entry> {
        self.rows.get(self.index).and_then(Row::entry)
    }
}

/// The rows of `page` as the machine, Core and the layout stand now.
fn rows_of(ctx: &Ctx, page: Page) -> Vec<Row> {
    match page {
        Page::Settings => rules::settings_rows(
            crate::settings::root_pages(ctx)
                .into_iter()
                .map(|page| page.id),
        ),
        Page::Main => {
            let shared = lock(&ctx.shared);
            let layout = &shared.hub.layout;
            let known: Vec<String> = layout
                .known
                .iter()
                .filter_map(|key| key.strip_prefix("category:"))
                .map(str::to_string)
                .collect();
            let live = Live {
                categories_loaded: shared.hub.categories_loaded,
                confirmed_categories: &shared.all_categories,
                update_enabled: crate::update::available(),
                kiosk: crate::kiosk::of(&shared.kiosk),
                ..Live::default()
            };
            let resolver = crate::hub::resolver(ctx, &shared);
            // A category unticked on this visit stays, to be ticked again.
            let removed = &shared.hub_items.removed;
            rules::main_rows(&live, &resolver, &known, &|category| {
                layout.builtin_position("category", category).is_some()
                    || removed.contains_key(&format!("category:{category}"))
            })
        }
    }
}

/// Show `page`, focused on the row `key` names.
fn show_page(ctx: &Ctx, app: &App, page: Page, key: &str, list_top: usize) {
    let rows = rows_of(ctx, page);
    {
        let mut shared = lock(&ctx.shared);
        let model = &mut shared.hub_items;
        model.page = page;
        model.index = rules::index_of(&rows, key);
        model.rows = rows;
        model.list_top = list_top;
        model.persist = SelectionPersist::new();
    }
    render(ctx, app);
    write_selection(&mut lock(&ctx.shared));
    crate::router::save_persist(&ctx.shared);
}

/// Open the screen from the Hub's Menu (`Fresh`, at the top), or where the
/// last run or the file browser left it (`Restore`).
pub(crate) fn enter(ctx: &Ctx, app: &App, entry: EntryMode) {
    if !crate::kiosk::allows(ctx, zaparoo_app::kiosk::Area::HubItems) {
        return;
    }
    let saved = {
        let mut shared = lock(&ctx.shared);
        shared.persist.active_screen = crate::Screen::HubItems.token().to_string();
        if entry == EntryMode::Fresh {
            shared.hub_items = Model::default();
            shared.persist.hub_items = zaparoo_core::persist::HubItemsState::default();
        }
        shared.persist.hub_items.clone()
    };
    show_page(
        ctx,
        app,
        Page::from_token(&saved.page),
        &saved.selected,
        saved.list_top.unwrap_or(0),
    );
    crate::router::transition_to_screen(app, crate::Screen::HubItems, 1);
}

/// Back onto the Hub, on the tile that was focused there.
fn leave(ctx: &Ctx, app: &App) {
    {
        let mut shared = lock(&ctx.shared);
        shared.hub_items = Model::default();
        shared.persist.hub_items = zaparoo_core::persist::HubItemsState::default();
        shared.persist.active_screen = crate::Screen::Hub.token().to_string();
    }
    crate::router::save_persist(&ctx.shared);
    crate::router::return_to_hub(ctx, app);
}

/// Core's categories, or what the Hub holds, changed under the open screen.
pub(crate) fn refresh(ctx: &Ctx, app: &App) {
    if app.global::<crate::Shell>().get_active_screen() != crate::Screen::HubItems {
        return;
    }
    let page = lock(&ctx.shared).hub_items.page;
    let rows = rows_of(ctx, page);
    {
        let mut shared = lock(&ctx.shared);
        let model = &mut shared.hub_items;
        let key = model.focused().map(Entry::key).unwrap_or_default();
        model.index = rules::index_of(&rows, &key);
        model.rows = rows;
    }
    render(ctx, app);
}

// ---------- Persistence ----------

fn write_selection(shared: &mut Shared) {
    let model = &shared.hub_items;
    shared.persist.hub_items = zaparoo_core::persist::HubItemsState {
        page: model.page.token().to_string(),
        selected: model.focused().map(Entry::key).unwrap_or_default(),
        list_top: Some(model.list_top),
    };
}

/// A move landed: write the selection once it rests, as the browse lists
/// do (`PERSIST_DEBOUNCE_MS`).
fn schedule_persist(ctx: &Ctx) {
    let seq = {
        let mut shared = lock(&ctx.shared);
        let model = &mut shared.hub_items;
        let key = model.focused().map(Entry::key).unwrap_or_default();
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
            if lock(&ctx.shared).hub_items.persist_seq == seq {
                flush_persist(&ctx);
            }
        },
    );
}

/// Commit a scheduled selection write now (Accept, hold release).
fn flush_persist(ctx: &Ctx) {
    let pending = {
        let mut shared = lock(&ctx.shared);
        shared.hub_items.persist_seq += 1;
        let pending = shared.hub_items.persist.flush().is_some();
        if pending {
            write_selection(&mut shared);
        }
        pending
    };
    if pending {
        crate::router::save_persist(&ctx.shared);
    }
}

// ---------- Rendering ----------

fn list_geometry(ctx: &Ctx, app: &App) -> list_rules::ListGeometry {
    let inputs = crate::router::output_scene(app).inputs();
    let shared = lock(&ctx.shared);
    let settings = &shared.persist.settings;
    let rotated = matches!(settings.orientation.as_str(), "cw" | "ccw");
    let pane = Some(crate::games::detail_pane_side(settings));
    list_rules::scene_list_geometry(
        &inputs,
        rotated,
        0,
        list_rules::list_visible_rows(ctx.crt_enabled, rotated, pane),
        pane,
    )
}

fn entry_name(labels: &Labels, entry: &Entry) -> SharedString {
    labels.invoke_hub(
        SharedString::from(entry.label_key.as_str()),
        SharedString::from(entry.name.as_str()),
    )
}

/// Whether the row's tile is on the Hub; `None` for a row that opens
/// something instead.
fn on_hub(shared: &Shared, entry: &Entry) -> Option<bool> {
    match &entry.item {
        Item::Tile { kind, id } => Some(
            shared
                .hub
                .layout
                .builtin_position(kind.as_str(), id)
                .is_some(),
        ),
        Item::SettingsPages | Item::BrowseFiles => None,
    }
}

fn cell_for(shared: &Shared, labels: &Labels, row: &Row) -> GridCell {
    match row {
        Row::Heading(group) => GridCell {
            name: labels.invoke_hub_items_group(SharedString::from(group.key())),
            heading: true,
            ..Default::default()
        },
        Row::Entry(entry) => {
            let on = on_hub(shared, entry);
            GridCell {
                name: entry_name(labels, entry),
                check: match on {
                    None => RowCheck::None,
                    Some(false) => RowCheck::Off,
                    Some(true) => RowCheck::On,
                },
                opens: on.is_none(),
                ..Default::default()
            }
        }
    }
}

/// The pane's facts: whether the item is on the Hub, and what the catalog
/// in memory says a category holds.
fn detail_rows(shared: &Shared, labels: &Labels, entry: &Entry) -> Vec<DetailRow> {
    let mut rows = Vec::new();
    let mut push = |key: &str, value: SharedString| {
        rows.push(DetailRow {
            key: SharedString::from(key),
            value,
        });
    };
    if let Some(on) = on_hub(shared, entry) {
        push("on_hub", labels.invoke_yes_no(on));
    }
    if let Item::Tile {
        kind: Kind::Category,
        id,
    } = &entry.item
    {
        let systems = crate::systems::project(shared, id);
        let count = |n: usize| labels.invoke_count(i32::try_from(n).unwrap_or(i32::MAX));
        if !systems.is_empty() {
            push("systems", count(systems.len()));
        }
        let games: Vec<u32> = systems.iter().filter_map(|s| s.media_count).collect();
        if !games.is_empty() {
            push(
                "games",
                count(games.iter().fold(0usize, |sum, n| {
                    sum.saturating_add(usize::try_from(*n).unwrap_or(usize::MAX))
                })),
            );
        }
    }
    rows
}

pub(crate) fn render(ctx: &Ctx, app: &App) {
    let geometry = list_geometry(ctx, app);
    let visible = geometry.visible_rows.max(1);
    let mut shared = lock(&ctx.shared);
    let view = app.global::<HubItemsView>();
    let labels = app.global::<Labels>();
    let model = &shared.hub_items;
    let count = model.rows.len();
    let current = model.index.min(count.saturating_sub(1));
    view.set_settings_pages(model.page == Page::Settings);
    view.set_focus_ready(true);
    let int = |n: usize| i32::try_from(n).unwrap_or(i32::MAX);
    let paging = list_rules::list_paging(current, count, Some(count), true, visible, false);
    view.set_list_page(int(paging.current_page));
    view.set_list_total_pages(int(paging.total_pages));
    // The position and its arrows count what can be picked, not the headings.
    let entries = |rows: &[Row]| rows.iter().filter(|row| row.entry().is_some()).count();
    let (position, total) = (entries(&model.rows[..current]), entries(&model.rows));
    view.set_count(int(total));
    view.set_current_index(int(position));
    view.set_has_items_above(position > 0);
    view.set_has_items_below(position + 1 < total);
    view.set_list_x(geometry.card_x as f32);
    view.set_list_y(geometry.card_y as f32);
    view.set_list_width(geometry.card_width as f32);
    view.set_list_height(geometry.card_height as f32);
    view.set_list_row_height(geometry.row_height as f32);
    if let Some(entry) = model.focused() {
        view.set_detail_title(entry_name(&labels, entry));
        view.set_detail_description(
            labels.invoke_hub_item_description(SharedString::from(entry.label_key.as_str())),
        );
        view.set_detail_glyph(SharedString::from(entry.glyph.as_str()));
        view.set_detail_rows(ModelRc::new(VecModel::from(detail_rows(
            &shared, &labels, entry,
        ))));
        view.set_opens(on_hub(&shared, entry).is_none());
    }
    let top = crate::browse_motion::publish_list(
        &view,
        &shared.input,
        current,
        count,
        visible,
        rules::top_with_heading(&model.rows, current, model.list_top),
        &model.rows,
        |row| cell_for(&shared, &labels, row),
    );
    shared.hub_items.list_top = top;
}

/// The scene changed size: refit the list and repaint.
pub(crate) fn relayout(ctx: &Ctx, app: &App) {
    if app.global::<crate::Shell>().get_active_screen() == crate::Screen::HubItems {
        render(ctx, app);
    }
}

// ---------- Input ----------

fn move_to(ctx: &Ctx, app: &App, next: impl FnOnce(&[form_list::Role], usize) -> usize) {
    let moved = {
        let mut shared = lock(&ctx.shared);
        let model = &mut shared.hub_items;
        let index = next(&rules::roles(&model.rows), model.index);
        let moved = index != model.index;
        model.index = index;
        moved
    };
    if moved {
        schedule_persist(ctx);
        render(ctx, app);
    }
}

fn move_page(ctx: &Ctx, app: &App, forward: bool) {
    let visible = list_geometry(ctx, app).visible_rows.max(1);
    move_to(ctx, app, |roles, index| {
        form_list::page(roles, index, visible, forward)
    });
}

/// Put the tile on the Hub or take it off, where it stands.
fn toggle(ctx: &Ctx, app: &App, entry: &Entry, kind: Kind, id: &str) {
    let key = entry.key();
    let changed = {
        let mut shared = lock(&ctx.shared);
        let Shared { hub, hub_items, .. } = &mut *shared;
        let changed = if let Some(taken) = hub.layout.take_builtin(kind.as_str(), id) {
            hub_items.removed.insert(key, taken);
            true
        } else if let Some((position, item)) = hub_items.removed.remove(&key) {
            hub.layout.put_back(position, item)
        } else {
            hub.layout.add_builtin(kind.as_str(), id)
        };
        if changed {
            hub.save(&ctx.handle);
        }
        changed
    };
    if changed {
        crate::hub::rebuild_keeping_focus(ctx, app);
        render(ctx, app);
    } else {
        tracing::warn!("hub update did nothing for {}:{id}", kind.as_str());
        let name = entry_name(&app.global::<Labels>(), entry);
        crate::router::report_action_error(ctx, app, "add_to_hub", &name);
    }
}

fn accept(ctx: &Ctx, app: &App) {
    flush_persist(ctx);
    let Some(entry) = lock(&ctx.shared).hub_items.focused().cloned() else {
        return;
    };
    match &entry.item {
        Item::Tile { kind, id } => toggle(ctx, app, &entry, *kind, id),
        Item::SettingsPages => show_page(ctx, app, Page::Settings, "", 0),
        Item::BrowseFiles => crate::hub::browse_files(ctx, app),
    }
}

fn cancel(ctx: &Ctx, app: &App) {
    let page = lock(&ctx.shared).hub_items.page;
    match page {
        Page::Main => leave(ctx, app),
        // The scroll rule brings the row into view from the top.
        Page::Settings => show_page(ctx, app, Page::Main, "more:settings", 0),
    }
}

pub(crate) fn handle_action(ctx: &Ctx, app: &App, action: &str) {
    match action {
        actions::UP | actions::DOWN => {
            let down = action == actions::DOWN;
            move_to(ctx, app, |roles, index| form_list::step(roles, index, down));
        }
        actions::LEFT | actions::RIGHT | actions::PAGE_PREV | actions::PAGE_NEXT => {
            let forward = matches!(action, actions::RIGHT | actions::PAGE_NEXT);
            // The Settings pages have no groups to jump: there it turns a
            // page, as the browse lists do.
            if lock(&ctx.shared).hub_items.page == Page::Settings {
                move_page(ctx, app, forward);
            } else {
                move_to(ctx, app, |roles, index| {
                    form_list::jump(roles, index, forward)
                });
            }
        }
        actions::ACCEPT => accept(ctx, app),
        actions::CANCEL => cancel(ctx, app),
        _ => {}
    }
}

// ---------- Pointer ----------

fn pointer_allowed(ctx: &Ctx, app: &App) -> bool {
    let shell = app.global::<crate::Shell>();
    shell.get_active_screen() == crate::Screen::HubItems
        && !shell.get_transitioning()
        && !crate::input::modal_open(app)
        && lock(&ctx.shared).persist.settings.mouse_enabled
}

/// Move focus to the visible row `local`; false when there is none, or it
/// is a heading.
fn point_at(ctx: &Ctx, app: &App, local: i32) -> bool {
    let Ok(local) = usize::try_from(local) else {
        return false;
    };
    // The list reports rows from the start of its published window.
    let base = usize::try_from(app.global::<HubItemsView>().get_list_view_top()).unwrap_or(0);
    let moved = {
        let mut shared = lock(&ctx.shared);
        let model = &mut shared.hub_items;
        let index = base + local;
        if model.rows.get(index).and_then(Row::entry).is_none() {
            return false;
        }
        let moved = model.index != index;
        model.index = index;
        moved
    };
    if moved {
        schedule_persist(ctx);
        render(ctx, app);
    }
    true
}

/// Wire the view's pointer callbacks.
pub(crate) fn bind(ctx: &Arc<Ctx>, app: &App) {
    let input = app.global::<HubItemsInput>();
    {
        let ctx = ctx.clone();
        let weak = app.as_weak();
        input.on_hovered(move |local| {
            if let Some(app) = weak.upgrade() {
                if pointer_allowed(&ctx, &app) {
                    point_at(&ctx, &app, local);
                }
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
                crate::router::handle_action(&ctx, &app, actions::ACCEPT);
            }
        });
    }
    // A wheel notch or a page chevron moves a page of rows, landing on the
    // nearest one that takes focus.
    let page = |ctx: Arc<Ctx>, weak: slint::Weak<App>| {
        move |delta: i32| {
            let Some(app) = weak.upgrade() else {
                return;
            };
            if delta == 0 || !pointer_allowed(&ctx, &app) {
                return;
            }
            move_page(&ctx, &app, delta > 0);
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
            crate::browse_motion::pan(&ctx, &app.global::<HubItemsView>(), top, shown, |index| {
                move_to(&ctx, &app, |roles, current| {
                    form_list::nearest(roles, index, index >= current)
                });
                schedule_persist(&ctx);
                render(&ctx, &app);
            });
        });
    }
    input.on_wheel(paging(ctx, app, page(ctx.clone(), app.as_weak())));
    input.on_page_requested(paging(ctx, app, page(ctx.clone(), app.as_weak())));
}
