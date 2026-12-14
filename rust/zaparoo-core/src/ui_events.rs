// Zaparoo Frontend
// Copyright (c) 2026 Wizzo Pty Ltd and the Zaparoo Project contributors.
// SPDX-License-Identifier: LicenseRef-PolyForm-Noncommercial-1.0.0
//
// Core's transient UI events (`ui`, `ui.changed`, `ui.respond`): notices,
// loaders, pickers and confirmations that any connected client may show.
// On MiSTer, while Main reports the frontend active, Core shows none of
// them itself, so this frontend is the only renderer.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum UiEventKind {
    #[default]
    Notice,
    Loader,
    Picker,
    Confirm,
    /// A kind this build does not know; never shown.
    #[serde(other)]
    Unknown,
}

/// The local game a picker choice launches, when it is one.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct UiChoiceMedia {
    #[serde(default)]
    pub system: String,
    #[serde(default)]
    pub path: String,
    #[serde(default)]
    pub name: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct UiChoice {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub media: Option<UiChoiceMedia>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UiEvent {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub kind: UiEventKind,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub message: String,
    #[serde(default)]
    pub choices: Vec<UiChoice>,
    #[serde(default)]
    pub selected_choice_id: String,
    #[serde(default)]
    pub dismissible: bool,
    /// The game a confirm is about (the launch guard's), for its cover.
    #[serde(default)]
    pub media: Option<UiChoiceMedia>,
    /// When Core answers the event itself (RFC 3339); absent for an event
    /// that waits for a choice.
    #[serde(default)]
    pub expires_at: Option<String>,
    /// The values Core's message key fills (`{name}` and the like).
    #[serde(default)]
    pub params: std::collections::BTreeMap<String, String>,
    /// How far the work behind the event has got, such as a download
    /// behind a loader; updated through `ui.updated`.
    #[serde(default)]
    pub progress: Option<UiProgress>,
}

impl UiEvent {
    /// `expires_at` as Unix milliseconds; `None` when absent or not RFC
    /// 3339.
    #[must_use]
    pub fn expires_unix_ms(&self) -> Option<i64> {
        let raw = self.expires_at.as_deref()?.trim();
        let at = time::OffsetDateTime::parse(raw, &time::format_description::well_known::Rfc3339)
            .ok()?;
        i64::try_from(at.unix_timestamp_nanos() / 1_000_000).ok()
    }
}

/// What a progress object's `stage` names.
pub const UI_STAGE_DOWNLOAD: &str = "download";
pub const UI_STAGE_EXTRACT: &str = "extract";

/// How far the work behind a UI event has got.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UiProgress {
    /// `download`, `extract`, or a stage this build does not know.
    #[serde(default)]
    pub stage: String,
    #[serde(default)]
    pub bytes_done: u64,
    /// Omitted when the size is unknown.
    #[serde(default)]
    pub bytes_total: Option<u64>,
    /// Whole percent, 0 to 100; omitted when `bytes_total` is.
    #[serde(default)]
    pub percent: Option<u8>,
}

/// `ui.updated`: the active event after its work made progress. Not a
/// state change: it carries no revision.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct UiUpdated {
    #[serde(default)]
    pub event: UiEvent,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UiResolution {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub outcome: String,
}

/// The `ui` result and the `ui.changed` params: the whole current state.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct UiState {
    #[serde(default)]
    pub revision: u64,
    #[serde(default)]
    pub events: Vec<UiEvent>,
    #[serde(default)]
    pub resolved: Vec<UiResolution>,
}

impl UiState {
    /// Take a `ui.updated` event in place of the listed event with the
    /// same id. An update for any other event is dropped: it may arrive
    /// after its event closed. True when it was applied.
    pub fn apply_update(&mut self, event: UiEvent) -> bool {
        match self.events.iter_mut().find(|listed| listed.id == event.id) {
            Some(listed) if !event.id.is_empty() => {
                *listed = event;
                true
            }
            _ => false,
        }
    }

