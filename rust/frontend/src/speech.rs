// Zaparoo Frontend
// Copyright (c) 2026 Wizzo Pty Ltd and the Zaparoo Project contributors.
// SPDX-License-Identifier: LicenseRef-PolyForm-Noncommercial-1.0.0

//! The screen reader. `SpokenWords` in `app.slint` words what has the focus,
//! `zaparoo_app::speech` decides what of it is news, and this says it: with
//! the voice built in on `MiSTer` and Zaparoo OS, the host's own voice where
//! the frontend is embedded, or a live region the desktop's screen reader
//! follows.

use std::cell::RefCell;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use slint::{ComponentHandle as _, Model as _, SharedString, Timer, TimerMode};
use zaparoo_app::speech::{self as rules, Around, Offer, Say, Speaker};
use zaparoo_core::input_actions::actions;

use crate::router::{lock, Ctx};
use crate::{App, Buttons, Shell, Speech as SpeechView, SpeechLabels, SpokenLine, StatusKind};

/// How long a press that moved nothing waits for some other answer before
/// the item is said again.
const AGAIN: Duration = Duration::from_millis(80);
/// News follows the item it came with, whichever of the two changed first.
const NEWS: Duration = Duration::from_millis(120);

/// One thing for a host's voice to say.
#[derive(Debug, Clone, PartialEq)]
pub struct Spoken {
    pub text: String,
    /// The interface language, as a tag such as `pt_BR`.
    pub language: String,
    /// How fast to speak next to the voice's own speed.
    pub speed: f32,
    /// How high next to the voice's own pitch.
    pub pitch: f32,
    /// 0 to 1.
    pub volume: f32,
    /// Stop what is being said first. Otherwise this waits for its end.
    pub interrupt: bool,
}

/// A host's voice. Both are called on the UI thread and must return at once.
#[derive(Clone)]
pub struct HostVoice {
    pub speak: Arc<dyn Fn(Spoken) + Send + Sync>,
    pub stop: Arc<dyn Fn() + Send + Sync>,
}

enum Way {
    /// The voice in this binary. It knows English.
    #[cfg(feature = "voice")]
    BuiltIn(built_in::Voice),
    /// The host's, once it has offered one.
    #[cfg_attr(
        not(feature = "hosted"),
        allow(dead_code, reason = "only a host offers a voice")
    )]
    Host(Mutex<Option<HostVoice>>),
    /// The desktop's own screen reader, which has its own settings.
    #[cfg_attr(
        any(feature = "voice", feature = "hosted"),
        allow(dead_code, reason = "only a desktop has a screen reader")
    )]
    Desktop,
    /// A test's: everything said, as it would be handed to the voice.
    #[cfg(all(test, feature = "mister"))]
    Recorded(Mutex<Vec<String>>),
}

impl std::fmt::Debug for HostVoice {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HostVoice").finish_non_exhaustive()
    }
}

/// What speaks. Cheap to clone; all clones are one voice.
#[derive(Clone)]
pub struct Speech(Arc<Way>);

impl std::fmt::Debug for Speech {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Speech").finish_non_exhaustive()
    }
}

impl Speech {
    /// The voice this build has.
    pub(crate) fn new(sounds: &crate::sounds::Sounds) -> Self {
        #[cfg(feature = "voice")]
        return Self(Arc::new(Way::BuiltIn(built_in::Voice::new(sounds.clone()))));
        #[cfg(not(feature = "voice"))]
        {
            let _ = sounds;
            #[cfg(feature = "hosted")]
            return Self(Arc::new(Way::Host(Mutex::default())));
            #[cfg(not(feature = "hosted"))]
            return Self(Arc::new(Way::Desktop));
        }
    }

    #[cfg(all(test, feature = "mister"))]
    pub(crate) fn recorded() -> Self {
        Self(Arc::new(Way::Recorded(Mutex::default())))
    }

    /// Nobody to speak: a host that never offers a voice.
    #[cfg(all(test, any(feature = "mister", feature = "hosted")))]
    pub(crate) fn none() -> Self {
        Self(Arc::new(Way::Host(Mutex::default())))
    }

    #[cfg(all(test, feature = "mister"))]
    pub(crate) fn said(&self) -> Vec<String> {
        match &*self.0 {
            Way::Recorded(said) => {
                std::mem::take(&mut *said.lock().unwrap_or_else(PoisonError::into_inner))
            }
            _ => Vec::new(),
        }
    }

