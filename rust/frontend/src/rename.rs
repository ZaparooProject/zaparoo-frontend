// Zaparoo Frontend
// Copyright (c) 2026 Wizzo Pty Ltd and the Zaparoo Project contributors.
// SPDX-License-Identifier: LicenseRef-PolyForm-Noncommercial-1.0.0
//
// The rename screen driver: a Hub tile's name typed on the full keyboard.
// Save writes the name to the tile's `[[hub.items]]` entry and returns to
// the Hub on that tile; Back returns without saving. The draft is kept in
// `persist.rename`, so a kill mid-edit comes back to the same text. Rules
// live in `zaparoo_app::text_entry`.
//
// The same screen names a deck: a new one, from a game's Add to deck page
// (made with the game in it) or the Decks screen (made empty), and an
// existing one being renamed. Create or Save returns to the screen it was
// opened from. That draft is kept too, with the deck or game it is for; a
// kill mid-name comes back to it, and leaving it then goes to the Hub, as
// the screen it was opened from is not restored behind it. A system's saved
// tags are named the same way, from its Tags page.
//
// Edit in Game Info types a game's details here too. Nothing of that is
// kept: the saved screen stays the one behind Game Info.

use slint::ComponentHandle;
use zaparoo_app::game_edit::Field;
use zaparoo_app::keyboard::{Edge, Key, Layer, Layers, Shift};
use zaparoo_app::text_entry::{self as rules, TILE_NAME_MAX_CHARS};
use zaparoo_core::input_actions::actions;
use zaparoo_core::persist::{HubTarget, RenameState};

use crate::core_settings::TextKind;
use crate::keyboard::{Flash, Keyboard, Press};
use crate::router::{lock, Ctx};
use crate::{App, RenameInput, RenameView};

/// `persist.rename.purpose` while a new deck is being named.
const PURPOSE_NEW_DECK: &str = "new_deck";
/// The same while a deck is being renamed.
const PURPOSE_RENAME_DECK: &str = "rename_deck";

/// What a deck name is for.
#[derive(Debug, Clone)]
pub(crate) enum DeckName {
    /// A new deck, with the game to put in it, if any.
    New(Option<crate::add_to_deck::DeckGame>),
    /// An existing deck, by its id.
    Rename(String),
}

/// A deck being named, and where to go back to.
#[derive(Debug, Clone)]
pub(crate) struct NewDeck {
    pub name: DeckName,
    /// The screen it was opened from.
    pub source: crate::Screen,
}

/// `persist.rename.purpose` while a system's tags are being saved; the
/// system follows.
const PURPOSE_SAVE_TAGS: &str = "save_tags:";
/// The same while saved tags are being renamed; the system, a colon and
/// their name follow.
const PURPOSE_RENAME_TAGS: &str = "rename_tags:";

/// What a name for saved tags is for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum TagsName {
    /// The system's filter, to save.
    Save,
    /// The saved set that has this name.
    Rename(String),
}

/// Saved tags being named, and where to go back to.
#[derive(Debug, Clone)]
struct NamedTags {
    what: TagsName,
    system: String,
    source: crate::Screen,
}

impl NamedTags {
    fn purpose(&self) -> String {
        match &self.what {
            TagsName::Save => format!("{PURPOSE_SAVE_TAGS}{}", self.system),
            TagsName::Rename(old) => format!("{PURPOSE_RENAME_TAGS}{}:{old}", self.system),
        }
    }

    /// The tags a saved purpose names. The screen it was opened from is
    /// not restored behind it, so it goes back to the Hub.
    fn parse(purpose: &str) -> Option<Self> {
        let (what, system) = if let Some(system) = purpose.strip_prefix(PURPOSE_SAVE_TAGS) {
            (TagsName::Save, system)
        } else {
            let (system, old) = purpose.strip_prefix(PURPOSE_RENAME_TAGS)?.split_once(':')?;
            (TagsName::Rename(old.to_string()), system)
        };
        Some(Self {
            what,
            system: system.to_string(),
            source: crate::Screen::Hub,
        })
    }
}

