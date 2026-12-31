// Zaparoo Frontend
// Copyright (c) 2026 Wizzo Pty Ltd and the Zaparoo Project contributors.
// SPDX-License-Identifier: LicenseRef-PolyForm-Noncommercial-1.0.0

//! Restarting, shutting down and sleeping the device Core runs on, from
//! the Hub's menu. Core says which of them the device can do and this
//! client may ask for; a `MiSTer`, for one, can only restart.

use crate::controllers::SUPPORTED;

/// One thing the menu can do to the device's power.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PowerAction {
    Restart,
    ShutDown,
    Sleep,
}

impl PowerAction {
    /// Every action, in menu order.
    pub const ALL: [Self; 3] = [Self::Restart, Self::ShutDown, Self::Sleep];

    /// The Hub menu row that runs it.
    pub fn row_id(self) -> &'static str {
        match self {
            Self::Restart => "hub_restart",
            Self::ShutDown => "hub_shut_down",
            Self::Sleep => "hub_sleep",
        }
    }

    /// The action behind a Hub menu row, if it is one of these.
    pub fn from_row(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|action| action.row_id() == id)
    }

    /// Whether it asks before it runs. Sleep loses nothing and a button
    /// undoes it; the others end whatever is running.
    pub fn confirms(self) -> bool {
        match self {
            Self::Restart | Self::ShutDown => true,
            Self::Sleep => false,
        }
    }

    /// The failure alert's context when Core did not do it.
    pub fn error_context(self) -> &'static str {
        match self {
            Self::Restart => "restart",
            Self::ShutDown => "shut_down",
            Self::Sleep => "sleep",
        }
    }
}

/// The failure alert's context when a backup or restore holds the device.
pub const BUSY_CONTEXT: &str = "busy";

/// The actions the menu offers, given what `capabilities.actions` says
/// about each. One Core leaves out, or does not permit, has no row.
pub fn offered<'a>(answer: impl Fn(PowerAction) -> Option<&'a str>) -> Vec<PowerAction> {
    PowerAction::ALL
        .into_iter()
        .filter(|&action| answer(action) == Some(SUPPORTED))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_supported_action_is_offered() {
        assert!(offered(|_| None).is_empty());
        assert!(offered(|_| Some("notPermitted")).is_empty());
        assert_eq!(offered(|_| Some("supported")), PowerAction::ALL);
        // A MiSTer lists its restart and nothing else.
        assert_eq!(
            offered(|a| (a == PowerAction::Restart).then_some("supported")),
            [PowerAction::Restart]
        );
    }

    #[test]
    fn what_ends_a_game_asks_first() {
        assert!(PowerAction::Restart.confirms());
        assert!(PowerAction::ShutDown.confirms());
        assert!(!PowerAction::Sleep.confirms());
    }

    #[test]
    fn rows_lead_back_to_their_action() {
        for action in PowerAction::ALL {
            assert_eq!(PowerAction::from_row(action.row_id()), Some(action));
        }
        assert_eq!(PowerAction::from_row("hub_quit"), None);
    }
}
