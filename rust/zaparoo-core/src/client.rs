// Zaparoo Frontend
// Copyright (c) 2026 Wizzo Pty Ltd and the Zaparoo Project contributors.
// SPDX-License-Identifier: LicenseRef-PolyForm-Noncommercial-1.0.0
//
// Async WebSocket JSON-RPC 2.0 client. Mirrors ZaparooClient.{cpp,h}.
// Runs on a tokio runtime; auto-reconnects with exponential backoff
// (1→2→4→8→16s, capped at 30s).
//
// `ConnectionState` is an explicit state machine published via `watch`
// (see the variant docs below for transitions). The outbound channel is
// session-scoped — every successful connect installs a fresh
// `mpsc<String>` so RPCs queued while the link is down can't replay
// against the next session, and `call()` fails fast with `not connected`
// instead of disappearing into a queue.

use crate::collections::{
    Deck, DeckIdParams, DeckImageParams, DeckNewParams, DeckUpdateParams, DecksParams, DecksResult,
};
use crate::device::{
    BluetoothDeviceParams, BluetoothScanParams, BluetoothState, DeviceEndpoints, DeviceStatus,
};
use crate::media_types::{
    ActiveMediaInfo, AuthLinkStatus, AuthStatusResult, BackupRemoteListResult,
    BackupRemoteRestoreResult, BackupRemoteRunResult, BackupStatusResponse, HealthResult,
    LaunchersResult, LocalBackup, LocalBackupListItem, LogDownloadResult, MediaActiveImageParams,
    MediaActiveParams, MediaArtworkRandomParams, MediaArtworkRandomResult, MediaAssetParams,
    MediaAssetResult, MediaBrowseIndexParams, MediaBrowseIndexResult, MediaBrowseParams,
    MediaBrowseResult, MediaControlParams, MediaHistoryLatestResult, MediaHistoryParams,
    MediaHistoryResult, MediaHistoryTopParams, MediaHistoryTopResult, MediaImageParams,
    MediaImageResult, MediaIndexParams, MediaLevels, MediaLevelsSubscribeParams, MediaLookupParams,
    MediaLookupResult, MediaMetaParams, MediaMetaResult, MediaMetaUpdateParams,
    MediaRecommendedParams, MediaRecommendedResult, MediaResult, MediaScrapeParams,
    MediaSearchParams, MediaSearchResult, MediaSimilarParams, MediaSimilarResult, MediaTagsParams,
    MediaTagsResult, MediaTagsUpdateParams, MediaTagsUpdateResult, MediaVersionsParams,
    MediaVersionsResult, OnlineStatusResult, PairStartResult, PlaylistsUpdateParams, ReadersResult,
    ReadersWriteParams, RemoteActivityResult, RunParams, ScrapersResult, ScrapingStatusResponse,
    SettingsResult, SystemsParams, SystemsResult, TokensHistoryResult, TokensResult,
    UpdateSettingsParams, VersionResult,
};
use crate::profile_types::{
    ActiveProfile, ClientsResult, ExtendPlaytimeParams, KioskState, NewProfileParams,
    PlaytimeLimits, PlaytimeStatus, Profile, ProfilesResult, SwitchProfileParams,
    UpdatePlaytimeLimitsParams, UpdateProfileParams, VerifiedProfile, VerifyProfileParams,
};
use crate::readers_types::{
    DriversResult, MappingsResult, NewMappingParams, PortsResult, TokenResolution,
    UpdateMappingParams,
};
use crate::transport::Transport;
use crate::ui_events::{UiRespondParams, UiState};
use futures_util::{SinkExt, StreamExt};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::{broadcast, mpsc, oneshot, watch};
use tokio_tungstenite::tungstenite::{protocol::WebSocketConfig, Message};
use tracing::{debug, info, warn};
use uuid::Uuid;

/// Consecutive connect failures after which the client advertises
/// `ConnectionState::Unreachable` to subscribers. The outer loop keeps
/// retrying past this point — the threshold exists so the UI can
/// escalate a transient drop into a "Core unreachable" banner rather
/// than cycling endlessly through "Reconnecting…".
const RETRY_ERROR_THRESHOLD: u32 = 10;

/// Ceiling on reconnect backoff. Chosen so a laptop waking from sleep
/// after hours still reconnects within half a minute.
const MAX_BACKOFF_SECS: u64 = 30;

/// Cold-boot window during which we retry the WebSocket every
/// `BOOT_RETRY` instead of using the exponential curve. Sized to cover
/// the worst observed Core cold-start on `MiSTer` (~22 s service-binary
/// prep + database open with a large media DB) plus headroom. While the
/// window is open and we have never connected, connect failures don't
/// count toward `RETRY_ERROR_THRESHOLD` — they're expected, not a
/// reachability problem.
const BOOT_WINDOW: Duration = Duration::from_secs(45);

/// Retry interval inside the boot window. A connect-refused on a
/// not-yet-bound port is one TCP SYN + RST, so 250 ms × 180 attempts
/// across the window is negligible CPU/network on `MiSTer` and lets the
/// frontend pick up Core within a quarter-second of HTTP bind instead
/// of waiting up to 16 s for the next exponential backoff slot.
const BOOT_RETRY: Duration = Duration::from_millis(250);

/// Longest wait between attempts while Core runs on this device. It says
/// which game is running, and until the frontend is connected again it does
/// not know to hand the screen over to one: a Core that starts a game right
/// after a restart must not wait out a 30 s slot. A refused loopback connect
/// costs next to nothing.
const LOCAL_RETRY: Duration = Duration::from_secs(1);

/// When the next failed attempt counts. Attempts to a local Core come more
/// often than the backoff curve, but failures are only counted along it, so
/// `Unreachable` appears after the same time wherever Core runs. That holds for
/// refused connections, which is what a stopped Core gives. An attempt that
/// hangs counts when it fails, which can be sooner than a remote one would.
#[derive(Debug, Default)]
struct RetrySlot {
    ends: Option<Instant>,
}

impl RetrySlot {
    /// Whether a failure at `now` is the slot's own rather than an extra try
    /// inside it.
    fn over(&self, now: Instant) -> bool {
        self.ends.is_none_or(|ends| now >= ends)
    }

    fn start(&mut self, now: Instant, length: Duration) {
        self.ends = Some(now + length);
    }

    /// How long to wait before the next attempt.
    fn wait(&self, now: Instant, local: bool) -> Duration {
        let left = self
            .ends
            .map_or(Duration::ZERO, |ends| ends.saturating_duration_since(now));
        if local {
            left.min(LOCAL_RETRY)
        } else {
            left
        }
    }
}

/// Rolling state of the WebSocket link, published via `watch` so late
/// subscribers (UI bindings that attach after the client has already
/// connected) read the current value rather than silently missing
/// transitions.
///
/// State machine:
///
/// ```text
///                        ┌──────── (success) ──────────┐
///                        ↓                              │
///       Disconnected ──→ Connecting ──→ Connected      │
///                          ↑                │           │
///                          │     (drop) ────┘           │
///                          │                            │
///        (recover) ←───────┴──── Reconnecting ──────────┘
///                                      │
///                                      │ (failures ≥ RETRY_ERROR_THRESHOLD)
///                                      ↓
///                                Unreachable(last_err)
///                                      │
///                                      └─ (eventual success → Connected;
///                                          stays Unreachable until then)
/// ```
///
/// Invariants the connect loop preserves:
/// - `Connecting` is published exactly once, on the first attempt before
///   any successful connect.
/// - After a successful connect that drops, the next published state is
///   `Reconnecting`, not `Connecting`. UI code can rely on `Connecting`
///   meaning "first-ever attempt" and `Reconnecting` meaning "lost a
///   live link."
/// - Once `Unreachable(msg)` is published, the loop keeps retrying
///   internally but does not republish `Reconnecting`. Recovery is
///   signalled by a single transition to `Connected`.
/// - `Disconnected` is the initial state only — the loop never returns
///   to it after the first attempt begins.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ConnectionState {
    /// No connect attempt has been made yet. Initial value before the
    /// connect loop's first iteration.
    Disconnected,
    /// First-ever `connect_async` in flight. Replaced by `Connected` on
    /// success or `Unreachable` after `RETRY_ERROR_THRESHOLD` consecutive
    /// failures; UI code may treat this as "boot-time wait."
    Connecting,
    /// ws link up and service loop running.
    Connected,
    /// Lost a previously-live link and the loop is retrying. Distinct
    /// from `Connecting` so UI can show "lost connection, retrying"
    /// without flickering "connecting…" every backoff cycle.
    Reconnecting,
    /// Threshold of consecutive connect failures hit. The inner string
    /// is the most recent connect error. Sticky: subsequent retries do
    /// not republish `Connecting` or `Reconnecting`; only a successful
    /// connect (→ `Connected`) clears it.
    Unreachable(String),
}

#[derive(Debug, Clone, Serialize)]
struct RpcRequest<'a, T: Serialize> {
    jsonrpc: &'a str,
    method: &'a str,
    params: &'a T,
    id: String,
}

#[derive(Debug, Deserialize)]
struct RpcResponse {
    id: Option<String>,
    result: Option<Value>,
    error: Option<RpcError>,
    method: Option<String>,
    params: Option<Value>,
}

/// The wire category (`error.data.category`) meaning the launch stopped for
/// something the user can act on. See `ClientError::is_launch_repair`.
const LAUNCH_REPAIR_CATEGORY: &str = "launch_repair";
/// JSON-RPC's "method not found" error code.
const METHOD_NOT_FOUND: i64 = -32601;
/// The visualizer's level push, routed to `Client::subscribe_levels`.
const MEDIA_LEVELS: &str = "media.levels";
/// Core's `error.data.category` for a request refused because something
/// else holds what it needs.
const BUSY_CATEGORY: &str = "busy";

/// How long a request waits for Core's answer. Core ends every bounded
/// request itself at 30 seconds (`config.APIRequestTimeout`) and says why,
/// so this only fires when Core stays connected and never answers at all;
/// the margin lets Core's own answer arrive first.
const REQUEST_DEADLINE: Duration = Duration::from_secs(35);

/// The methods Core runs with no whole-operation deadline (a full backup
/// or restore, an update install): the same list as Core's
/// `MethodHasUnboundedRuntime`, so the two sides cannot disagree about
/// when a request has been abandoned.
fn has_unbounded_runtime(method: &str) -> bool {
    matches!(
        method,
        "settings.backup"
            | "settings.backup.restore"
            | "settings.backup.remote.run"
            | "settings.backup.remote.restore"
            | "update.apply"
    )
}

/// The wait `call` allows `method`, or None for one Core does not bound.
fn request_deadline(method: &str) -> Option<Duration> {
    (!has_unbounded_runtime(method)).then_some(REQUEST_DEADLINE)
}

/// `error.data` on a JSON-RPC error response. Every category shares this
/// shape; only `launch_repair` currently populates `reason`/`params`, but
/// parsing is generic rather than category-specific.
#[derive(Debug, Deserialize, Clone, Default)]
struct RpcErrorData {
    #[serde(default)]
    category: Option<String>,
    #[serde(default)]
    reason: Option<String>,
    #[serde(default)]
    params: Option<HashMap<String, String>>,
}

#[derive(Debug, Deserialize, Clone)]
struct RpcError {
    #[serde(default)]
    code: Option<i64>,
    message: String,
    #[serde(default)]
    data: Option<RpcErrorData>,
}

#[derive(Debug)]
pub struct ClientError {
    pub message: String,
    /// `error.data.category`, when Core sent one. `None` for a transport
    /// failure or an older Core that predates categorized errors.
    pub category: Option<String>,
    /// `error.data.reason`, when the category documents one (currently only
    /// `launch_repair`). A closed, machine-readable set documented at
    /// `docs/api/methods.md#launch-repair-errors` upstream.
    pub reason: Option<String>,
    /// `error.data.params`, when the reason carries one. Display names only
    /// (`launcher`, `plugin`), never identifiers, paths or URIs. A key is
    /// absent when Core has no name for it. Boxed: rarely populated, and an
    /// inline `HashMap` would make every `Result<_, ClientError>` carry its
    /// size whether or not this field is ever set.
    pub params: Option<Box<HashMap<String, String>>>,
    /// The JSON-RPC `error.code`, when Core answered with one.
    code: Option<i64>,
    /// The request never got an answer because there was no live link:
    /// not connected, or the session ended while it waited. Retrying once
    /// Core is connected again can succeed; nothing Core said applies.
    transport: bool,
}

