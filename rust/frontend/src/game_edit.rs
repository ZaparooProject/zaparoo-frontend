// Zaparoo Frontend
// Copyright (c) 2026 Wizzo Pty Ltd and the Zaparoo Project contributors.
// SPDX-License-Identifier: LicenseRef-PolyForm-Noncommercial-1.0.0

//! Edit, in Game Info: the game's fields, in the panel's place. Each change
//! is saved as it is made (`media.meta.update`), and the panel is laid out
//! again from Core's answer. Text is typed on the Rename screen and an
//! image picked in the file browser; both close Game Info and open it here
//! again after. The code page hands the whole edit to the Zaparoo App. The
//! rules are `zaparoo_app::game_edit`.

use std::collections::BTreeMap;

use slint::{ComponentHandle, ModelRc, VecModel};
use zaparoo_app::form_list;
use zaparoo_app::game_edit::{self as rules, Action, Field, ImageKind, Reach, Row};
use zaparoo_core::endpoints::decks::DeckEndpoint;
use zaparoo_core::input_actions::actions;
use zaparoo_core::media_types::{
    MediaImageSource, MediaMeta, MediaMetaUpdateParams, MediaMetaUpdatePatch, MediaTagsParams,
    TagInfo,
};
use zaparoo_core::store::{Endpoint, Tag};

use crate::game_info::Subject;
use crate::router::{lock, Ctx, Shared};
use crate::{App, GameEditAction, GameEditItem, GameEditPage, GameEditRow, GameEditView, MenuRole};

/// A hosted frontend runs inside the App: there is nothing to hand over to.
const WITH_APP: bool = cfg!(not(feature = "hosted"));

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Page {
    Fields,
    Actions(Field),
    Values(Field),
    WithApp,
}

/// One value of a checklist.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Choice {
    value: String,
    name: String,
}

#[derive(Debug, Default)]
pub struct Model {
    page: Option<Page>,
    /// The fields page, and its focused row.
    rows: Vec<Row>,
    index: usize,
    /// The focused row of the page over it.
    at: usize,
    actions: Vec<Action>,
    /// `None` until Core has listed them.
    choices: Option<Vec<Choice>>,
    ticked: Vec<String>,
    /// The page the code was opened from.
    under: Option<Page>,
    /// The last thing a page asked Core; an answer to another is dropped.
    seq: u64,
    /// The field Core is saving. It can take seconds on a large library.
    saving: Option<Field>,
}

impl Model {
    pub(crate) fn is_open(&self) -> bool {
        self.page.is_some()
    }

    /// Edit as it first opens, or closed. What was asked before is no longer
    /// wanted, and a save still on its way is still on its way.
    fn restart(&mut self, page: Option<Page>) {
        self.next_seq();
        *self = Self {
            page,
            seq: self.seq,
            saving: self.saving,
            ..Self::default()
        };
    }

    fn next_seq(&mut self) -> u64 {
        self.seq = self.seq.wrapping_add(1);
        self.seq
    }

    fn roles(&self) -> Vec<form_list::Role> {
        let count = match self.page {
            Some(Page::Fields) => return rules::roles(&self.rows),
            Some(Page::Actions(_)) => self.actions.len(),
            Some(Page::Values(_)) => self.choices.as_ref().map_or(0, Vec::len),
            Some(Page::WithApp) | None => 0,
        };
        vec![form_list::Role::Option; count]
    }

    fn cursor(&mut self) -> &mut usize {
        if self.page == Some(Page::Fields) {
            &mut self.index
        } else {
            &mut self.at
        }
    }
}

/// One change to a game.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Change {
    /// A typed field's text; blank clears a tag.
    Text(Field, String),
    /// A checklist's ticks.
    Values(Field, Vec<String>),
    /// An image Core holds, by its browse root and its path under it.
    Image(ImageKind, String, String),
    Reset(Field),
}

impl Change {
    fn field(&self) -> Field {
        match self {
            Self::Text(field, _) | Self::Values(field, _) | Self::Reset(field) => *field,
            Self::Image(kind, ..) => Field::Image(*kind),
        }
    }

    /// Saved as the keyboard opened. Sending it would mark a value the user
    /// left alone as theirs, and drop the others of a game with several.
    fn is_nothing(&self, meta: &MediaMeta) -> bool {
        matches!(self, Self::Text(field, text)
            if rules::same_text(&typed_value(meta, *field), text))
    }