    /// Take a host's voice, or its leave.
    #[cfg_attr(
        not(feature = "hosted"),
        allow(dead_code, reason = "only a host offers a voice")
    )]
    pub(crate) fn configure(&self, voice: Option<HostVoice>) {
        if let Way::Host(slot) = &*self.0 {
            let before = std::mem::replace(
                &mut *slot.lock().unwrap_or_else(PoisonError::into_inner),
                voice,
            );
            // Nobody could reach it later to cut it off.
            if let Some(before) = before {
                (before.stop)();
            }
        }
    }

    /// There is a voice of ours here for the interface language, so the
    /// settings about it mean something.
    pub(crate) fn available(&self, language: &str) -> bool {
        #[cfg(not(any(feature = "voice", feature = "mister")))]
        let _ = language;
        match &*self.0 {
            #[cfg(feature = "voice")]
            Way::BuiltIn(_) => english(language),
            Way::Host(voice) => voice
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .is_some(),
            Way::Desktop => false,
            #[cfg(all(test, feature = "mister"))]
            Way::Recorded(_) => english(language),
        }
    }

    /// The voice is the one in this binary, which reads English and nothing
    /// else.
    fn built_in(&self) -> bool {
        match &*self.0 {
            #[cfg(feature = "voice")]
            Way::BuiltIn(_) => true,
            #[cfg(all(test, feature = "mister"))]
            Way::Recorded(_) => true,
            _ => false,
        }
    }

    fn stop(&self) {
        match &*self.0 {
            #[cfg(feature = "voice")]
            Way::BuiltIn(voice) => voice.stop(),
            Way::Host(voice) => {
                let voice = voice.lock().unwrap_or_else(PoisonError::into_inner).clone();
                if let Some(voice) = voice {
                    (voice.stop)();
                }
            }
            _ => {}
        }
    }

    /// What was being waited for has come: a notice of it that is still
    /// behind something else is not said.
    #[cfg_attr(
        not(feature = "voice"),
        allow(
            clippy::unused_self,
            reason = "only the built-in voice has a queue here"
        )
    )]
    fn waited(&self) {
        #[cfg(feature = "voice")]
        if let Way::BuiltIn(voice) = &*self.0 {
            voice.waited();
        }
    }

    /// Have the voice ready, or let go of what it holds once it is done.
    fn ready(&self, on: bool) {
        match (&*self.0, on) {
            #[cfg(feature = "voice")]
            (Way::BuiltIn(voice), on) => voice.ready(on),
            _ => {}
        }
    }
}

fn english(setting: &str) -> bool {
    crate::interface_language(setting)
        .split(['-', '_'])
        .next()
        .is_some_and(|base| base.eq_ignore_ascii_case("en"))
}

/// Where a press found the focus.
struct Pressed {
    at: (String, (i32, i32)),
    /// Down or right; `None` when it was not a move.
    down: Option<bool>,
}

/// What the screen reader know between presses. The window's thread is the
/// only one that asks.
#[derive(Default)]
#[allow(
    clippy::struct_excessive_bools,
    reason = "independent facts about the last press and line"
)]
struct State {
    speaker: Speaker,
    line: Option<rules::Line>,
    place: (i32, i32),
    pressed: Option<Pressed>,
    /// The press in hand repeats one that is being held.
    repeating: bool,
    settle: Timer,
    again: Timer,
    news: Timer,
    /// The next line waits for what is being said, which led to it.
    follow: bool,
    /// What was just said covers the focused item: until the next press,
    /// its line is taken as said.
    covered: bool,
    /// What the news last said, so a count that climbs is said once.
    told: String,
    told_kind: Option<StatusKind>,
    offer: Offer,
    offer_again: Timer,
    /// Alternates, so a screen reader hears the same text twice as a change.
    flip: bool,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::default();
}

fn with<R>(act: impl FnOnce(&mut State) -> R) -> R {
    STATE.with(|state| act(&mut state.borrow_mut()))
}

/// The screen reader is on, here and now.
pub(crate) fn speaks(ctx: &Ctx) -> bool {
    if matches!(&*ctx.speech.0, Way::Desktop) {
        return true;
    }
    let (on, language) = {
        let shared = lock(&ctx.shared);
        let s = &shared.persist.settings;
        (s.screen_reader, s.language.clone())
    };
    on && ctx.speech.available(&language)
}