    /// The event to show. Core keeps at most one today.
    #[must_use]
    pub fn current(&self) -> Option<&UiEvent> {
        self.events
            .iter()
            .find(|event| event.kind != UiEventKind::Unknown)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum UiAction {
    Dismiss,
    Select,
    Confirm,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UiRespondParams {
    pub id: String,
    pub action: UiAction,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub choice_id: String,
}

#[cfg(test)]
#[allow(clippy::unwrap_used, reason = "test assertions")]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn reads_a_picker_with_game_choices() {
        let state: UiState = serde_json::from_value(json!({
            "revision": 12,
            "events": [{"id": "e1", "kind": "picker", "title": "Couch co-op",
                "choices": [{"id": "c1", "label": "Mario",
                             "media": {"system": "SNES", "path": "/m.sfc", "name": "Mario"}},
                            {"id": "c2", "label": "Script"}],
                "selectedChoiceId": "c1", "dismissible": true,
                "createdAt": "2026-07-16T12:00:00Z"}],
            "resolved": []
        }))
        .unwrap();
        let event = state.current().unwrap();
        assert_eq!(event.kind, UiEventKind::Picker);
        assert_eq!(event.choices[0].media.as_ref().unwrap().system, "SNES");
        assert!(event.choices[1].media.is_none());
    }

    #[test]
    fn unknown_kinds_are_never_current() {
        let state: UiState = serde_json::from_value(json!({
            "revision": 1, "events": [{"id": "e", "kind": "survey", "dismissible": false}],
            "resolved": []
        }))
        .unwrap();
        assert!(state.current().is_none());
    }

    #[test]
    fn respond_omits_choice_unless_selecting() {
        let dismiss = UiRespondParams {
            id: "e".into(),
            action: UiAction::Dismiss,
            choice_id: String::new(),
        };
        assert_eq!(
            serde_json::to_value(dismiss).unwrap(),
            json!({"id": "e", "action": "dismiss"})
        );
    }

    #[test]
    fn a_timed_event_reads_its_deadline() {
        let timed: UiEvent = serde_json::from_value(json!({
            "id": "e1", "kind": "picker", "dismissible": true,
            "expiresAt": "2026-07-16T12:00:10.500Z"
        }))
        .unwrap();
        assert_eq!(timed.expires_unix_ms(), Some(1_784_203_210_500));
        let waiting: UiEvent =
            serde_json::from_value(json!({"id": "e2", "kind": "picker"})).unwrap();
        assert_eq!(waiting.expires_unix_ms(), None);
        let garbled = UiEvent {
            expires_at: Some("soon".into()),
            ..UiEvent::default()
        };
        assert_eq!(garbled.expires_unix_ms(), None);
    }

    #[test]
    fn a_download_loader_reads_its_progress_and_name() {
        let updated: UiUpdated = serde_json::from_value(json!({
            "event": {
                "id": "e1", "kind": "loader", "dismissible": true,
                "message": "Downloading Super Metroid... 45% (12.3 / 27.0 MB)",
                "messageKey": "installer.downloading.progress",
                "params": {"name": "Super Metroid", "percent": "45", "done": "12.3", "total": "27.0"},
                "createdAt": "2026-07-16T12:00:00Z",
                "progress": {"stage": "download", "bytesDone": 12_897_485_u64,
                             "bytesTotal": 28_311_552_u64, "percent": 45}
            }
        }))
        .unwrap();
        let progress = updated.event.progress.as_ref().unwrap();
        assert_eq!(progress.stage, UI_STAGE_DOWNLOAD);
        assert_eq!(progress.bytes_total, Some(28_311_552));
        assert_eq!(progress.percent, Some(45));
        assert_eq!(updated.event.params["name"], "Super Metroid");
        let unknown: UiProgress =
            serde_json::from_value(json!({"stage": "download", "bytesDone": 5})).unwrap();
        assert_eq!((unknown.bytes_total, unknown.percent), (None, None));
    }

    #[test]
    fn an_update_lands_only_on_the_event_it_names() {
        let mut state: UiState = serde_json::from_value(json!({
            "revision": 3, "resolved": [],
            "events": [{"id": "e1", "kind": "loader", "dismissible": true}]
        }))
        .unwrap();
        let later = UiEvent {
            id: "e1".into(),
            kind: UiEventKind::Loader,
            progress: Some(UiProgress {
                stage: UI_STAGE_DOWNLOAD.into(),
                bytes_done: 10,
                ..UiProgress::default()
            }),
            ..UiEvent::default()
        };
        assert!(state.apply_update(later));
        assert_eq!(state.events[0].progress.as_ref().unwrap().bytes_done, 10);
        assert_eq!(state.revision, 3, "progress is not a state change");
        let stray = UiEvent {
            id: "gone".into(),
            ..UiEvent::default()
        };
        assert!(!state.apply_update(stray));
    }
}
