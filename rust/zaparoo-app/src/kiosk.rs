// Zaparoo Frontend
// Copyright (c) 2026 Wizzo Pty Ltd and the Zaparoo Project contributors.
// SPDX-License-Identifier: LicenseRef-PolyForm-Noncommercial-1.0.0

//! Core's kiosk lock, as the frontend follows it.
//!
//! While Core reports the device locked, the frontend's connection may
//! only browse, launch and stop, move between profiles and open the lock;
//! Core refuses the rest. So the frontend hides what a locked device must
//! not offer: Settings and the screens under it, Quit, Update, card
//! writing, the collections, deck and Hub layout edits, and the settings
//! Core keeps. A temporary unlock brings everything back, with Lock now
//! leading the Hub's More. Sort and Group by stay: they are the reader's
//! own view of a list, not a change to it.

use std::time::Duration;

use crate::page_bar::{Chip, Surface};
use crate::power::PowerAction;

/// Core's `state`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Lock {
    /// Kiosk mode is off.
    #[default]
    Off,
    Locked,
    /// An admin unlocked the device for a while.
    Unlocked,
}

impl Lock {
    /// Core's token. A state this build does not know reads as off: the
    /// frontend cannot tell what it would keep, and Core still refuses
    /// whatever it does not allow.
    pub fn from_token(token: &str) -> Self {
        match token {
            "locked" => Self::Locked,
            "unlocked" => Self::Unlocked,
            _ => Self::Off,
        }
    }
}

/// Where `Main_MiSTer`'s saved settings hold its kiosk switch.
const MAIN_KIOSK_BYTE: usize = 1;

/// Whether `Main_MiSTer`'s saved settings (`zaparoo_settings.bin`) hold its
/// menu locked. Core sets the switch while the device is locked, so it says
/// what the lock was before Core can answer. A missing or short file reads
/// as off, as Main reads it.
pub fn main_locked(settings: &[u8]) -> bool {
    settings.get(MAIN_KIOSK_BYTE).is_some_and(|&byte| byte != 0)
}

/// The lock and the kiosk settings the frontend acts on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Kiosk {
    pub lock: Lock,
    /// An admin may unlock the device with a PIN (`settings.deviceUnlock`).
    pub device_unlock: bool,
    /// The active profile may change between non-admin profiles while
    /// locked (`settings.profileSwitching`).
    pub profile_switching: bool,
}

impl Kiosk {
    pub fn locked(self) -> bool {
        self.lock == Lock::Locked
    }

    pub fn unlocked(self) -> bool {
        self.lock == Lock::Unlocked
    }
}

/// The places a locked device keeps closed. Each is open again during a
/// temporary unlock.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Area {
    /// Settings and every page under it.
    Settings,
    About,
    Credits,
    /// Add item: what the Hub holds.
    HubItems,
    /// The rename keyboard: Hub tiles, decks, profiles, searches.
    Rename,
    /// The file browser: backgrounds, the header logo, deck covers, tile
    /// icons, pinned folders.
    FileBrowser,
    Update,
    /// The login for `RetroAchievements`.
    RaLogin,
    /// "Choose a game", which hands a game to a card or deck edit.
    GamePicker,
    /// Quitting to the host's own menu.
    Quit,
    /// Writing a card, or showing its QR code.
    TokenWrite,
    /// Indexing media, which the first run offers.
    Index,
}

/// Whether `area` is open under `kiosk`.
pub fn allows(kiosk: Kiosk, area: Area) -> bool {
    match area {
        Area::Settings
        | Area::About
        | Area::Credits
        | Area::HubItems
        | Area::Rename
        | Area::FileBrowser
        | Area::Update
        | Area::RaLogin
        | Area::GamePicker
        | Area::Quit
        | Area::TokenWrite
        | Area::Index => !kiosk.locked(),
    }
}

