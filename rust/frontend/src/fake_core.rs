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
#[allow(
    clippy::struct_excessive_bools,
    reason = "independent things a test sets"
)]
struct State {
    indexing: bool,
    runs: u32,
    lose_next: bool,
    outbox: Vec<Value>,
    /// It lets a request wait for the job that is running.
    queues: bool,
    index_waits: bool,
    /// The source being fetched from, or that waits to be.
    scrape: Option<String>,
    signed_in: bool,
    /// It turns the next request for covers down.
    refuses_covers: bool,
    /// What `device.status` says of the device's actions.
    actions: serde_json::Map<String, Value>,
    /// The error category it refuses a power action with.
    refuses_power: Option<&'static str>,
    /// What it was asked to do, in order.
    asked: Vec<String>,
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
        if std::mem::take(&mut state.index_waits) {
            state.runs += 1;
            state.indexing = true;
            state.outbox.push(notice(true));
        } else if let Some(source) = state.scrape.clone() {
            state.outbox.push(scraping(&source, true, false));
        }
    }

    /// One that queues, and sources that need a login.
    pub(crate) fn queueing(self) -> Self {
        self.0.lock().unwrap().queues = true;
        self
    }

    /// The covers are in.
    pub(crate) fn finish_covers(&self) {
        let mut state = self.0.lock().unwrap();
        if let Some(source) = state.scrape.take() {
            state.outbox.push(scraping(&source, false, false));
        }
    }

    pub(crate) fn refuse_covers(&self) {
        self.0.lock().unwrap().refuses_covers = true;
    }

    /// Say `answer` for each of `actions` in `device.status`.
    pub(crate) fn offer(&self, actions: &[&str], answer: &str) {
        self.0.lock().unwrap().actions = actions
            .iter()
            .map(|action| ((*action).to_string(), answer.into()))
            .collect();
    }

    pub(crate) fn refuse_power(&self, category: &'static str) {
        self.0.lock().unwrap().refuses_power = Some(category);
    }

    pub(crate) fn asked(&self) -> Vec<String> {
        self.0.lock().unwrap().asked.clone()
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
            let Some(mut answer) = self.answer(
                request["method"].as_str().unwrap_or_default(),
                &request["params"],
            ) else {
                return;
            };
            answer["jsonrpc"] = "2.0".into();
            answer["id"] = request["id"].clone();
            let _ = socket.send(Message::text(answer.to_string())).await;
        }
    }

    /// `None` drops the link.
    fn answer(&self, method: &str, params: &Value) -> Option<Value> {
        let mut state = self.0.lock().unwrap();
        Some(match method {
            "media" => json!({"result": {"database": database(state.indexing), "active": []}}),
            "media.scrape.status" => json!({"result": {
                "scraperId": "", "systemId": "", "processed": 0, "total": 0,
                "matched": 0, "skipped": 0, "scraping": false, "done": false,
            }}),
            "scrapers" => json!({"result": {"scrapers": [
                {"id": "gamelist.xml", "name": "ES gamelist.xml", "supportedSystems": []},
                {"id": "libretro-thumbnails", "name": "Libretro", "supportedSystems": []},
                {"id": "screenscraper", "name": "ScreenScraper", "supportedSystems": []},
            ]}}),
            "settings.auth.status" => json!({"result": {
                "linked": state.signed_in, "screenscraper": {"devCredentials": true},
            }}),
            "settings.auth.login" if params["password"] == "right" => {
                state.signed_in = true;
                state.asked.push(format!(
                    "login {} {}",
                    params["provider"].as_str().unwrap(),
                    params["username"].as_str().unwrap()
                ));
                json!({"result": {"provider": params["provider"], "username": params["username"]}})
            }
            "settings.auth.login" => json!({"error": {
                "code": 1, "message": "refused", "data": {"category": "invalid_params"},
            }}),
            "systems" if params["covers"] == true => json!({"result": {"systems": [
                {"id": "NES", "name": "NES", "mediaCount": 10, "coverCount": 7},
            ]}}),
            "media.scrape" if std::mem::take(&mut state.refuses_covers) => json!({"error": {
                "code": 1, "message": "busy", "data": {"category": "busy"},
            }}),
            "media.scrape" => {
                let source = params["scraperId"].as_str().unwrap().to_string();
                state.asked.push(format!("scrape {source}"));
                state.scrape = Some(source.clone());
                let waits = state.indexing;
                state.outbox.push(scraping(&source, true, waits));
                json!({"result": {"queued": waits}})
            }
            "media.scrape.cancel" => {
                let source = params["scraperId"].as_str().unwrap_or("all").to_string();
                state.asked.push(format!("cancel {source}"));
                state.scrape = None;
                state.outbox.push(scraping(&source, false, false));
                json!({"result": {"message": "scraping cancelled"}})
            }
            "media.generate" if state.indexing && state.queues && params["queue"] == true => {
                state.asked.push("index".into());
                state.index_waits = true;
                json!({"result": {"queued": true}})
            }
            "media.generate" if state.indexing => json!({"error": {
                "code": 1, "message": "indexing", "data": {"category": "busy"},
            }}),
            "media.generate" => {
                state.asked.push("index".into());
                state.runs += 1;
                state.indexing = true;
                if std::mem::take(&mut state.lose_next) {
                    return None;
                }
                state.outbox.push(notice(true));
                json!({"result": null})
            }
            "media.tags.update" => {
                let tags: Vec<Value> = params["add"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|tag| tag.as_str()?.split_once(':'))
                    .map(|(kind, tag)| json!({"type": kind, "tag": tag}))
                    .collect();
                state.asked.push(format!("tag {}", tags.len()));
                json!({"result": {"tags": tags}})
            }
            "device.status" => json!({"result": {"capabilities": {"actions": state.actions}}}),
            _ if method.starts_with("device.power.") => {
                state.asked.push(method.to_string());
                state.refuses_power.map_or_else(
                    || json!({"result": null}),
                    |category| {
                        json!({"error": {
                            "code": 1, "message": "refused", "data": {"category": category},
                        }})
                    },
                )
            }
            "decks" => json!({"result": {"decks": []}}),
            "decks.update" => json!({"result": {"deckId": params["deckId"], "owned": true}}),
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

fn scraping(source: &str, running: bool, queued: bool) -> Value {
    json!({"jsonrpc": "2.0", "method": "media.scraping", "params": {
        "scraperId": source, "systemId": "", "processed": 0, "total": 0,
        "matched": 0, "skipped": 0, "scraping": running, "done": !running,
        "paused": false, "queued": queued,
    }})
}