impl ClientError {
    pub(crate) fn plain(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            category: None,
            reason: None,
            params: None,
            code: None,
            transport: false,
        }
    }

    /// A request that never reached Core, or lost its link before Core
    /// answered.
    pub(crate) fn transport(message: impl Into<String>) -> Self {
        Self {
            transport: true,
            ..Self::plain(message)
        }
    }

    /// Built from Core's own error response, so `data` (when present) rides
    /// along with the message.
    fn from_rpc(err: RpcError) -> Self {
        let data = err.data.unwrap_or_default();
        Self {
            message: err.message,
            category: data.category,
            reason: data.reason,
            params: data.params.map(Box::new),
            code: err.code,
            transport: false,
        }
    }

    /// See [`ClientError::transport`]: true when the failure is the link's,
    /// not an answer from Core.
    pub fn is_transport(&self) -> bool {
        self.transport
    }

    /// Whether Core answered that it has no such method: a Core older than
    /// the method. A reply Core sent but this client could not read is
    /// not this.
    pub fn is_method_not_found(&self) -> bool {
        self.code == Some(METHOD_NOT_FOUND)
    }

    /// Whether Core refused this because something else holds what the
    /// request needs (its `busy` category): a media database write while
    /// an index, a metadata update or an optimization pass is running.
    pub fn is_busy(&self) -> bool {
        self.category.as_deref() == Some(BUSY_CATEGORY)
    }

    /// Whether this is a `launch_repair` error: the launch stopped for
    /// something the user can act on. `reason`/`params` describe how, and
    /// `zaparoo_app::launch_repair` turns `reason` into wording.
    pub fn is_launch_repair(&self) -> bool {
        self.category.as_deref() == Some(LAUNCH_REPAIR_CATEGORY)
    }
}

impl std::fmt::Display for ClientError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for ClientError {}

type PendingMap = Arc<Mutex<HashMap<String, oneshot::Sender<Result<Value, ClientError>>>>>;

/// Removes a pending RPC when its `call()` future is canceled or times out.
/// Normal responses remove the same key first, making this drop a no-op.
struct PendingRequestGuard {
    id: String,
    pending: PendingMap,
}

impl Drop for PendingRequestGuard {
    #[allow(clippy::unwrap_used, reason = "mutex poisoning is unrecoverable")]
    fn drop(&mut self) {
        self.pending.lock().unwrap().remove(&self.id);
    }
}

fn deserialize_timed<T: DeserializeOwned>(
    method: &'static str,
    val: Value,
) -> Result<T, ClientError> {
    let started = Instant::now();
    let result = serde_json::from_value(val).map_err(|e| ClientError::plain(e.to_string()));
    debug!(
        method,
        duration_ms = started.elapsed().as_millis(),
        ok = result.is_ok(),
        "rpc deserialize",
    );
    result
}

/// Session-scoped outbound sender. `None` means no live ws session, so
/// `call()` fails fast with `not connected` instead of queueing into a
/// channel that might be drained against a later session.
type OutboundSlot = Arc<Mutex<Option<mpsc::UnboundedSender<String>>>>;