#[derive(Debug)]
pub struct Model {
    keyboard: Keyboard,
    flash: Flash,
    /// The tile's own name, which an empty or unchanged field keeps.
    default_name: String,
    /// The tile's kind has a name of its own to fall back to; a script
    /// tile without one would show its script.
    has_default: bool,
    /// Set while the screen names a new deck rather than a tile.
    new_deck: Option<NewDeck>,
    /// Set while the screen names saved tags.
    tags: Option<NamedTags>,
    /// Set while the screen types a Settings value: a profile's name, a
    /// reader's address or path.
    text: Option<TextKind>,
    /// Set while the screen types one of a game's details.
    game_field: Option<Field>,
}

impl Default for Model {
    fn default() -> Self {
        Self {
            keyboard: Keyboard::new(Layers::Full, TILE_NAME_MAX_CHARS),
            flash: Flash::default(),
            default_name: String::new(),
            has_default: true,
            new_deck: None,
            tags: None,
            text: None,
            game_field: None,
        }
    }
}

fn can_save(model: &Model) -> bool {
    if let Some(field) = model.game_field {
        return zaparoo_app::game_edit::can_save(field, model.keyboard.text());
    }
    model.has_default || !model.keyboard.text().trim().is_empty()
}

pub(crate) fn render(ctx: &Ctx, app: &App) {
    let shared = lock(&ctx.shared);
    let model = &shared.rename;
    let view = app.global::<RenameView>();
    let (before, at, after) = model.keyboard.display();
    view.set_before(before);
    view.set_at(at);
    view.set_after(after);
    crate::view_model::publish(&view.get_keys(), model.keyboard.cells(), |rows| {
        view.set_keys(rows);
    });
    view.set_key_rows(i32::try_from(model.keyboard.row_count()).unwrap_or(5));
    view.set_shift_active(model.keyboard.layer() == Layer::Upper);
    view.set_shift_locked(model.keyboard.shift() == Shift::Locked);
    view.set_symbols_active(model.keyboard.layer() == Layer::Symbols);
    view.set_key_index(i32::try_from(model.keyboard.index()).unwrap_or(0));
    view.set_key_kind(model.keyboard.key_kind());
    view.set_pressed_key(model.flash.index());
    view.set_can_save(can_save(model));
    let tags = model.tags.as_ref().map(|tags| match tags.what {
        TagsName::Save => crate::RenamePurpose::SaveTags,
        TagsName::Rename(_) => crate::RenamePurpose::RenameTags,
    });
    let detail = model.game_field.map(|field| match field {
        Field::Year => crate::RenamePurpose::GameYear,
        Field::Developer => crate::RenamePurpose::GameDeveloper,
        Field::Publisher => crate::RenamePurpose::GamePublisher,
        _ => crate::RenamePurpose::GameName,
    });
    view.set_purpose(tags.or(detail).unwrap_or(
        match (&model.text, model.new_deck.as_ref().map(|deck| &deck.name)) {
            (Some(TextKind::ProfileName(_)), _) => crate::RenamePurpose::ProfileName,
            (Some(TextKind::NewProfile), _) => crate::RenamePurpose::NewProfile,
            (Some(TextKind::ReaderAddress), _) => crate::RenamePurpose::ReaderAddress,
            (Some(TextKind::ReaderPath), _) => crate::RenamePurpose::ReaderPath,
            (None, Some(DeckName::New(_))) => crate::RenamePurpose::NewDeck,
            (None, Some(DeckName::Rename(_))) => crate::RenamePurpose::RenameDeck,
            (None, None) => crate::RenamePurpose::Tile,
        },
    ));
}

/// Keep the draft on disk, so a kill mid-edit restores it.
fn persist_draft(ctx: &Ctx) {
    {
        let mut shared = lock(&ctx.shared);
        if shared.rename.game_field.is_some() {
            return;
        }
        let draft = shared.rename.keyboard.text().to_string();
        let caret = shared.rename.keyboard.caret();
        shared.persist.rename.draft = draft;
        shared.persist.rename.caret = caret;
    }
    crate::router::save_persist(&ctx.shared);
}

fn show(ctx: &Ctx, app: &App) {
    lock(&ctx.shared).persist.active_screen = crate::Screen::Rename.token().to_string();
    crate::router::save_persist(&ctx.shared);
    render(ctx, app);
    crate::router::transition_to_screen(app, crate::Screen::Rename, 1);
}