/// The Settings page and the first start's row have something to control.
pub(crate) fn offered(ctx: &Ctx) -> bool {
    let language = lock(&ctx.shared).persist.settings.language.clone();
    ctx.speech.available(&language)
}

fn short(ctx: &Ctx) -> bool {
    !matches!(&*ctx.speech.0, Way::Desktop)
        && lock(&ctx.shared).persist.settings.speech_detail == "short"
}

/// Connect the view's words, and start as the settings say.
pub(crate) fn bind(ctx: &Ctx, app: &App) {
    let view = app.global::<SpeechView>();
    let (held, weak) = (ctx.clone(), app.as_weak());
    view.on_heard(move |line| {
        if let Some(app) = weak.upgrade() {
            heard(&held, &app, &line);
        }
    });
    let (held, weak) = (ctx.clone(), app.as_weak());
    view.on_news(move |text| {
        if let Some(app) = weak.upgrade() {
            news(&held, &app, &text);
        }
    });
    apply(ctx, app);
}

/// The screen reader may have been turned on or off: by their setting, the
/// language, a host's voice, or a game taking over.
pub(crate) fn apply(ctx: &Ctx, app: &App) {
    let view = app.global::<SpeechView>();
    let dormant = app.global::<Shell>().get_dormant();
    let on = speaks(ctx) && !dormant;
    #[cfg(feature = "voice")]
    ctx.sounds.speaks(on);
    if dormant {
        ctx.speech.stop();
    }
    ctx.speech.ready(on);
    if on != view.get_on() {
        with(|state| {
            state.speaker.forget();
            state.line = None;
            state.told.clear();
            state.told_kind = None;
            state.settle.stop();
            state.again.stop();
            state.news.stop();
        });
        view.set_on(on);
    }
}

/// Say `text` whether or not the menus are spoken: what turns them on or
/// off is heard either way.
fn announce(ctx: &Ctx, app: &App, text: &str) {
    deliver(
        ctx,
        app,
        &Say {
            parts: vec![text.to_string()],
            interrupt: true,
        },
    );
}

/// The screen reader was turned on or off by hand: say so, whichever it is.
pub(crate) fn switched(ctx: &Ctx, app: &App, on: bool) {
    let text = app.global::<SpeechLabels>().invoke_shortcut(on);
    if on {
        apply(ctx, app);
        with(|state| state.follow = true);
        announce(ctx, app, &text);
    } else {
        // While there is still a voice to say it.
        announce(ctx, app, &text);
        apply(ctx, app);
    }
}

fn keep(ctx: &Ctx, app: &App, on: bool) {
    lock(&ctx.shared).persist.settings.screen_reader = on;
    crate::settings::save(ctx, app);
}

/// L1 and R1 were held together long enough.
pub(crate) fn shortcut(ctx: &Ctx, app: &App) {
    if !offered(ctx) || unseen(app) {
        return;
    }
    with(|state| state.offer = Offer::Over);
    let on = !lock(&ctx.shared).persist.settings.screen_reader;
    keep(ctx, app, on);
    switched(ctx, app, on);
    crate::settings::refresh(ctx, app);
}

/// The language is about to change. A voice that cannot read the new one
/// says so while it can still be understood.
pub(crate) fn before_language(ctx: &Ctx, app: &App, language: &str) {
    if ctx.speech.built_in() && speaks(ctx) && !english(language) {
        let text = app.global::<SpeechLabels>().invoke_language_stops();
        announce(ctx, app, &text);
    }
}

fn unseen(app: &App) -> bool {
    let shell = app.global::<Shell>();
    shell.get_saver_armed() || shell.get_dormant()
}

/// The context menu's collection strip is a part of the menu, which has
/// said its title already. Its places are numbered from here.
const STRIP: i32 = 10_000;

/// Which surface has the focus, and where on it.
fn place(ctx: &Ctx, app: &App) -> (String, (i32, i32)) {
    let (surface, at) = crate::sounds::focus_key(ctx, app);
    if surface == "strip" {
        ("menu:Root".to_string(), (STRIP + at.0, 1))
    } else {
        (surface, at)
    }
}