#[allow(clippy::unwrap_used, reason = "mutex poisoning is unrecoverable")]
fn teardown_session(tx_slot: &OutboundSlot, pending: &PendingMap) {
    let drained: Vec<_> = {
        // Keep session invalidation and pending-request draining in one
        // critical section. `call()` uses the same lock while registering and
        // sending, so teardown cannot miss a request from the ending session.
        let mut sender = tx_slot.lock().unwrap();
        *sender = None;
        let drained = pending.lock().unwrap().drain().collect();
        drop(sender);
        drained
    };
    for (_, response) in drained {
        let _ = response.send(Err(ClientError::transport("disconnected")));
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Notification {
    pub method: String,
    pub params: Value,
}

#[allow(clippy::unwrap_used, reason = "mutex poisoning is unrecoverable")]
fn handle_incoming(
    resp: RpcResponse,
    pending: &PendingMap,
    notifications: &broadcast::Sender<Notification>,
    levels: &watch::Sender<MediaLevels>,
) {
    if let Some(id) = resp.id {
        let sender = pending.lock().unwrap().remove(&id);
        if let Some(tx) = sender {
            let result = if let Some(err) = resp.error {
                Err(ClientError::from_rpc(err))
            } else {
                Ok(resp.result.unwrap_or(Value::Null))
            };
            let _ = tx.send(result);
        }
    } else if let Some(method) = resp.method {
        // Levels arrive about 30 times a second per playing slot. They go
        // to their own channel, read at the visualizer's own pace, so they
        // never crowd the notification stream or lag its receivers.
        if method == MEDIA_LEVELS {
            if let Some(params) = resp.params.as_ref() {
                levels.send_if_modified(|current| current.apply(params));
            }
            return;
        }
        let _ = notifications.send(Notification {
            method,
            params: resp.params.unwrap_or(Value::Null),
        });
    }
}

enum SessionEnd {
    Disconnected,
    Replaced,
    Closed,
}

/// A session owns its outbound queue; no message crosses an endpoint change.
async fn serve_session(
    socket: std::pin::Pin<Box<dyn crate::transport::Socket>>,
    transport: &Transport,
    target: &mut watch::Receiver<Option<Transport>>,
    mut outgoing: mpsc::UnboundedReceiver<String>,
    pending: &PendingMap,
    notifications: &broadcast::Sender<Notification>,
    levels: &watch::Sender<MediaLevels>,
) -> SessionEnd {
    let (mut write, mut read) = socket.split();
    loop {
        tokio::select! {
            changed = target.changed() => {
                return if changed.is_ok() { SessionEnd::Replaced } else { SessionEnd::Closed };
            }
            message = outgoing.recv() => {
                let Some(text) = message else {
                    // Host invalidation retires the sender before notifying the watch.
                    return SessionEnd::Disconnected;
                };
                tokio::select! {
                    biased;
                    changed = target.changed() => {
                        return if changed.is_ok() { SessionEnd::Replaced } else { SessionEnd::Closed };
                    }
                    result = write.send(Message::Text(text.into())) => {
                        if let Err(error) = result {
                            warn!("ws send error: {error}");
                            return SessionEnd::Disconnected;
                        }
                    }
                }
            }
            message = read.next() => {
                match message {
                    Some(Ok(Message::Text(text))) => {
                        if let Ok(response) = serde_json::from_str::<RpcResponse>(text.as_str()) {
                            let current = target.borrow();
                            if current.as_ref() == Some(transport)
                                && !target.has_changed().unwrap_or(true)
                            {
                                handle_incoming(response, pending, notifications, levels);
                            }
                        }
                    }
                    Some(Ok(Message::Close(_))) | None => {
                        debug!("ws closed");
                        return SessionEnd::Disconnected;
                    }
                    Some(Err(error)) => {
                        warn!("ws read error: {error}");
                        return SessionEnd::Disconnected;
                    }
                    _ => {}
                }
            }
        }
    }
}

/// Bookkeeping for the connection state machine. Extracted from the
/// connect loop so the transition rules can be unit-tested without
/// driving real WebSocket I/O.
#[derive(Debug, Default)]
struct ConnectionFsm {
    /// Consecutive connect failures since the last successful handshake.
    /// Resets on `on_connected`.
    failures: u32,
    /// Set on the first `Connected` and never cleared. Drives
    /// `Connecting` (first-ever attempt) vs `Reconnecting` (post-drop).
    ever_connected: bool,
    /// Latches the moment `Unreachable` is published so subsequent retry
    /// attempts stay silent until a successful connect clears it. Without
    /// this, the loop would clobber `Unreachable` with `Reconnecting` on
    /// every backoff cycle.
    unreachable_published: bool,
}

impl ConnectionFsm {
    /// Returns the state to publish before the next connect attempt, or
    /// `None` if no transition is needed (already at the right state, or
    /// `Unreachable` has latched).
    fn before_attempt(&self, current: &ConnectionState) -> Option<ConnectionState> {
        if self.unreachable_published {
            return None;
        }
        let trying = if self.ever_connected {
            ConnectionState::Reconnecting
        } else {
            ConnectionState::Connecting
        };
        if *current == trying {
            None
        } else {
            Some(trying)
        }
    }

    /// Records a successful connect and returns the state to publish.
    /// Always `Connected`; the loop should always publish this so a
    /// recovery from `Unreachable` produces a visible transition.
    fn on_connected(&mut self) -> ConnectionState {
        self.failures = 0;
        self.ever_connected = true;
        self.unreachable_published = false;
        ConnectionState::Connected
    }

    /// Records a failed connect attempt and returns the state to publish,
    /// or `None` if the failure shouldn't change the published state
    /// (below threshold, already `Unreachable`, or still inside the
    /// cold-boot window before the first successful connect).
    ///
    /// `boot_window` is true while we have never connected and the
    /// process is younger than [`BOOT_WINDOW`]. During that period
    /// connect failures are expected (Core is starting), so they don't
    /// increment the failure counter or escalate to `Unreachable`.
    fn on_attempt_failed(&mut self, err: String, boot_window: bool) -> Option<ConnectionState> {
        if boot_window {
            return None;
        }
        self.failures = self.failures.saturating_add(1);
        if self.failures >= RETRY_ERROR_THRESHOLD && !self.unreachable_published {
            self.unreachable_published = true;
            Some(ConnectionState::Unreachable(err))
        } else {
            None
        }
    }

    fn current_failures(&self) -> u32 {
        self.failures
    }

    fn ever_connected(&self) -> bool {
        self.ever_connected
    }
}

#[derive(Clone, Debug)]
pub struct Client {
    tx: OutboundSlot,
    pending: PendingMap,
    notifications: broadcast::Sender<Notification>,
    /// The latest `media.levels` of each slot, kept off `notifications`.
    levels: Arc<watch::Sender<MediaLevels>>,
    pub connection: Arc<watch::Sender<ConnectionState>>,
    transport: watch::Sender<Option<Transport>>,
}

impl Client {
    pub fn new(endpoint: String, runtime: &tokio::runtime::Handle) -> Arc<Self> {
        Self::with_transport(Transport::tcp(endpoint, None), runtime)
    }

    pub fn with_transport(transport: Transport, runtime: &tokio::runtime::Handle) -> Arc<Self> {
        Self::with_optional_transport(Some(transport), runtime)
    }

    /// Wait for a host-owned endpoint rather than probing a desktop default.
    pub fn waiting(runtime: &tokio::runtime::Handle) -> Arc<Self> {
        Self::with_optional_transport(None, runtime)
    }

    #[allow(
        clippy::too_many_lines,
        reason = "one connection task that owns every channel a session feeds"
    )]
    fn with_optional_transport(
        transport: Option<Transport>,
        runtime: &tokio::runtime::Handle,
    ) -> Arc<Self> {
        let (transport_tx, mut transport_rx) = watch::channel(transport);
        let (connection_tx, _) = watch::channel(ConnectionState::Disconnected);
        let pending: PendingMap = Arc::new(Mutex::new(HashMap::new()));
        let pending_clone = pending.clone();
        let connection_arc = Arc::new(connection_tx);
        let connection_clone = connection_arc.clone();
        let tx_slot: OutboundSlot = Arc::new(Mutex::new(None));
        let tx_slot_clone = tx_slot.clone();
        let (notification_tx, _) = broadcast::channel(64);
        let notification_tx_clone = notification_tx.clone();
        let levels = Arc::new(watch::channel(MediaLevels::default()).0);
        let levels_clone = levels.clone();

        let client = Arc::new(Self {
            tx: tx_slot,
            pending,
            notifications: notification_tx,
            levels,
            connection: connection_arc,
            transport: transport_tx,
        });

        runtime.spawn(async move {
            let mut fsm = ConnectionFsm::default();
            let process_start = Instant::now();
            let mut slot = RetrySlot::default();

            loop {
                let target = { transport_rx.borrow_and_update().clone() };
                let Some(transport) = target else {
                    if fsm.ever_connected() {
                        connection_clone.send_replace(ConnectionState::Reconnecting);
                    }
                    if transport_rx.changed().await.is_err() {
                        return;
                    }
                    continue;
                };
                // Cold-boot fast-retry window: while we have never
                // connected and the process is young, Core is probably
                // still starting up. Retry tightly so we pick up Core's
                // HTTP bind within ~250 ms instead of waiting up to
                // 16 s for the next exponential slot.
                let boot_window = !fsm.ever_connected() && process_start.elapsed() < BOOT_WINDOW;

                // Bind the borrow to a local so it's dropped before
                // `send_replace` — temporaries in the scrutinee of an
                // `if let` outlive the body, so inlining the borrow
                // here would hold a read lock across `send_replace`'s
                // write lock and deadlock the connection task.
                let next = {
                    let current = connection_clone.borrow();
                    fsm.before_attempt(&current)
                };
                if let Some(next) = next {
                    connection_clone.send_replace(next);
                }

                // tungstenite's default 16 MiB frame / 64 MiB message
                // caps exist to "prevent memory eating by a malicious
                // user". The frontend connects to exactly one trusted
                // Core on the LAN, so that threat model doesn't apply —
                // and a legitimate bulk `media.image` response can
                // exceed 16 MiB, which kills the session and cascades
                // every in-flight watcher into "disconnected". Disable
                // both incoming caps; outbound traffic is small JSON
                // requests that never approach the limits.
                let ws_config = WebSocketConfig::default()
                    .max_message_size(None)
                    .max_frame_size(None);
                let connected = tokio::select! {
                    biased;
                    changed = transport_rx.changed() => {
                        if changed.is_err() { return; }
                        slot = RetrySlot::default();
                        continue;
                    }
                    result = transport.connect(ws_config) => result,
                };
                let slot_over = match connected {
                    Ok(ws_stream) => {
                        info!(?transport, "connected to core");

                        // Fresh outbound channel per session — see the
                        // OutboundSlot doc comment for why this isn't
                        // shared across reconnects.
                        let (msg_tx, msg_rx) = mpsc::unbounded_channel::<String>();
                        {
                            // Fence endpoint replacement against installing a session
                            // whose handshake completed just as its credential expired.
                            let current = transport_rx.borrow();
                            if current.as_ref() != Some(&transport)
                                || transport_rx.has_changed().unwrap_or(true)
                            {
                                slot = RetrySlot::default();
                                continue;
                            }
                            #[allow(
                                clippy::unwrap_used,
                                reason = "mutex poisoning is unrecoverable"
                            )]
                            {
                                *tx_slot_clone.lock().unwrap() = Some(msg_tx);
                            }
                            connection_clone.send_replace(fsm.on_connected());
                        }

                        slot = RetrySlot::default();
                        let ended = serve_session(
                            ws_stream,
                            &transport,
                            &mut transport_rx,
                            msg_rx,
                            &pending_clone,
                            &notification_tx_clone,
                            &levels_clone,
                        )
                        .await;
                        teardown_session(&tx_slot_clone, &pending_clone);
                        // A subscription ends with its connection.
                        levels_clone.send_replace(MediaLevels::default());
                        match ended {
                            SessionEnd::Replaced => continue,
                            SessionEnd::Closed => return,
                            SessionEnd::Disconnected => true,
                        }
                    }
                    Err(e) => {
                        let counts = slot.over(Instant::now());
                        if let Some(next) =
                            fsm.on_attempt_failed(e.to_string(), boot_window || !counts)
                        {
                            connection_clone.send_replace(next);
                        }
                        debug!(
                            "ws connect failed (attempt {}, boot_window={boot_window}): {e}",
                            fsm.current_failures()
                        );
                        counts
                    }
                };
                let now = Instant::now();
                if slot_over {
                    slot.start(now, backoff_delay(fsm.current_failures(), boot_window));
                }
                tokio::select! {
                    biased;
                    changed = transport_rx.changed() => {
                        if changed.is_err() { return; }
                        slot = RetrySlot::default();
                    }
                    () = tokio::time::sleep(slot.wait(now, transport.is_local())) => {}
                }
            }
        });

        client
    }

    /// Invalidates queued/in-flight work before publishing replacement credentials.
    /// Identical updates are idempotent; None retires the session until readiness.
    pub fn set_transport(&self, transport: Option<Transport>) {
        self.transport.send_if_modified(|current| {
            if *current == transport {
                return false;
            }
            teardown_session(&self.tx, &self.pending);
            self.levels.send_replace(MediaLevels::default());
            self.connection.send_if_modified(|state| {
                if matches!(state, ConnectionState::Connected) {
                    *state = ConnectionState::Reconnecting;
                    true
                } else {
                    false
                }
            });
            *current = transport;
            true
        });
    }

    /// The transport this client connects with, for a second connection
    /// to the same Core.
    pub fn current_transport(&self) -> Option<Transport> {
        self.transport.borrow().clone()
    }

    pub fn is_local(&self) -> bool {
        self.transport
            .borrow()
            .as_ref()
            .is_some_and(Transport::is_local)
    }

    pub fn subscribe_notifications(&self) -> broadcast::Receiver<Notification> {
        self.notifications.subscribe()
    }

    /// The latest `media.levels` of each slot. Core sends them only to a
    /// connection that asked (`media_levels_subscribe`); they reset to
    /// silence when the connection ends.
    pub fn subscribe_levels(&self) -> watch::Receiver<MediaLevels> {
        self.levels.subscribe()
    }

    async fn call<P: Serialize>(&self, method: &str, params: &P) -> Result<Value, ClientError> {
        self.call_within(method, params, request_deadline(method))
            .await
    }

    /// `call` with the wait for Core's answer bounded by `deadline`, or
    /// unbounded when it is None.
    async fn call_within<P: Serialize>(
        &self,
        method: &str,
        params: &P,
        deadline: Option<Duration>,
    ) -> Result<Value, ClientError> {
        let id = Uuid::new_v4().to_string();
        let req = RpcRequest {
            jsonrpc: "2.0",
            method,
            params,
            id: id.clone(),
        };
        let text = serde_json::to_string(&req).map_err(|e| ClientError::plain(e.to_string()))?;
        let started = Instant::now();

        let (resp_tx, resp_rx) = oneshot::channel();
        #[allow(clippy::unwrap_used, reason = "mutex poisoning is unrecoverable")]
        let send_result = {
            // Register and send while holding the session lock also used by
            // teardown. This makes the sender snapshot and pending entry one
            // session-scoped operation: teardown either runs before all three
            // steps or drains the newly registered request afterward.
            let sender = self.tx.lock().unwrap();
            let sender = sender
                .as_ref()
                .ok_or_else(|| ClientError::transport("not connected"))?;
            self.pending.lock().unwrap().insert(id.clone(), resp_tx);
            sender.send(text)
        };
        let _pending_guard = PendingRequestGuard {
            id: id.clone(),
            pending: self.pending.clone(),
        };

        if send_result.is_err() {
            // Receiver dropped unexpectedly while the session still owned its
            // sender. Clean up the pending entry so it doesn't leak.
            #[allow(clippy::unwrap_used, reason = "mutex poisoning is unrecoverable")]
            {
                self.pending.lock().unwrap().remove(&id);
            }
            debug!(
                method,
                request_id = %id,
                duration_ms = started.elapsed().as_millis(),
                error = "not connected",
                "rpc round trip",
            );
            return Err(ClientError::transport("not connected"));
        }

        let answer = match deadline {
            None => resp_rx.await,
            Some(deadline) => {
                let Ok(answer) = tokio::time::timeout(deadline, resp_rx).await else {
                    // `_pending_guard` drops the entry, so a late answer
                    // finds nobody waiting.
                    warn!(method, request_id = %id, "rpc timed out");
                    return Err(ClientError::transport("request timed out"));
                };
                answer
            }
        };
        let result = answer.map_err(|_| ClientError::transport("channel closed"))?;
        match result {
            Ok(val) => {
                if let Some(payload_bytes) = debug_payload_bytes(&val) {
                    debug!(
                        method,
                        request_id = %id,
                        duration_ms = started.elapsed().as_millis(),
                        payload_bytes,
                        "rpc round trip",
                    );
                }
                Ok(val)
            }
            Err(e) => {
                debug!(
                    method,
                    request_id = %id,
                    duration_ms = started.elapsed().as_millis(),
                    error = %e.message,
                    "rpc round trip",
                );
                Err(e)
            }
        }
    }

    pub async fn systems(&self, params: SystemsParams) -> Result<SystemsResult, ClientError> {
        let val = self.call("systems", &params).await?;
        serde_json::from_value(val).map_err(|e| ClientError::plain(e.to_string()))
    }

    pub async fn readers(&self) -> Result<ReadersResult, ClientError> {
        #[derive(Serialize)]
        struct P {}
        let val = self.call("readers", &P {}).await?;
        serde_json::from_value(val).map_err(|e| ClientError::plain(e.to_string()))
    }

    pub async fn health(&self) -> Result<HealthResult, ClientError> {
        #[derive(Serialize)]
        struct P {}
        let val = self.call("health", &P {}).await?;
        serde_json::from_value(val).map_err(|e| ClientError::plain(e.to_string()))
    }

    pub async fn tokens(&self) -> Result<TokensResult, ClientError> {
        #[derive(Serialize)]
        struct P {}
        let val = self.call("tokens", &P {}).await?;
        serde_json::from_value(val).map_err(|e| ClientError::plain(e.to_string()))
    }

    pub async fn tokens_history(&self) -> Result<TokensHistoryResult, ClientError> {
        #[derive(Serialize)]
        struct P {}
        let val = self.call("tokens.history", &P {}).await?;
        serde_json::from_value(val).map_err(|e| ClientError::plain(e.to_string()))
    }

    pub async fn settings(&self) -> Result<SettingsResult, ClientError> {
        #[derive(Serialize)]
        struct P {}
        let val = self.call("settings", &P {}).await?;
        serde_json::from_value(val).map_err(|e| ClientError::plain(e.to_string()))
    }

    pub async fn settings_update(&self, params: UpdateSettingsParams) -> Result<(), ClientError> {
        self.call("settings.update", &params).await?;
        Ok(())
    }

    /// Whether Core holds an Online credential for `url`. Local only; the
    /// token is never validated or returned.
    pub async fn settings_auth_status(&self, url: &str) -> Result<AuthStatusResult, ClientError> {
        #[derive(Serialize)]
        struct P<'a> {
            url: &'a str,
        }
        let val = self.call("settings.auth.status", &P { url }).await?;
        serde_json::from_value(val).map_err(|e| ClientError::plain(e.to_string()))
    }

    /// Start linking this device to an Online account. Core answers the code
    /// and URL to show, then waits for approval in the background.
    pub async fn settings_auth_link(&self) -> Result<AuthLinkStatus, ClientError> {
        #[derive(Serialize)]
        struct P {}
        let val = self.call("settings.auth.link", &P {}).await?;
        serde_json::from_value(val).map_err(|e| ClientError::plain(e.to_string()))
    }

    pub async fn settings_auth_link_status(&self) -> Result<AuthLinkStatus, ClientError> {
        #[derive(Serialize)]
        struct P {}
        let val = self.call("settings.auth.link.status", &P {}).await?;
        serde_json::from_value(val).map_err(|e| ClientError::plain(e.to_string()))
    }

    /// Cancel the pending link. Core errors when none is pending, which the
    /// caller may ignore.
    pub async fn settings_auth_link_cancel(&self) -> Result<(), ClientError> {
        #[derive(Serialize)]
        struct P {}
        self.call("settings.auth.link.cancel", &P {}).await?;
        Ok(())
    }

    /// Remove this device's Online account credentials.
    pub async fn settings_auth_unlink(&self) -> Result<(), ClientError> {
        #[derive(Serialize)]
        struct P {}
        self.call("settings.auth.unlink", &P {}).await?;
        Ok(())
    }

    /// The Online account link and the features Online last reported for
    /// it. Core before the method existed answers method-not-found.
    pub async fn online_status(&self) -> Result<OnlineStatusResult, ClientError> {
        #[derive(Serialize)]
        struct P {}
        let val = self.call("online.status", &P {}).await?;
        serde_json::from_value(val).map_err(|e| ClientError::plain(e.to_string()))
    }

    pub async fn settings_backup_status(&self) -> Result<BackupStatusResponse, ClientError> {
        #[derive(Serialize)]
        struct P {}
        let val = self.call("settings.backup.status", &P {}).await?;
        serde_json::from_value(val).map_err(|e| ClientError::plain(e.to_string()))
    }

    /// This device's local backup ZIPs, metadata only.
    pub async fn settings_backup_list(&self) -> Result<Vec<LocalBackupListItem>, ClientError> {
        #[derive(Serialize)]
        struct P {}
        let val = self.call("settings.backup.list", &P {}).await?;
        // A list with nothing in it may come back as null.
        if val.is_null() {
            return Ok(Vec::new());
        }
        serde_json::from_value(val).map_err(|e| ClientError::plain(e.to_string()))
    }

    /// One local backup's manifest, read without hashing its payloads.
    pub async fn settings_backup_inspect(&self, name: &str) -> Result<LocalBackup, ClientError> {
        #[derive(Serialize)]
        struct P<'a> {
            name: &'a str,
        }
        let val = self.call("settings.backup.inspect", &P { name }).await?;
        serde_json::from_value(val).map_err(|e| ClientError::plain(e.to_string()))
    }

    /// Delete one local backup ZIP.
    pub async fn settings_backup_delete(&self, name: &str) -> Result<(), ClientError> {
        #[derive(Serialize)]
        struct P<'a> {
            name: &'a str,
        }
        self.call("settings.backup.delete", &P { name }).await?;
        Ok(())
    }

    /// Back up this device to the cloud now, outside its schedule.
    pub async fn settings_backup_remote_run(&self) -> Result<BackupRemoteRunResult, ClientError> {
        #[derive(Serialize)]
        struct P {}
        let val = self.call("settings.backup.remote.run", &P {}).await?;
        serde_json::from_value(val).map_err(|e| ClientError::plain(e.to_string()))
    }

    pub async fn settings_backup_remote_list(&self) -> Result<BackupRemoteListResult, ClientError> {
        #[derive(Serialize)]
        struct P {}
        let val = self.call("settings.backup.remote.list", &P {}).await?;
        serde_json::from_value(val).map_err(|e| ClientError::plain(e.to_string()))
    }

    /// Restore this device from a cloud snapshot. Core restarts to finish
    /// applying it once this answers.
    pub async fn settings_backup_remote_restore(
        &self,
        id: &str,
    ) -> Result<BackupRemoteRestoreResult, ClientError> {
        #[derive(Serialize)]
        struct P<'a> {
            id: &'a str,
        }
        let val = self
            .call("settings.backup.remote.restore", &P { id })
            .await?;
        serde_json::from_value(val).map_err(|e| ClientError::plain(e.to_string()))
    }

    /// The remote-control poller's current status and recent activity, for
    /// the Online settings page. Local clients only.
    pub async fn remote_activity(&self) -> Result<RemoteActivityResult, ClientError> {
        #[derive(Serialize)]
        struct P {}
        let val = self.call("remote.activity", &P {}).await?;
        serde_json::from_value(val).map_err(|e| ClientError::plain(e.to_string()))
    }

    pub async fn settings_logs_download(&self) -> Result<LogDownloadResult, ClientError> {
        #[derive(Serialize)]
        struct P {}
        let val = self.call("settings.logs.download", &P {}).await?;
        serde_json::from_value(val).map_err(|e| ClientError::plain(e.to_string()))
    }

    /// Start pairing a device. Core only accepts this from a local
    /// client, and answers the PIN to read out plus the deadline it stops
    /// working at. It can refuse, for instance when the paired-client cap
    /// is already reached.
    ///
    /// `role` is `"admin"` or `"member"`; `None` leaves it to Core, which
    /// pairs the first device as an admin and any later one as a member.
    pub async fn clients_pair_start(
        &self,
        role: Option<&str>,
    ) -> Result<PairStartResult, ClientError> {
        #[derive(Serialize)]
        struct P<'a> {
            #[serde(skip_serializing_if = "Option::is_none")]
            role: Option<&'a str>,
        }
        let val = self.call("clients.pair.start", &P { role }).await?;
        serde_json::from_value(val).map_err(|e| ClientError::plain(e.to_string()))
    }

    /// Drop the pending pairing. Core accepts this whether or not one is
    /// still open, so it is safe on every exit path.
    pub async fn clients_pair_cancel(&self) -> Result<(), ClientError> {
        #[derive(Serialize)]
        struct P {}
        self.call("clients.pair.cancel", &P {}).await?;
        Ok(())
    }

    /// The device Core runs on (`device.status`). Ask once per connect;
    /// later changes arrive as `device.changed`.
    pub async fn device_status(&self) -> Result<DeviceStatus, ClientError> {
        let val = self.call("device.status", &serde_json::json!({})).await?;
        deserialize_timed("device.status", val)
    }

    /// Who the device Core runs on is (`device.endpoints`). Core answers
    /// localhost and authenticated clients only.
    pub async fn device_endpoints(&self) -> Result<DeviceEndpoints, ClientError> {
        let val = self
            .call("device.endpoints", &serde_json::json!({}))
            .await?;
        deserialize_timed("device.endpoints", val)
    }

    /// Change the device's power state: `method` is one of the
    /// `device::ACTION_POWER_*` methods. Core answers once it has accepted,
    /// before the device goes down, and refuses with `busy` while a backup
    /// or restore runs.
    pub async fn device_power(&self, method: &'static str) -> Result<(), ClientError> {
        self.call(method, &serde_json::json!({})).await?;
        Ok(())
    }

    /// Paired Bluetooth devices and those the last scan found
    /// (`device.bluetooth.devices`).
    pub async fn bluetooth_devices(&self) -> Result<BluetoothState, ClientError> {
        let val = self
            .call("device.bluetooth.devices", &serde_json::json!({}))
            .await?;
        deserialize_timed("device.bluetooth.devices", val)
    }

    /// Start looking for Bluetooth devices (`device.bluetooth.scan.start`).
    /// Core stops on its own after the timeout.
    pub async fn bluetooth_scan_start(
        &self,
        params: BluetoothScanParams,
    ) -> Result<BluetoothState, ClientError> {
        let val = self.call("device.bluetooth.scan.start", &params).await?;
        deserialize_timed("device.bluetooth.scan.start", val)
    }

    pub async fn bluetooth_scan_stop(&self) -> Result<BluetoothState, ClientError> {
        let val = self
            .call("device.bluetooth.scan.stop", &serde_json::json!({}))
            .await?;
        deserialize_timed("device.bluetooth.scan.stop", val)
    }

    /// Start pairing a device (`device.bluetooth.pair`). Core answers at
    /// once with the attempt underway; `device.bluetooth.changed` carries
    /// the outcome.
    pub async fn bluetooth_pair(&self, id: &str) -> Result<BluetoothState, ClientError> {
        let params = BluetoothDeviceParams { id: id.to_string() };
        let val = self.call("device.bluetooth.pair", &params).await?;
        deserialize_timed("device.bluetooth.pair", val)
    }

    /// Remove a paired device (`device.bluetooth.forget`).
    pub async fn bluetooth_forget(&self, id: &str) -> Result<BluetoothState, ClientError> {
        let params = BluetoothDeviceParams { id: id.to_string() };
        let val = self.call("device.bluetooth.forget", &params).await?;
        deserialize_timed("device.bluetooth.forget", val)
    }

    pub async fn launchers(&self) -> Result<LaunchersResult, ClientError> {
        #[derive(Serialize)]
        struct P {}
        let val = self.call("launchers", &P {}).await?;
        serde_json::from_value(val).map_err(|e| ClientError::plain(e.to_string()))
    }

    /// Ask Core to re-evaluate which launchers are installed.
    pub async fn launchers_refresh(&self) -> Result<(), ClientError> {
        #[derive(Serialize)]
        struct P {}
        self.call("launchers.refresh", &P {}).await?;
        Ok(())
    }

    pub async fn media_search(
        &self,
        params: MediaSearchParams,
    ) -> Result<MediaSearchResult, ClientError> {
        let val = self.call("media.search", &params).await?;
        deserialize_timed("media.search", val)
    }

    /// Other versions of one media item's game: regions, revisions and
    /// releases under another name, the item itself marked `current`.
    pub async fn media_versions(
        &self,
        params: MediaVersionsParams,
    ) -> Result<MediaVersionsResult, ClientError> {
        let val = self.call("media.versions", &params).await?;
        deserialize_timed("media.versions", val)
    }

    /// Games like one media item, best first (`media.similar`).
    pub async fn media_similar(
        &self,
        params: MediaSimilarParams,
    ) -> Result<MediaSimilarResult, ClientError> {
        let val = self.call("media.similar", &params).await?;
        deserialize_timed("media.similar", val)
    }

    /// What the active profile may want to play next
    /// (`media.recommended`).
    pub async fn media_recommended(
        &self,
        params: MediaRecommendedParams,
    ) -> Result<MediaRecommendedResult, ClientError> {
        let val = self.call("media.recommended", &params).await?;
        deserialize_timed("media.recommended", val)
    }

    pub async fn media_browse(
        &self,
        params: MediaBrowseParams,
    ) -> Result<MediaBrowseResult, ClientError> {
        debug!(
            path = %params.path,
            systems = ?params.systems,
            max_results = ?params.max_results,
            cursor_set = params.cursor.is_some(),
            letter = ?params.letter,
            sort = ?params.sort,
            root_view = ?params.root_view,
            "media.browse request",
        );
        let val = self.call("media.browse", &params).await?;
        let entries_len = val
            .get("entries")
            .and_then(Value::as_array)
            .map_or(0, Vec::len);
        let total_files = val.get("totalFiles").and_then(Value::as_u64).unwrap_or(0);
        debug!(entries_len, total_files, "media.browse response");
        deserialize_timed("media.browse", val)
    }

    pub async fn media_browse_index(
        &self,
        params: MediaBrowseIndexParams,
    ) -> Result<MediaBrowseIndexResult, ClientError> {
        debug!(
            path = %params.path,
            systems = ?params.systems,
            sort = ?params.sort,
            "media.browse.index request",
        );
        let val = self.call("media.browse.index", &params).await?;
        deserialize_timed("media.browse.index", val)
    }

    /// Fetches a single best-match cover image for the given media row.
    /// Identified by `mediaId` when available, otherwise `(system,
    /// path)` where `path` is the canonical indexed media path returned
    /// by `media.search` or `media.browse`. Returns the `media.image`
    /// payload: actual delivery mode, content type, file extension (when
    /// derivable), inline base64 bytes or an opaque local thumbnail path,
    /// and the resolved property type tag.
    pub async fn media_image(
        &self,
        params: MediaImageParams,
    ) -> Result<MediaImageResult, ClientError> {
        let val = self.call("media.image", &params).await?;
        serde_json::from_value(val).map_err(|e| ClientError::plain(e.to_string()))
    }

    /// Fetches one chunk of an allowlisted file-backed asset (`media.asset`),
    /// today only a game's PDF manual. Start at offset zero, then follow
    /// `next_offset` with the same `etag` until `complete`.
    pub async fn media_asset(
        &self,
        params: MediaAssetParams,
    ) -> Result<MediaAssetResult, ClientError> {
        let val = self.call("media.asset", &params).await?;
        serde_json::from_value(val).map_err(|e| ClientError::plain(e.to_string()))
    }

    /// Fetches the full metadata graph for a single media row —
    /// ROM-level + title-level tags and scraped properties. Identified
    /// by `mediaId` when available, otherwise `(system, path)` with the
    /// canonical indexed media path from `media.search`/`media.browse`.
    /// Property values
    /// surface their MIME type and extension when binary-backed, so
    /// callers can render or cache them without sniffing.
    pub async fn media_meta(
        &self,
        params: MediaMetaParams,
    ) -> Result<MediaMetaResult, ClientError> {
        let val = self.call("media.meta", &params).await?;
        deserialize_timed("media.meta", val)
    }

    /// Resolves a game name within one system to its indexed media row
    /// (`media.lookup`). `matched` is `None` when Core finds no title or is
    /// not confident enough in one.
    pub async fn media_lookup(
        &self,
        params: MediaLookupParams,
    ) -> Result<MediaLookupResult, ClientError> {
        let val = self.call("media.lookup", &params).await?;
        deserialize_timed("media.lookup", val)
    }

    /// Changes a game's launcher override or the details the user sets by
    /// hand, then returns the updated metadata (the `media_meta` shape).
    /// Core checks every value and refuses the whole patch for a bad one.
    /// It sends no notification: other clients read the game again.
    pub async fn media_meta_update(
        &self,
        params: MediaMetaUpdateParams,
    ) -> Result<MediaMetaResult, ClientError> {
        let val = self.call("media.meta.update", &params).await?;
        deserialize_timed("media.meta.update", val)
    }

    /// The most played games, ranked by total play time
    /// (`media.history.top`).
    pub async fn media_history_top(
        &self,
        params: MediaHistoryTopParams,
    ) -> Result<MediaHistoryTopResult, ClientError> {
        let val = self.call("media.history.top", &params).await?;
        deserialize_timed("media.history.top", val)
    }

    /// Random indexed media with artwork of the requested types
    /// (`media.artwork.random`). Nothing launches; fetch each image with
    /// `media.image` by system and path.
    pub async fn media_artwork_random(
        &self,
        params: MediaArtworkRandomParams,
    ) -> Result<MediaArtworkRandomResult, ClientError> {
        let val = self.call("media.artwork.random", &params).await?;
        deserialize_timed("media.artwork.random", val)
    }

    pub async fn media_history(
        &self,
        params: MediaHistoryParams,
    ) -> Result<MediaHistoryResult, ClientError> {
        debug!(
            limit = ?params.limit,
            systems = ?params.systems,
            cursor_set = params.cursor.is_some(),
            "media.history request",
        );
        let val = self.call("media.history", &params).await?;
        let entries_len = val
            .get("entries")
            .and_then(Value::as_array)
            .map_or(0, Vec::len);
        debug!(entries_len, "media.history response");
        deserialize_timed("media.history", val)
    }

    /// Fetches the latest play-history row without media DB enrichment.
    pub async fn media_history_latest(&self) -> Result<MediaHistoryLatestResult, ClientError> {
        let val = self
            .call("media.history.latest", &serde_json::json!({}))
            .await?;
        serde_json::from_value(val).map_err(|e| ClientError::plain(e.to_string()))
    }

    /// Lists the tags available for browse filtering (`media.tags`),
    /// scoped to `params.systems` or every system when empty. Core caps
    /// long-tail types at 100 entries each.
    pub async fn media_tags(
        &self,
        params: MediaTagsParams,
    ) -> Result<MediaTagsResult, ClientError> {
        let val = self.call("media.tags", &params).await?;
        deserialize_timed("media.tags", val)
    }

    /// Lists every deck without its items (`decks`), most recently changed
    /// first. Naming a game (`system` and `path`) also says which decks
    /// hold it.
    pub async fn decks(&self, params: DecksParams) -> Result<DecksResult, ClientError> {
        let val = self.call("decks", &params).await?;
        deserialize_timed("decks", val)
    }

    /// One deck with its items (`decks.get`).
    pub async fn deck_get(&self, deck_id: &str) -> Result<Deck, ClientError> {
        let params = DeckIdParams {
            deck_id: deck_id.to_owned(),
        };
        let val = self.call("decks.get", &params).await?;
        deserialize_timed("decks.get", val)
    }

    /// Creates a deck (`decks.new`); returns it with its items.
    pub async fn deck_new(&self, params: DeckNewParams) -> Result<Deck, ClientError> {
        let val = self.call("decks.new", &params).await?;
        deserialize_timed("decks.new", val)
    }

    /// Renames, reorders, adds to, removes from or sets the cover of a deck
    /// (`decks.update`); returns it with its items.
    pub async fn deck_update(&self, params: DeckUpdateParams) -> Result<Deck, ClientError> {
        let val = self.call("decks.update", &params).await?;
        deserialize_timed("decks.update", val)
    }

    /// Deletes a deck (`decks.delete`).
    pub async fn deck_delete(&self, deck_id: &str) -> Result<(), ClientError> {
        let params = DeckIdParams {
            deck_id: deck_id.to_owned(),
        };
        self.call("decks.delete", &params).await?;
        Ok(())
    }

    /// A deck's cover, or a card item's art (`decks.image`). Same result as
    /// `media.image`.
    pub async fn deck_image(
        &self,
        params: DeckImageParams,
    ) -> Result<MediaImageResult, ClientError> {
        let val = self.call("decks.image", &params).await?;
        serde_json::from_value(val).map_err(|e| ClientError::plain(e.to_string()))
    }

    /// Lists the roots Core browses for a purpose (`files.browse` without
    /// `root`), or one page of a folder under a root. Core v2.24.0 and later.
    pub async fn files_browse(
        &self,
        params: crate::files_types::FilesBrowseParams,
    ) -> Result<crate::files_types::FilesBrowseResult, ClientError> {
        let val = self.call("files.browse", &params).await?;
        serde_json::from_value(val).map_err(|e| ClientError::plain(e.to_string()))
    }

    /// One image `files.browse` listed, in the `media.image` shape.
    pub async fn files_image(
        &self,
        params: crate::files_types::FilesImageParams,
    ) -> Result<MediaImageResult, ClientError> {
        let val = self.call("files.image", &params).await?;
        serde_json::from_value(val).map_err(|e| ClientError::plain(e.to_string()))
    }

    /// Core's current UI events (`ui`). Ask after every connect; later
    /// changes arrive as `ui.changed`.
    pub async fn ui(&self) -> Result<UiState, ClientError> {
        let val = self.call("ui", &serde_json::json!({})).await?;
        deserialize_timed("ui", val)
    }

    /// Answers a UI event (`ui.respond`). The first answer from any client
    /// wins; a late one is a client error.
    pub async fn ui_respond(&self, params: UiRespondParams) -> Result<(), ClientError> {
        self.call("ui.respond", &params).await?;
        Ok(())
    }

    /// Tells Core an event is on screen (`ui.shown`): its time to answer
    /// restarts from now, and a press no longer cancels what it waits on.
    pub async fn ui_shown(&self, id: &str) -> Result<(), ClientError> {
        self.call("ui.shown", &serde_json::json!({ "id": id }))
            .await?;
        Ok(())
    }

    /// Adds or removes mutable user tags for one indexed media item.
    pub async fn media_tags_update(
        &self,
        params: MediaTagsUpdateParams,
    ) -> Result<MediaTagsUpdateResult, ClientError> {
        let val = self.call("media.tags.update", &params).await?;
        serde_json::from_value(val).map_err(|e| ClientError::plain(e.to_string()))
    }

    /// Snapshot of Core's media state — database build status plus the
    /// active-media list. The frontend uses the `database` block to seed
    /// the status pill / first-run gate; later notifications
    /// (`media.indexing`) supersede the seed.
    pub async fn media(&self) -> Result<MediaResult, ClientError> {
        #[derive(Serialize)]
        struct P {}
        let val = self.call("media", &P {}).await?;
        serde_json::from_value(val).map_err(|e| ClientError::plain(e.to_string()))
    }

    /// One slot's active media (`media.active`), `None` when the slot is
    /// idle.
    pub async fn media_active(&self, slot: &str) -> Result<Option<ActiveMediaInfo>, ClientError> {
        let val = self
            .call(
                "media.active",
                &MediaActiveParams {
                    slot: slot.to_string(),
                },
            )
            .await?;
        serde_json::from_value(val).map_err(|e| ClientError::plain(e.to_string()))
    }

    /// A launcher control on one slot's media (`media.control`): pause,
    /// resume, stop, or a relative seek.
    pub async fn media_control(&self, params: MediaControlParams) -> Result<(), ClientError> {
        self.call("media.control", &params).await?;
        Ok(())
    }

    /// Turn the `media.levels` push on or off for this connection
    /// (`media.levels.subscribe`). A Core without it answers method not
    /// found (`ClientError::is_method_not_found`).
    pub async fn media_levels_subscribe(&self, enabled: bool) -> Result<(), ClientError> {
        self.call(
            "media.levels.subscribe",
            &MediaLevelsSubscribeParams { enabled },
        )
        .await?;
        Ok(())
    }

    /// Shuffle an open playlist or change its repeat mode
    /// (`playlists.update`). The new state arrives as `playlists.changed`.
    pub async fn playlists_update(&self, params: PlaylistsUpdateParams) -> Result<(), ClientError> {
        self.call("playlists.update", &params).await?;
        Ok(())
    }

    /// The playing track's cover art on one slot (`media.active.image`).
    pub async fn media_active_image(
        &self,
        params: MediaActiveImageParams,
    ) -> Result<MediaImageResult, ClientError> {
        let val = self.call("media.active.image", &params).await?;
        serde_json::from_value(val).map_err(|e| ClientError::plain(e.to_string()))
    }

    /// Triggers a (re)build of Core's media database. With an empty
    /// `params`, the build runs across every configured system. Core
    /// emits `media.indexing` notifications during the run.
    pub async fn media_generate(&self, params: MediaIndexParams) -> Result<(), ClientError> {
        self.call("media.generate", &params).await?;
        Ok(())
    }

    /// Cancels an in-flight `media.generate`. Core's response is null on
    /// success and an error if no build is running, which surfaces
    /// through `ClientError`.
    pub async fn media_generate_cancel(&self) -> Result<(), ClientError> {
        #[derive(Serialize)]
        struct P {}
        self.call("media.generate.cancel", &P {}).await?;
        Ok(())
    }

    /// Runs a scraper across (a subset of) Core's media database.
    /// `scraper_id` is required server-side — pick one from `scrapers()`.
    /// Core emits `media.scraping` notifications during the run.
    pub async fn media_scrape(&self, params: MediaScrapeParams) -> Result<(), ClientError> {
        self.call("media.scrape", &params).await?;
        Ok(())
    }

    /// Cancels an in-flight `media.scrape` and what waits behind it. As
    /// with the indexer, Core returns an error when no scraper is running.
    pub async fn media_scrape_cancel(&self) -> Result<(), ClientError> {
        #[derive(Serialize)]
        struct P {}
        self.call("media.scrape.cancel", &P {}).await?;
        Ok(())
    }

    /// Cancels one scraper's running and waiting runs and leaves the rest.
    /// An older Core cancels everything.
    pub async fn media_scrape_cancel_one(&self, scraper_id: &str) -> Result<(), ClientError> {
        #[derive(Serialize)]
        #[serde(rename_all = "camelCase")]
        struct P<'a> {
            scraper_id: &'a str,
        }
        self.call("media.scrape.cancel", &P { scraper_id }).await?;
        Ok(())
    }

    /// Whether Core holds a login for a scraper that needs an account.
    pub async fn settings_auth_provider(
        &self,
        provider: &str,
    ) -> Result<AuthStatusResult, ClientError> {
        #[derive(Serialize)]
        struct P<'a> {
            provider: &'a str,
        }
        let val = self.call("settings.auth.status", &P { provider }).await?;
        serde_json::from_value(val).map_err(|e| ClientError::plain(e.to_string()))
    }

    /// Check a login with its service and have Core keep it. Core saves
    /// nothing the service refuses.
    pub async fn settings_auth_login(
        &self,
        provider: &str,
        username: &str,
        password: &str,
    ) -> Result<(), ClientError> {
        #[derive(Serialize)]
        struct P<'a> {
            provider: &'a str,
            username: &'a str,
            password: &'a str,
        }
        self.call(
            "settings.auth.login",
            &P {
                provider,
                username,
                password,
            },
        )
        .await?;
        Ok(())
    }

    /// One-shot scraper status. Mirrors the TUI's `getScrapeStatus` —
    /// the `media.scraping` notification stream only fires while a scrape
    /// is running, so a fresh frontend seeing an idle Core has no other
    /// way to learn the cumulative `total_scraped`.
    pub async fn media_scrape_status(&self) -> Result<ScrapingStatusResponse, ClientError> {
        #[derive(Serialize)]
        struct P {}
        let val = self.call("media.scrape.status", &P {}).await?;
        serde_json::from_value(val).map_err(|e| ClientError::plain(e.to_string()))
    }

    /// Lists the scrapers Core knows how to run. Used to resolve a
    /// default `scraperId` for the "Run scraper" Settings action.
    pub async fn scrapers(&self) -> Result<ScrapersResult, ClientError> {
        #[derive(Serialize)]
        struct P {}
        let val = self.call("scrapers", &P {}).await?;
        serde_json::from_value(val).map_err(|e| ClientError::plain(e.to_string()))
    }

    pub async fn run(&self, params: RunParams) -> Result<(), ClientError> {
        // `RunParams` already derives `Serialize`; forwarding it as-is
        // means new optional fields the upstream API gains (`type`,
        // `uid`, `data`, `unsafe`) flow through with no client edits.
        // Upstream returns null on success; swallow it.
        self.call("run", &params).await?;
        Ok(())
    }

    pub async fn readers_write(&self, params: ReadersWriteParams) -> Result<(), ClientError> {
        self.call("readers.write", &params).await?;
        Ok(())
    }

    /// Stop waiting for a token to write; Core errors when nothing is
    /// pending, which callers may ignore.
    pub async fn readers_write_cancel(&self, reader_id: Option<&str>) -> Result<(), ClientError> {
        #[derive(Serialize)]
        #[serde(rename_all = "camelCase")]
        struct P<'a> {
            #[serde(skip_serializing_if = "Option::is_none")]
            reader_id: Option<&'a str>,
        }
        self.call("readers.write.cancel", &P { reader_id }).await?;
        Ok(())
    }

    /// The drivers this Core can run.
    pub async fn readers_drivers(&self) -> Result<DriversResult, ClientError> {
        #[derive(Serialize)]
        struct P {}
        let val = self.call("readers.drivers", &P {}).await?;
        serde_json::from_value(val).map_err(|e| ClientError::plain(e.to_string()))
    }

    /// The paths a driver could connect on.
    pub async fn readers_ports(&self, driver: &str) -> Result<PortsResult, ClientError> {
        #[derive(Serialize)]
        struct P<'a> {
            driver: &'a str,
        }
        let val = self.call("readers.ports", &P { driver }).await?;
        serde_json::from_value(val).map_err(|e| ClientError::plain(e.to_string()))
    }

    /// What the last token read (on `reader_id` when given) would do.
    pub async fn tokens_resolve(
        &self,
        reader_id: Option<&str>,
    ) -> Result<TokenResolution, ClientError> {
        #[derive(Serialize)]
        #[serde(rename_all = "camelCase")]
        struct P<'a> {
            #[serde(skip_serializing_if = "Option::is_none")]
            reader_id: Option<&'a str>,
        }
        let val = self.call("tokens.resolve", &P { reader_id }).await?;
        serde_json::from_value(val).map_err(|e| ClientError::plain(e.to_string()))
    }

    /// Stop Core running `ZapScript` for as long as this connection lives.
    pub async fn settings_zapscript_hold(&self) -> Result<(), ClientError> {
        #[derive(Serialize)]
        struct P {}
        self.call("settings.zapscript.hold", &P {}).await?;
        Ok(())
    }

    pub async fn mappings(&self) -> Result<MappingsResult, ClientError> {
        #[derive(Serialize)]
        struct P {}
        let val = self.call("mappings", &P {}).await?;
        serde_json::from_value(val).map_err(|e| ClientError::plain(e.to_string()))
    }

    pub async fn mappings_new(&self, params: NewMappingParams) -> Result<(), ClientError> {
        self.call("mappings.new", &params).await?;
        Ok(())
    }

    pub async fn mappings_update(&self, params: UpdateMappingParams) -> Result<(), ClientError> {
        self.call("mappings.update", &params).await?;
        Ok(())
    }

    pub async fn mappings_delete(&self, id: i64) -> Result<(), ClientError> {
        #[derive(Serialize)]
        struct P {
            id: i64,
        }
        self.call("mappings.delete", &P { id }).await?;
        Ok(())
    }

    pub async fn profiles(&self) -> Result<ProfilesResult, ClientError> {
        #[derive(Serialize)]
        struct P {}
        let val = self.call("profiles", &P {}).await?;
        serde_json::from_value(val).map_err(|e| ClientError::plain(e.to_string()))
    }

    /// The active profile; `None` is the shared profile.
    pub async fn profiles_active(&self) -> Result<Option<ActiveProfile>, ClientError> {
        #[derive(Serialize)]
        struct P {}
        let val = self.call("profiles.active", &P {}).await?;
        serde_json::from_value(val).map_err(|e| ClientError::plain(e.to_string()))
    }

    /// The kiosk lock. A Core without kiosk mode answers with an error,
    /// which callers read as off.
    pub async fn kiosk(&self) -> Result<KioskState, ClientError> {
        #[derive(Serialize)]
        struct P {}
        let val = self.call("kiosk", &P {}).await?;
        serde_json::from_value(val).map_err(|e| ClientError::plain(e.to_string()))
    }

    /// Lift the lock for Core's `unlockDuration` as an admin profile with
    /// its PIN. Core accepts a PIN only from the device, and only while
    /// `deviceUnlock` is on.
    pub async fn kiosk_unlock(
        &self,
        profile_id: &str,
        pin: &str,
    ) -> Result<KioskState, ClientError> {
        #[derive(Serialize)]
        #[serde(rename_all = "camelCase")]
        struct P<'a> {
            profile_id: &'a str,
            pin: &'a str,
        }
        let val = self.call("kiosk.unlock", &P { profile_id, pin }).await?;
        serde_json::from_value(val).map_err(|e| ClientError::plain(e.to_string()))
    }

    /// End a temporary unlock early.
    pub async fn kiosk_lock(&self) -> Result<KioskState, ClientError> {
        #[derive(Serialize)]
        struct P {}
        let val = self.call("kiosk.lock", &P {}).await?;
        serde_json::from_value(val).map_err(|e| ClientError::plain(e.to_string()))
    }

    pub async fn profiles_switch(&self, params: SwitchProfileParams) -> Result<(), ClientError> {
        self.call("profiles.switch", &params).await?;
        Ok(())
    }

    pub async fn profiles_verify(
        &self,
        params: VerifyProfileParams,
    ) -> Result<VerifiedProfile, ClientError> {
        let val = self.call("profiles.verify", &params).await?;
        serde_json::from_value(val).map_err(|e| ClientError::plain(e.to_string()))
    }

    /// End a pending verify-by-scan.
    pub async fn profiles_verify_cancel(&self) -> Result<(), ClientError> {
        #[derive(Serialize)]
        struct P {}
        self.call("profiles.verify.cancel", &P {}).await?;
        Ok(())
    }

    pub async fn profiles_new(&self, params: NewProfileParams) -> Result<Profile, ClientError> {
        let val = self.call("profiles.new", &params).await?;
        serde_json::from_value(val).map_err(|e| ClientError::plain(e.to_string()))
    }

    pub async fn profiles_update(&self, params: UpdateProfileParams) -> Result<(), ClientError> {
        self.call("profiles.update", &params).await?;
        Ok(())
    }

    pub async fn profiles_delete(&self, profile_id: &str) -> Result<(), ClientError> {
        #[derive(Serialize)]
        #[serde(rename_all = "camelCase")]
        struct P<'a> {
            profile_id: &'a str,
        }
        self.call("profiles.delete", &P { profile_id }).await?;
        Ok(())
    }

    /// Paired devices. Local callers only.
    pub async fn clients(&self) -> Result<ClientsResult, ClientError> {
        #[derive(Serialize)]
        struct P {}
        let val = self.call("clients", &P {}).await?;
        serde_json::from_value(val).map_err(|e| ClientError::plain(e.to_string()))
    }

    /// Revoke a paired device. Local callers only.
    pub async fn clients_delete(&self, client_id: &str) -> Result<(), ClientError> {
        #[derive(Serialize)]
        #[serde(rename_all = "camelCase")]
        struct P<'a> {
            client_id: &'a str,
        }
        self.call("clients.delete", &P { client_id }).await?;
        Ok(())
    }

    pub async fn playtime_limits(&self) -> Result<PlaytimeLimits, ClientError> {
        #[derive(Serialize)]
        struct P {}
        let val = self.call("settings.playtime.limits", &P {}).await?;
        serde_json::from_value(val).map_err(|e| ClientError::plain(e.to_string()))
    }

    pub async fn playtime_limits_update(
        &self,
        params: UpdatePlaytimeLimitsParams,
    ) -> Result<(), ClientError> {
        self.call("settings.playtime.limits.update", &params)
            .await?;
        Ok(())
    }

    /// Where playtime stands now: time left, and any extra time.
    pub async fn playtime(&self) -> Result<PlaytimeStatus, ClientError> {
        #[derive(Serialize)]
        struct P {}
        let val = self.call("playtime", &P {}).await?;
        serde_json::from_value(val).map_err(|e| ClientError::plain(e.to_string()))
    }

    /// Grant extra time to the session being limited now. Core answers
    /// with what it granted; the caller refetches `playtime` for the rest.
    pub async fn playtime_extend(&self, params: ExtendPlaytimeParams) -> Result<(), ClientError> {
        self.call("playtime.extend", &params).await?;
        Ok(())
    }

    pub async fn version(&self) -> Result<VersionResult, ClientError> {
        #[derive(Serialize)]
        struct P {}
        let val = self.call("version", &P {}).await?;
        serde_json::from_value(val).map_err(|e| ClientError::plain(e.to_string()))
    }
}