    fn patch(&self) -> MediaMetaUpdatePatch {
        let mut patch = MediaMetaUpdatePatch::default();
        let tags = |field: &Field, values| {
            field
                .tag_type()
                .map(|kind| BTreeMap::from([(kind.to_string(), values)]))
                .unwrap_or_default()
        };
        match self {
            Self::Text(Field::Name, text) => patch.name = Some(Some(text.trim().to_string())),
            Self::Text(field, text) => patch.tags = tags(field, Some(rules::typed_values(text))),
            Self::Values(field, values) => patch.tags = tags(field, Some(values.clone())),
            Self::Image(kind, root, path) => {
                patch.images.insert(
                    kind.id().to_string(),
                    Some(MediaImageSource::Browse {
                        root: root.clone(),
                        path: path.clone(),
                    }),
                );
            }
            Self::Reset(Field::Name) => patch.name = Some(None),
            Self::Reset(Field::Description) => patch.description = Some(None),
            Self::Reset(Field::Image(kind)) => {
                patch.images.insert(kind.id().to_string(), None);
            }
            Self::Reset(field) => patch.tags = tags(field, None),
        }
        patch
    }

    /// The kind of image it changes.
    fn image(&self) -> Option<ImageKind> {
        match self {
            Self::Image(kind, ..) | Self::Reset(Field::Image(kind)) => Some(*kind),
            _ => None,
        }
    }
}

/// The user set `field` by hand.
fn edited(meta: &MediaMeta, field: Field) -> bool {
    let key = field.edited_key();
    meta.title
        .user_edited
        .iter()
        .chain(&meta.user_edited)
        .any(|edited| *edited == key)
}

/// A tag's name in the reader's language.
fn tag_name(app: &App, tag: &TagInfo) -> String {
    let tag = zaparoo_app::game_details::Tag {
        tag_type: &tag.tag_type,
        tag: &tag.tag,
        label: &tag.label,
    };
    zaparoo_app::game_details::values(&tag)
        .iter()
        .map(|value| crate::game_info_data::name_text(app, &value.name))
        .collect::<Vec<_>>()
        .join(", ")
}

/// The title's values for `field`, a tag.
fn title_tags(meta: &MediaMeta, field: Field) -> impl Iterator<Item = &TagInfo> {
    meta.title
        .tags
        .iter()
        .filter(move |tag| Some(tag.tag_type.as_str()) == field.tag_type())
}

/// What the keyboard opens with for `field`.
pub(crate) fn typed_value(meta: &MediaMeta, field: Field) -> String {
    if field == Field::Name {
        return meta.title.name.trim().to_string();
    }
    title_tags(meta, field)
        .next()
        .map(|tag| {
            let label = tag.label.trim();
            // Core keeps a company's typed name as the label of its tag.
            if label.is_empty() { &tag.tag } else { label }.to_string()
        })
        .unwrap_or_default()
}

/// What a field's row says it is now.
fn shown_value(app: &App, meta: &MediaMeta, field: Field) -> String {
    match field {
        Field::Name => meta.title.name.trim().to_string(),
        Field::Description | Field::Image(_) => String::new(),
        _ => title_tags(meta, field)
            .map(|tag| tag_name(app, tag))
            .collect::<Vec<_>>()
            .join(", "),
    }
}

fn item(field: Field) -> GameEditItem {
    match field {
        Field::Name => GameEditItem::Name,
        Field::Year => GameEditItem::Year,
        Field::Developer => GameEditItem::Developer,
        Field::Publisher => GameEditItem::Publisher,
        Field::Genre => GameEditItem::Genre,
        Field::Players => GameEditItem::Players,
        Field::Description => GameEditItem::Description,
        Field::Image(ImageKind::Main) => GameEditItem::Image,
        Field::Image(ImageKind::BoxArt) => GameEditItem::Boxart,
        Field::Image(ImageKind::Screenshot) => GameEditItem::Screenshot,
        Field::Image(ImageKind::TitleScreen) => GameEditItem::Titleshot,
        Field::Image(ImageKind::Logo) => GameEditItem::Wheel,
    }
}

