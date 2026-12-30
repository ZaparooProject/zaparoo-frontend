// Zaparoo Frontend
// Copyright (c) 2026 Wizzo Pty Ltd and the Zaparoo Project contributors.
// SPDX-License-Identifier: LicenseRef-PolyForm-Noncommercial-1.0.0
//
// `MediaStatusResource` — the live snapshot of Core's media-database
// build state and scraper state, surfaced as a single
// `tokio::sync::watch` channel.
//
// Why this isn't an `Endpoint`: endpoints are pull-only — Core decides
// the value, the resource fetches and caches it. Media status is
// half-pull/half-push: the initial value comes from a `media` query, but
// every subsequent change is pushed through the `media.indexing`,
// `media.scraping`, and `media.started`/`media.stopped` notification
// streams. Folding those notifications into the same shape keeps the UI
// binding cost flat: one `watch::Receiver` and a single projection
// function.
//
// `watch` (not `broadcast`) so a freshly-mounted modal sees the current
// state, not just the next edge — see `feedback_broadcast_vs_watch` in
// the project memory.

use crate::client::{Client, ClientError, ConnectionState, Notification};
use crate::media_types::{
    is_primary_slot, ActiveMediaInfo, IndexingStatusResponse, MediaIndexParams, MediaScrapeParams,
    ScrapeSystemProgressResponse, ScrapingStatusResponse,
};
use std::sync::Arc;
use tokio::runtime::Handle;
use tokio::sync::{broadcast, watch};
use tokio::time::{sleep, Duration};
use tracing::{debug, warn};

/// Snapshot of every field the frontend renders from `media`,
/// `media.indexing`, and `media.scraping`. Cloned out of the watch
/// channel by the UI projection function; keep field counts modest
/// and types cheap to clone (no nested `Vec`s of large payloads).
///
/// `seeded` flips true after the first successful `media` query so the
/// UI can distinguish "we don't know yet" from "we know there's no
/// database." Without it, the empty-DB first-run gate would trip on the
/// initial `Default::default()` value before the seed lands.
#[allow(
    clippy::struct_excessive_bools,
    reason = "wire-faithful flags; one bool per Core status field"
)]
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MediaStatusState {
    pub seeded: bool,

    // From `media.database` and `media.indexing`.
    pub exists: bool,
    pub indexing: bool,
    pub optimizing: bool,
    pub paused: bool,
    pub current_step: i32,
    pub total_steps: i32,
    pub current_step_display: String,
    pub total_files: i32,
    pub total_media: i32,

    /// Another index waits to run.
    pub index_queued: bool,

    // Primary launch lifecycle from `media.active` and the
    // `media.started` / `media.stopped` notifications. Secondary slots
    // (for example background audio) must not suspend the frontend.
    pub primary_active: Option<ActiveMediaInfo>,

    // From `media.scraping`.
    pub scraping: bool,
    pub scrape_done: bool,
    pub scrape_paused: bool,
    pub scrape_processed: i32,
    pub scrape_total: i32,
    pub scrape_matched: i32,
    pub scrape_skipped: i32,
    pub scrape_total_scraped: i32,
    pub scrape_force: bool,
    pub scrape_force_known: bool,
    pub scrape_system_id: String,
    pub scrape_scraper_id: String,
    pub scrape_state: String,
    pub scrape_error: String,
    /// The run failed because its source is down.
    pub scrape_unavailable: bool,
    /// The scrape waits for its turn; `scraping` is true too.
    pub scrape_queued: bool,
    pub scrape_current_step: i32,
    pub scrape_total_steps: i32,
    pub scrape_current_step_display: String,

    // From `media.scraping`'s `currentSystem` object. Core's docs mark the
    // flat `scrape_processed`/`_total`/`_matched`/`_skipped` fields above as
    // compatibility-only and recommend this object for per-system progress
    // going forward — see `docs/core/contributing/scraper` "API Surface".
    pub scrape_current_system_id: String,
    pub scrape_current_system_name: String,
    pub scrape_current_processed: i32,
    pub scrape_current_total: i32,
    pub scrape_current_matched: i32,
    pub scrape_current_skipped: i32,
}