/// Delay before the next connect attempt.
///
/// Two regimes:
///
/// - **Boot window** (`boot_window == true`): fixed [`BOOT_RETRY`].
///   Used while the frontend has never successfully connected and the
///   process is younger than [`BOOT_WINDOW`]. Lets us pick up Core
///   within ~250 ms of its HTTP bind on cold `MiSTer` boots, instead of
///   waiting up to 16 s for the next exponential slot.
///
/// - **Steady state**: exponential backoff capped at
///   `MAX_BACKOFF_SECS`. `failures == 0` represents "we just
///   disconnected from a successful session" and yields a 1 s retry so
///   a brief drop doesn't feel sluggish; each subsequent consecutive
///   failure doubles the delay until the cap.
///
///   Sequence: 0→1, 1→1, 2→2, 3→4, 4→8, 5→16, 6→30, 7+→30 (seconds).
///
/// `pub(crate)` so `remote_resource` can reuse the same curve for
/// in-session RPC retry without duplicating the math. Callers in the
/// RPC retry path always pass `boot_window: false` — that fast-retry
/// regime applies only to the connect loop.
pub(crate) fn backoff_delay(failures: u32, boot_window: bool) -> Duration {
    if boot_window {
        return BOOT_RETRY;
    }
    let exp = failures.saturating_sub(1).min(5);
    let secs = 1u64 << exp;
    Duration::from_secs(secs.min(MAX_BACKOFF_SECS))
}