fn field_row(app: &App, meta: &MediaMeta, row: Row, saving: Option<Field>) -> GameEditRow {
    let blank = GameEditRow {
        action: GameEditAction::None,
        edited: false,
        saving: false,
        item: GameEditItem::WithApp,
        role: MenuRole::Action,
        text: slint::SharedString::default(),
        value: slint::SharedString::default(),
    };
    match row {
        Row::WithApp => blank,
        Row::Header(reach) => GameEditRow {
            item: match reach {
                Reach::EveryVersion => GameEditItem::EveryVersion,
                Reach::ThisVersion => GameEditItem::ThisVersion,
            },
            role: MenuRole::Header,
            ..blank
        },
        // A chevron on every field: each opens something, and a field with
        // no value yet still reads as a field.
        Row::Field(field) => GameEditRow {
            item: item(field),
            value: shown_value(app, meta, field).into(),
            edited: edited(meta, field),
            saving: saving == Some(field),
            role: MenuRole::Submenu,
            ..blank
        },
    }
}

fn action_row(action: Action) -> GameEditRow {
    GameEditRow {
        action: match action {
            Action::Change => GameEditAction::Change,
            Action::WithApp => GameEditAction::WithApp,
            Action::Reset => GameEditAction::Reset,
        },
        edited: false,
        saving: false,
        item: GameEditItem::WithApp,
        role: MenuRole::Action,
        text: slint::SharedString::default(),
        value: slint::SharedString::default(),
    }
}

/// Show the open page as it now stands.
fn render(ctx: &Ctx, app: &App) {
    let Some((page, rows, index, waiting, saving, field)) = ({
        let shared = lock(&ctx.shared);
        let model = &shared.game_info.edit;
        let subject = crate::game_info::subject(&shared);
        model.page.zip(subject).map(|(page, subject)| {
            let (rows, index, field) = match page {
                Page::Fields => (
                    model
                        .rows
                        .iter()
                        .map(|row| field_row(app, &subject.meta, *row, model.saving))
                        .collect(),
                    model.index,
                    None,
                ),
                Page::Actions(field) => (
                    model.actions.iter().copied().map(action_row).collect(),
                    model.at,
                    Some(field),
                ),
                Page::Values(field) => (
                    model
                        .choices
                        .iter()
                        .flatten()
                        .map(|choice| GameEditRow {
                            text: choice.name.as_str().into(),
                            role: if model.ticked.contains(&choice.value) {
                                MenuRole::CheckOn
                            } else {
                                MenuRole::CheckOff
                            },
                            ..action_row(Action::Change)
                        })
                        .collect(),
                    model.at,
                    Some(field),
                ),
                Page::WithApp => (Vec::<GameEditRow>::new(), 0, None),
            };
            let waiting = matches!(page, Page::Values(_)) && model.choices.is_none();
            (page, rows, index, waiting, model.saving.is_some(), field)
        })
    }) else {
        return;
    };
    let view = app.global::<GameEditView>();
    if let Some(field) = field {
        view.set_item(item(field));
    }
    view.set_waiting(waiting);
    view.set_saving(saving);
    view.set_rows(ModelRc::new(VecModel::from(rows)));
    view.set_index(i32::try_from(index).unwrap_or(0));
    view.set_page(match page {
        Page::Fields => GameEditPage::Fields,
        Page::Actions(_) => GameEditPage::Actions,
        Page::Values(_) => GameEditPage::Values,
        Page::WithApp => GameEditPage::WithApp,
    });
}

/// Edit on the panel, or the way back to it from a screen `at` was typed or
/// picked on.
pub(crate) fn open(ctx: &Ctx, app: &App, at: Option<Field>) {
    {
        let mut shared = lock(&ctx.shared);
        if crate::game_info::subject(&shared).is_none() {
            return;
        }
        shared.game_info.edit.restart(Some(Page::Fields));
        seat(&mut shared, at.map(Row::Field));
    }
    render(ctx, app);
}

/// The fields page's rows from what Core last said, focused on `row`.
fn seat(shared: &mut Shared, row: Option<Row>) {
    let Some(subject) = crate::game_info::subject(shared) else {
        return;
    };
    let model = &mut shared.game_info.edit;
    model.rows = rules::rows(WITH_APP, |field| edited(&subject.meta, field));
    model.index = row
        .and_then(|row| model.rows.iter().position(|r| *r == row))
        .unwrap_or_else(|| form_list::first(&rules::roles(&model.rows)));
}