/// A press is about to be handled: it cuts off what is being said.
pub(crate) fn before(ctx: &Ctx, app: &App, action: &str) {
    if !app.global::<SpeechView>().get_on() || unseen(app) {
        return;
    }
    ctx.speech.stop();
    let repeating = crate::input::any_repeat_held_ms(ctx) > 0;
    let at = place(ctx, app);
    with(|state| {
        state.again.stop();
        state.news.stop();
        state.repeating = repeating;
        state.covered = false;
        state.pressed = Some(Pressed {
            at,
            down: match action {
                actions::DOWN | actions::RIGHT | actions::PAGE_NEXT => Some(true),
                actions::UP | actions::LEFT | actions::PAGE_PREV => Some(false),
                _ => None,
            },
        });
    });
}

/// The press was handled. A move that went nowhere says where it is.
pub(crate) fn after(ctx: &Ctx, app: &App) {
    if !app.global::<SpeechView>().get_on() || unseen(app) {
        return;
    }
    let at = place(ctx, app);
    let stuck = with(|state| {
        !state.repeating
            && state
                .pressed
                .as_ref()
                .is_some_and(|pressed| pressed.down.is_some() && pressed.at == at)
    });
    if !stuck {
        return;
    }
    let (held, weak) = (ctx.clone(), app.as_weak());
    with(|state| {
        state.again.start(TimerMode::SingleShot, AGAIN, move || {
            let Some(app) = weak.upgrade() else {
                return;
            };
            let short = short(&held);
            if let Some(say) = with(|state| state.speaker.again(short)) {
                deliver(&held, &app, &say);
            }
        });
    });
}

/// The words for what has the focus changed.
fn heard(ctx: &Ctx, app: &App, spoken: &SpokenLine) {
    if !app.global::<SpeechView>().get_on() {
        return;
    }
    let (line, place) = compose(ctx, app, spoken);
    let silent = line.title.is_empty() && line.name.is_empty() && line.body.is_empty();
    let unseen = unseen(app);
    let wait = with(|state| {
        state.again.stop();
        state.settle.stop();
        if silent {
            // The screensaver, a game: what comes after is said in full.
            state.speaker.forget();
            state.line = None;
            if unseen {
                state.news.stop();
                ctx.speech.stop();
            }
            return None;
        }
        state.line = Some(line);
        state.place = place;
        Some(state.repeating)
    });
    match wait {
        Some(true) => {
            let (ctx, weak) = (ctx.clone(), app.as_weak());
            with(|state| {
                state.settle.start(
                    TimerMode::SingleShot,
                    Duration::from_millis(rules::SETTLE_MS),
                    move || {
                        if let Some(app) = weak.upgrade() {
                            say_line(&ctx, &app, true);
                        }
                    },
                );
            });
        }
        Some(false) => say_line(ctx, app, false),
        None => {}
    }
}

/// Say what of the latest line is news. `settled` when it is where a held
/// direction came to rest, which may have gone around more than once.
fn say_line(ctx: &Ctx, app: &App, settled: bool) {
    let short = short(ctx);
    let labels = app.global::<SpeechLabels>();
    let (to_top, to_bottom) = (labels.invoke_to_top(), labels.invoke_to_bottom());
    let say = with(|state| {
        let line = state.line.clone()?;
        let around = match state.pressed.take() {
            Some(Pressed {
                at: (surface, from),
                down: Some(down),
            }) if !settled && surface == line.surface => {
                // One of the two counts the items; the other is the page's
                // own part, and a change of part is not a step.
                let (from, to) = if from.0 == state.place.0 {
                    (from.1, state.place.1)
                } else if from.1 == state.place.1 {
                    (from.0, state.place.0)
                } else {
                    (0, 0)
                };
                (loops(&line.surface) && state.place.0 < STRIP)
                    .then(|| rules::around(down, from, to))
                    .flatten()
            }
            _ => None,
        };
        let around = match around {
            Some(Around::ToTop) => to_top.as_str(),
            Some(Around::ToBottom) => to_bottom.as_str(),
            None => "",
        };
        let mut say = state.speaker.line(line, around, short)?;
        if std::mem::take(&mut state.follow) {
            say.interrupt = false;
        }
        (!state.covered).then_some(say)
    });
    if let Some(say) = say {
        deliver(ctx, app, &say);
    }
}

/// Whether the surface is a list of things with a top and a bottom. Keys,
/// buttons in a row and the player's controls have neither.
fn loops(surface: &str) -> bool {
    ![
        "Search:",
        "Rename:",
        "RaLogin:",
        "GamePicker:",
        "Music:Player",
        "Update:",
        "pin:Entry",
        "dialog:",
        "info:",
        "write:",
        "crt:",
    ]
    .iter()
    .any(|other| surface.starts_with(other))
}

