// Zaparoo Frontend
// Copyright (c) 2026 Wizzo Pty Ltd and the Zaparoo Project contributors.
// SPDX-License-Identifier: LicenseRef-PolyForm-Noncommercial-1.0.0

//! The start screen: what shows at startup and after a game. The Hub is
//! the default; the other two are a screen that asks for a card and a
//! screen of solid black, for a device meant to feel like a console.
//!
//! At power-on a card may already be on the reader, and Core launches it
//! once the reader is up. Asking for a card then would be wrong, so the
//! prompt is held back until a reader is known to be empty.

use std::time::Duration;

use crate::kiosk::{Kiosk, Lock};

/// The setting's values, in the order the picker offers them.
pub const START_SCREENS: &[&str] = &["hub", "insert-card", "blank"];

/// The persisted default.
pub const DEFAULT: &str = "hub";

/// How long a reader has to stay empty before it counts as empty: Core can
/// list a reader a moment before that reader's first scan.
pub const EMPTY_SETTLE: Duration = Duration::from_millis(1500);

/// The longest a start waits: for a reader that never appears, and for a
/// Core that never answers.
pub const HOLD_LIMIT: Duration = Duration::from_secs(15);

/// How often the readers are read while the prompt is held.
pub const HOLD_POLL: Duration = Duration::from_millis(500);

/// The start screen setting.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum StartScreen {
    #[default]
    Hub,
    InsertCard,
    Blank,
}

impl StartScreen {
    /// A persisted token; anything unknown is the Hub.
    pub fn parse(token: &str) -> Self {
        match token.trim() {
            "insert-card" => Self::InsertCard,
            "blank" => Self::Blank,
            _ => Self::Hub,
        }
    }

    /// The persisted token for this value.
    pub fn token(self) -> &'static str {
        match self {
            Self::Hub => "hub",
            Self::InsertCard => "insert-card",
            Self::Blank => "blank",
        }
    }

    /// The frontend opens on a screen of its own rather than the Hub.
    pub fn replaces_hub(self) -> bool {
        self != Self::Hub
    }

    /// The screen a start opens on, given the one that was saved. Settings
    /// and the screens it opens still come back when the frontend was
    /// `relaunched`: a language or resolution change restarts it from them.
    pub fn opens_on(self, saved: &str, relaunched: bool) -> &str {
        match (self, saved) {
            (Self::Hub, "start") => "hub",
            (Self::Hub, _) => saved,
            (_, "settings" | "about" | "credits") if relaunched => saved,
            _ => "start",
        }
    }
}

/// What Core's readers say about a card, over the connected ones.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Readers {
    /// None is attached, or Core has not answered.
    None,
    /// This many are attached and no card rests on any.
    Empty(usize),
    /// A card rests on one.
    Card,
}

impl Readers {
    /// From each connected reader's "it is on a port" and "a card rests on
    /// it". A reader on no port is one Core always lists (the external
    /// drive reader with no drive in): being empty, it says nothing about
    /// whether the reader the user has was found yet.
    pub fn of(connected: impl IntoIterator<Item = (bool, bool)>) -> Self {
        let mut empty = 0;
        for (on_port, card) in connected {
            if card {
                return Self::Card;
            }
            empty += usize::from(on_port);
        }
        if empty == 0 {
            Self::None
        } else {
            Self::Empty(empty)
        }
    }
}

/// The prompt held back at power-on. Times are measured from the start.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Hold {
    /// How many readers are empty, and since when.
    empty: Option<(usize, Duration)>,
}

impl Hold {
    /// Take in what the readers say at `now`, and answer whether the prompt
    /// may show.
    pub fn step(&mut self, readers: Readers, now: Duration) -> bool {
        match readers {
            Readers::Empty(count) => {
                // Another reader turned up: it gets its own time to scan.
                let since = match self.empty {
                    Some((seen, since)) if seen == count => since,
                    _ => now,
                };
                self.empty = Some((count, since));
                if now.saturating_sub(since) >= EMPTY_SETTLE {
                    return true;
                }
            }
            Readers::None | Readers::Card => self.empty = None,
        }
        now >= HOLD_LIMIT
    }
}

/// What a press on the start screen does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Press {
    /// Go on to the Hub.
    Hub,
    /// Ask an admin for the PIN that unlocks the device.
    Unlock,
    Nothing,
}