/// The panel closed, or opened anew: no page is up.
pub(crate) fn closed(app: &App) {
    let view = app.global::<GameEditView>();
    view.set_page(GameEditPage::Closed);
    view.set_waiting(false);
    view.set_rows(ModelRc::default());
    view.set_qr(slint::Image::default());
    view.set_qr_modules(0);
}

pub fn handle_action(ctx: &Ctx, app: &App, action: &str) {
    // The file browser is reading Core's folders behind the panel: Back
    // calls it off, and nothing else acts until it opens.
    if app.global::<crate::Shell>().get_transitioning() {
        if action == actions::CANCEL {
            crate::file_browser::call_off(ctx);
            crate::navigation::cancel(ctx, app);
        }
        return;
    }
    match action {
        actions::CANCEL => back(ctx, app),
        actions::ACCEPT => accept(ctx, app),
        actions::UP | actions::DOWN => {
            move_to(ctx, app, |roles, at| {
                form_list::step(roles, at, action == actions::DOWN)
            });
        }
        actions::LEFT | actions::RIGHT | actions::PAGE_PREV | actions::PAGE_NEXT => {
            let forward = matches!(action, actions::RIGHT | actions::PAGE_NEXT);
            let visible = app.global::<GameEditView>().get_visible_rows();
            let visible = usize::try_from(visible).unwrap_or(1).max(1);
            move_to(ctx, app, |roles, at| {
                form_list::page(roles, at, visible, forward)
            });
        }
        _ => {}
    }
}

fn move_to(ctx: &Ctx, app: &App, next: impl FnOnce(&[form_list::Role], usize) -> usize) {
    let index = {
        let mut shared = lock(&ctx.shared);
        let model = &mut shared.game_info.edit;
        let roles = model.roles();
        if roles.is_empty() {
            return;
        }
        let cursor = model.cursor();
        *cursor = next(&roles, *cursor);
        *cursor
    };
    app.global::<GameEditView>()
        .set_index(i32::try_from(index).unwrap_or(0));
}

/// Put `page` up, focused on its first row.
fn turn(ctx: &Ctx, app: &App, page: Page) {
    {
        let mut shared = lock(&ctx.shared);
        let model = &mut shared.game_info.edit;
        model.page = Some(page);
        if page != Page::Fields {
            model.at = 0;
        }
        // Whatever the page before was waiting for is no longer wanted.
        model.next_seq();
    }
    render(ctx, app);
}

fn back(ctx: &Ctx, app: &App) {
    let page = lock(&ctx.shared).game_info.edit.page;
    match page {
        None => {}
        Some(Page::Fields) => {
            lock(&ctx.shared).game_info.edit.restart(None);
            closed(app);
            crate::game_info::refocus(app);
        }
        Some(Page::Actions(_)) => turn(ctx, app, Page::Fields),
        Some(Page::Values(field)) => {
            let change = {
                let shared = lock(&ctx.shared);
                let model = &shared.game_info.edit;
                crate::game_info::subject(&shared)
                    .filter(|_| model.choices.is_some())
                    .filter(|subject| {
                        !rules::same_values(&held_values(&subject.meta, field), &model.ticked)
                    })
                    .map(|_| Change::Values(field, model.ticked.clone()))
            };
            turn(ctx, app, Page::Fields);
            if let Some(change) = change {
                commit(ctx, app, change);
            }
        }
        Some(Page::WithApp) => {
            let under = lock(&ctx.shared).game_info.edit.under.take();
            turn(ctx, app, under.unwrap_or(Page::Fields));
            app.global::<GameEditView>().set_qr_modules(0);
            reread(ctx, app, true);
        }
    }
}

