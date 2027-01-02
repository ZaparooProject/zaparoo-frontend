// Zaparoo Frontend
// Copyright (c) 2026 Wizzo Pty Ltd and the Zaparoo Project contributors.
// SPDX-License-Identifier: LicenseRef-PolyForm-Noncommercial-1.0.0

//! What the screen reader say, and when. The view words what is on screen
//! ([`Line`]); this decides which parts of it are news, whether they cut off
//! what is being said, and how a name reads to a voice that only knows
//! English. Order and manners follow what screen readers do: name, kind of
//! control, value, position, then the description.

use std::collections::HashSet;
use std::fmt::Write as _;

pub const SPEEDS: &[&str] = &["slow", "normal", "fast", "faster", "fastest"];
pub const PITCHES: &[&str] = &["low", "normal", "high"];
pub const VOLUMES: &[&str] = &["quiet", "normal", "loud"];
pub const DETAILS: &[&str] = &["full", "short"];

/// How long a held direction has to rest on an item before it is named:
/// longer than any repeat step.
pub const SETTLE_MS: u64 = 250;

/// Both shoulders held this long turn the screen reader on or off.
pub const SHORTCUT_HOLD_MS: u64 = 2000;

/// The pause between two parts, so they do not run into one another.
pub const PAUSE_MS: u64 = 160;

/// How long the first start waits before it offers speech again.
pub const OFFER_AGAIN_MS: u64 = 10_000;

/// How long each sound lasts next to normal speech.
pub fn stretch(speed: &str) -> f32 {
    match speed {
        "slow" => 1.25,
        "fast" => 0.78,
        "faster" => 0.62,
        "fastest" => 0.48,
        _ => 1.0,
    }
}

/// How high or low the voice is. Played back faster or slower, the one
/// recording is of a smaller or larger speaker, which keeps a high or a low
/// pitch from sounding forced.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Pitch {
    /// How much smaller the speaker sounds than the recording. A host's voice,
    /// which has a pitch of its own, is moved by as much.
    pub size: f32,
    /// What the built-in voice is heard at, and how far it moves around that.
    pub hz: f32,
    pub spread: f32,
}

pub fn pitch(pitch: &str) -> Pitch {
    let (size, hz, spread) = match pitch {
        "low" => (0.86, 78.0, 9.0),
        "high" => (1.2, 195.0, 26.0),
        // The recording as it is.
        _ => (1.0, 95.0, 11.0),
    };
    Pitch { size, hz, spread }
}

pub fn gain(volume: &str) -> f32 {
    match volume {
        "quiet" => 0.4,
        "loud" => 1.5,
        _ => 0.85,
    }
}

/// Which way a menu went around its end.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Around {
    /// Down from the last item to the first.
    ToTop,
    /// Up from the first item to the last.
    ToBottom,
}

/// Whether a press took the focus around the end of a menu: a step one way
/// that landed further the other way.
pub fn around(down: bool, before: i32, after: i32) -> Option<Around> {
    match (down, after.cmp(&before)) {
        (true, std::cmp::Ordering::Less) => Some(Around::ToTop),
        (false, std::cmp::Ordering::Greater) => Some(Around::ToBottom),
        _ => None,
    }
}

/// What is on screen and has the focus, in words, with the keys that tell
/// one place and one item from the next.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Line {
    /// The screen, page or panel, as a key.
    pub surface: String,
    /// The item on it, as a key.
    pub item: String,
    pub title: String,
    /// Text a dialog or a page opens with.
    pub body: String,
    /// A code to type somewhere else, said one character at a time.
    pub spelled: String,
    /// What a text field holds: said on the way in, and when typing
    /// changes it. Never a password or a PIN.
    pub typed: String,
    pub name: String,
    pub role: String,
    pub value: String,
    pub position: String,
    /// How the item's own work stands.
    pub status: String,
    pub description: String,
    /// What the buttons do here.
    pub hint: String,
}

/// One thing to say.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Say {
    pub parts: Vec<String>,
    /// Cut off what is being said; otherwise wait for its end.
    pub interrupt: bool,
}

/// What was said last, and which screens have had their hint.
#[derive(Debug, Clone, Default)]
pub struct Speaker {
    last: Option<Line>,
    /// What had the focus on the screen or panel before this one.
    left: Option<Line>,
    hinted: HashSet<String>,
}

fn parts<'a>(words: impl IntoIterator<Item = &'a str>) -> Vec<String> {
    words
        .into_iter()
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .map(str::to_string)
        .collect()
}