impl MediaStatusState {
    fn apply_indexing(&mut self, status: &IndexingStatusResponse) {
        self.exists = status.exists;
        self.indexing = status.indexing;
        self.optimizing = status.optimizing;
        self.paused = status.paused;
        self.index_queued = status.queued;
        self.current_step = status.current_step.unwrap_or(0);
        self.total_steps = status.total_steps.unwrap_or(0);
        status
            .current_step_display
            .as_deref()
            .unwrap_or_default()
            .clone_into(&mut self.current_step_display);
        self.total_files = status.total_files.unwrap_or(0);
        // Core only reports the library size on some frames (older Core
        // only in the `media` query), so a frame without it keeps the
        // last known count. A missing database has no titles at all.
        if let Some(total) = status.total_media {
            self.total_media = total;
        } else if !status.exists {
            self.total_media = 0;
        }
    }

    fn apply_active(&mut self, active: &[ActiveMediaInfo]) {
        self.primary_active = active
            .iter()
            .find(|item| is_primary_slot(&item.slot))
            .cloned();
    }

    fn apply_scraping(&mut self, status: &ScrapingStatusResponse) {
        self.scraping = status.scraping;
        self.scrape_done = status.done;
        self.scrape_paused = status.paused;
        self.scrape_processed = status.processed;
        self.scrape_total = status.total;
        self.scrape_matched = status.matched;
        self.scrape_skipped = status.skipped;
        if let Some(total) = status.total_scraped {
            self.scrape_total_scraped = total;
        }
        self.scrape_force = status.force.unwrap_or(false);
        self.scrape_force_known = status.force.is_some();
        self.scrape_system_id.clone_from(&status.system_id);
        self.scrape_scraper_id.clone_from(&status.scraper_id);
        self.scrape_state.clone_from(&status.state);
        self.scrape_error.clone_from(&status.error);
        self.scrape_unavailable = status.error_category == "unavailable";
        self.scrape_queued = status.queued;
        self.scrape_current_step = status.current_step.unwrap_or(0);
        self.scrape_total_steps = status.total_steps.unwrap_or(0);
        status
            .current_step_display
            .as_deref()
            .unwrap_or_default()
            .clone_into(&mut self.scrape_current_step_display);
        self.apply_current_system(status.current_system.as_ref());
    }

    fn busy(&self) -> Busy {
        Busy {
            index: self.indexing || self.optimizing,
            scrape: self.scraping,
        }
    }

    fn apply_current_system(&mut self, current: Option<&ScrapeSystemProgressResponse>) {
        let current = current.cloned().unwrap_or_default();
        self.scrape_current_system_id = current.system_id;
        self.scrape_current_system_name = current.system_name;
        self.scrape_current_processed = current.processed;
        self.scrape_current_total = current.total;
        self.scrape_current_matched = current.matched;
        self.scrape_current_skipped = current.skipped;
    }
}

/// Which jobs were running, read before and after folding a notification
/// to spot the moment one finishes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Busy {
    index: bool,
    scrape: bool,
}

/// A job that just finished, whose counts are re-queried from Core
/// rather than trusted from the final notification.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Settled {
    None,
    Index,
    Scrape,
}

fn settled(before: Busy, after: Busy) -> Settled {
    if before.index && !after.index {
        Settled::Index
    } else if before.scrape && !after.scrape {
        Settled::Scrape
    } else {
        Settled::None
    }
}

/// Live media-status publisher. One per `Store`; subscribers go through
/// `subscribe()` to receive a `watch::Receiver` whose initial value is
/// whatever the publisher last set (always either the `Default` sentinel
/// or a real seeded value).
pub struct MediaStatusResource {
    state: Arc<watch::Sender<MediaStatusState>>,
    client: Arc<Client>,
}