/// Menu rows a locked device hides, wherever they appear: Options menus,
/// their pages, and the page menus.
const LOCKED_ROWS: [&str; 34] = [
    // Writing a card.
    "write_token",
    "write_card",
    "qr_code",
    "write_deck_games",
    // Manage pages and what is on them.
    "manage_game",
    "manage_system",
    "manage_category",
    "manage_deck",
    "change_launcher",
    "toggle_hidden",
    "toggle_hide_system",
    "scrape_game",
    "scrape_system",
    "scrape_category",
    "index_system",
    "index_category",
    // The Hub's layout.
    "edit_tile",
    "hub_rename",
    "hub_icon",
    "hub_move",
    "hub_remove",
    "add_to_hub",
    "hub_add",
    "hub_reset",
    // Decks.
    "add_to_deck",
    "deck_use_cover",
    "deck_move",
    "deck_remove",
    "deck_filter",
    "deck_hub",
    "deck_rename",
    "deck_cover_choose",
    "deck_cover_remove",
    "deck_delete",
];

/// Rows only a locked device hides that are not on any Options menu: the
/// Hub's way out, the device's power, deck creation, and the music
/// settings Core keeps.
const LOCKED_PAGE_ROWS: [&str; 9] = [
    "hub_settings",
    "hub_restart",
    "hub_shut_down",
    "hub_sleep",
    "hub_quit",
    "new_deck",
    "music_autoplay",
    "music_pause_games",
    "music_volume",
];

/// Whether a menu row is offered under `kiosk`.
pub fn allows_row(kiosk: Kiosk, id: &str) -> bool {
    !kiosk.locked() || !(LOCKED_ROWS.contains(&id) || LOCKED_PAGE_ROWS.contains(&id))
}

/// Whether a chip is on the row under `kiosk`. More is decided by its
/// rows (`more_rows`): it goes when they are all hidden.
pub fn allows_chip(kiosk: Kiosk, chip: Chip) -> bool {
    !kiosk.locked()
        || !matches!(
            chip,
            Chip::AddItem | Chip::AddToHub | Chip::NewDeck | Chip::MusicVolume
        )
}

/// The Menu row that unlocks the device for a while.
pub const UNLOCK_ROW: &str = "kiosk_unlock";
/// The Menu row that locks it again before the unlock runs out.
pub const LOCK_ROW: &str = "kiosk_lock";

/// The rows behind a screen's More chip under `kiosk`. Locked, the Hub's
/// More holds only Unlock, and only where an admin may unlock here.
/// Unlocked, Lock now leads it. The Hub's also holds the `power` actions
/// Core offers, above Quit.
pub fn more_rows(kiosk: Kiosk, surface: Surface, power: &[PowerAction]) -> Vec<&'static str> {
    let mut rows = crate::page_bar::more_rows(surface).to_vec();
    if surface == Surface::Hub {
        if kiosk.locked() {
            return unlock_row(kiosk);
        }
        add_power_rows(&mut rows, power);
        if kiosk.unlocked() {
            rows.insert(0, LOCK_ROW);
        }
    }
    rows.retain(|id| allows_row(kiosk, id));
    rows
}

/// Put the power actions above Quit, the last way out.
fn add_power_rows(rows: &mut Vec<&'static str>, power: &[PowerAction]) {
    let at = rows
        .iter()
        .position(|&id| id == "hub_quit")
        .unwrap_or(rows.len());
    rows.splice(at..at, power.iter().map(|action| action.row_id()));
}

fn unlock_row(kiosk: Kiosk) -> Vec<&'static str> {
    if kiosk.device_unlock {
        vec![UNLOCK_ROW]
    } else {
        Vec::new()
    }
}

/// The Hub's Menu list, where the chip row is not on screen: the chips'
/// actions, then More's rows.
pub fn hub_page_menu(kiosk: Kiosk, power: &[PowerAction]) -> Vec<&'static str> {
    let mut rows = Vec::new();
    if kiosk.unlocked() {
        rows.push(LOCK_ROW);
    }
    rows.push("hub_search");
    if kiosk.locked() {
        rows.extend(unlock_row(kiosk));
        return rows;
    }
    rows.extend(["hub_add", "hub_reset", "hub_settings", "hub_quit"]);
    add_power_rows(&mut rows, power);
    rows
}