impl Speaker {
    /// Nothing counts as said any more: the next line is said in full.
    pub fn forget(&mut self) {
        self.last = None;
        self.left = None;
    }

    /// The buttons of this kind of place have yet to be said.
    pub fn hints(&self, surface: &str) -> bool {
        !self.hinted.contains(place(surface))
    }

    /// What is new in `line`. `around` is how the menu word for going
    /// around its end reads, when it did.
    pub fn line(&mut self, line: Line, around: &str, short: bool) -> Option<Say> {
        let last = self.last.take();
        let same = |was: &Line| was.surface == line.surface && was.title == line.title;
        let here = last.clone().filter(same);
        // Back from a list or a menu to the row it was opened on: that row
        // has been described already.
        let back = here.is_none() && {
            let left = std::mem::replace(&mut self.left, last);
            left.is_some_and(|was| same(&was) && was.item == line.item && was.name == line.name)
        };
        let (body, typed, item, value) = match &here {
            None => (true, true, true, true),
            Some(last) => (
                last.body != line.body || last.spelled != line.spelled,
                last.typed != line.typed,
                last.item != line.item || last.name != line.name,
                last.value != line.value,
            ),
        };
        let mut words: Vec<&str> = Vec::new();
        if here.is_none() {
            words.push(&line.title);
        }
        let spelled = spell(&line.spelled);
        if body {
            words.extend([&*line.body, &spelled]);
        }
        if typed {
            words.push(&line.typed);
        }
        if item {
            words.extend([around, &line.name]);
            if !short && !back {
                words.push(&line.role);
            }
            words.push(&line.value);
            if !short {
                words.push(&line.position);
                if !back {
                    words.extend([&*line.status, &line.description]);
                }
                // Once per place, and only with something there to use.
                let there = !line.name.is_empty() || !line.body.is_empty();
                if there
                    && !line.hint.is_empty()
                    && self.hinted.insert(place(&line.surface).to_string())
                {
                    words.push(&line.hint);
                }
            }
        } else if value {
            // The setting under the cursor changed: only its value is news.
            words.push(&line.value);
        }
        // What else can change under a resting cursor (a count, a late
        // detail of something already named) is not worth interrupting for.
        let say = say(parts(words));
        self.last = Some(line);
        say
    }

    /// The item again, for a press that could not move.
    pub fn again(&self, short: bool) -> Option<Say> {
        let last = self.last.as_ref()?;
        say(parts(if short {
            [&*last.name, &last.value, ""]
        } else {
            [&*last.name, &last.value, &last.position]
        }))
    }
}

/// The screen or kind of panel a surface is one page of: `settings:sound`
/// has the buttons `settings:video` has.
fn place(surface: &str) -> &str {
    surface.split(':').next().unwrap_or_default()
}

/// A code, one character at a time.
fn spell(code: &str) -> String {
    let mut out = String::new();
    for c in code.chars().filter(|c| c.is_alphanumeric()) {
        if !out.is_empty() {
            out.push_str(", ");
        }
        out.push(c);
    }
    out
}

fn say(parts: Vec<String>) -> Option<Say> {
    (!parts.is_empty()).then_some(Say {
        parts,
        interrupt: true,
    })
}

/// News that did not come from a press: it waits its turn.
pub fn notice(text: &str) -> Option<Say> {
    let parts = parts([text]);
    (!parts.is_empty()).then_some(Say {
        parts,
        interrupt: false,
    })
}

/// Whether a notice is only true until the wait it tells of is over, such as
/// "Loading games…". An ellipsis says so (docs/content-style.md).
pub fn is_wait(text: &str) -> bool {
    text.trim_end().ends_with('…')
}

/// The first start's offer to turn speech on: said, said once more when
/// nothing was pressed, and over with the first press.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Offer {
    #[default]
    Over,
    /// Said this many times.
    Open(u8),
}

impl Offer {
    /// Whether to say it now, as the page opens and again when the wait
    /// runs out.
    pub fn due(&mut self) -> bool {
        match self {
            Self::Open(said) if *said < 2 => {
                *said += 1;
                true
            }
            _ => false,
        }
    }

    /// The first press ends it. True when that press takes it up.
    pub fn press(&mut self, up: bool) -> bool {
        let open = matches!(self, Self::Open(_));
        *self = Self::Over;
        open && up
    }
}