fn accept(ctx: &Ctx, app: &App) {
    enum Press {
        Row(Row),
        Act(Field, Action),
        Tick,
    }
    let press = {
        let mut shared = lock(&ctx.shared);
        let model = &mut shared.game_info.edit;
        // One change at a time: Core answers this one first.
        if model.saving.is_some() {
            return;
        }
        match model.page {
            Some(Page::Fields) => model.rows.get(model.index).copied().map(Press::Row),
            Some(Page::Actions(field)) => model
                .actions
                .get(model.at)
                .map(|action| Press::Act(field, *action)),
            Some(Page::Values(_)) => {
                let value = model
                    .choices
                    .as_ref()
                    .and_then(|choices| choices.get(model.at))
                    .map(|choice| choice.value.clone());
                value.map(|value| {
                    model.ticked = rules::toggle(&model.ticked, &value);
                    Press::Tick
                })
            }
            Some(Page::WithApp) | None => None,
        }
    };
    match press {
        Some(Press::Row(Row::WithApp)) => open_code(ctx, app),
        Some(Press::Row(Row::Field(field))) => {
            let actions = {
                let shared = lock(&ctx.shared);
                let Some(subject) = crate::game_info::subject(&shared) else {
                    return;
                };
                rules::actions(field, WITH_APP, edited(&subject.meta, field))
            };
            if let [only] = actions[..] {
                act(ctx, app, field, only);
            } else {
                lock(&ctx.shared).game_info.edit.actions = actions;
                turn(ctx, app, Page::Actions(field));
            }
        }
        Some(Press::Act(field, action)) => act(ctx, app, field, action),
        Some(Press::Tick) => render(ctx, app),
        Some(Press::Row(Row::Header(_))) | None => {}
    }
}

fn act(ctx: &Ctx, app: &App, field: Field, action: Action) {
    match action {
        Action::WithApp => open_code(ctx, app),
        Action::Reset => {
            turn(ctx, app, Page::Fields);
            commit(ctx, app, Change::Reset(field));
        }
        Action::Change => match field {
            Field::Image(kind) => crate::file_browser::open_game_image(ctx, app, kind),
            _ if field.ticked() => open_values(ctx, app, field),
            _ => crate::rename::open_game_field(ctx, app, field),
        },
    }
}

// ---------- The checklist ----------

fn held_values(meta: &MediaMeta, field: Field) -> Vec<String> {
    title_tags(meta, field).map(|tag| tag.tag.clone()).collect()
}

/// Every value Core knows for `field`, with the game's own ticked.
fn open_values(ctx: &Ctx, app: &App, field: Field) {
    let Some(kind) = field.tag_type() else { return };
    let Some(subject) = crate::game_info::subject(&lock(&ctx.shared)) else {
        return;
    };
    {
        let mut shared = lock(&ctx.shared);
        let model = &mut shared.game_info.edit;
        model.choices = None;
        model.ticked = held_values(&subject.meta, field);
    }
    turn(ctx, app, Page::Values(field));
    let seq = lock(&ctx.shared).game_info.edit.seq;
    let ctx2 = ctx.clone();
    let weak = app.as_weak();
    ctx.handle.spawn(async move {
        let listed = ctx2
            .store
            .client()
            .media_tags(MediaTagsParams {
                types: vec![kind.to_string()],
                ..MediaTagsParams::default()
            })
            .await;
        let _ = weak.upgrade_in_event_loop(move |app| {
            if !awaited(&lock(&ctx2.shared), subject.ticket, seq) {
                return;
            }
            match listed {
                Ok(listed) => values_landed(&ctx2, &app, &subject.meta, field, &listed.tags),
                Err(error) => {
                    tracing::warn!(kind, "listing tag values failed: {}", error.message);
                    turn(&ctx2, &app, Page::Fields);
                    crate::router::report_action_error(&ctx2, &app, "generic", "");
                }
            }
        });
    });
}

fn values_landed(ctx: &Ctx, app: &App, meta: &MediaMeta, field: Field, listed: &[TagInfo]) {
    let mut choices: Vec<Choice> = Vec::with_capacity(listed.len());
    let known = listed
        .iter()
        .filter(|tag| Some(tag.tag_type.as_str()) == field.tag_type());
    // A value the game has is listed whatever Core's list holds, or it
    // could not be unticked.
    for tag in known.chain(title_tags(meta, field)) {
        if choices.iter().all(|choice| choice.value != tag.tag) {
            choices.push(Choice {
                value: tag.tag.clone(),
                name: tag_name(app, tag),
            });
        }
    }
    choices.sort_by_cached_key(|choice| rules::sort_key(&choice.value, &choice.name));
    {
        let mut shared = lock(&ctx.shared);
        let model = &mut shared.game_info.edit;
        // Open on the game's first value, not at the top of a long list.
        model.at = choices
            .iter()
            .position(|choice| model.ticked.contains(&choice.value))
            .unwrap_or(0);
        model.choices = Some(choices);
    }
    render(ctx, app);
}

/// Whether the page that asked Core `seq` is still up.
fn awaited(shared: &Shared, ticket: u64, seq: u64) -> bool {
    crate::game_info::is_open_as(shared, ticket) && shared.game_info.edit.seq == seq
}