/// Whether a Hub action tile shows under `kiosk`. Settings and Update are
/// gone while locked; Switch profile stays where Core lets the profile
/// change, and opens the profile picker in place of Settings.
pub fn shows_action(kiosk: Kiosk, id: &str) -> bool {
    if !kiosk.locked() {
        return true;
    }
    match id {
        "settings" | "update" => false,
        "switchprofile" => kiosk.profile_switching,
        _ => true,
    }
}

/// Whether a Settings page pinned to the Hub shows under `kiosk`.
pub fn shows_setting_tile(kiosk: Kiosk) -> bool {
    !kiosk.locked()
}

/// Why Core reports the lock is not sealed (`seal.unsealed`), as the
/// `Labels.kiosk-unsealed` keys the unlock panel words. A reason this
/// build does not know is shown as Core gave it.
pub fn unsealed_key(reason: &str) -> &str {
    match reason {
        "hostMenus" => "host_menus",
        "mainLock" => "main_lock",
        "mainControls" => "main_controls",
        "frontend" => "frontend",
        "idleReset" => "idle_reset",
        other => other,
    }
}

/// How long the unlock has left, `elapsed` after Core said it had
/// `left`, never past `cap` (the unlock duration, which a clock Core and
/// the frontend do not share could otherwise stretch).
pub fn unlock_left(left: Duration, elapsed: Duration, cap: Option<Duration>) -> Duration {
    let left = cap.map_or(left, |cap| left.min(cap));
    left.saturating_sub(elapsed)
}

/// `media.stopped`'s `reason` when Core's idle reset stopped the game.
pub const IDLE_STOP: &str = "idle";

/// Whether Core's idle reset (`last_idle_reset`, Unix seconds) stopped a
/// game after this frontend last saved where the user was (`saved_at`):
/// the frontend was not running to see it, as on `MiSTer`, where a running
/// core replaces the frontend, so it starts from the Hub.
pub fn reset_while_away(last_idle_reset: Option<i64>, saved_at: Option<i64>) -> bool {
    matches!((last_idle_reset, saved_at), (Some(reset), Some(saved)) if reset > saved)
}

/// Why Core refused a launch (`kiosk.launch.refused` `reason`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    /// The game is hidden, denied, or not on the profile's allowed list.
    Content,
    /// It would need a download.
    Download,
}

impl Refusal {
    /// Core's reason token. One this build does not know is still a
    /// refusal of the game.
    pub fn from_reason(reason: &str) -> Self {
        if reason == "download" {
            Self::Download
        } else {
            Self::Content
        }
    }
}

/// Whether a failed launch's alert waits for `kiosk.launch.refused`: on a
/// locked device Core answers a refused `run` with a `blocked` error and
/// also sends the notification, which words the refusal. The generic
/// alert shows only if no refusal follows within `REFUSAL_WAIT`.
pub fn holds_launch_error(kiosk: Kiosk, category: Option<&str>) -> bool {
    kiosk.locked() && category == Some("blocked")
}

/// How long a held launch error waits for Core's refusal notification.
pub const REFUSAL_WAIT: Duration = Duration::from_millis(750);

/// How long after a refusal alert a held launch error is taken as the
/// same refusal.
pub const REFUSAL_DEDUPE: Duration = Duration::from_secs(3);

#[cfg(test)]
mod tests {
    use super::*;

    const LOCKED: Kiosk = Kiosk {
        lock: Lock::Locked,
        device_unlock: true,
        profile_switching: false,
    };
    const UNLOCKED: Kiosk = Kiosk {
        lock: Lock::Unlocked,
        device_unlock: true,
        profile_switching: false,
    };
    const OFF: Kiosk = Kiosk {
        lock: Lock::Off,
        device_unlock: false,
        profile_switching: false,
    };