/// Rename tile… on a Hub tile's Options menu.
pub(crate) fn open(ctx: &Ctx, app: &App, hub_index: i32) {
    let Some(tile) = crate::hub::edit_target(ctx, app, hub_index) else {
        return;
    };
    {
        let mut shared = lock(&ctx.shared);
        let mut model = Model {
            default_name: tile.default_name.clone(),
            has_default: tile.has_default,
            ..Model::default()
        };
        let initial = if tile.custom_name.is_empty() {
            &tile.default_name
        } else {
            &tile.custom_name
        };
        model.keyboard.set_text(initial);
        shared.rename = model;
        shared.persist.rename = RenameState {
            target: tile.target,
            draft: shared.rename.keyboard.text().to_string(),
            caret: shared.rename.keyboard.caret(),
            ..RenameState::default()
        };
    }
    show(ctx, app);
}

/// New deck… on a game's Add to deck page: name the deck on the keyboard.
pub(crate) fn open_new_deck(
    ctx: &Ctx,
    app: &App,
    game: crate::add_to_deck::DeckGame,
    source: crate::Screen,
) {
    open_deck_name(ctx, app, DeckName::New(Some(game)), "", source);
}

/// New deck… on the Decks screen: an empty deck.
pub(crate) fn open_empty_deck(ctx: &Ctx, app: &App, source: crate::Screen) {
    open_deck_name(ctx, app, DeckName::New(None), "", source);
}

/// Rename deck…: the deck's name, to change.
pub(crate) fn open_deck_rename(
    ctx: &Ctx,
    app: &App,
    deck_id: &str,
    name: &str,
    source: crate::Screen,
) {
    open_deck_name(
        ctx,
        app,
        DeckName::Rename(deck_id.to_string()),
        name,
        source,
    );
}

fn open_deck_name(ctx: &Ctx, app: &App, name: DeckName, initial: &str, source: crate::Screen) {
    {
        let mut shared = lock(&ctx.shared);
        let mut state = RenameState::default();
        match &name {
            DeckName::New(game) => {
                state.purpose = PURPOSE_NEW_DECK.to_string();
                if let Some(game) = game {
                    state.deck_system.clone_from(&game.system);
                    state.deck_path.clone_from(&game.path);
                }
            }
            DeckName::Rename(deck_id) => {
                state.purpose = PURPOSE_RENAME_DECK.to_string();
                state.deck_id.clone_from(deck_id);
            }
        }
        let mut model = Model {
            has_default: false,
            new_deck: Some(NewDeck { name, source }),
            ..Model::default()
        };
        model.keyboard.set_text(initial);
        state.draft = model.keyboard.text().to_string();
        state.caret = model.keyboard.caret();
        shared.rename = model;
        shared.persist.rename = state;
    }
    show(ctx, app);
}

/// "Save tags…" and a saved set's "Rename…": the name they go by in
/// `system`.
pub(crate) fn open_tags_name(ctx: &Ctx, app: &App, system: &str, what: TagsName, initial: &str) {
    let tags = NamedTags {
        what,
        system: system.to_string(),
        source: app.global::<crate::Shell>().get_active_screen(),
    };
    show_tags_name(ctx, app, tags, initial, None);
}

fn show_tags_name(ctx: &Ctx, app: &App, tags: NamedTags, text: &str, caret: Option<usize>) {
    {
        let mut shared = lock(&ctx.shared);
        let purpose = tags.purpose();
        let mut model = Model {
            keyboard: Keyboard::new(Layers::Full, zaparoo_app::saved_tags::NAME_MAX_CHARS),
            has_default: false,
            tags: Some(tags),
            ..Model::default()
        };
        model.keyboard.set_text(text);
        if let Some(caret) = caret {
            model.keyboard.set_caret(caret);
        }
        shared.persist.rename = RenameState {
            purpose,
            draft: model.keyboard.text().to_string(),
            caret: model.keyboard.caret(),
            ..RenameState::default()
        };
        shared.rename = model;
    }
    show(ctx, app);
}