impl std::fmt::Debug for MediaStatusResource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MediaStatusResource")
            .finish_non_exhaustive()
    }
}

impl MediaStatusResource {
    pub fn new(client: &Arc<Client>, runtime: &Handle) -> Arc<Self> {
        let (state_tx, _) = watch::channel(MediaStatusState::default());
        let state_arc = Arc::new(state_tx);

        let resource = Arc::new(Self {
            state: state_arc.clone(),
            client: client.clone(),
        });

        // Drive the seed on connect and fold notifications into the
        // shared state. The task lives for the lifetime of the runtime;
        // it exits when the connection watch is closed (i.e. the
        // `Client` is dropped).
        let connection_rx = client.connection.subscribe();
        let notifications_rx = client.subscribe_notifications();
        let client_for_task = client.clone();
        let state_for_task = state_arc;
        runtime.spawn(async move {
            run_task(
                client_for_task,
                connection_rx,
                notifications_rx,
                state_for_task,
            )
            .await;
        });

        resource
    }

    pub fn subscribe(&self) -> watch::Receiver<MediaStatusState> {
        self.state.subscribe()
    }

    /// Trigger `media.generate`. The Core notification stream — not
    /// this call's return value — drives the resulting state changes;
    /// the caller only sees whether the request reached Core.
    pub async fn start_index(&self, params: MediaIndexParams) -> Result<(), ClientError> {
        self.client.media_generate(params).await
    }

    pub async fn cancel_index(&self) -> Result<(), ClientError> {
        self.client.media_generate_cancel().await
    }

    pub async fn start_scrape(&self, params: MediaScrapeParams) -> Result<(), ClientError> {
        self.client.media_scrape(params).await
    }

    pub async fn cancel_scrape(&self) -> Result<(), ClientError> {
        self.client.media_scrape_cancel().await
    }
}

/// Re-seed delay after a failed `media` query while the connection is
/// still up. Keeps a flapping Core from hammering the RPC layer; long
/// enough that a real recovery (Core finishing its own startup) fits
/// inside one cycle.
const SEED_RETRY_DELAY: Duration = Duration::from_secs(2);

/// Retries for a failed `media.scrape.status` seed. Scrape notifications
/// only arrive while a scrape runs, so without a retry an idle Core's
/// scraped count would stay unknown until the next reconnect.
const SCRAPE_SEED_ATTEMPTS: u32 = 3;

async fn run_task(
    client: Arc<Client>,
    mut connection_rx: watch::Receiver<ConnectionState>,
    mut notifications_rx: broadcast::Receiver<Notification>,
    state: Arc<watch::Sender<MediaStatusState>>,
) {
    // Connection-driven outer loop. On every `Connected` transition,
    // re-seed via `media`; while connected, fold notifications into
    // the watch state. A drop / reconnect cycle exits the inner loop
    // and re-seeds — Core's view of the DB may have changed during the
    // outage.
    loop {
        let current = connection_rx.borrow_and_update().clone();
        if matches!(current, ConnectionState::Connected) {
            seed_now(&client, &state).await;

            // Inner notification-fold loop. Exits on connection-state
            // change (caught by the outer `changed().await` below).
            loop {
                tokio::select! {
                    notification = notifications_rx.recv() => {
                        match notification {
                            Ok(n) => {
                                let before = { state.borrow().busy() };
                                fold_notification(&n, &state);
                                let after = { state.borrow().busy() };
                                refresh_settled(&client, &state, settled(before, after)).await;
                            }
                            Err(broadcast::error::RecvError::Lagged(skipped)) => {
                                // Lossy broadcast caught up — re-seed
                                // so we don't drift from Core.
                                warn!(skipped, "media_status: notifications lagged; re-seeding");
                                seed_now(&client, &state).await;
                            }
                            Err(broadcast::error::RecvError::Closed) => return,
                        }
                    }
                    changed = connection_rx.changed() => {
                        if changed.is_err() {
                            return;
                        }
                        // Re-evaluate outer loop on every connection
                        // transition, including spurious reconnects.
                        break;
                    }
                }
            }
        } else if connection_rx.changed().await.is_err() {
            return;
        }
    }
}