    #[test]
    fn main_locks_by_its_second_settings_byte() {
        assert!(main_locked(&[0, 1, 1, 0]));
        assert!(!main_locked(&[1, 0, 1, 0]));
        assert!(!main_locked(&[1]));
        assert!(!main_locked(&[]));
    }

    #[test]
    fn lock_reads_core_tokens() {
        assert_eq!(Lock::from_token("locked"), Lock::Locked);
        assert_eq!(Lock::from_token("unlocked"), Lock::Unlocked);
        assert_eq!(Lock::from_token("off"), Lock::Off);
        assert_eq!(Lock::from_token("sideways"), Lock::Off);
    }

    #[test]
    fn only_a_lock_closes_areas() {
        for area in [Area::Settings, Area::Quit, Area::FileBrowser, Area::Update] {
            assert!(!allows(LOCKED, area));
            assert!(allows(UNLOCKED, area));
            assert!(allows(OFF, area));
        }
    }

    #[test]
    fn locked_hub_more_is_unlock_alone() {
        assert_eq!(more_rows(LOCKED, Surface::Hub, &[]), [UNLOCK_ROW]);
        let fixed = Kiosk {
            device_unlock: false,
            ..LOCKED
        };
        assert!(more_rows(fixed, Surface::Hub, &[]).is_empty());
    }

    #[test]
    fn unlocked_hub_more_leads_with_lock_now() {
        assert_eq!(
            more_rows(UNLOCKED, Surface::Hub, &[]),
            [LOCK_ROW, "hub_reset", "hub_settings", "hub_quit"]
        );
        assert_eq!(
            more_rows(OFF, Surface::Hub, &[]),
            ["hub_reset", "hub_settings", "hub_quit"]
        );
    }

    #[test]
    fn power_sits_above_quit_and_goes_with_the_lock() {
        let all = &PowerAction::ALL;
        assert_eq!(
            more_rows(OFF, Surface::Hub, all),
            [
                "hub_reset",
                "hub_settings",
                "hub_restart",
                "hub_shut_down",
                "hub_sleep",
                "hub_quit"
            ]
        );
        assert_eq!(
            more_rows(UNLOCKED, Surface::Hub, &[PowerAction::Restart]),
            [
                LOCK_ROW,
                "hub_reset",
                "hub_settings",
                "hub_restart",
                "hub_quit"
            ]
        );
        assert_eq!(
            hub_page_menu(OFF, all)[4..],
            ["hub_restart", "hub_shut_down", "hub_sleep", "hub_quit"]
        );
        assert_eq!(more_rows(LOCKED, Surface::Hub, all), [UNLOCK_ROW]);
        assert_eq!(hub_page_menu(LOCKED, all), ["hub_search", UNLOCK_ROW]);
        for action in PowerAction::ALL {
            assert!(!allows_row(LOCKED, action.row_id()));
            assert!(allows_row(UNLOCKED, action.row_id()));
        }
        // Only the Hub holds them.
        assert_eq!(more_rows(OFF, Surface::Favorites, all), ["back_to_hub"]);
    }

    #[test]
    fn locked_deck_and_music_more_lose_their_edits() {
        assert!(more_rows(LOCKED, Surface::Deck, &[]).is_empty());
        assert_eq!(
            more_rows(LOCKED, Surface::MusicPlayer, &[]),
            [
                "music_track_name",
                "music_visualizer",
                "music_visualizer_style"
            ]
        );
        assert_eq!(more_rows(LOCKED, Surface::Favorites, &[]), ["back_to_hub"]);
        assert_eq!(more_rows(UNLOCKED, Surface::Deck, &[]).len(), 6);
    }