/// Saved tags' name, as it was being typed when the frontend went away. The
/// Hub when what it was for is gone.
fn restore_tags_name(ctx: &Ctx, app: &App, tags: NamedTags, saved: &RenameState) {
    let known = crate::browse_filter::can_name(&lock(&ctx.shared), &tags.system, &tags.what);
    if known {
        show_tags_name(ctx, app, tags, &saved.draft, Some(saved.caret));
        return;
    }
    {
        let mut shared = lock(&ctx.shared);
        shared.persist.rename = RenameState::default();
        shared.persist.active_screen = crate::Screen::Hub.token().to_string();
    }
    crate::router::save_persist(&ctx.shared);
}

/// Leave the name of saved tags: kept as `name` on Save, as it was on Back.
/// Ticks made on the Tags page before it are applied now.
fn leave_tags_name(ctx: &Ctx, app: &App, tags: &NamedTags, name: Option<&str>) {
    leave_to(ctx, app, tags.source);
    if let Some(name) = name {
        crate::browse_filter::named(ctx, app, &tags.system, &tags.what, name);
    }
    if tags.source == crate::Screen::Games {
        crate::games::render(ctx, app);
        crate::browse_filter::apply(ctx, app);
    }
}

/// Type a Settings value: a profile's name, or where a reader being added
/// is. Save and Back hand the text to `core_settings::text_entered`.
pub(crate) fn open_text(ctx: &Ctx, app: &App, kind: TextKind, initial: &str) {
    {
        let mut shared = lock(&ctx.shared);
        let max = match kind {
            TextKind::ProfileName(_) | TextKind::NewProfile => rules::PROFILE_NAME_MAX_CHARS,
            TextKind::ReaderAddress | TextKind::ReaderPath => rules::READER_PATH_MAX_CHARS,
        };
        let state = RenameState {
            purpose: kind.token(),
            ..RenameState::default()
        };
        let mut model = Model {
            keyboard: Keyboard::new(Layers::Full, max),
            has_default: false,
            text: Some(kind),
            ..Model::default()
        };
        model.keyboard.set_text(initial);
        shared.persist.rename = RenameState {
            draft: model.keyboard.text().to_string(),
            caret: model.keyboard.caret(),
            ..state
        };
        shared.rename = model;
    }
    show(ctx, app);
}

/// Type one of the details of the game Game Info shows. Save and Back both
/// return there, on the field.
pub(crate) fn open_game_field(ctx: &Ctx, app: &App, field: Field) {
    let Some(max) = field.typed() else { return };
    {
        let mut shared = lock(&ctx.shared);
        let Some(subject) = crate::game_info::subject(&shared) else {
            return;
        };
        let mut model = Model {
            keyboard: Keyboard::new(Layers::Full, max),
            game_field: Some(field),
            ..Model::default()
        };
        model
            .keyboard
            .set_text(&crate::game_edit::typed_value(&subject.meta, field));
        shared.rename = model;
    }
    crate::game_info::go_away(ctx, app);
    render(ctx, app);
    crate::router::transition_to_screen(app, crate::Screen::Rename, 1);
}

/// Leave a game's detail: with its text on Save, without on Back.
fn leave_game_field(ctx: &Ctx, app: &App, field: Field, text: Option<String>) {
    lock(&ctx.shared).rename = Model::default();
    let change = text.map(|text| crate::game_edit::Change::Text(field, text));
    crate::game_edit::come_back(ctx, app, field, change);
}

/// Leave a Settings value's entry: with its text on Save, without on Back.
fn leave_text(ctx: &Ctx, app: &App, kind: &TextKind, text: Option<String>) {
    {
        let mut shared = lock(&ctx.shared);
        shared.rename = Model::default();
        shared.persist.rename = RenameState::default();
        shared.persist.active_screen = crate::Screen::Settings.token().to_string();
    }
    crate::router::save_persist(&ctx.shared);
    crate::core_settings::text_entered(ctx, app, kind, text);
}

