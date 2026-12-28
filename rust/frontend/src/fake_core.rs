// Zaparoo Frontend
// Copyright (c) 2026 Wizzo Pty Ltd and the Zaparoo Project contributors.
// SPDX-License-Identifier: LicenseRef-PolyForm-Noncommercial-1.0.0

//! A Core that indexes: enough of one, on a real socket, to test what the
//! frontend asks of it and when. Events for the UI thread queue here too, for
//! a test without an event loop to run.
#![allow(
    clippy::unwrap_used,
    reason = "a broken fixture should fail the test that uses it"
)]

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures_util::{SinkExt as _, StreamExt as _};
use serde_json::{json, Value};
use tokio::net::{TcpListener, TcpStream};
use tokio_tungstenite::tungstenite::Message;

type Event = Box<dyn FnOnce() + Send>;
static EVENTS: Mutex<VecDeque<Event>> = Mutex::new(VecDeque::new());

/// Queues what other threads send the UI thread; `run_events` runs it.
pub(crate) struct Proxy;

impl slint::platform::EventLoopProxy for Proxy {
    fn quit_event_loop(&self) -> Result<(), slint::EventLoopError> {
        Ok(())
    }
    fn invoke_from_event_loop(&self, event: Event) -> Result<(), slint::EventLoopError> {
        EVENTS.lock().unwrap().push_back(event);
        Ok(())
    }
}

pub(crate) fn run_events() {
    loop {
        let event = EVENTS.lock().unwrap().pop_front();
        let Some(event) = event else { break };
        event();
    }
}

#[derive(Default)]
struct State {
    indexing: bool,
    runs: u32,
    lose_next: bool,
    outbox: Vec<Value>,
}

#[derive(Clone)]
pub(crate) struct FakeCore(Arc<Mutex<State>>);

impl FakeCore {
    /// Answers on `listener`, one connection after another, on a thread of
    /// its own that ends with the test's process.
    pub(crate) fn start(listener: std::net::TcpListener) -> Self {
        let core = Self(Arc::default());
        let served = core.clone();
        listener.set_nonblocking(true).unwrap();
        std::thread::spawn(move || {
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap()
                .block_on(async move {
                    let listener = TcpListener::from_std(listener).unwrap();
                    while let Ok((stream, _)) = listener.accept().await {
                        served.serve(stream).await;
                    }
                });
        });
        core
    }

    /// An index run is going, as one started before the frontend.
    pub(crate) fn begin(&self) {
        self.0.lock().unwrap().indexing = true;
    }

    pub(crate) fn finish(&self) {
        let mut state = self.0.lock().unwrap();
        state.indexing = false;
        state.outbox.push(notice(false));
    }

    /// Take the next request to index, start, and drop the link unanswered.
    pub(crate) fn lose_next(&self) {
        self.0.lock().unwrap().lose_next = true;
    }

    /// Index runs started so far.
    pub(crate) fn runs(&self) -> u32 {
        self.0.lock().unwrap().runs
    }

    async fn serve(&self, stream: TcpStream) {
        let Ok(mut socket) = tokio_tungstenite::accept_async(stream).await else {
            return;
        };
        loop {
            let out = std::mem::take(&mut self.0.lock().unwrap().outbox);
            for notice in out {
                let _ = socket.send(Message::text(notice.to_string())).await;
            }
            let next = tokio::time::timeout(Duration::from_millis(10), socket.next()).await;
            let text = match next {
                Ok(Some(Ok(Message::Text(text)))) => text,
                Err(_) | Ok(Some(Ok(_))) => continue,
                Ok(_) => return,
            };
            let request: Value = serde_json::from_str(&text).unwrap();
            let Some(mut answer) = self.answer(request["method"].as_str().unwrap_or_default())
            else {
                return;
            };
            answer["jsonrpc"] = "2.0".into();
            answer["id"] = request["id"].clone();
            let _ = socket.send(Message::text(answer.to_string())).await;
        }
    }

    /// `None` drops the link.
    fn answer(&self, method: &str) -> Option<Value> {
        let mut state = self.0.lock().unwrap();
        Some(match method {
            "media" => json!({"result": {"database": database(state.indexing), "active": []}}),
            "media.scrape.status" => json!({"result": {
                "scraperId": "", "systemId": "", "processed": 0, "total": 0,
                "matched": 0, "skipped": 0, "scraping": false, "done": false,
            }}),
            "media.generate" if state.indexing => json!({"error": {
                "code": 1, "message": "indexing", "data": {"category": "busy"},
            }}),
            "media.generate" => {
                state.runs += 1;
                state.indexing = true;
                if std::mem::take(&mut state.lose_next) {
                    return None;
                }
                state.outbox.push(notice(true));
                json!({"result": null})
            }
            _ => json!({"result": null}),
        })
    }
}

fn database(indexing: bool) -> Value {
    json!({
        "exists": true, "indexing": indexing, "optimizing": false,
        "paused": false, "totalMedia": 0,
    })
}

fn notice(indexing: bool) -> Value {
    json!({"jsonrpc": "2.0", "method": "media.indexing", "params": database(indexing)})
}