/// A text for the voice, cleaned of what it would stumble over. `None` when
/// too little of it is written in letters the voice knows.
pub fn readable(text: &str) -> Option<String> {
    let mut out = String::with_capacity(text.len());
    let (mut known, mut unknown) = (0usize, 0usize);
    let text = text.replace("<1m", "less than 1m");
    for c in text.chars() {
        match c {
            ' '..='~' => {
                known += usize::from(c.is_ascii_alphanumeric());
                match c {
                    '&' => out.push_str(" and "),
                    '+' => out.push_str(" plus "),
                    '_' | '|' | '~' | '*' | '#' | '<' | '>' | '^' | '`' | '{' | '}' | '\\' => {
                        out.push(' ');
                    }
                    '(' | ')' | '[' | ']' => out.push_str(", "),
                    _ => out.push(c),
                }
            }
            '\u{2018}' | '\u{2019}' => out.push('\''),
            '\u{201c}' | '\u{201d}' => out.push('"'),
            '\u{2013}' | '\u{2014}' | '\u{b7}' | '\u{2022}' => out.push_str(", "),
            '\u{2026}' => out.push('.'),
            '\u{d7}' => out.push_str(" by "),
            '\u{2122}' | '\u{ae}' | '\u{a9}' => {}
            _ if c.is_alphabetic() => {
                if let Some(plain) = plain_latin(c) {
                    known += 1;
                    out.push_str(plain);
                } else {
                    unknown += 1;
                }
            }
            _ => out.push(' '),
        }
    }
    if unknown > known {
        return None;
    }
    Some(words(&out))
}

/// The letter behind an accent.
fn plain_latin(c: char) -> Option<&'static str> {
    Some(match c {
        'À'..='Å' | 'Ā' | 'Ă' | 'Ą' => "A",
        'à'..='å' | 'ā' | 'ă' | 'ą' => "a",
        'Æ' => "Ae",
        'æ' => "ae",
        'Ç' | 'Ć' | 'Č' => "C",
        'ç' | 'ć' | 'č' => "c",
        'Ð' | 'Ď' | 'Đ' => "D",
        'ð' | 'ď' | 'đ' => "d",
        'È'..='Ë' | 'Ē' | 'Ę' | 'Ě' => "E",
        'è'..='ë' | 'ē' | 'ę' | 'ě' => "e",
        'Ğ' => "G",
        'ğ' => "g",
        'Ì'..='Ï' | 'Ī' | 'İ' => "I",
        'ì'..='ï' | 'ī' | 'ı' => "i",
        'Ł' | 'Ľ' => "L",
        'ł' | 'ľ' => "l",
        'Ñ' | 'Ń' | 'Ň' => "N",
        'ñ' | 'ń' | 'ň' => "n",
        'Ò'..='Ö' | 'Ø' | 'Ō' | 'Ő' => "O",
        'ò'..='ö' | 'ø' | 'ō' | 'ő' => "o",
        'Œ' => "Oe",
        'œ' => "oe",
        'Ř' => "R",
        'ř' => "r",
        'Ś' | 'Š' | 'Ş' | 'Ș' => "S",
        'ś' | 'š' | 'ş' | 'ș' => "s",
        'ß' => "ss",
        'Ť' | 'Ț' => "T",
        'ť' | 'ț' => "t",
        'Ù'..='Ü' | 'Ū' | 'Ů' | 'Ű' => "U",
        'ù'..='ü' | 'ū' | 'ů' | 'ű' => "u",
        'Ý' => "Y",
        'ý' | 'ÿ' => "y",
        'Ź' | 'Ż' | 'Ž' => "Z",
        'ź' | 'ż' | 'ž' => "z",
        _ => return None,
    })
}

/// Names the voice would read as words, or get wrong.
const SPELLED: &[(&str, &str)] = &[
    ("NES", "N E S"),
    ("SNES", "S N E S"),
    ("PSX", "P S X"),
    ("GBA", "G B A"),
    ("MSX", "M S X"),
    ("USA", "U S A"),
    ("RPG", "R P G"),
    ("CPS", "C P S"),
    ("Zaparoo", "Zappa roo"),
    ("MiSTer", "Mister"),
    ("RetroAchievements", "Retro Achievements"),
    ("NFC", "N F C"),
    ("SD", "S D"),
    ("USB", "U S B"),
];