    #[test]
    fn hub_page_menu_follows_the_lock() {
        assert_eq!(hub_page_menu(LOCKED, &[]), ["hub_search", UNLOCK_ROW]);
        let fixed = Kiosk {
            device_unlock: false,
            ..LOCKED
        };
        assert_eq!(hub_page_menu(fixed, &[]), ["hub_search"]);
        assert_eq!(
            hub_page_menu(UNLOCKED, &[]),
            [
                LOCK_ROW,
                "hub_search",
                "hub_add",
                "hub_reset",
                "hub_settings",
                "hub_quit"
            ]
        );
        assert_eq!(hub_page_menu(OFF, &[])[0], "hub_search");
    }

    #[test]
    fn locked_chips_drop_edits_but_keep_views() {
        for chip in [
            Chip::AddItem,
            Chip::AddToHub,
            Chip::NewDeck,
            Chip::MusicVolume,
        ] {
            assert!(!allows_chip(LOCKED, chip));
            assert!(allows_chip(UNLOCKED, chip));
        }
        for chip in [
            Chip::Search,
            Chip::Sort,
            Chip::GroupBy,
            Chip::Filter,
            Chip::More,
        ] {
            assert!(allows_chip(LOCKED, chip));
        }
    }

    #[test]
    fn locked_rows_hide_writes_edits_and_collections_pages() {
        for id in [
            "write_token",
            "manage_game",
            "hub_move",
            "add_to_deck",
            "deck_delete",
        ] {
            assert!(!allows_row(LOCKED, id), "{id}");
            assert!(allows_row(UNLOCKED, id), "{id}");
        }
        for id in [
            "more_info",
            "choose_disc",
            "choose_version",
            "similar_games",
            "play_deck",
            "launch_system",
            "artwork",
        ] {
            assert!(allows_row(LOCKED, id), "{id}");
        }
    }

    #[test]
    fn locked_hub_tiles() {
        assert!(!shows_action(LOCKED, "settings"));
        assert!(!shows_action(LOCKED, "update"));
        assert!(!shows_action(LOCKED, "switchprofile"));
        let switching = Kiosk {
            profile_switching: true,
            ..LOCKED
        };
        assert!(shows_action(switching, "switchprofile"));
        assert!(shows_action(LOCKED, "favorites"));
        assert!(shows_action(UNLOCKED, "settings"));
        assert!(!shows_setting_tile(LOCKED));
        assert!(shows_setting_tile(UNLOCKED));
    }

    #[test]
    fn unsealed_reasons_map_to_keys_or_pass_through() {
        assert_eq!(unsealed_key("mainControls"), "main_controls");
        assert_eq!(unsealed_key("somethingNew"), "somethingNew");
    }

    #[test]
    fn unlock_countdown_runs_down_and_is_capped() {
        let min = |m: u64| Duration::from_secs(m * 60);
        assert_eq!(unlock_left(min(10), min(3), None), min(7));
        assert_eq!(unlock_left(min(10), min(30), None), Duration::ZERO);
        assert_eq!(unlock_left(min(600), min(0), Some(min(15))), min(15));
    }

    #[test]
    fn refusals_read_reasons() {
        assert_eq!(Refusal::from_reason("download"), Refusal::Download);
        assert_eq!(Refusal::from_reason("hidden"), Refusal::Content);
        assert_eq!(Refusal::from_reason("notAllowed"), Refusal::Content);
    }

    #[test]
    fn only_a_blocked_launch_on_a_locked_device_waits_for_the_refusal() {
        let locked = Kiosk {
            lock: Lock::Locked,
            ..Kiosk::default()
        };
        assert!(holds_launch_error(locked, Some("blocked")));
        assert!(!holds_launch_error(locked, Some("media_not_found")));
        assert!(!holds_launch_error(locked, None));
        assert!(!holds_launch_error(Kiosk::default(), Some("blocked")));
    }

    #[test]
    fn an_idle_reset_after_the_last_save_was_missed() {
        assert!(reset_while_away(Some(200), Some(100)));
        assert!(!reset_while_away(Some(100), Some(200)));
        assert!(!reset_while_away(Some(100), Some(100)));
        assert!(!reset_while_away(None, Some(100)));
        assert!(!reset_while_away(Some(200), None));
    }
}