/// The size of an RPC result for the round-trip debug line. Measuring it
/// re-serializes the whole result, so it only happens when that line would
/// actually be written.
fn debug_payload_bytes(val: &Value) -> Option<usize> {
    tracing::enabled!(tracing::Level::DEBUG)
        .then(|| serde_json::to_vec(val).map_or(0, |bytes| bytes.len()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::pin::Pin;
    use std::task::{Context, Poll};

    struct BackpressuredSocket(Option<oneshot::Sender<()>>);

    impl futures_util::Stream for BackpressuredSocket {
        type Item = Result<Message, tokio_tungstenite::tungstenite::Error>;
        fn poll_next(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<Option<Self::Item>> {
            Poll::Pending
        }
    }

    impl futures_util::Sink<Message> for BackpressuredSocket {
        type Error = tokio_tungstenite::tungstenite::Error;
        fn poll_ready(
            mut self: Pin<&mut Self>,
            _: &mut Context<'_>,
        ) -> Poll<Result<(), Self::Error>> {
            if let Some(waiting) = self.0.take() {
                let _ = waiting.send(());
            }
            Poll::Pending
        }
        fn start_send(self: Pin<&mut Self>, _: Message) -> Result<(), Self::Error> {
            Ok(())
        }
        fn poll_flush(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
            Poll::Pending
        }
        fn poll_close(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
            Poll::Pending
        }
    }

    #[tokio::test]
    #[allow(clippy::unwrap_used, reason = "bounded fake-transport regression test")]
    async fn endpoint_change_cancels_a_backpressured_write() {
        tokio::time::timeout(Duration::from_secs(2), async {
            let transport = Transport::tcp("ws://localhost/api/v0.1".into(), None);
            let (target, mut target_rx) = watch::channel(Some(transport.clone()));
            let (outgoing, outgoing_rx) = mpsc::unbounded_channel();
            let (waiting, blocked) = oneshot::channel();
            let session = tokio::spawn(async move {
                let pending = PendingMap::default();
                let (notifications, _) = broadcast::channel(1);
                serve_session(
                    Box::pin(BackpressuredSocket(Some(waiting))),
                    &transport,
                    &mut target_rx,
                    outgoing_rx,
                    &pending,
                    &notifications,
                    &watch::channel(MediaLevels::default()).0,
                )
                .await
            });
            outgoing.send("queued request".into()).unwrap();
            blocked.await.unwrap();
            target.send_replace(None);
            assert!(matches!(session.await.unwrap(), SessionEnd::Replaced));
        })
        .await
        .unwrap();
    }

    /// Callers retry a request that never reached Core, and must not
    /// treat Core's own refusal the same way.
    #[tokio::test]
    #[allow(clippy::unwrap_used, reason = "bounded in-memory RPC fixtures")]
    async fn only_link_failures_are_transport_errors() {
        let (notifications, _) = broadcast::channel(1);
        let client = Client {
            tx: Arc::new(Mutex::new(None)),
            pending: PendingMap::default(),
            notifications: notifications.clone(),
            levels: Arc::new(watch::channel(MediaLevels::default()).0),
            connection: Arc::new(watch::channel(ConnectionState::Connecting).0),
            transport: watch::channel(None).0,
        };
        let not_connected = client.call("media.image", &Value::Null).await.unwrap_err();
        assert!(not_connected.is_transport());

        let (msg_tx, _msg_rx) = mpsc::unbounded_channel();
        let tx_slot: OutboundSlot = Arc::new(Mutex::new(Some(msg_tx)));
        let pending = PendingMap::default();
        let (tx, rx) = oneshot::channel();
        pending.lock().unwrap().insert("waiting".into(), tx);
        teardown_session(&tx_slot, &pending);
        assert!(
            rx.await.unwrap().unwrap_err().is_transport(),
            "a session ending mid-request"
        );

        let (tx, rx) = oneshot::channel();
        pending.lock().unwrap().insert("refused".into(), tx);
        let response: RpcResponse = serde_json::from_value(serde_json::json!({
            "id": "refused", "error": {"message": "not allowed"}
        }))
        .unwrap();
        handle_incoming(
            response,
            &pending,
            &notifications,
            &watch::channel(MediaLevels::default()).0,
        );
        assert!(
            !rx.await.unwrap().unwrap_err().is_transport(),
            "Core's own refusal"
        );
    }

    /// Levels skip the notification stream: a burst of them must not lag
    /// the stores that fold every other push.
    #[test]
    #[allow(clippy::unwrap_used, reason = "test constructs known-good JSON")]
    fn levels_go_to_their_own_channel() {
        let pending = PendingMap::default();
        let (notifications, mut rx) = broadcast::channel(1);
        let (levels, levels_rx) = watch::channel(MediaLevels::default());
        let push = |method: &str, params: Value| -> RpcResponse {
            serde_json::from_value(serde_json::json!({
                "jsonrpc": "2.0", "method": method, "params": params
            }))
            .unwrap()
        };
        for _ in 0..3 {
            handle_incoming(
                push(
                    "media.levels",
                    serde_json::json!({"slot": "background", "peak": 0.5, "bands": [0.25]}),
                ),
                &pending,
                &notifications,
                &levels,
            );
        }
        assert!(rx.try_recv().is_err(), "no level reached the stream");
        assert_eq!(levels_rx.borrow().background.seq, 3);
        assert!((levels_rx.borrow().background.bands[0] - 0.25).abs() < f32::EPSILON);
        handle_incoming(
            push("media.started", serde_json::json!({"slot": "background"})),
            &pending,
            &notifications,
            &levels,
        );
        assert_eq!(rx.try_recv().unwrap().method, "media.started");
    }

    #[allow(clippy::unwrap_used, reason = "test constructs known-good JSON")]
    fn error_from(value: &Value) -> ClientError {
        let response: RpcResponse = serde_json::from_value(serde_json::json!({
            "id": "x", "error": value
        }))
        .unwrap();
        ClientError::from_rpc(response.error.unwrap())
    }

    #[test]
    fn a_launch_repair_error_carries_its_reason_and_params() {
        let err = error_from(&serde_json::json!({
            "message": "this launcher's plugin for this system is not installed",
            "data": {
                "category": "launch_repair",
                "reason": "launcher_plugin_missing",
                "params": {"launcher": "RetroArch", "plugin": "Mesen"},
            },
        }));
        assert!(err.is_launch_repair());
        assert_eq!(err.category.as_deref(), Some("launch_repair"));
        assert_eq!(err.reason.as_deref(), Some("launcher_plugin_missing"));
        assert_eq!(
            err.params.as_ref().and_then(|p| p.get("launcher")),
            Some(&"RetroArch".to_string())
        );
        assert_eq!(
            err.params.as_ref().and_then(|p| p.get("plugin")),
            Some(&"Mesen".to_string())
        );
        assert_eq!(
            err.message,
            "this launcher's plugin for this system is not installed"
        );
    }

    #[test]
    fn only_core_s_method_not_found_code_reads_as_an_unknown_method() {
        let err = error_from(&serde_json::json!({
            "code": -32601,
            "message": "method not found",
        }));
        assert!(err.is_method_not_found());
        let err = error_from(&serde_json::json!({
            "code": -32603,
            "message": "internal error",
        }));
        assert!(!err.is_method_not_found());
        assert!(!ClientError::plain("bad reply").is_method_not_found());
    }

    #[test]
    fn a_category_with_no_reason_or_params_leaves_them_absent() {
        let err = error_from(&serde_json::json!({
            "message": "media not found",
            "data": {"category": "media_not_found"},
        }));
        assert!(!err.is_launch_repair());
        assert_eq!(err.category.as_deref(), Some("media_not_found"));
        assert_eq!(err.reason, None);
        assert_eq!(err.params, None);
    }

    #[test]
    fn an_older_core_with_no_data_field_leaves_everything_absent() {
        let err = error_from(&serde_json::json!({ "message": "something failed" }));
        assert!(!err.is_launch_repair());
        assert_eq!(err.category, None);
        assert_eq!(err.reason, None);
        assert_eq!(err.params, None);
        assert_eq!(err.message, "something failed");
    }

    #[test]
    fn an_absent_param_key_is_absent_not_empty() {
        let err = error_from(&serde_json::json!({
            "message": "this launcher is not installed",
            "data": {
                "category": "launch_repair",
                "reason": "launcher_not_installed",
                "params": {"launcher": "RetroArch"},
            },
        }));
        assert!(err
            .params
            .as_ref()
            .is_some_and(|p| !p.contains_key("plugin")));
    }

    #[tokio::test]
    #[allow(clippy::unwrap_used, reason = "bounded transport regression test")]
    async fn endpoint_replacement_fails_pending_work_and_drop_closes_session() {
        tokio::time::timeout(Duration::from_secs(5), async {
            let first = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let second = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let first_target = Transport::tcp(
                format!("ws://{}/api/v0.1", first.local_addr().unwrap()),
                None,
            );
            let second_target = Transport::tcp(
                format!("ws://{}/api/v0.1", second.local_addr().unwrap()),
                None,
            );
            let (received_tx, received_rx) = oneshot::channel();
            let first_server = tokio::spawn(async move {
                let (stream, _) = first.accept().await.unwrap();
                let mut socket = tokio_tungstenite::accept_async(stream).await.unwrap();
                assert!(matches!(socket.next().await, Some(Ok(Message::Text(_)))));
                received_tx.send(()).unwrap();
                // Replacement must drop this socket, not replay its queued request.
                assert!(!matches!(socket.next().await, Some(Ok(Message::Text(_)))));
            });
            let second_server = tokio::spawn(async move {
                let (stream, _) = second.accept().await.unwrap();
                let mut socket = tokio_tungstenite::accept_async(stream).await.unwrap();
                let request = socket.next().await.unwrap().unwrap();
                let request: Value = serde_json::from_str(request.to_text().unwrap()).unwrap();
                assert_eq!(request["method"], "replacement");
                socket
                    .send(Message::Text(
                        serde_json::json!({
                            "jsonrpc": "2.0", "id": request["id"], "result": "new-session"
                        })
                        .to_string()
                        .into(),
                    ))
                    .await
                    .unwrap();
                // Dropping the last Client must stop its background connection task.
                assert!(!matches!(socket.next().await, Some(Ok(Message::Text(_)))));
            });
            let client = Client::waiting(&tokio::runtime::Handle::current());
            assert!(!client.is_local());
            assert!(client.call("offline", &Value::Null).await.is_err());
            let mut connection = client.connection.subscribe();
            client.set_transport(Some(first_target.clone()));
            drop(
                connection
                    .wait_for(|state| matches!(state, ConnectionState::Connected))
                    .await
                    .unwrap(),
            );
            assert!(client.is_local());
            let pending = tokio::spawn({
                let client = client.clone();
                async move { client.call("old-pending", &Value::Null).await }
            });
            received_rx.await.unwrap();
            client.set_transport(Some(first_target)); // Same identity must not tear down.
            assert!(matches!(*connection.borrow(), ConnectionState::Connected));
            client.set_transport(None);
            assert!(!client.is_local());
            assert_eq!(pending.await.unwrap().unwrap_err().message, "disconnected");
            assert!(client.call("offline", &Value::Null).await.is_err());
            first_server.await.unwrap();
            client.set_transport(Some(second_target));
            drop(
                connection
                    .wait_for(|state| matches!(state, ConnectionState::Connected))
                    .await
                    .unwrap(),
            );
            assert_eq!(
                client.call("replacement", &Value::Null).await.unwrap(),
                "new-session"
            );
            drop(client);
            second_server.await.unwrap();
        })
        .await
        .unwrap();
    }

    #[test]
    #[allow(clippy::unwrap_used, reason = "test mutex must remain healthy")]
    fn pending_request_guard_cleans_up_canceled_call() {
        let pending = PendingMap::default();
        let (sender, _receiver) = oneshot::channel();
        pending.lock().unwrap().insert("request".into(), sender);
        {
            let _guard = PendingRequestGuard {
                id: "request".into(),
                pending: pending.clone(),
            };
        }
        assert!(pending.lock().unwrap().is_empty());
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    #[allow(
        clippy::expect_used,
        reason = "concurrency regression test should fail fast on task or timeout errors"
    )]
    async fn concurrent_call_and_teardown_never_strands_response() {
        let (msg_tx, _msg_rx) = mpsc::unbounded_channel();
        let tx_slot: OutboundSlot = Arc::new(Mutex::new(Some(msg_tx)));
        let pending = PendingMap::default();
        let (notifications, _) = broadcast::channel(1);
        let (connection, _) = watch::channel(ConnectionState::Connected);
        let client = Arc::new(Client {
            tx: tx_slot.clone(),
            pending: pending.clone(),
            notifications,
            connection: Arc::new(connection),
            transport: watch::channel(None).0,
            levels: Arc::new(watch::channel(MediaLevels::default()).0),
        });
        let barrier = Arc::new(tokio::sync::Barrier::new(2));

        let call_task = tokio::spawn({
            let client = client.clone();
            let barrier = barrier.clone();
            async move {
                barrier.wait().await;
                client.call("test.concurrent", &Value::Null).await
            }
        });
        let teardown_task = tokio::spawn(async move {
            barrier.wait().await;
            teardown_session(&tx_slot, &pending);
        });

        teardown_task.await.expect("teardown task should complete");
        let call_result = tokio::time::timeout(Duration::from_secs(1), call_task)
            .await
            .expect("call must not remain pending after teardown")
            .expect("call task should complete");
        let error = call_result.expect_err("teardown cannot produce a successful response");
        assert!(matches!(
            error.message.as_str(),
            "disconnected" | "not connected"
        ));
    }

    fn connected_client() -> (Client, mpsc::UnboundedReceiver<String>, PendingMap) {
        let (msg_tx, msg_rx) = mpsc::unbounded_channel();
        let pending = PendingMap::default();
        let (notifications, _) = broadcast::channel(1);
        let (connection, _) = watch::channel(ConnectionState::Connected);
        let client = Client {
            tx: Arc::new(Mutex::new(Some(msg_tx))),
            pending: pending.clone(),
            notifications,
            connection: Arc::new(connection),
            transport: watch::channel(None).0,
            levels: Arc::new(watch::channel(MediaLevels::default()).0),
        };
        (client, msg_rx, pending)
    }

    #[tokio::test]
    async fn a_request_core_never_answers_fails_after_its_deadline() {
        let (client, _outbound, pending) = connected_client();
        let answer = client
            .call_within(
                "media.browse",
                &Value::Null,
                Some(Duration::from_millis(30)),
            )
            .await;
        assert!(
            answer.is_err(),
            "an unanswered request must not wait forever"
        );
        let Err(error) = answer else {
            return;
        };
        assert!(error.is_transport(), "the cursor it carried is still good");
        assert_eq!(error.message, "request timed out");
        #[allow(clippy::unwrap_used, reason = "mutex poisoning is unrecoverable")]
        let waiting = pending.lock().unwrap().len();
        assert_eq!(waiting, 0, "a late answer has nobody left to wake");
    }

    #[test]
    fn only_the_methods_core_leaves_unbounded_have_no_deadline() {
        assert_eq!(request_deadline("media.browse"), Some(REQUEST_DEADLINE));
        assert_eq!(request_deadline("run"), Some(REQUEST_DEADLINE));
        assert_eq!(request_deadline("readers.write"), Some(REQUEST_DEADLINE));
        for method in [
            "settings.backup",
            "settings.backup.restore",
            "settings.backup.remote.run",
            "settings.backup.remote.restore",
            "update.apply",
        ] {
            assert_eq!(request_deadline(method), None, "{method}");
        }
        // Core answers a bounded request first; this is only the backstop.
        assert!(REQUEST_DEADLINE > Duration::from_secs(30));
    }

    #[test]
    fn backoff_follows_exponential_curve_then_caps() {
        assert_eq!(backoff_delay(0, false), Duration::from_secs(1));
        assert_eq!(backoff_delay(1, false), Duration::from_secs(1));
        assert_eq!(backoff_delay(2, false), Duration::from_secs(2));
        assert_eq!(backoff_delay(3, false), Duration::from_secs(4));
        assert_eq!(backoff_delay(4, false), Duration::from_secs(8));
        assert_eq!(backoff_delay(5, false), Duration::from_secs(16));
        assert_eq!(
            backoff_delay(6, false),
            Duration::from_secs(MAX_BACKOFF_SECS)
        );
        assert_eq!(
            backoff_delay(7, false),
            Duration::from_secs(MAX_BACKOFF_SECS)
        );
        assert_eq!(
            backoff_delay(u32::MAX, false),
            Duration::from_secs(MAX_BACKOFF_SECS)
        );
    }

    /// Replays failed attempts against `RetrySlot` and returns when each one
    /// was made and when `Unreachable` was published, in seconds.
    fn retry_times(local: bool) -> (Vec<u64>, u64) {
        let start = Instant::now();
        let mut now = start;
        let mut fsm = ConnectionFsm::default();
        fsm.on_connected();
        let mut slot = RetrySlot::default();
        // The session just ended.
        slot.start(now, backoff_delay(fsm.current_failures(), false));
        let mut attempts = Vec::new();
        loop {
            now += slot.wait(now, local);
            attempts.push((now - start).as_secs());
            let counts = slot.over(now);
            if fsm.on_attempt_failed("refused".into(), !counts).is_some() {
                return (attempts, (now - start).as_secs());
            }
            if slot.over(now) {
                slot.start(now, backoff_delay(fsm.current_failures(), false));
            }
        }
    }

    #[test]
    fn a_core_on_this_device_is_retried_every_second() {
        let (attempts, _) = retry_times(true);
        assert_eq!(attempts[0], 1);
        assert!(attempts.windows(2).all(|pair| pair[1] - pair[0] == 1));
    }

    #[test]
    fn a_remote_core_keeps_the_backoff_curve() {
        let (attempts, _) = retry_times(false);
        assert_eq!(attempts[..7], [1, 2, 4, 8, 16, 32, 62]);
    }

    #[test]
    fn core_unreachable_appears_after_the_same_time_either_way() {
        assert_eq!(retry_times(true).1, retry_times(false).1);
    }

    #[test]
    fn backoff_uses_boot_retry_inside_boot_window_regardless_of_failures() {
        // While `boot_window` is true, the failure count is ignored and
        // we always return the fast-retry interval. This is what lets
        // the frontend pick up Core within ~250 ms of HTTP bind on a
        // cold MiSTer boot, instead of being stuck in a 16 s
        // exponential slot.
        assert_eq!(backoff_delay(0, true), BOOT_RETRY);
        assert_eq!(backoff_delay(1, true), BOOT_RETRY);
        assert_eq!(backoff_delay(5, true), BOOT_RETRY);
        assert_eq!(backoff_delay(u32::MAX, true), BOOT_RETRY);
    }

    /// Replays a scripted sequence of connect outcomes through
    /// `ConnectionFsm` and returns the distinct sequence of states
    /// published to the watch — i.e. the public-visible transitions.
    /// `outcomes` is `Ok(())` for a successful connect or `Err(msg)` for
    /// a failed connect attempt. Models the post-boot-window steady
    /// state; for boot-window scenarios use [`replay_with_window`].
    fn replay(outcomes: &[Result<(), &str>]) -> Vec<ConnectionState> {
        replay_with_window(&outcomes.iter().map(|o| (false, *o)).collect::<Vec<_>>())
    }

    /// Like [`replay`] but each outcome carries an explicit
    /// `boot_window` flag, so tests can model the cold-boot fast-retry
    /// regime (where failures don't escalate to `Unreachable`) and the
    /// transition out of it.
    fn replay_with_window(outcomes: &[(bool, Result<(), &str>)]) -> Vec<ConnectionState> {
        let mut fsm = ConnectionFsm::default();
        let mut current = ConnectionState::Disconnected;
        let mut log = Vec::new();
        for (boot_window, outcome) in outcomes {
            if let Some(next) = fsm.before_attempt(&current) {
                current = next.clone();
                log.push(next);
            }
            match outcome {
                Ok(()) => {
                    let next = fsm.on_connected();
                    current = next.clone();
                    log.push(next);
                }
                Err(e) => {
                    if let Some(next) = fsm.on_attempt_failed((*e).to_string(), *boot_window) {
                        current = next.clone();
                        log.push(next);
                    }
                }
            }
        }
        log
    }

    #[tokio::test]
    async fn offline_test_endpoint_is_rejected_before_transport() {
        // The UI harness relies on a scheme with no transport/default port.
        // Keep this rejection locked when upgrading the WebSocket dependency.
        let result = tokio::time::timeout(
            Duration::from_secs(1),
            tokio_tungstenite::connect_async("zaparoo-offline://localhost"),
        )
        .await;
        assert!(matches!(
            result,
            Ok(Err(tokio_tungstenite::tungstenite::Error::Url(
                tokio_tungstenite::tungstenite::error::UrlError::UnsupportedUrlScheme
            )))
        ));
    }

    #[test]
    fn first_ever_attempt_publishes_connecting_then_connected() {
        assert_eq!(
            replay(&[Ok(())]),
            vec![ConnectionState::Connecting, ConnectionState::Connected],
        );
    }

    #[test]
    fn drop_after_connected_transitions_through_reconnecting_not_connecting() {
        let log = replay(&[Ok(()), Err("dropped"), Ok(())]);
        assert_eq!(
            log,
            vec![
                ConnectionState::Connecting,
                ConnectionState::Connected,
                // The failed second attempt does not republish; the
                // pre-attempt of the third attempt publishes Reconnecting.
                ConnectionState::Reconnecting,
                ConnectionState::Connected,
            ],
        );
    }

    #[test]
    fn unreachable_is_sticky_until_recovery() {
        // Ten failed first-attempts, then a successful one. Unreachable
        // is published exactly once, and recovery clears it.
        let mut script: Vec<Result<(), &str>> = (0..RETRY_ERROR_THRESHOLD)
            .map(|_| Err("conn refused"))
            .collect();
        script.push(Ok(()));
        let log = replay(&script);
        assert_eq!(
            log,
            vec![
                ConnectionState::Connecting,
                ConnectionState::Unreachable("conn refused".into()),
                ConnectionState::Connected,
            ],
        );
    }

    #[test]
    fn unreachable_does_not_republish_reconnecting_during_extended_outage() {
        // 20 failures (twice the threshold). Unreachable should appear
        // exactly once; no Reconnecting/Connecting flapping in between.
        let script: Vec<Result<(), &str>> = (0..20).map(|_| Err("conn refused")).collect();
        let log = replay(&script);
        assert_eq!(
            log,
            vec![
                ConnectionState::Connecting,
                ConnectionState::Unreachable("conn refused".into()),
            ],
        );
    }

    #[test]
    fn second_unreachable_window_after_recovery_publishes_again() {
        // Drop after Connected, fail past threshold a second time. The
        // second Unreachable goes out because the recovery cleared the
        // latch.
        let mut script: Vec<Result<(), &str>> = vec![Ok(()), Err("first drop")];
        for _ in 0..RETRY_ERROR_THRESHOLD {
            script.push(Err("flaky"));
        }
        script.push(Ok(()));
        let log = replay(&script);
        assert_eq!(
            log,
            vec![
                ConnectionState::Connecting,
                ConnectionState::Connected,
                ConnectionState::Reconnecting,
                ConnectionState::Unreachable("flaky".into()),
                ConnectionState::Connected,
            ],
        );
    }

    #[test]
    fn boot_window_failures_do_not_escalate_to_unreachable() {
        // Many failed attempts entirely inside the boot window. We
        // should publish `Connecting` once and then stay silent —
        // boot-window failures are expected (Core is starting up) and
        // must not flip the UI to "Core unreachable".
        let script: Vec<(bool, Result<(), &str>)> = (0..(RETRY_ERROR_THRESHOLD * 2) as usize)
            .map(|_| (true, Err("conn refused")))
            .collect();
        let log = replay_with_window(&script);
        assert_eq!(log, vec![ConnectionState::Connecting]);
    }

    #[test]
    fn boot_window_fast_path_then_steady_state_unreachable() {
        // Boot-window fast retries fail without escalating. Once we
        // exit the boot window (timer expired without a successful
        // connect), the steady-state regime takes over and the next
        // RETRY_ERROR_THRESHOLD failures publish Unreachable.
        let mut script: Vec<(bool, Result<(), &str>)> =
            (0..50).map(|_| (true, Err("conn refused"))).collect();
        for _ in 0..RETRY_ERROR_THRESHOLD {
            script.push((false, Err("conn refused")));
        }
        let log = replay_with_window(&script);
        assert_eq!(
            log,
            vec![
                ConnectionState::Connecting,
                ConnectionState::Unreachable("conn refused".into()),
            ],
        );
    }

    #[test]
    fn boot_window_then_successful_connect_is_clean() {
        // The expected MiSTer cold-boot path: a burst of refused
        // connects while Core's HTTP server is still binding, then a
        // successful connect once it's up. The frontend should publish
        // exactly Connecting → Connected with no Unreachable in
        // between.
        let mut script: Vec<(bool, Result<(), &str>)> =
            (0..30).map(|_| (true, Err("conn refused"))).collect();
        script.push((true, Ok(())));
        let log = replay_with_window(&script);
        assert_eq!(
            log,
            vec![ConnectionState::Connecting, ConnectionState::Connected],
        );
    }

    #[test]
    fn payload_size_is_measured_only_when_debug_is_on() {
        let val = serde_json::json!({ "entries": [1, 2, 3] });
        // No subscriber: the debug line is off, so nothing is re-serialized.
        assert_eq!(debug_payload_bytes(&val), None);
        let info = tracing_subscriber::fmt()
            .with_max_level(tracing::Level::INFO)
            .with_writer(std::io::sink)
            .finish();
        tracing::subscriber::with_default(info, || {
            assert_eq!(debug_payload_bytes(&val), None);
        });
        let debug = tracing_subscriber::fmt()
            .with_max_level(tracing::Level::DEBUG)
            .with_writer(std::io::sink)
            .finish();
        tracing::subscriber::with_default(debug, || {
            assert_eq!(
                debug_payload_bytes(&val),
                Some(serde_json::to_vec(&val).map_or(0, |b| b.len()))
            );
        });
    }
}