/// Cold start on the rename screen: the same tile and draft, or the Hub
/// when the tile is no longer where it was. A Settings value's entry is
/// not restored: it may be behind the admin gate, which a cold start never
/// opens, so the restore lands on its Settings page instead.
pub(crate) fn restore(ctx: &Ctx, app: &App) {
    let saved = lock(&ctx.shared).persist.rename.clone();
    if let Some(kind) = TextKind::parse(&saved.purpose) {
        {
            let mut shared = lock(&ctx.shared);
            shared.persist.rename = RenameState::default();
            shared.persist.active_screen = crate::Screen::Settings.token().to_string();
        }
        crate::router::save_persist(&ctx.shared);
        crate::core_settings::restore_text(ctx, app, &kind);
        return;
    }
    if let Some(tags) = NamedTags::parse(&saved.purpose) {
        restore_tags_name(ctx, app, tags, &saved);
        return;
    }
    if saved.purpose == PURPOSE_NEW_DECK || saved.purpose == PURPOSE_RENAME_DECK {
        restore_new_deck(ctx, app, &saved);
        return;
    }
    let Some(tile) = crate::hub::edit_target_matching(ctx, app, &saved.target) else {
        lock(&ctx.shared).persist.active_screen = crate::Screen::Hub.token().to_string();
        crate::router::save_persist(&ctx.shared);
        return;
    };
    {
        let mut shared = lock(&ctx.shared);
        let mut model = Model {
            default_name: tile.default_name,
            has_default: tile.has_default,
            ..Model::default()
        };
        model.keyboard.set_text(&saved.draft);
        model.keyboard.set_caret(saved.caret);
        shared.rename = model;
    }
    show(ctx, app);
}

/// A deck's name, as it was being typed when the frontend went away. A
/// rename without its deck has nothing to name: the Hub.
fn restore_new_deck(ctx: &Ctx, app: &App, saved: &RenameState) {
    let name = if saved.purpose == PURPOSE_RENAME_DECK {
        (!saved.deck_id.is_empty()).then(|| DeckName::Rename(saved.deck_id.clone()))
    } else {
        let game = (!saved.deck_system.is_empty() && !saved.deck_path.is_empty()).then(|| {
            crate::add_to_deck::DeckGame {
                system: saved.deck_system.clone(),
                path: saved.deck_path.clone(),
                name: String::new(),
            }
        });
        Some(DeckName::New(game))
    };
    let Some(name) = name else {
        let mut shared = lock(&ctx.shared);
        shared.persist.rename = RenameState::default();
        shared.persist.active_screen = crate::Screen::Hub.token().to_string();
        drop(shared);
        crate::router::save_persist(&ctx.shared);
        return;
    };
    {
        let mut shared = lock(&ctx.shared);
        let mut model = Model {
            has_default: false,
            new_deck: Some(NewDeck {
                name,
                source: crate::Screen::Hub,
            }),
            ..Model::default()
        };
        model.keyboard.set_text(&saved.draft);
        model.keyboard.set_caret(saved.caret);
        shared.rename = model;
    }
    show(ctx, app);
}

/// Back to the screen a new deck or saved tags were named from, made or not.
fn leave_to(ctx: &Ctx, app: &App, source: crate::Screen) {
    {
        let mut shared = lock(&ctx.shared);
        shared.rename = Model::default();
        shared.persist.rename = RenameState::default();
        shared.persist.active_screen = source.token().to_string();
    }
    crate::router::save_persist(&ctx.shared);
    match source {
        crate::Screen::Hub => crate::router::return_to_hub(ctx, app),
        crate::Screen::Decks => crate::decks::return_to_decks(ctx, app),
        _ => {
            crate::router::transition_to_screen(app, source, -1);
            crate::games::render(ctx, app);
        }
    }
}

/// Create on a new deck's name: make it, with the game in it if there is
/// one; Save on a deck's: rename it. The return is at once; Core's answer
/// only matters if it fails.
fn create_deck(ctx: &Ctx, app: &App, new_deck: &NewDeck, name: String) {
    use zaparoo_core::collections::{DeckItemInput, DeckNewParams};
    use zaparoo_core::endpoints::decks::DeckNewMutation;

    let game = match &new_deck.name {
        DeckName::Rename(deck_id) => {
            crate::decks::rename(ctx, app, deck_id, &name);
            leave_to(ctx, app, new_deck.source);
            return;
        }
        DeckName::New(game) => game,
    };
    let params = DeckNewParams {
        name: name.clone(),
        items: game
            .iter()
            .map(|game| DeckItemInput::game(&game.system, &game.path))
            .collect(),
    };
    let adding = game.is_some();
    let store = ctx.store.clone();
    let ctx2 = ctx.clone();
    let weak = app.as_weak();
    let wait = crate::cue::begin(ctx, app, crate::AppCue::Saving, "", "");
    ctx.handle.spawn(async move {
        let result = store.run_mutation::<DeckNewMutation>(params).await;
        let _ = weak.upgrade_in_event_loop(move |app| {
            crate::cue::end(&ctx2, &app, wait);
            if let Err(e) = result {
                tracing::warn!("deck create failed for {name}: {}", e.message);
                crate::router::report_action_error(&ctx2, &app, "deck_create", &name);
            } else if adding {
                ctx2.sounds.play(zaparoo_app::sounds::Sound::Success);
            }
        });
    });
    leave_to(ctx, app, new_deck.source);
}