// ---------- Edit with App ----------

/// The code that opens the App's own editor on this game.
fn open_code(ctx: &Ctx, app: &App) {
    let Some(subject) = crate::game_info::subject(&lock(&ctx.shared)) else {
        return;
    };
    {
        let mut shared = lock(&ctx.shared);
        let model = &mut shared.game_info.edit;
        model.under = model.page;
    }
    app.global::<GameEditView>().set_qr_modules(0);
    turn(ctx, app, Page::WithApp);
    let seq = lock(&ctx.shared).game_info.edit.seq;
    let ctx2 = ctx.clone();
    let weak = app.as_weak();
    ctx.handle.spawn(async move {
        // Core keeps its ID from a client it does not trust; the App then
        // uses the device it is on.
        let device = match ctx2.store.client().device_endpoints().await {
            Ok(endpoints) => endpoints.device_id,
            Err(error) => {
                tracing::info!("device id not available: {}", error.message);
                String::new()
            }
        };
        let _ = weak.upgrade_in_event_loop(move |app| {
            if awaited(&lock(&ctx2.shared), subject.ticket, seq) {
                show_code(&app, &subject, &device);
            }
        });
    });
}

fn show_code(app: &App, subject: &Subject, device: &str) {
    let url = crate::qr::edit_url(
        device,
        subject.entry.media_id,
        &subject.system,
        &subject.path,
    );
    if let Some((image, modules)) = crate::qr::qr_image(&url, crate::qr::code_colors(app)) {
        let view = app.global::<GameEditView>();
        view.set_qr(image);
        view.set_qr_modules(i32::try_from(modules).unwrap_or(0));
    }
}

/// The open game may have changed with no word from Core about it: the App
/// edited it while its code was up, or an import brought back what a reset
/// left empty. Read it again. After the App (`by_app`), an image the user set
/// may be another one that Core describes the same way.
pub(crate) fn reread(ctx: &Ctx, app: &App, by_app: bool) {
    let Some(subject) = crate::game_info::subject(&lock(&ctx.shared)) else {
        return;
    };
    let params = crate::game_info::meta_params(&subject.entry, &subject.system).with_launcher();
    let ctx2 = ctx.clone();
    let weak = app.as_weak();
    ctx.handle.spawn(async move {
        let Ok(result) = ctx2.store.client().media_meta(params).await else {
            return;
        };
        let _ = weak.upgrade_in_event_loop(move |app| {
            // The panel has moved on since, by an edit made here: this answer
            // may be from before it.
            let moved_on = {
                let shared = lock(&ctx2.shared);
                shared.game_info.edit.saving.is_some()
                    || crate::game_info::subject(&shared)
                        .is_none_or(|now| now.ticket != subject.ticket || now.meta != subject.meta)
            };
            let images = by_app && !result.media.user_edited.is_empty();
            if !moved_on && (images || result.media != subject.meta) {
                changed(&ctx2, &app, &subject, &result.media, true, None);
            }
        });
    });
}

// ---------- Saving ----------

/// Save `change` to the game on show.
pub(crate) fn commit(ctx: &Ctx, app: &App, change: Change) {
    let Some(subject) = crate::game_info::subject(&lock(&ctx.shared)) else {
        return;
    };
    if change.is_nothing(&subject.meta) {
        return;
    }
    lock(&ctx.shared).game_info.edit.saving = Some(change.field());
    render(ctx, app);
    let wait = crate::cue::begin(ctx, app, crate::AppCue::Saving, "", "");
    let params = MediaMetaUpdateParams::for_row(
        subject.entry.media_id,
        subject.system.clone(),
        subject.path.clone(),
        change.patch(),
    );
    let ctx2 = ctx.clone();
    let weak = app.as_weak();
    ctx.handle.spawn(async move {
        let result = ctx2.store.client().media_meta_update(params).await;
        let _ = weak.upgrade_in_event_loop(move |app| {
            crate::cue::end(&ctx2, &app, wait);
            {
                let mut shared = lock(&ctx2.shared);
                if crate::game_info::is_open_as(&shared, subject.ticket) {
                    shared.game_info.edit.saving = None;
                }
            }
            match result {
                Ok(result) => {
                    let image = change.image();
                    let shown = image.filter(|_| matches!(change, Change::Image(..)));
                    changed(
                        &ctx2,
                        &app,
                        &subject,
                        &result.media,
                        image.is_some(),
                        shown.map(|kind| kind.id().to_string()),
                    );
                }
                Err(error) => {
                    tracing::warn!(path = %subject.path, "edit refused: {}", error.message);
                    let kind = if error.is_busy() {
                        "media_busy"
                    } else {
                        "game_edit"
                    };
                    if crate::game_info::is_open_as(&lock(&ctx2.shared), subject.ticket) {
                        render(&ctx2, &app);
                    }
                    crate::router::report_action_error(&ctx2, &app, kind, "");
                }
            }
        });
    });
}