/// Roman numerals in titles. A lone I, V or X is more often a letter.
const NUMERALS: &[(&str, &str)] = &[
    ("II", "2"),
    ("III", "3"),
    ("IV", "4"),
    ("VI", "6"),
    ("VII", "7"),
    ("VIII", "8"),
    ("IX", "9"),
    ("XI", "11"),
    ("XII", "12"),
    ("XIII", "13"),
    ("XIV", "14"),
    ("XV", "15"),
    ("XVI", "16"),
];

/// A length of time as the menus write it: 3h, 5m.
fn time(word: &str) -> Option<String> {
    let (digits, unit) = match word.strip_suffix('h') {
        Some(digits) => (digits, "hour"),
        None => (word.strip_suffix('m')?, "minute"),
    };
    let count: u32 = digits.parse().ok()?;
    Some(format!(
        "{count} {unit}{}",
        if count == 1 { "" } else { "s" }
    ))
}

/// Word by word: spell, count, and close up the gaps.
fn words(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for word in text.split_whitespace() {
        let core = word.trim_matches(|c: char| !c.is_ascii_alphanumeric());
        if core.is_empty() {
            // Punctuation by itself is only a pause.
            if !out.is_empty() && !out.ends_with([',', '.']) && word.contains([',', '.', '-', '/'])
            {
                out.push(',');
            }
            continue;
        }
        if !out.is_empty() {
            out.push(' ');
        }
        let said = SPELLED
            .iter()
            .chain(NUMERALS)
            .find(|(written, _)| *written == core)
            .map(|(_, said)| (*said).to_string());
        // 1,863 is one number, not two.
        let said = said.or_else(|| {
            let digits = core.contains(',') && core.chars().all(|c| c.is_ascii_digit() || c == ',');
            digits.then(|| core.replace(',', ""))
        });
        let said = said.or_else(|| time(core));
        match said {
            Some(said) => {
                let _ = write!(out, "{}", word.replacen(core, &said, 1));
            }
            None => out.push_str(word),
        }
    }
    out
}

/// A long text in pieces the voice can start on at once, cut at sentences.
pub fn sentences(text: &str) -> Vec<String> {
    const LONGEST: usize = 240;
    let mut out = Vec::new();
    let mut piece = String::new();
    let mut words = text
        .split_inclusive('\n')
        .flat_map(|line| line.split_inclusive(' '))
        .peekable();
    while let Some(word) = words.next() {
        piece.push_str(word);
        let word = word.trim_end_matches(' ');
        let ends = word.ends_with(['.', '!', '?', ':', ';', '\n']);
        if ends || piece.len() > LONGEST || words.peek().is_none() {
            let done = piece.trim();
            if !done.is_empty() {
                out.push(done.to_string());
            }
            piece.clear();
        }
    }
    out
}

/// The silence the voice leaves around every sentence, cut off as it comes:
/// speech starts at once, and the pauses are ours ([`PAUSE_MS`]).
#[derive(Debug, Default)]
pub struct Trim {
    started: bool,
    /// Quiet that is only worth playing when more speech follows.
    held: Vec<i16>,
}

impl Trim {
    pub fn push(&mut self, samples: &[i16]) -> Vec<i16> {
        const QUIET: u16 = 200;
        let mut out = Vec::with_capacity(samples.len());
        for &sample in samples {
            if sample.unsigned_abs() > QUIET {
                self.started = true;
                out.append(&mut self.held);
                out.push(sample);
            } else if self.started {
                self.held.push(sample);
            }
        }
        out
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, reason = "a test may panic")]
mod tests {
    use super::*;

    fn game(item: &str, name: &str, position: &str) -> Line {
        Line {
            surface: "games".into(),
            item: item.into(),
            title: "Mega Drive".into(),
            name: name.into(),
            position: position.into(),
            hint: "A, play".into(),
            ..Line::default()
        }
    }

    fn setting(value: &str) -> Line {
        Line {
            surface: "settings".into(),
            item: "1".into(),
            title: "Appearance".into(),
            name: "Menu sounds".into(),
            role: "list".into(),
            value: value.into(),
            position: "8 of 12".into(),
            description: "Sets how loud sounds are.".into(),
            ..Line::default()
        }
    }

    fn said(say: Option<Say>) -> Vec<String> {
        say.unwrap().parts
    }