/// Back to the Hub on the tile, saved or not.
fn leave(ctx: &Ctx, app: &App) {
    let field = lock(&ctx.shared).rename.game_field;
    if let Some(field) = field {
        leave_game_field(ctx, app, field, None);
        return;
    }
    let text = lock(&ctx.shared).rename.text.clone();
    if let Some(kind) = text {
        leave_text(ctx, app, &kind, None);
        return;
    }
    let tags = lock(&ctx.shared).rename.tags.clone();
    if let Some(tags) = tags {
        leave_tags_name(ctx, app, &tags, None);
        return;
    }
    let new_deck = lock(&ctx.shared).rename.new_deck.clone();
    if let Some(new_deck) = new_deck {
        leave_to(ctx, app, new_deck.source);
        return;
    }
    let target = {
        let mut shared = lock(&ctx.shared);
        shared.persist.active_screen = crate::Screen::Hub.token().to_string();
        std::mem::take(&mut shared.persist.rename).target
    };
    crate::router::save_persist(&ctx.shared);
    crate::hub::return_to_tile(ctx, app, &target);
}

fn save(ctx: &Ctx, app: &App) {
    let detail = {
        let shared = lock(&ctx.shared);
        let model = &shared.rename;
        model
            .game_field
            .map(|field| (field, can_save(model), model.keyboard.text().to_string()))
    };
    if let Some((field, valid, text)) = detail {
        if valid {
            leave_game_field(ctx, app, field, Some(text));
        } else {
            render(ctx, app);
        }
        return;
    }
    let text = {
        let shared = lock(&ctx.shared);
        shared
            .rename
            .text
            .clone()
            .map(|kind| (kind, shared.rename.keyboard.text().trim().to_string()))
    };
    if let Some((kind, value)) = text {
        if value.is_empty() {
            render(ctx, app);
        } else {
            leave_text(ctx, app, &kind, Some(value));
        }
        return;
    }
    let tags = {
        let shared = lock(&ctx.shared);
        shared
            .rename
            .tags
            .clone()
            .map(|tags| (tags, shared.rename.keyboard.text().trim().to_string()))
    };
    if let Some((tags, name)) = tags {
        if name.is_empty() {
            render(ctx, app);
        } else {
            leave_tags_name(ctx, app, &tags, Some(&name));
        }
        return;
    }
    let new_deck = {
        let shared = lock(&ctx.shared);
        shared
            .rename
            .new_deck
            .clone()
            .map(|new_deck| (new_deck, shared.rename.keyboard.text().trim().to_string()))
    };
    if let Some((new_deck, name)) = new_deck {
        if name.is_empty() {
            render(ctx, app);
        } else {
            create_deck(ctx, app, &new_deck, name);
        }
        return;
    }
    let (target, name) = {
        let shared = lock(&ctx.shared);
        if !can_save(&shared.rename) {
            drop(shared);
            render(ctx, app);
            return;
        }
        (
            shared.persist.rename.target.clone(),
            rules::tile_name(shared.rename.keyboard.text(), &shared.rename.default_name),
        )
    };
    crate::hub::set_tile_name(ctx, app, &target, &name);
    crate::router::forget_menu_return(ctx);
    leave(ctx, app);
}

fn apply_press(ctx: &Ctx, app: &App, press: Press) {
    match press {
        Press::Edited | Press::Moved => {
            persist_draft(ctx);
            render(ctx, app);
        }
        Press::Layer | Press::None => render(ctx, app),
        Press::Submit => save(ctx, app),
    }
}

fn flash_key(ctx: &Ctx, app: &App) {
    let index = lock(&ctx.shared).rename.keyboard.index();
    crate::input::flash_key(
        ctx,
        app,
        index,
        |shared| &mut shared.rename.flash,
        |app| app.global::<RenameView>().set_pressed_key(-1),
    );
}

