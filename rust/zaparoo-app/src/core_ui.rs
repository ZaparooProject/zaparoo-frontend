// Zaparoo Frontend
// Copyright (c) 2026 Wizzo Pty Ltd and the Zaparoo Project contributors.
// SPDX-License-Identifier: LicenseRef-PolyForm-Noncommercial-1.0.0
//
// Rules for Core's UI events (`ui`, `ui.changed`, `ui.respond`): which
// state to believe, and what each kind of event puts on screen. The
// frontend adapter (`rust/frontend/src/core_ui.rs`) applies them.

/// Orders Core's UI state. Every `ui.changed` and every `ui` answer carries
/// the whole state with a revision that only grows while Core runs; an
/// older one arriving late (a query answered after a notification) is
/// stale. A new connection may be a restarted Core counting from zero, so
/// a connect starts the order over.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Revisions {
    newest: Option<u64>,
}

impl Revisions {
    /// Whether a state at `revision` is current. The same revision again
    /// is the same state, so it is accepted (applying it changes nothing).
    pub fn accept(&mut self, revision: u64) -> bool {
        if self.newest.is_some_and(|newest| revision < newest) {
            return false;
        }
        self.newest = Some(revision);
        true
    }

    /// A new connection: whatever Core says next is current.
    pub fn reset(&mut self) {
        self.newest = None;
    }
}

/// Whole seconds left until a timed event's deadline, rounded up so the
/// count reads 1 until the deadline itself, and 0 after it.
pub fn seconds_left(deadline_ms: i64, now_ms: i64) -> u32 {
    let left = deadline_ms.saturating_sub(now_ms);
    if left <= 0 {
        return 0;
    }
    u32::try_from((left + 999) / 1000).unwrap_or(u32::MAX)
}

/// What the work behind a download panel is doing, from its progress
/// object's `stage`. A stage this build does not know is shown without a
/// stage name, as the API asks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DownloadStage {
    #[default]
    Download,
    Extract,
    Other,
}

impl DownloadStage {
    pub fn parse(stage: &str) -> Self {
        match stage {
            "download" => Self::Download,
            "extract" => Self::Extract,
            _ => Self::Other,
        }
    }
}

/// What the download panel shows: the stage, the amount done and the
/// total in megabytes, and the fill. A size Core does not know has no
/// total and no fill; the track marches instead.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct DownloadView {
    pub stage: DownloadStage,
    pub done: String,
    pub total: Option<String>,
    pub percent: Option<u8>,
}

/// Bytes as megabytes to one decimal, the way Core words them (1 MB is
/// 1024 × 1024 bytes).
pub fn megabytes(bytes: u64) -> String {
    let tenths = (u128::from(bytes) * 10 + (1 << 19)) / (1 << 20);
    format!("{}.{}", tenths / 10, tenths % 10)
}

/// The panel for a loader's progress.
pub fn download_view(
    stage: &str,
    bytes_done: u64,
    bytes_total: Option<u64>,
    percent: Option<u8>,
) -> DownloadView {
    let total = bytes_total.filter(|total| *total > 0);
    DownloadView {
        stage: DownloadStage::parse(stage),
        done: megabytes(bytes_done),
        total: total.map(megabytes),
        percent: total.and(percent).map(|percent| percent.min(100)),
    }
}

/// The one line a loader or notice shows: its message, or its title when
/// Core sent only that. Core's own renderer reads them the same way.
pub fn line_text<'a>(title: &'a str, message: &'a str) -> &'a str {
    let message = message.trim();
    if message.is_empty() {
        title.trim()
    } else {
        message
    }
}

/// Where focus starts in a picker: the choice Core preselected, else the
/// first.
pub fn initial_choice(ids: &[&str], selected: &str) -> usize {
    ids.iter().position(|id| *id == selected).unwrap_or(0)
}

/// One step through a picker's choices, wrapping at the ends like every
/// other list.
pub fn step(len: usize, index: usize, forward: bool) -> usize {
    if len == 0 {
        return 0;
    }
    let index = index.min(len - 1);
    if forward {
        (index + 1) % len
    } else {
        (index + len - 1) % len
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stale_states_are_dropped_and_a_connect_starts_over() {
        let mut revisions = Revisions::default();
        assert!(revisions.accept(5));
        assert!(revisions.accept(5));
        assert!(!revisions.accept(4));
        assert!(revisions.accept(9));
        revisions.reset();
        assert!(revisions.accept(1));
    }

    #[test]
    fn a_line_prefers_the_message() {
        assert_eq!(line_text("Title", " Body "), "Body");
        assert_eq!(line_text(" Title ", "  "), "Title");
        assert_eq!(line_text("", ""), "");
    }

    #[test]
    fn focus_starts_on_the_preselected_choice() {
        assert_eq!(initial_choice(&["a", "b", "c"], "b"), 1);
        assert_eq!(initial_choice(&["a", "b"], "z"), 0);
        assert_eq!(initial_choice(&[], "z"), 0);
    }

    #[test]
    fn steps_wrap() {
        assert_eq!(step(3, 2, true), 0);
        assert_eq!(step(3, 0, false), 2);
        assert_eq!(step(3, 7, true), 0);
        assert_eq!(step(0, 0, true), 0);
    }

    #[test]
    fn a_countdown_reads_whole_seconds_up_to_its_deadline() {
        assert_eq!(seconds_left(10_000, 0), 10);
        assert_eq!(seconds_left(10_000, 1), 10);
        assert_eq!(seconds_left(10_000, 9_001), 1);
        assert_eq!(seconds_left(10_000, 10_000), 0);
        assert_eq!(seconds_left(10_000, 12_000), 0);
    }

    #[test]
    fn a_download_reads_in_core_megabytes() {
        assert_eq!(megabytes(12_897_485), "12.3");
        assert_eq!(megabytes(28_311_552), "27.0");
        assert_eq!(megabytes(0), "0.0");
        let known = download_view("download", 12_897_485, Some(28_311_552), Some(45));
        assert_eq!(known.stage, DownloadStage::Download);
        assert_eq!(
            (known.done.as_str(), known.total.as_deref()),
            ("12.3", Some("27.0"))
        );
        assert_eq!(known.percent, Some(45));
        let unknown = download_view("download", 5 << 20, None, Some(10));
        assert_eq!((unknown.total, unknown.percent), (None, None));
        assert_eq!(
            download_view("extract", 1, Some(2), Some(140)).percent,
            Some(100)
        );
        assert_eq!(DownloadStage::parse("verify"), DownloadStage::Other);
    }
}