    #[test]
    fn a_new_screen_names_itself_then_the_item_then_the_buttons_once() {
        let mut speaker = Speaker::default();
        assert_eq!(
            said(speaker.line(game("0", "Sonic", "1 of 40"), "", false)),
            ["Mega Drive", "Sonic", "1 of 40", "A, play"]
        );
        assert_eq!(
            said(speaker.line(game("1", "Streets of Rage", "2 of 40"), "", false)),
            ["Streets of Rage", "2 of 40"]
        );
        // Away and back: the title again, the buttons not.
        speaker.line(setting("Quiet"), "", false);
        assert_eq!(
            said(speaker.line(game("1", "Streets of Rage", "2 of 40"), "", false)),
            ["Mega Drive", "Streets of Rage", "2 of 40"]
        );
    }

    #[test]
    fn a_setting_reads_name_kind_value_position_description() {
        let mut speaker = Speaker::default();
        assert_eq!(
            said(speaker.line(setting("Quiet"), "", false)),
            [
                "Appearance",
                "Menu sounds",
                "list",
                "Quiet",
                "8 of 12",
                "Sets how loud sounds are."
            ]
        );
        assert_eq!(said(speaker.line(setting("Loud"), "", false)), ["Loud"]);
        assert_eq!(speaker.line(setting("Loud"), "", false), None);
    }

    #[test]
    fn coming_back_from_a_list_says_the_new_value_without_describing_the_row_again() {
        let choice = |name: &str| Line {
            surface: "picker".into(),
            item: name.into(),
            title: "Menu sounds".into(),
            name: name.into(),
            ..Line::default()
        };
        let mut speaker = Speaker::default();
        speaker.line(setting("Quiet"), "", false);
        speaker.line(choice("Quiet"), "", false);
        speaker.line(choice("Loud"), "", false);
        assert_eq!(
            said(speaker.line(setting("Loud"), "", false)),
            ["Appearance", "Menu sounds", "Loud", "8 of 12"]
        );
        // Landing on another row is news in full.
        speaker.line(choice("Loud"), "", false);
        let mut other = setting("On");
        other.item = "2".into();
        other.name = "Clock".into();
        assert!(said(speaker.line(other, "", false)).contains(&"list".to_string()));
        // So is the same row once nothing counts as said.
        speaker.line(choice("Loud"), "", false);
        speaker.forget();
        assert!(said(speaker.line(setting("Loud"), "", false)).contains(&"list".to_string()));
    }

    #[test]
    fn short_leaves_the_name_the_value_and_going_around() {
        let mut speaker = Speaker::default();
        assert_eq!(
            said(speaker.line(setting("Quiet"), "", true)),
            ["Appearance", "Menu sounds", "Quiet"]
        );
        let mut first = setting("On");
        first.item = "0".into();
        first.name = "Color scheme".into();
        assert_eq!(
            said(speaker.line(first, "Back to top", true)),
            ["Back to top", "Color scheme", "On"]
        );
    }

    #[test]
    fn the_same_name_twice_is_said_twice() {
        let mut speaker = Speaker::default();
        speaker.line(game("0", "Tetris", "1 of 2"), "", false);
        assert_eq!(
            said(speaker.line(game("1", "Tetris", "2 of 2"), "", false)),
            ["Tetris", "2 of 2"]
        );
    }

    #[test]
    fn late_details_do_not_interrupt_and_a_late_name_is_said() {
        let mut speaker = Speaker::default();
        speaker.line(game("0", "", ""), "", false);
        assert_eq!(
            said(speaker.line(game("0", "Sonic", "1 of 40"), "", false)),
            ["Sonic", "1 of 40", "A, play"]
        );
        let mut more = game("0", "Sonic", "1 of 400");
        more.description = "1991".into();
        assert_eq!(speaker.line(more, "", false), None);
    }

    #[test]
    fn a_press_that_cannot_move_says_where_it_is() {
        let mut speaker = Speaker::default();
        assert_eq!(speaker.again(false), None);
        speaker.line(setting("Quiet"), "", false);
        assert_eq!(
            said(speaker.again(false)),
            ["Menu sounds", "Quiet", "8 of 12"]
        );
        assert_eq!(said(speaker.again(true)), ["Menu sounds", "Quiet"]);
    }

    #[test]
    fn typing_says_what_the_field_holds_and_moving_says_the_key() {
        let key = |item: &str, typed: &str| Line {
            surface: "search".into(),
            item: item.into(),
            title: "Search".into(),
            name: item.into(),
            typed: typed.into(),
            ..Line::default()
        };
        let mut speaker = Speaker::default();
        assert_eq!(
            said(speaker.line(key("q", "empty"), "", false)),
            ["Search", "empty", "q"]
        );
        assert_eq!(said(speaker.line(key("w", "empty"), "", false)), ["w"]);
        assert_eq!(said(speaker.line(key("w", "w"), "", false)), ["w"]);
    }