/// A character from a physical keyboard. Focus moves to the Save key so
/// Enter saves.
pub(crate) fn type_char(ctx: &Ctx, app: &App, c: char) {
    let press = {
        let mut shared = lock(&ctx.shared);
        let press = shared.rename.keyboard.insert(c);
        shared.rename.keyboard.focus(Key::Submit);
        press
    };
    apply_press(ctx, app, press);
}

/// Focus is on the Shift key.
pub(crate) fn on_shift(ctx: &Ctx) -> bool {
    lock(&ctx.shared).rename.keyboard.key() == Some(Key::Shift)
}

/// Seat focus on a key, for route tests.
#[cfg(all(test, feature = "mister"))]
pub(crate) fn focus_key_for_test(ctx: &Ctx, key: Key) {
    lock(&ctx.shared).rename.keyboard.focus(key);
}

/// Shift held down: caps until it is tapped again.
pub(crate) fn lock_shift(ctx: &Ctx, app: &App) {
    lock(&ctx.shared).rename.keyboard.lock_shift();
    render(ctx, app);
}

/// Whether Accept on the focused key repeats while held.
pub(crate) fn key_repeats(ctx: &Ctx) -> bool {
    lock(&ctx.shared).rename.keyboard.key_repeats()
}

pub fn handle_action(ctx: &Ctx, app: &App, action: &str) {
    match action {
        actions::UP | actions::DOWN | actions::LEFT | actions::RIGHT => {
            {
                let mut shared = lock(&ctx.shared);
                let keyboard = &mut shared.rename.keyboard;
                // With nothing beside the keyboard, every edge wraps.
                match keyboard.step(action, true) {
                    Some(Edge::Up) => keyboard.enter_row(true),
                    Some(Edge::Down) => keyboard.enter_row(false),
                    Some(Edge::Left | Edge::Right) | None => {}
                }
            }
            render(ctx, app);
        }
        actions::ACCEPT => {
            let press = lock(&ctx.shared).rename.keyboard.press();
            flash_key(ctx, app);
            apply_press(ctx, app, press);
        }
        actions::CANCEL => {
            leave(ctx, app);
            crate::router::return_to_menu(ctx, app, zaparoo_app::options_menu::Opens::Rename);
        }
        _ => {
            if action == zaparoo_app::input::TEXT_KEY {
                flash_key(ctx, app);
            }
            let held = crate::input::repeat_held_ms(ctx);
            let press = lock(&ctx.shared).rename.keyboard.text_action(action, held);
            if let Some(press) = press {
                apply_press(ctx, app, press);
            }
        }
    }
}

fn pointer_allowed(ctx: &Ctx, app: &App) -> bool {
    crate::input::text_owner(app) == Some(crate::input::TextOwner::Rename)
        && lock(&ctx.shared).persist.settings.mouse_enabled
}

/// Wire the view's pointer callbacks.
pub fn bind(ctx: &Ctx, app: &App) {
    let input = app.global::<RenameInput>();
    {
        let ctx = ctx.clone();
        let weak = app.as_weak();
        input.on_hovered(move |index| {
            let Some(app) = weak.upgrade() else {
                return;
            };
            let Ok(index) = usize::try_from(index) else {
                return;
            };
            if pointer_allowed(&ctx, &app) && lock(&ctx.shared).rename.keyboard.set_index(index) {
                render(&ctx, &app);
            }
        });
    }
    let ctx = ctx.clone();
    let weak = app.as_weak();
    input.on_clicked(move |index| {
        let Some(app) = weak.upgrade() else {
            return;
        };
        let Ok(index) = usize::try_from(index) else {
            return;
        };
        if !pointer_allowed(&ctx, &app) || !lock(&ctx.shared).rename.keyboard.set_index(index) {
            return;
        }
        handle_action(&ctx, &app, actions::ACCEPT);
    });
}

/// The tile a rename acts on, as the persisted state records it.
pub(crate) fn target(hub_index: i32, identity: &str) -> HubTarget {
    HubTarget {
        hub_index: u32::try_from(hub_index).unwrap_or(0),
        identity: identity.to_string(),
    }
}