/// Loading, a result, or the header's line.
fn news(ctx: &Ctx, app: &App, text: &SharedString) {
    if !app.global::<SpeechView>().get_on() || unseen(app) {
        return;
    }
    let status = app.global::<crate::Status>();
    let kind = (!text.is_empty() && *text == status.invoke_label()).then(|| status.get_kind());
    let fresh = with(|state| {
        state.news.stop();
        ctx.speech.waited();
        // A job's line changes with every system it reaches. Its start and
        // its end are the news.
        let fresh =
            !text.is_empty() && *text != state.told && (kind.is_none() || kind != state.told_kind);
        state.told = text.to_string();
        if kind.is_some() || text.is_empty() {
            state.told_kind = kind;
        }
        fresh
    });
    if !fresh {
        return;
    }
    let (ctx, weak, text) = (ctx.clone(), app.as_weak(), text.to_string());
    with(|state| {
        state.news.start(TimerMode::SingleShot, NEWS, move || {
            let Some(app) = weak.upgrade().filter(|app| !unseen(app)) else {
                return;
            };
            if let Some(say) = rules::notice(&text) {
                deliver(&ctx, &app, &say);
            }
        });
    });
}

/// The view's words, with what only Rust can count or look up.
fn compose(ctx: &Ctx, app: &App, spoken: &SpokenLine) -> (rules::Line, (i32, i32)) {
    let (surface, place) = place(ctx, app);
    let mut line = rules::Line {
        item: format!("{}:{}", place.0, place.1),
        title: spoken.title.to_string(),
        body: spoken.body.to_string(),
        spelled: spoken.spelled.to_string(),
        typed: spoken.typed.to_string(),
        name: spoken.name.to_string(),
        role: spoken.role.to_string(),
        value: spoken.value.to_string(),
        position: spoken.position.to_string(),
        status: spoken.status.to_string(),
        description: spoken.description.to_string(),
        hint: if with(|state| state.speaker.hints(&surface)) {
            hint(app)
        } else {
            String::new()
        },
        surface,
    };
    let labels = app.global::<SpeechLabels>();
    let ov = app.global::<crate::Overlays>();
    let edit = app.global::<crate::GameEditView>();
    let roles = |rows: &slint::ModelRc<crate::MenuEntry>| rows.iter().map(|row| row.role).collect();
    let menu: Option<(Vec<crate::MenuRole>, i32)> = if line.surface.starts_with("list:") {
        Some((roles(&ov.get_list_entries()), ov.get_list_index()))
    } else if line.surface.starts_with("menu:") {
        Some((roles(&ov.get_context_entries()), ov.get_context_index()))
    } else if line.surface.starts_with("edit:") && !line.name.is_empty() {
        let rows = edit.get_rows();
        let index = edit.get_index();
        // The same fields can be a game's or one version's: which is the
        // heading they are under.
        let over = rows
            .iter()
            .take(usize::try_from(index).unwrap_or(0))
            .filter(|row| row.role == crate::MenuRole::Header)
            .last();
        if let Some(heading) = over {
            line.description = edit.invoke_row_name(heading).to_string();
        }
        Some((rows.iter().map(|row| row.role).collect(), index))
    } else {
        None
    };
    if let Some((rows, index)) = menu {
        // Headings are not among what can be picked.
        let picks = |until: usize| {
            rows.iter()
                .take(until)
                .filter(|role| **role != crate::MenuRole::Header)
                .count()
        };
        let at = picks(usize::try_from(index).unwrap_or(0));
        let count = picks(usize::MAX);
        line.position = labels
            .invoke_position(
                i32::try_from(at).unwrap_or(0),
                i32::try_from(count).unwrap_or(0),
            )
            .to_string();
    }
    let info = app.global::<crate::GameInfoView>();
    if line.surface.starts_with("info:") && line.name.is_empty() && info.get_focus() >= 0 {
        let row = info
            .get_info_rows()
            .iter()
            .find(|row| row.kind != crate::RowKind::Header && row.stop == info.get_focus());
        if let Some(row) = row {
            line.name = app
                .global::<crate::TagNames>()
                .invoke_label(row.key)
                .to_string();
            line.value = row.value.to_string();
        }
    }
    // It opens on Play, or on its first item.
    if line.surface.starts_with("info:") && info.get_focus() == info.get_play_stop().max(0) {
        line.description = [line.description, details(app)]
            .into_iter()
            .filter(|text| !text.is_empty())
            .collect::<Vec<_>>()
            .join(". ");
    }
    let update = app.global::<crate::UpdateView>();
    if line.surface.starts_with("Update:") && update.get_info_open() {
        line.body = update
            .get_info_databases()
            .iter()
            .map(|name| name.to_string())
            .collect::<Vec<_>>()
            .join(", ");
    }
    if line.surface == "Credits:Reading" {
        line.body = reading(app);
    }
    (line, place)
}