/// `known` is Core having answered whether the device is locked, or the
/// frontend having stopped waiting for it: until then a press does nothing,
/// so a locked device cannot be entered in its first seconds. `menu` is a
/// press of the Menu button.
pub fn press(kiosk: Kiosk, known: bool, menu: bool) -> Press {
    if !known {
        return Press::Nothing;
    }
    match kiosk.lock {
        Lock::Locked if menu && kiosk.device_unlock => Press::Unlock,
        Lock::Locked => Press::Nothing,
        Lock::Off | Lock::Unlocked => Press::Hub,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const fn ms(ms: u64) -> Duration {
        Duration::from_millis(ms)
    }

    #[test]
    fn tokens_round_trip_and_unknown_is_the_hub() {
        for token in START_SCREENS {
            assert_eq!(StartScreen::parse(token).token(), *token);
        }
        assert_eq!(StartScreen::parse(DEFAULT), StartScreen::default());
        assert_eq!(StartScreen::parse(""), StartScreen::Hub);
        assert_eq!(StartScreen::parse("cartridge"), StartScreen::Hub);
        assert!(!StartScreen::Hub.replaces_hub());
        assert!(StartScreen::InsertCard.replaces_hub());
        assert!(StartScreen::Blank.replaces_hub());
    }

    #[test]
    fn a_start_opens_on_the_start_screen_or_back_in_settings() {
        for relaunched in [false, true] {
            assert_eq!(StartScreen::Hub.opens_on("games", relaunched), "games");
            assert_eq!(
                StartScreen::Hub.opens_on("settings", relaunched),
                "settings"
            );
            assert_eq!(StartScreen::Hub.opens_on("start", relaunched), "hub");
        }
        for setting in [StartScreen::InsertCard, StartScreen::Blank] {
            for saved in ["", "hub", "games", "start"] {
                assert_eq!(setting.opens_on(saved, true), "start");
            }
            for saved in ["settings", "about", "credits"] {
                assert_eq!(setting.opens_on(saved, true), saved);
                assert_eq!(
                    setting.opens_on(saved, false),
                    "start",
                    "a start the user made opens on the start screen"
                );
            }
        }
    }

    #[test]
    fn one_card_on_any_reader_counts() {
        assert_eq!(Readers::of([]), Readers::None);
        assert_eq!(
            Readers::of([(true, false), (true, false)]),
            Readers::Empty(2)
        );
        assert_eq!(
            Readers::of([(true, false), (true, true), (true, false)]),
            Readers::Card
        );
    }

    #[test]
    fn a_reader_on_no_port_only_counts_with_a_card() {
        assert_eq!(Readers::of([(false, false)]), Readers::None);
        assert_eq!(
            Readers::of([(false, false), (true, false)]),
            Readers::Empty(1)
        );
        assert_eq!(Readers::of([(false, true)]), Readers::Card);
    }

    #[test]
    fn a_second_reader_restarts_the_settle() {
        let mut hold = Hold::default();
        assert!(!hold.step(Readers::Empty(1), ms(4000)));
        assert!(!hold.step(Readers::Empty(2), ms(5000)));
        assert!(!hold.step(Readers::Empty(2), ms(6000)));
        assert!(hold.step(Readers::Empty(2), ms(6500)));
    }

    #[test]
    fn an_empty_reader_shows_the_prompt_once_it_settles() {
        let mut hold = Hold::default();
        assert!(!hold.step(Readers::None, ms(0)));
        assert!(!hold.step(Readers::Empty(1), ms(4000)));
        assert!(!hold.step(Readers::Empty(1), ms(5000)));
        assert!(hold.step(Readers::Empty(1), ms(5500)));
    }

    #[test]
    fn a_card_read_just_after_the_reader_appears_keeps_the_prompt_back() {
        let mut hold = Hold::default();
        assert!(!hold.step(Readers::Empty(1), ms(4000)));
        assert!(!hold.step(Readers::Card, ms(4500)));
        assert!(!hold.step(Readers::Card, ms(9000)));
        // Lifted off before it launched: the settle starts again.
        assert!(!hold.step(Readers::Empty(1), ms(9500)));
        assert!(hold.step(Readers::Empty(1), ms(11_000)));
    }

    #[test]
    fn nothing_holds_the_prompt_past_the_limit() {
        for readers in [Readers::None, Readers::Card] {
            let mut hold = Hold::default();
            assert!(!hold.step(readers, HOLD_LIMIT.saturating_sub(ms(1))));
            assert!(hold.step(readers, HOLD_LIMIT));
        }
    }

    #[test]
    fn a_locked_device_opens_nothing_but_its_unlock() {
        let locked = Kiosk {
            lock: Lock::Locked,
            device_unlock: true,
            ..Kiosk::default()
        };
        assert_eq!(press(locked, true, false), Press::Nothing);
        assert_eq!(press(locked, true, true), Press::Unlock);
        let sealed = Kiosk {
            device_unlock: false,
            ..locked
        };
        assert_eq!(press(sealed, true, true), Press::Nothing);
    }

    #[test]
    fn an_open_device_goes_to_the_hub_once_the_lock_is_known() {
        for lock in [Lock::Off, Lock::Unlocked] {
            let kiosk = Kiosk {
                lock,
                ..Kiosk::default()
            };
            assert_eq!(press(kiosk, false, false), Press::Nothing);
            assert_eq!(press(kiosk, true, false), Press::Hub);
            assert_eq!(press(kiosk, true, true), Press::Hub);
        }
    }
}