/// Core's answer to an edit of the open game, without asking Core.
#[cfg(all(test, feature = "mister"))]
pub(crate) fn answer_for_test(ctx: &Ctx, app: &App, meta: &MediaMeta, shown: Option<&str>) {
    let subject = crate::game_info::subject(&lock(&ctx.shared));
    if let Some(subject) = subject {
        changed(
            ctx,
            app,
            &subject,
            meta,
            shown.is_some(),
            shown.map(str::to_string),
        );
    }
}

/// The game is not what it was: what the lists, the covers and the panel
/// hold about it is out of date. Core sends no word of an edit, so this is
/// the only place that hears of one. `shown` is the image to put up.
pub(crate) fn changed(
    ctx: &Ctx,
    app: &App,
    subject: &Subject,
    meta: &MediaMeta,
    images: bool,
    shown: Option<String>,
) {
    ctx.store.invalidate(&Tag::MEDIA_DB);
    ctx.store.invalidate(&Tag::any(DeckEndpoint::NAME));
    crate::games::clear_detail_cache();
    rename_rows(ctx, subject, &meta.title.name);
    if images {
        ctx.media.clear();
        // The covers saved for a cold start may name the old file.
        crate::hub_covers::refresh_for_image_type(ctx);
        crate::games::expect_covers(ctx);
        crate::hub::rebuild_keeping_focus(ctx, app);
    }
    crate::games::reproject(ctx, app);
    crate::games::schedule_detail(ctx, app, true);
    let open = crate::game_info::is_open_as(&lock(&ctx.shared), subject.ticket);
    if !open {
        return;
    }
    crate::game_info::relay(ctx, app, &keep_launcher(meta, &subject.meta), shown);
    let editing = {
        let mut shared = lock(&ctx.shared);
        let model = &shared.game_info.edit;
        let row = model.rows.get(model.index).copied();
        let editing = model.is_open();
        if editing {
            seat(&mut shared, row);
        }
        editing
    };
    if editing {
        render(ctx, app);
    }
}

/// Core names the game's launcher only when asked for the details, never in
/// its answer to an edit, and no edit made here changes it.
fn keep_launcher(meta: &MediaMeta, before: &MediaMeta) -> MediaMeta {
    let mut meta = meta.clone();
    if meta.launcher.is_none() && meta.launcher_override == before.launcher_override {
        meta.launcher.clone_from(&before.launcher);
        meta.default_launcher.clone_from(&before.default_launcher);
    }
    meta
}

/// The game's rows in the open list take its new name where they stand; a
/// list read again sorts them by it.
fn rename_rows(ctx: &Ctx, subject: &Subject, name: &str) {
    if name.trim().is_empty() {
        return;
    }
    let mut shared = lock(&ctx.shared);
    let games = &mut shared.games;
    let system = games.system_id.clone();
    for row in games.rows.iter_mut() {
        let row_system = if row.system_id.is_empty() {
            &system
        } else {
            &row.system_id
        };
        if row.path == subject.entry.path && *row_system == subject.system {
            row.name = name.to_string();
        }
    }
}

// ---------- Screens in front of the panel ----------

/// The keyboard or the file browser is done with `field`: Game Info again,
/// on the fields page, with `change` saved from there.
pub(crate) fn come_back(ctx: &Ctx, app: &App, field: Field, change: Option<Change>) {
    crate::game_info::come_back(ctx, app);
    open(ctx, app, Some(field));
    if let Some(change) = change {
        commit(ctx, app, change);
    }
}