/// The rows of Game Info that never take the focus, said as it opens: the
/// others are said when the focus comes to them.
fn details(app: &App) -> String {
    let info = app.global::<crate::GameInfoView>();
    if info.get_manual_state() != crate::ManualState::Closed
        || info.get_viewer_open()
        || info.get_values_open()
    {
        return String::new();
    }
    let names = app.global::<crate::TagNames>();
    let mut rows: Vec<_> = info
        .get_info_rows()
        .iter()
        .filter(|row| row.kind != crate::RowKind::Header && row.stop < 0 && !row.value.is_empty())
        .collect();
    // A path is long and the least use, so a press can cut it off.
    rows.sort_by_key(|row| row.key == "path");
    rows.into_iter()
        .map(|row| format!("{}, {}", names.invoke_label(row.key), row.value))
        .collect::<Vec<_>>()
        .join(". ")
}

/// The start of the license on the reading page. The whole of one can take
/// an hour to say.
fn reading(app: &App) -> String {
    const LONGEST: usize = 6000;
    let mut text = String::new();
    for block in app.global::<crate::CreditsView>().get_blocks().iter() {
        if text.len() > LONGEST {
            break;
        }
        text.push_str(&block.text);
        text.push('\n');
    }
    text
}

/// What the buttons do here, as the help bar says it.
fn hint(app: &App) -> String {
    let buttons = app.global::<Buttons>();
    let labels = app.global::<SpeechLabels>();
    let style = buttons.get_style();
    let mut out: Vec<String> = Vec::new();
    for entry in app.invoke_help_entries().iter() {
        let names = entry
            .buttons
            .iter()
            .map(|token| labels.invoke_button(style.clone(), buttons.invoke_file(token)))
            .reduce(|names, name| labels.invoke_either(names, name));
        if let Some(names) = names.filter(|_| !entry.label.is_empty()) {
            out.push(format!("{names}, {}", entry.label));
        }
    }
    out.join(". ")
}

/// Hand something to whatever speaks here.
fn deliver(ctx: &Ctx, app: &App, say: &Say) {
    let (language, speed, pitch, volume) = {
        let shared = lock(&ctx.shared);
        let s = &shared.persist.settings;
        (
            crate::interface_language(&s.language),
            s.speech_speed.clone(),
            rules::pitch(&s.speech_pitch),
            s.speech_volume.clone(),
        )
    };
    let parts = if ctx.speech.built_in() {
        let unreadable = app.global::<SpeechLabels>().invoke_unreadable().to_string();
        let mut parts: Vec<String> = Vec::new();
        for part in &say.parts {
            let part = rules::readable(part).unwrap_or_else(|| unreadable.clone());
            if !part.is_empty() && parts.last() != Some(&part) {
                parts.push(part);
            }
        }
        parts
    } else {
        say.parts.clone()
    };
    if parts.is_empty() {
        return;
    }
    match &*ctx.speech.0 {
        #[cfg(feature = "voice")]
        Way::BuiltIn(built_in) => built_in.say(
            parts,
            built_in::Sound {
                pitch,
                stretch: rules::stretch(&speed),
                gain: rules::gain(&volume),
            },
            say.interrupt,
            !say.interrupt && say.parts.iter().any(|part| rules::is_wait(part)),
        ),
        Way::Host(voice) => {
            let voice = voice.lock().unwrap_or_else(PoisonError::into_inner).clone();
            if let Some(voice) = voice {
                (voice.speak)(Spoken {
                    text: parts.join(". "),
                    language,
                    speed: 1.0 / rules::stretch(&speed),
                    pitch: pitch.size,
                    volume: (rules::gain(&volume) / rules::gain("loud")).min(1.0),
                    interrupt: say.interrupt,
                });
            }
        }
        Way::Desktop => {
            let flip = with(|state| {
                state.flip = !state.flip;
                state.flip
            });
            let end = if flip { "." } else { ". " };
            let view = app.global::<SpeechView>();
            view.set_live_now(say.interrupt);
            view.set_live(format!("{}{end}", parts.join(". ")).into());
        }
        #[cfg(all(test, feature = "mister"))]
        Way::Recorded(said) => said
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(parts.join(" | ")),
    }
}