async fn seed_now(client: &Arc<Client>, state: &Arc<watch::Sender<MediaStatusState>>) {
    match seed_database(client, state).await {
        Ok(()) => debug!("media_status: seeded from media query"),
        Err(e) => {
            // Don't hammer the RPC layer — wait a beat and let the
            // outer connection loop re-trigger the seed on the next
            // change. If the link is still up after the delay, the
            // notification stream will drive any state change; if it
            // dropped, the outer loop catches the disconnect.
            warn!("media_status: media seed failed: {e}");
            sleep(SEED_RETRY_DELAY).await;
            return;
        }
    }
    // Scrape state has its own one-shot endpoint — `media.scraping`
    // notifications only fire while a scrape is running, so without
    // this call a fresh frontend seeing an idle Core would always
    // report `total_scraped = 0`. Mirrors the TUI's `getScrapeStatus`.
    match seed_scrape(client, state).await {
        Ok(()) => debug!("media_status: seeded scrape status"),
        Err(e) => {
            warn!("media_status: scrape status seed failed: {e}");
            // Retry off the notification loop so a slow Core can't hold
            // up indexing and launch updates.
            let client = client.clone();
            let state = state.clone();
            tokio::spawn(async move { retry_scrape_seed(&client, &state).await });
        }
    }
}

async fn seed_database(
    client: &Arc<Client>,
    state: &Arc<watch::Sender<MediaStatusState>>,
) -> Result<(), ClientError> {
    let media = client.media().await?;
    state.send_modify(|s| {
        s.apply_indexing(&media.database);
        s.apply_active(&media.active);
        s.seeded = true;
    });
    Ok(())
}

async fn seed_scrape(
    client: &Arc<Client>,
    state: &Arc<watch::Sender<MediaStatusState>>,
) -> Result<(), ClientError> {
    let status = client.media_scrape_status().await?;
    state.send_modify(|s| s.apply_scraping(&status));
    Ok(())
}

async fn retry_scrape_seed(client: &Arc<Client>, state: &Arc<watch::Sender<MediaStatusState>>) {
    for attempt in 1..=SCRAPE_SEED_ATTEMPTS {
        sleep(SEED_RETRY_DELAY).await;
        let connected = { matches!(*client.connection.borrow(), ConnectionState::Connected) };
        if !connected {
            // The reconnect seeds again.
            return;
        }
        match seed_scrape(client, state).await {
            Ok(()) => {
                debug!(attempt, "media_status: seeded scrape status on retry");
                return;
            }
            Err(e) => warn!(
                attempt,
                "media_status: scrape status seed retry failed: {e}"
            ),
        }
    }
}

/// Re-query the counts once a job finishes. Older Core leaves them out of
/// its notifications, so the final frame can't be trusted to carry them.
async fn refresh_settled(
    client: &Arc<Client>,
    state: &Arc<watch::Sender<MediaStatusState>>,
    settled: Settled,
) {
    let result = match settled {
        Settled::None => return,
        Settled::Index => seed_database(client, state).await,
        Settled::Scrape => seed_scrape(client, state).await,
    };
    if let Err(e) = result {
        warn!(
            ?settled,
            "media_status: refresh after job finished failed: {e}"
        );
    }
}