    #[test]
    fn a_panel_that_moves_on_says_its_new_text_and_spells_a_code() {
        let panel = |body: &str, code: &str| Line {
            surface: "pair".into(),
            title: "Pair a device".into(),
            body: body.into(),
            spelled: code.into(),
            ..Line::default()
        };
        let mut speaker = Speaker::default();
        speaker.line(panel("Starting", ""), "", false);
        assert_eq!(
            said(speaker.line(panel("Enter this PIN", "40-92"), "", false)),
            ["Enter this PIN", "4, 0, 9, 2"]
        );
    }

    #[test]
    fn notices_wait_and_presses_do_not() {
        assert!(!notice("40 games").unwrap().interrupt);
        assert_eq!(notice("  "), None);
        assert!(is_wait("Loading games…"));
        assert!(!is_wait("40 games"));
        let mut speaker = Speaker::default();
        assert!(speaker.line(setting("Quiet"), "", false).unwrap().interrupt);
    }

    #[test]
    fn going_around_is_a_step_that_lands_the_other_way() {
        assert_eq!(around(true, 9, 0), Some(Around::ToTop));
        assert_eq!(around(false, 0, 9), Some(Around::ToBottom));
        assert_eq!(around(true, 3, 4), None);
        assert_eq!(around(false, 3, 2), None);
        assert_eq!(around(true, 0, 0), None);
    }

    #[test]
    fn the_offer_is_made_twice_and_ends_with_any_press() {
        let mut offer = Offer::Open(0);
        assert!(offer.due() && offer.due() && !offer.due());
        assert!(offer.press(true), "up takes it, even after the second");
        assert!(!offer.press(true), "and up only moves from then on");
        let mut offer = Offer::Open(1);
        assert!(!offer.press(false));
        assert!(!offer.due() && !offer.press(true));
        assert!(!Offer::default().due());
    }

    #[test]
    fn names_are_cleaned_for_an_english_voice() {
        let read = |text: &str| readable(text).unwrap();
        assert_eq!(read("Final Fantasy VII (USA)"), "Final Fantasy 7, U S A,");
        assert_eq!(read("Pokémon Édition Jaune"), "Pokemon Edition Jaune");
        assert_eq!(read("Chip & Dale"), "Chip and Dale");
        assert_eq!(read("412 of 1,863"), "412 of 1863");
        assert_eq!(read("Mega Man X"), "Mega Man X");
        assert_eq!(read("Games · SNES"), "Games, S N E S");
        assert_eq!(read("Played for 3h 1m"), "Played for 3 hours 1 minute");
        assert_eq!(read("Played for <1m"), "Played for less than 1 minute");
        assert_eq!(read(""), "");
        assert_eq!(readable("ゼルダの伝説"), None);
        assert_eq!(readable("Тетрис"), None);
        // A little of another script is left out, not refused.
        assert_eq!(read("Street Fighter ストII"), "Street Fighter 2");
    }

    #[test]
    fn long_text_is_cut_at_sentences() {
        assert_eq!(
            sentences("One. Two two!\n\nThree"),
            ["One.", "Two two!", "Three"]
        );
        assert!(sentences(" \n").is_empty());
        let long = "word ".repeat(200);
        let pieces = sentences(&long);
        assert!(pieces.len() > 3 && pieces.iter().all(|p| p.len() < 260));
    }

    #[test]
    fn silence_around_speech_is_cut_and_inside_it_kept() {
        let mut trim = Trim::default();
        assert!(trim.push(&[0, 3, -5]).is_empty());
        assert_eq!(trim.push(&[900, 0, 0]), [900]);
        assert_eq!(trim.push(&[0, -700, 1]), [0, 0, 0, -700]);
        assert!(trim.push(&[0; 50]).is_empty());
    }

    #[test]
    fn every_option_has_its_own_effect() {
        let mut speeds: Vec<f32> = SPEEDS.iter().map(|s| stretch(s)).collect();
        assert!(speeds.windows(2).all(|w| w[0] > w[1]));
        speeds.dedup();
        assert_eq!(speeds.len(), SPEEDS.len());
        assert!(PITCHES.windows(2).all(|w| {
            let (lower, higher) = (pitch(w[0]), pitch(w[1]));
            lower.hz < higher.hz && lower.size < higher.size
        }));
        assert!(VOLUMES.windows(2).all(|w| gain(w[0]) < gain(w[1])));
    }
}