/// The first start's first page opened: offer speech, aloud, where there is
/// a voice and it is off.
pub(crate) fn offer(ctx: &Ctx, app: &App) {
    if !offered(ctx) || speaks(ctx) {
        return;
    }
    #[cfg(feature = "voice")]
    ctx.sounds.speaks(true);
    ctx.speech.ready(true);
    with(|state| state.offer = Offer::Open(0));
    make_offer(ctx, app);
}

fn make_offer(ctx: &Ctx, app: &App) {
    if unseen(app) || !with(|state| state.offer.due()) {
        return;
    }
    let text = app.global::<SpeechLabels>().invoke_offer();
    announce(ctx, app, &text);
    let (held, weak) = (ctx.clone(), app.as_weak());
    with(|state| {
        state.offer_again.start(
            TimerMode::SingleShot,
            Duration::from_millis(rules::OFFER_AGAIN_MS),
            move || {
                if let Some(app) = weak.upgrade() {
                    make_offer(&held, &app);
                }
            },
        );
    });
}

/// A press on the first start's first page. True when it took the offer up:
/// the screen reader is on now, and the press does nothing else but move to
/// their row.
pub(crate) fn answer_offer(ctx: &Ctx, app: &App, action: &str) -> bool {
    let (open, taken) = with(|state| {
        let open = matches!(state.offer, Offer::Open(_));
        let taken = state.offer.press(action == actions::UP);
        if open {
            state.offer_again.stop();
        }
        (open, taken)
    });
    if !open {
        return false;
    }
    if !taken {
        ctx.speech.stop();
        // It stays off: nothing is kept ready for it.
        apply(ctx, app);
        return false;
    }
    keep(ctx, app, true);
    apply(ctx, app);
    with(|state| state.covered = true);
    let text = app.global::<SpeechLabels>().invoke_offer_taken();
    announce(ctx, app, &text);
    true
}

#[cfg(feature = "voice")]
mod built_in {
    //! Flite's `kal16` voice on a thread of its own.

    use super::rules;
    use crate::sounds::Sounds;
    use flite_rs::{Engine, Flow};
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::{mpsc, Arc, Mutex, PoisonError};
    use std::time::Duration;
    use zaparoo_app::sounds::{Frame, Resampler, RATE};

    /// How far the voice runs ahead of what is heard, in frames: about two
    /// seconds. A cut drops it, and it is all the memory speech takes.
    const AHEAD: usize = 2 * RATE as usize;

    #[derive(Clone, Copy)]
    pub(super) struct Sound {
        pub pitch: rules::Pitch,
        pub stretch: f32,
        pub gain: f32,
    }

    enum Job {
        Say {
            utterance: u64,
            /// A notice of this wait, and of no use after it.
            wait: Option<u64>,
            parts: Vec<String>,
            sound: Sound,
        },
        Ready(bool),
    }

    pub(super) struct Voice {
        sounds: Sounds,
        jobs: Mutex<Option<mpsc::Sender<Job>>>,
        utterance: AtomicU64,
        /// Counts the waits that are over.
        waits: Arc<AtomicU64>,
    }

    impl Voice {
        pub(super) fn new(sounds: Sounds) -> Self {
            Self {
                sounds,
                jobs: Mutex::new(None),
                utterance: AtomicU64::new(0),
                waits: Arc::default(),
            }
        }

        pub(super) fn stop(&self) {
            self.utterance.store(self.sounds.hush(), Ordering::Release);
        }

        /// The thread starts with the first thing there is for it to do.
        pub(super) fn ready(&self, on: bool) {
            if on
                || self
                    .jobs
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .is_some()
            {
                self.send(Job::Ready(on));
            }
        }

        pub(super) fn waited(&self) {
            self.waits.fetch_add(1, Ordering::AcqRel);
        }