fn fold_notification(notification: &Notification, state: &Arc<watch::Sender<MediaStatusState>>) {
    match notification.method.as_str() {
        "media.indexing" => {
            match serde_json::from_value::<IndexingStatusResponse>(notification.params.clone()) {
                Ok(status) => state.send_modify(|s| {
                    s.apply_indexing(&status);
                    s.seeded = true;
                }),
                Err(e) => warn!("media_status: media.indexing decode failed: {e}"),
            }
        }
        "media.scraping" => {
            match serde_json::from_value::<ScrapingStatusResponse>(notification.params.clone()) {
                Ok(status) => state.send_modify(|s| s.apply_scraping(&status)),
                Err(e) => warn!("media_status: media.scraping decode failed: {e}"),
            }
        }
        "media.started" => {
            match serde_json::from_value::<ActiveMediaInfo>(notification.params.clone()) {
                Ok(active) if is_primary_slot(&active.slot) => {
                    state.send_modify(|s| s.primary_active = Some(active));
                }
                Ok(_) => {}
                Err(e) => warn!("media_status: media.started decode failed: {e}"),
            }
        }
        "media.stopped" => {
            match serde_json::from_value::<ActiveMediaInfo>(notification.params.clone()) {
                Ok(active) if is_primary_slot(&active.slot) => {
                    state.send_modify(|s| {
                        if s.primary_active
                            .as_ref()
                            .is_some_and(|current| same_media_identity(current, &active))
                        {
                            s.primary_active = None;
                        }
                    });
                }
                Ok(_) => {}
                Err(e) => warn!("media_status: media.stopped decode failed: {e}"),
            }
        }
        _ => {}
    }
}

/// Core names the launcher in `media.stopped` and `media.active` but not in
/// `media.started`, so a missing launcher matches any.
fn same_media_identity(left: &ActiveMediaInfo, right: &ActiveMediaInfo) -> bool {
    (left.launcher_id.is_empty()
        || right.launcher_id.is_empty()
        || left.launcher_id == right.launcher_id)
        && left.system_id == right.system_id
        && left.media_path == right.media_path
        && left.media_name == right.media_name
}