/// Pointer input on a row: hover moves focus, a click accepts.
pub fn bind(ctx: &Ctx, app: &App) {
    let ctx = ctx.clone();
    let weak = app.as_weak();
    app.global::<GameEditView>()
        .on_pointer(move |index, accept| {
            let Some(app) = weak.upgrade() else { return };
            let Ok(index) = usize::try_from(index) else {
                return;
            };
            if crate::press_feedback::pending(&app)
                || app.global::<crate::Overlays>().get_dialog_open()
                || !lock(&ctx.shared).persist.settings.mouse_enabled
            {
                return;
            }
            let takes_focus = lock(&ctx.shared)
                .game_info
                .edit
                .roles()
                .get(index)
                .is_some_and(|role| *role != form_list::Role::Header);
            if !takes_focus {
                return;
            }
            move_to(&ctx, &app, |_, _| index);
            crate::router::reset_idle(&ctx, &app);
            if accept {
                crate::router::handle_action(&ctx, &app, actions::ACCEPT);
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sent(change: &Change) -> serde_json::Value {
        serde_json::to_value(change.patch()).unwrap_or_default()
    }

    #[test]
    fn a_change_sends_its_own_field_and_nothing_else() {
        assert_eq!(
            sent(&Change::Text(Field::Name, " Zelda ".into())),
            serde_json::json!({"name": "Zelda"})
        );
        assert_eq!(
            sent(&Change::Text(Field::Developer, "Square".into())),
            serde_json::json!({"tags": {"developer": ["Square"]}})
        );
        assert_eq!(
            sent(&Change::Text(Field::Year, String::new())),
            serde_json::json!({"tags": {"year": []}}),
            "blank is none, not a reset"
        );
        assert_eq!(
            sent(&Change::Values(
                Field::Players,
                vec!["1".into(), "2".into()]
            )),
            serde_json::json!({"tags": {"players": ["1", "2"]}})
        );
        assert_eq!(
            sent(&Change::Image(
                ImageKind::BoxArt,
                "sd".into(),
                "art/x.png".into()
            )),
            serde_json::json!({"images": {
                "boxart": {"kind": "browse", "root": "sd", "path": "art/x.png"}
            }})
        );
    }

    #[test]
    fn a_reset_sends_null() {
        assert_eq!(
            sent(&Change::Reset(Field::Name)),
            serde_json::json!({"name": null})
        );
        assert_eq!(
            sent(&Change::Reset(Field::Description)),
            serde_json::json!({"description": null})
        );
        assert_eq!(
            sent(&Change::Reset(Field::Genre)),
            serde_json::json!({"tags": {"genre": null}})
        );
        assert_eq!(
            sent(&Change::Reset(Field::Image(ImageKind::Logo))),
            serde_json::json!({"images": {"wheel": null}})
        );
    }

    #[test]
    fn a_company_is_typed_by_its_name_not_its_tag() {
        let mut meta = MediaMeta::default();
        meta.title.tags = vec![TagInfo {
            tag: "square-enix".into(),
            tag_type: "developer".into(),
            label: "Square Enix".into(),
            count: 0,
        }];
        assert_eq!(typed_value(&meta, Field::Developer), "Square Enix");
        assert_eq!(typed_value(&meta, Field::Publisher), "");
    }

    #[test]
    fn text_saved_as_it_opened_changes_nothing() {
        let mut meta = MediaMeta::default();
        meta.title.name = "Chrono Trigger".into();
        meta.title.tags = ["Square", "Tose"]
            .map(|name| TagInfo {
                tag: name.to_lowercase(),
                tag_type: "developer".into(),
                label: name.into(),
                count: 0,
            })
            .into();
        let typed = |field, text: &str| Change::Text(field, text.into()).is_nothing(&meta);
        assert!(typed(Field::Developer, "Square"));
        assert!(typed(Field::Name, "Chrono Trigger "));
        assert!(typed(Field::Year, ""));
        assert!(!typed(Field::Developer, "Tose"));
        assert!(!typed(Field::Developer, ""));
        assert!(!Change::Reset(Field::Name).is_nothing(&meta));
    }

    #[test]
    fn a_page_asked_before_edit_reopened_is_not_awaited() {
        let mut model = Model::default();
        model.restart(Some(Page::Fields));
        let asked = model.next_seq();
        model.saving = Some(Field::Name);
        model.restart(None);
        model.restart(Some(Page::Fields));
        assert_ne!(model.next_seq(), asked);
        assert!(model.seq > asked);
        assert_eq!(model.saving, Some(Field::Name), "the save is still out");
    }
}