        pub(super) fn say(&self, parts: Vec<String>, sound: Sound, interrupt: bool, wait: bool) {
            if interrupt {
                self.stop();
            }
            self.send(Job::Say {
                utterance: self.utterance.load(Ordering::Acquire),
                wait: wait.then(|| self.waits.load(Ordering::Acquire)),
                parts,
                sound,
            });
        }

        fn send(&self, job: Job) {
            let mut jobs = self.jobs.lock().unwrap_or_else(PoisonError::into_inner);
            let tx = jobs.get_or_insert_with(|| {
                let (tx, rx) = mpsc::channel();
                let (sounds, waits) = (self.sounds.clone(), self.waits.clone());
                let started = std::thread::Builder::new()
                    .name("speech".to_string())
                    .spawn(move || {
                        crate::cpu::spare_time();
                        work(&rx, &sounds, &waits);
                    });
                if let Err(e) = started {
                    tracing::warn!("no speech: {e}");
                }
                tx
            });
            let _ = tx.send(job);
        }
    }

    fn engine() -> Option<Engine> {
        match Engine::try_new() {
            Ok(mut engine) => {
                engine.select_voice("kal16");
                Some(engine)
            }
            Err(e) => {
                tracing::warn!("no speech: {e:?}");
                None
            }
        }
    }

    fn work(rx: &mpsc::Receiver<Job>, sounds: &Sounds, waits: &AtomicU64) {
        let mut voice = None;
        while let Ok(job) = rx.recv() {
            match job {
                Job::Ready(true) => voice = voice.or_else(engine),
                Job::Ready(false) => voice = None,
                Job::Say {
                    utterance,
                    wait,
                    parts,
                    sound,
                } => {
                    if wait.is_some_and(|wait| !still(wait, utterance, sounds, waits)) {
                        continue;
                    }
                    voice = voice.or_else(engine);
                    if let Some(voice) = &mut voice {
                        tune(voice, sound);
                        say(voice, sounds, utterance, &parts, sound);
                    }
                }
            }
        }
    }

    /// Holds the notice of a wait until what comes before it has been heard.
    /// False once the wait is over or something else is to be said.
    fn still(wait: u64, utterance: u64, sounds: &Sounds, waits: &AtomicU64) -> bool {
        let spoken = sounds.spoken();
        loop {
            if waits.load(Ordering::Acquire) != wait || !spoken.wanted(utterance) {
                return false;
            }
            if spoken.waiting() == 0 {
                return true;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// Played back at another rate, everything about the voice moves with it:
    /// what should not is set off against it here.
    fn tune(voice: &mut Engine, sound: Sound) {
        let rules::Pitch { size, hz, spread } = sound.pitch;
        voice.set_duration_stretch(sound.stretch * size);
        let params = voice.params_mut();
        params.int_f0_target_mean = hz / size;
        params.int_f0_target_stddev = spread / size;
    }

    fn say(voice: &Engine, sounds: &Sounds, utterance: u64, parts: &[String], sound: Sound) {
        let spoken = sounds.spoken();
        let source = (voice.sample_rate() as f32 * sound.pitch.size) as u32;
        let pause = vec![
            [0i16; 2];
            (rules::PAUSE_MS as f32 * sound.stretch) as usize * RATE as usize / 1000
        ];
        for part in parts {
            for sentence in rules::sentences(part) {
                let mut rate = Resampler::new(source, RATE);
                let mut trim = rules::Trim::default();
                voice.synthesize_streaming(&sentence, |samples: &[i16]| {
                    let frames: Vec<Frame> = trim
                        .push(samples)
                        .into_iter()
                        .map(|s| {
                            let s = (f32::from(s) * sound.gain)
                                .clamp(f32::from(i16::MIN), f32::from(i16::MAX))
                                as i16;
                            [s, s]
                        })
                        .collect();
                    while spoken.wanted(utterance) && spoken.waiting() > AHEAD {
                        std::thread::sleep(Duration::from_millis(20));
                    }
                    if !spoken.wanted(utterance) {
                        return Flow::Stop;
                    }
                    let frames = rate.push(&frames);
                    if !frames.is_empty() {
                        sounds.say(utterance, frames);
                    }
                    Flow::Continue
                });
                if !spoken.wanted(utterance) {
                    return;
                }
                sounds.say(utterance, pause.clone());
            }
        }
    }
}