#[cfg(test)]
#[allow(
    clippy::expect_used,
    clippy::unwrap_used,
    reason = "tests should fail-fast on unexpected errors"
)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn apply_indexing_unwraps_optional_counters() {
        let mut state = MediaStatusState::default();
        let status = IndexingStatusResponse {
            total_steps: Some(4),
            current_step: Some(2),
            current_step_display: Some("Indexing SNES".into()),
            total_files: Some(1234),
            total_media: Some(567),
            exists: true,
            indexing: true,
            optimizing: false,
            paused: false,
            queued: false,
        };
        state.apply_indexing(&status);
        assert!(state.exists);
        assert!(state.indexing);
        assert_eq!(state.current_step, 2);
        assert_eq!(state.total_steps, 4);
        assert_eq!(state.current_step_display, "Indexing SNES");
        assert_eq!(state.total_files, 1234);
        assert_eq!(state.total_media, 567);
    }

    #[test]
    fn apply_indexing_treats_missing_progress_as_zero() {
        // Idle Core sends `*int omitempty` with the counters absent —
        // the wire-level `None` lands as a numeric zero, not as a
        // sentinel that breaks the UI projection.
        let mut state = MediaStatusState::default();
        state.apply_indexing(&IndexingStatusResponse {
            exists: true,
            ..IndexingStatusResponse::default()
        });
        assert!(state.exists);
        assert_eq!(state.current_step, 0);
        assert_eq!(state.total_steps, 0);
        assert_eq!(state.current_step_display, "");
        assert_eq!(state.total_files, 0);
    }

    #[test]
    fn apply_indexing_keeps_total_media_when_absent() {
        let mut state = MediaStatusState {
            exists: true,
            total_media: 567,
            ..MediaStatusState::default()
        };
        state.apply_indexing(&IndexingStatusResponse {
            exists: true,
            indexing: true,
            current_step: Some(1),
            ..IndexingStatusResponse::default()
        });
        assert_eq!(state.total_media, 567);

        state.apply_indexing(&IndexingStatusResponse {
            exists: true,
            total_media: Some(600),
            ..IndexingStatusResponse::default()
        });
        assert_eq!(state.total_media, 600);
    }

    #[test]
    fn apply_indexing_clears_total_media_without_a_database() {
        let mut state = MediaStatusState {
            exists: true,
            total_media: 567,
            ..MediaStatusState::default()
        };
        state.apply_indexing(&IndexingStatusResponse::default());
        assert!(!state.exists);
        assert_eq!(state.total_media, 0);
    }

    #[test]
    fn fold_notification_keeps_total_media_through_an_index_run() {
        let (tx, rx) = watch::channel(MediaStatusState {
            seeded: true,
            exists: true,
            total_media: 567,
            ..MediaStatusState::default()
        });
        let tx = Arc::new(tx);
        fold_notification(
            &Notification {
                method: "media.indexing".into(),
                params: json!({
                    "totalSteps": 3, "currentStep": 1, "currentStepDisplay": "Discovering files",
                    "exists": true, "indexing": true, "optimizing": false, "paused": false
                }),
            },
            &tx,
        );
        assert_eq!(rx.borrow().total_media, 567);
    }

    #[test]
    fn fold_notification_keeps_total_scraped_only_when_absent() {
        let (tx, rx) = watch::channel(MediaStatusState {
            scrape_total_scraped: 50,
            ..MediaStatusState::default()
        });
        let tx = Arc::new(tx);
        let scraping = |params| Notification {
            method: "media.scraping".into(),
            params,
        };
        fold_notification(
            &scraping(json!({ "scraperId": "screenscraper", "scraping": true })),
            &tx,
        );
        assert_eq!(rx.borrow().scrape_total_scraped, 50);

        // A reported zero is real: scraped data can be cleared.
        fold_notification(
            &scraping(json!({ "scraperId": "screenscraper", "done": true, "totalScraped": 0 })),
            &tx,
        );
        assert_eq!(rx.borrow().scrape_total_scraped, 0);
    }

    #[test]
    fn settled_reports_the_job_that_finished() {
        let idle = Busy {
            index: false,
            scrape: false,
        };
        let indexing = Busy {
            index: true,
            scrape: false,
        };
        let scraping = Busy {
            index: false,
            scrape: true,
        };
        assert_eq!(settled(indexing, idle), Settled::Index);
        assert_eq!(settled(scraping, idle), Settled::Scrape);
        assert_eq!(settled(idle, indexing), Settled::None);
        assert_eq!(settled(indexing, indexing), Settled::None);
        assert_eq!(settled(idle, idle), Settled::None);
    }

    #[test]
    fn busy_counts_optimizing_as_indexing() {
        let state = MediaStatusState {
            optimizing: true,
            ..MediaStatusState::default()
        };
        assert!(state.busy().index);
        assert!(!state.busy().scrape);
    }

    #[test]
    fn fold_notification_routes_indexing_into_state() {
        let (tx, rx) = watch::channel(MediaStatusState::default());
        let tx = Arc::new(tx);
        let payload = json!({
            "totalSteps": 3, "currentStep": 1, "currentStepDisplay": "Discovering files",
            "totalFiles": 100, "totalMedia": 50,
            "exists": true, "indexing": true, "optimizing": false, "paused": false
        });
        fold_notification(
            &Notification {
                method: "media.indexing".into(),
                params: payload,
            },
            &tx,
        );
        let snapshot = rx.borrow().clone();
        assert!(snapshot.indexing);
        assert!(snapshot.seeded);
        assert_eq!(snapshot.current_step, 1);
        assert_eq!(snapshot.current_step_display, "Discovering files");
    }

    #[test]
    fn fold_notification_routes_scraping_into_state() {
        let (tx, rx) = watch::channel(MediaStatusState::default());
        let tx = Arc::new(tx);
        let payload = json!({
            "scraperId": "screenscraper", "systemId": "SNES",
            "state": "running", "currentStep": 2, "totalSteps": 5,
            "currentStepDisplay": "Super Nintendo",
            "processed": 12, "total": 200, "matched": 10, "skipped": 2,
            "totalScraped": 50, "force": true, "scraping": true, "done": false, "paused": false,
            "currentSystem": {
                "systemId": "SNES", "systemName": "Super Nintendo Entertainment System",
                "processed": 12, "total": 200, "matched": 10, "skipped": 2
            }
        });
        fold_notification(
            &Notification {
                method: "media.scraping".into(),
                params: payload,
            },
            &tx,
        );
        let snapshot = rx.borrow().clone();
        assert!(snapshot.scraping);
        assert_eq!(snapshot.scrape_processed, 12);
        assert_eq!(snapshot.scrape_total, 200);
        assert!(snapshot.scrape_force);
        assert!(snapshot.scrape_force_known);
        assert_eq!(snapshot.scrape_system_id, "SNES");
        assert_eq!(snapshot.scrape_state, "running");
        assert_eq!(snapshot.scrape_current_step, 2);
        assert_eq!(snapshot.scrape_total_steps, 5);
        assert_eq!(snapshot.scrape_current_step_display, "Super Nintendo");
        assert_eq!(snapshot.scrape_current_system_id, "SNES");
        assert_eq!(
            snapshot.scrape_current_system_name,
            "Super Nintendo Entertainment System"
        );
        assert_eq!(snapshot.scrape_current_processed, 12);
        assert_eq!(snapshot.scrape_current_total, 200);
        assert_eq!(snapshot.scrape_current_matched, 10);
        assert_eq!(snapshot.scrape_current_skipped, 2);
        // `scraped`-side notifications must not flip the indexing
        // `seeded` flag — that's the `media` query's job.
        assert!(!snapshot.seeded);
    }

    #[test]
    fn fold_notification_clears_current_system_when_absent() {
        // Idle/whole-run frames (e.g. the terminal `done` update) may omit
        // `currentSystem` entirely — the per-system fields must reset to
        // empty rather than keep stale data from an earlier system.
        let (tx, rx) = watch::channel(MediaStatusState {
            scrape_current_system_id: "SNES".into(),
            scrape_current_system_name: "Super Nintendo Entertainment System".into(),
            scrape_current_processed: 12,
            scrape_current_total: 200,
            scrape_current_matched: 10,
            scrape_current_skipped: 2,
            ..MediaStatusState::default()
        });
        let tx = Arc::new(tx);
        fold_notification(
            &Notification {
                method: "media.scraping".into(),
                params: json!({
                    "scraperId": "gamelist.xml", "scraping": false,
                    "done": true, "paused": false
                }),
            },
            &tx,
        );
        let snapshot = rx.borrow().clone();
        assert_eq!(snapshot.scrape_current_system_id, "");
        assert_eq!(snapshot.scrape_current_system_name, "");
        assert_eq!(snapshot.scrape_current_processed, 0);
        assert_eq!(snapshot.scrape_current_total, 0);
    }

    #[test]
    fn fold_notification_keeps_scrape_force_unknown_when_missing() {
        let (tx, rx) = watch::channel(MediaStatusState::default());
        let tx = Arc::new(tx);
        fold_notification(
            &Notification {
                method: "media.scraping".into(),
                params: json!({
                    "scraperId": "screenscraper", "scraping": true,
                    "done": false, "paused": false
                }),
            },
            &tx,
        );
        let snapshot = rx.borrow().clone();
        assert!(snapshot.scraping);
        assert!(!snapshot.scrape_force);
        assert!(!snapshot.scrape_force_known);
    }

    #[test]
    fn apply_active_selects_primary_and_ignores_secondary_slots() {
        let mut state = MediaStatusState::default();
        state.apply_active(&[
            ActiveMediaInfo {
                slot: "background".into(),
                media_name: "Background music".into(),
                ..ActiveMediaInfo::default()
            },
            ActiveMediaInfo {
                slot: "primary".into(),
                media_name: "Super Metroid".into(),
                ..ActiveMediaInfo::default()
            },
        ]);
        assert_eq!(
            state
                .primary_active
                .as_ref()
                .map(|item| item.media_name.as_str()),
            Some("Super Metroid")
        );

        state.apply_active(&[ActiveMediaInfo {
            slot: "background".into(),
            ..ActiveMediaInfo::default()
        }]);
        assert!(state.primary_active.is_none());
    }

    #[test]
    fn fold_notification_tracks_primary_media_lifecycle() {
        let (tx, rx) = watch::channel(MediaStatusState::default());
        let tx = Arc::new(tx);
        fold_notification(
            &Notification {
                method: "media.started".into(),
                params: json!({
                    "systemId": "SNES", "systemName": "Super Nintendo",
                    "mediaPath": "/games/Super Metroid.sfc", "mediaName": "Super Metroid"
                }),
            },
            &tx,
        );
        assert_eq!(
            rx.borrow()
                .primary_active
                .as_ref()
                .map(|item| item.media_name.as_str()),
            Some("Super Metroid")
        );

        fold_notification(
            &Notification {
                method: "media.stopped".into(),
                params: json!({
                    "systemId": "SNES", "systemName": "Super Nintendo",
                    "mediaPath": "/games/Super Metroid.sfc", "mediaName": "Super Metroid",
                    "launcherId": "RetroArchSnes9x", "slot": "primary"
                }),
            },
            &tx,
        );
        assert!(rx.borrow().primary_active.is_none());
    }

    #[test]
    fn stale_stop_does_not_clear_a_newer_primary_launch() {
        let current = ActiveMediaInfo {
            launcher_id: "retroarch".into(),
            system_id: "SNES".into(),
            media_path: "/games/Super Metroid.sfc".into(),
            media_name: "Super Metroid".into(),
            slot: "primary".into(),
            ..ActiveMediaInfo::default()
        };
        let (tx, rx) = watch::channel(MediaStatusState {
            primary_active: Some(current.clone()),
            ..MediaStatusState::default()
        });
        let tx = Arc::new(tx);

        fold_notification(
            &Notification {
                method: "media.stopped".into(),
                params: json!({
                    "launcherId": "retroarch", "systemId": "NES",
                    "mediaPath": "/games/Mega Man.nes", "mediaName": "Mega Man",
                    "slot": "primary"
                }),
            },
            &tx,
        );

        assert_eq!(rx.borrow().primary_active.as_ref(), Some(&current));
    }

    #[test]
    fn fold_notification_ignores_secondary_media_lifecycle() {
        let existing = ActiveMediaInfo {
            media_name: "Game".into(),
            ..ActiveMediaInfo::default()
        };
        let (tx, rx) = watch::channel(MediaStatusState {
            primary_active: Some(existing.clone()),
            ..MediaStatusState::default()
        });
        let tx = Arc::new(tx);
        fold_notification(
            &Notification {
                method: "media.started".into(),
                params: json!({ "slot": "background", "mediaName": "Music" }),
            },
            &tx,
        );
        fold_notification(
            &Notification {
                method: "media.stopped".into(),
                params: json!({ "slot": "background", "mediaName": "Music" }),
            },
            &tx,
        );
        assert_eq!(rx.borrow().primary_active.as_ref(), Some(&existing));
    }

    #[test]
    fn fold_notification_ignores_unrelated_methods() {
        let (tx, rx) = watch::channel(MediaStatusState::default());
        let tx = Arc::new(tx);
        let before = rx.borrow().clone();
        fold_notification(
            &Notification {
                method: "tokens.added".into(),
                params: json!({}),
            },
            &tx,
        );
        let after = rx.borrow().clone();
        assert_eq!(before, after);
    }

    #[test]
    fn fold_notification_swallows_decode_errors() {
        // A malformed `media.indexing` payload must not panic; the
        // existing state stays put and a warning is logged.
        let (tx, rx) = watch::channel(MediaStatusState {
            exists: true,
            indexing: false,
            ..MediaStatusState::default()
        });
        let tx = Arc::new(tx);
        let before = rx.borrow().clone();
        fold_notification(
            &Notification {
                method: "media.indexing".into(),
                params: json!("not an object"),
            },
            &tx,
        );
        let after = rx.borrow().clone();
        assert_eq!(before, after);
    }
}
