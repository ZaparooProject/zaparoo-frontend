// Zaparoo Frontend
// Copyright (c) 2026 Wizzo Pty Ltd and the Zaparoo Project contributors.
// SPDX-License-Identifier: LicenseRef-PolyForm-Noncommercial-1.0.0
//
// The covers panel: opened by Update metadata wherever it is, by the setup
// page's Covers row and by the first start's. It asks Core which sources it
// has, whether they are signed in and, for the whole library, how many games
// have no cover, then offers the likely thing first. What the rows are is
// decided in `zaparoo_app::cover_sources`; the form with every choice stays
// behind the last one (`crate::media_setup`).

use slint::ComponentHandle as _;
use zaparoo_app::cover_sources::{self as rules, Account, Offer, Row, Source};
use zaparoo_app::media_setup::{Kind, Scope};
use zaparoo_core::client::{Client, ClientError};
use zaparoo_core::media_types::{MediaScrapeParams, SystemsParams};

use crate::router::{lock, menu_row_keyed, with_role, Ctx, ListContext, Shared};
use crate::{App, MenuEntry, MenuRole};

/// Which list the panel shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Page {
    /// The suggestion, and where to go from it.
    Offer,
    /// The suggested sources by name.
    Sources,
    /// Every source Core has.
    All,
}

/// Rows a page may hold before it needs the windowed list.
const SHORT_LIST: usize = 9;

#[derive(Debug)]
pub struct Model {
    /// Retires the answer to a panel that was closed or opened again.
    seq: u64,
    scope: Scope,
    systems: Vec<String>,
    sources: Vec<Source>,
    missing: Option<u32>,
    /// Opened straight on the sources, so Back leaves from there.
    first: Page,
    /// The source a login is for.
    login: String,
    /// The form is open over the panel, and Back from it returns here.
    pub(crate) form: bool,
}

impl Default for Model {
    fn default() -> Self {
        Self {
            seq: 0,
            scope: Scope::All,
            systems: Vec::new(),
            sources: Vec::new(),
            missing: None,
            first: Page::Offer,
            login: String::new(),
            form: false,
        }
    }
}

#[cfg(all(test, feature = "mister"))]
impl Model {
    pub(crate) fn clone_seq(&self) -> u64 {
        self.seq
    }
}

/// What Core said about its sources.
#[derive(Debug)]
pub(crate) struct Found {
    pub sources: Vec<Source>,
    pub missing: Option<u32>,
}

/// Covers for `scope`: the panel, once Core has answered.
pub fn open(ctx: &Ctx, app: &App, scope: Scope) {
    start(ctx, app, scope, Page::Offer);
}

/// The list of sources, to choose where covers come from.
pub fn choose(ctx: &Ctx, app: &App) {
    start(ctx, app, Scope::All, Page::Sources);
}

fn start(ctx: &Ctx, app: &App, scope: Scope, first: Page) {
    let (seq, count) = {
        let mut shared = lock(&ctx.shared);
        let systems = crate::media_setup::systems_of(&shared, &scope);
        // Core reads no systems as all of them: a scope that has emptied
        // must not turn into the whole library.
        if scope != Scope::All && systems.is_empty() {
            return;
        }
        let whole = scope == Scope::All;
        let model = &mut shared.covers;
        model.seq = model.seq.wrapping_add(1);
        model.scope = scope;
        model.systems = systems;
        model.first = first;
        (model.seq, whole && first == Page::Offer)
    };
    // A menu whose row opened this stays up until there is a panel to show.
    let held = crate::router::hold_menu_for(|ctx| {
        let mut shared = lock(&ctx.shared);
        shared.covers.seq = shared.covers.seq.wrapping_add(1);
    })
    .then(|| crate::press_feedback::keep_held(app));
    let client = ctx.store.client();
    let (ctx2, weak) = (ctx.clone(), app.as_weak());
    let place = |app: &App| {
        (
            app.global::<crate::Shell>().get_active_screen(),
            app.global::<crate::SettingsView>().get_page(),
        )
    };
    let from = place(app);
    let wait = crate::cue::begin(ctx, app, crate::AppCue::LoadingDetails, "", "");
    ctx.handle.spawn(async move {
        let found = look(&client, count).await;
        let _ = weak.upgrade_in_event_loop(move |app| {
            crate::cue::end(&ctx2, &app, wait);
            if lock(&ctx2.shared).covers.seq != seq {
                return;
            }
            if let Some(hold) = held {
                crate::press_feedback::release(&app, hold);
                release_menu(&ctx2, &app);
            }
            // The user has moved on: the panel would open over something else.
            if place(&app) != from || crate::input::modal_open(&app) {
                return;
            }
            landed(&ctx2, &app, found);
        });
    });
}

/// The menu whose row opened the panel goes as the panel comes, with the page
/// of it the row was on.
fn release_menu(ctx: &Ctx, app: &App) {
    crate::router::end_held_wait(app);
    crate::router::close_context_menu(ctx, app);
}

async fn look(client: &Client, count: bool) -> Result<Found, ClientError> {
    let (scrapers, scraper_login, grid_login, counted) = tokio::join!(
        client.scrapers(),
        client.settings_auth_provider("screenscraper"),
        client.settings_auth_provider("steamgriddb"),
        async {
            if !count {
                return None;
            }
            client
                .systems(SystemsParams {
                    covers: true,
                    ..SystemsParams::default()
                })
                .await
                .ok()
        }
    );
    let sources = scrapers?
        .scrapers
        .into_iter()
        // A Core without the keys for it lists the source and can do
        // nothing with it.
        .filter(|s| {
            s.id != rules::SCREENSCRAPER
                || scraper_login.as_ref().is_ok_and(|login| {
                    login
                        .screenscraper
                        .as_ref()
                        .is_some_and(|status| status.dev_credentials)
                })
        })
        .map(|s| {
            let login = match rules::provider(&s.id) {
                Some("screenscraper") => Some(&scraper_login),
                Some(_) => Some(&grid_login),
                None => None,
            };
            Source {
                account: match login {
                    None => Account::NotNeeded,
                    Some(login) if login.as_ref().is_ok_and(|l| l.linked) => Account::SignedIn,
                    Some(_) => Account::Needed,
                },
                name: match rules::name(&s.id) {
                    Some(name) => name.to_string(),
                    None if s.name.is_empty() => s.id.clone(),
                    None => s.name,
                },
                id: s.id,
                systems: s.supported_systems,
            }
        })
        .collect();
    Ok(Found {
        sources,
        missing: counted.and_then(|systems| {
            let counts: Vec<_> = systems
                .systems
                .iter()
                .filter(|s| s.zap_script.is_empty())
                .map(|s| (s.id.as_str(), s.media_count.unwrap_or(0), s.cover_count))
                .collect();
            rules::missing(&counts)
        }),
    })
}

fn landed(ctx: &Ctx, app: &App, found: Result<Found, ClientError>) {
    let found = match found {
        Ok(found) => found,
        Err(e) => {
            tracing::warn!("cover sources unavailable: {}", e.message);
            crate::router::report_action_error(ctx, app, "media_scrapers", "");
            return;
        }
    };
    let first = {
        let mut shared = lock(&ctx.shared);
        shared.covers.sources = found.sources;
        shared.covers.missing = found.missing;
        shared.covers.first
    };
    show(ctx, app, first);
}

/// What Core answered, for tests that answer for it.
#[cfg(all(test, feature = "mister"))]
pub(crate) fn landed_for_test(ctx: &Ctx, app: &App, found: Found) {
    crate::press_feedback::cancel(app);
    release_menu(ctx, app);
    landed(ctx, app, Ok(found));
}

/// The source in use: the one new games get theirs from, where the host
/// keeps that, or the one picked last. Empty when nobody picked one: the
/// setting starts out on a source that only reads files the user has made.
pub(crate) fn used(shared: &Shared) -> String {
    let covers = &shared.persist.device_setup.covers;
    if !covers.is_empty() && covers != rules::OFF {
        return covers.clone();
    }
    let picked = &shared.persist.settings.metadata_scraper;
    if *picked == zaparoo_core::persist::SettingsState::default().metadata_scraper {
        String::new()
    } else {
        picked.clone()
    }
}

fn account_key(source: &Source) -> &'static str {
    match source.account {
        Account::NotNeeded => "covers:free",
        Account::Needed => "covers:account",
        Account::SignedIn => "covers:signed_in",
    }
}

fn source_row(source: &Source, key: &str) -> MenuEntry {
    let mut row = menu_row_keyed(&format!("get:{}", source.id), key, &source.name);
    row.detail_key = account_key(source).into();
    if source.account == Account::Needed {
        row.role = MenuRole::Submenu;
    }
    row
}

fn page_row(id: &str, key: &str) -> MenuEntry {
    with_role(menu_row_keyed(id, key, ""), MenuRole::Submenu)
}

fn show(ctx: &Ctx, app: &App, page: Page) {
    let running = crate::router::media_state(ctx).scraping;
    let (title, arg, entries, chosen) = {
        let shared = lock(&ctx.shared);
        let model = &shared.covers;
        let used = used(&shared);
        let offer = Offer {
            sources: &model.sources,
            systems: &model.systems,
            used: &used,
            missing: model.missing,
            running,
        };
        let named = |rows: Vec<&Source>| -> Vec<MenuEntry> {
            rows.into_iter()
                .map(|source| {
                    let row = source_row(source, "");
                    if source.id == used {
                        with_role(row, MenuRole::Chosen)
                    } else {
                        row
                    }
                })
                .collect()
        };
        let (title, arg, entries) = match page {
            Page::Offer => {
                let (title, arg) = heading(&shared);
                (title, arg, offer.rows().iter().map(row_entry).collect())
            }
            Page::Sources => {
                let mut rows = named(offer.suggested());
                if offer.has_others() {
                    rows.push(page_row("all", "covers:more"));
                }
                if keeps_covers(ctx) && shared.persist.device_setup.covers != rules::OFF {
                    rows.push(with_role(
                        menu_row_keyed("off", "covers:none", ""),
                        MenuRole::Action,
                    ));
                }
                ("title:covers_source", String::new(), rows)
            }
            Page::All => ("title:covers_source", String::new(), named(offer.all())),
        };
        let chosen = entries
            .iter()
            .position(|row| row.role == MenuRole::Chosen)
            .unwrap_or(0);
        (title, arg, entries, chosen)
    };
    let long = entries.len() > SHORT_LIST;
    crate::router::present_list(ctx, app, ListContext::Covers(page), title, entries);
    let overlays = app.global::<crate::Overlays>();
    overlays.set_list_arg(arg.into());
    let missing = lock(&ctx.shared).covers.missing.unwrap_or(0);
    overlays.set_list_number(i32::try_from(missing).unwrap_or(i32::MAX));
    overlays.set_list_form(long);
    overlays.set_list_index(i32::try_from(chosen).unwrap_or(0));
}

fn heading(shared: &Shared) -> (&'static str, String) {
    let model = &shared.covers;
    match (&model.scope, model.missing) {
        (Scope::All, Some(0)) => ("title:covers_complete", String::new()),
        (Scope::All, Some(missing)) => (
            "title:covers_missing",
            zaparoo_app::format::count(i64::from(missing), &shared.persist.settings.language),
        ),
        (Scope::System(id), _) => ("title:covers_for", crate::systems::display_name(shared, id)),
        (Scope::Game(game), _) => ("title:covers_for", game.name.clone()),
        _ => ("title:covers", String::new()),
    }
}

fn row_entry(row: &Row<'_>) -> MenuEntry {
    match row {
        Row::Get(source) => source_row(source, "covers:get"),
        Row::Try(source) => source_row(source, "covers:try"),
        Row::Again(source) => {
            menu_row_keyed(&format!("get:{}", source.id), "covers:again", &source.name)
        }
        Row::Stop => menu_row_keyed("stop", "covers:stop", ""),
        Row::Other => page_row("other", "covers:other"),
        Row::More => page_row("more", "covers:options"),
    }
}

/// The host has folders of its own, so covers for what is added to them
/// can follow by themselves.
fn keeps_covers(ctx: &Ctx) -> bool {
    ctx.folders.available()
}

/// Whether a pick turns the panel to another of its pages.
pub(crate) fn turns_page(id: &str) -> bool {
    matches!(id, "other" | "all")
}

/// Back: to the page this one was opened from. False when that was no page.
pub(crate) fn back(ctx: &Ctx, app: &App, page: Page) -> bool {
    let first = lock(&ctx.shared).covers.first;
    let to = match page {
        _ if page == first => return false,
        Page::All => Page::Sources,
        Page::Sources | Page::Offer => Page::Offer,
    };
    show(ctx, app, to);
    true
}

pub(crate) fn accept(ctx: &Ctx, app: &App, id: &str) {
    match id {
        "other" => show(ctx, app, Page::Sources),
        "all" => show(ctx, app, Page::All),
        "more" => {
            let scope = {
                let mut shared = lock(&ctx.shared);
                shared.covers.form = true;
                shared.covers.scope.clone()
            };
            crate::media_setup::open(ctx, app, Kind::Scrape, scope);
        }
        "stop" => {
            crate::router::forget_menu_return(ctx);
            stop(ctx, app, None);
        }
        "off" => crate::device_setup::covers_off(ctx, app),
        _ => {
            let Some(id) = id.strip_prefix("get:") else {
                return;
            };
            let account = {
                let mut shared = lock(&ctx.shared);
                let Some(source) = shared.covers.sources.iter().find(|s| s.id == id) else {
                    return;
                };
                let account = source.account;
                shared.covers.login = id.to_string();
                account
            };
            crate::router::forget_menu_return(ctx);
            if account == Account::Needed {
                crate::ra_login::open_source(ctx, app, id);
            } else {
                fetch(ctx, app, id);
            }
        }
    }
}

/// Back from the form. True when the panel it was opened from is up again.
pub(crate) fn form_closed(ctx: &Ctx, app: &App) -> bool {
    let first = {
        let model = &mut lock(&ctx.shared).covers;
        if !std::mem::take(&mut model.form) {
            return false;
        }
        model.first
    };
    show(ctx, app, first);
    true
}

/// The login for a source went through: on with what it was for.
pub(crate) fn signed_in(ctx: &Ctx, app: &App) {
    let id = lock(&ctx.shared).covers.login.clone();
    fetch(ctx, app, &id);
}

/// Stop fetching: one source's runs, or everything.
pub(crate) fn stop(ctx: &Ctx, app: &App, source: Option<String>) {
    let client = ctx.store.client();
    let (ctx2, weak) = (ctx.clone(), app.as_weak());
    let wait = crate::cue::begin(ctx, app, crate::AppCue::Cancelling, "", "");
    ctx.handle.spawn(async move {
        let result = match &source {
            Some(source) => client.media_scrape_cancel_one(source).await,
            None => client.media_scrape_cancel().await,
        };
        let _ = weak.upgrade_in_event_loop(move |app| {
            crate::cue::end(&ctx2, &app, wait);
            if let Err(e) = result {
                tracing::warn!("cancel covers failed: {}", e.message);
                crate::router::report_action_error(&ctx2, &app, "media_cancel", "");
            }
        });
    });
}

/// Fetch from `source` for what the panel is about, and remember the choice.
/// The source it takes over from stops, and what it brought stays.
fn fetch(ctx: &Ctx, app: &App, source: &str) {
    let ms = crate::router::media_state(ctx);
    let old = (ms.scraping
        && ms.scrape_scraper_id != source
        && rules::SUGGESTED.contains(&ms.scrape_scraper_id.as_str()))
    .then(|| ms.scrape_scraper_id.clone());
    let (scope, systems) = {
        let mut shared = lock(&ctx.shared);
        shared.persist.settings.metadata_scraper = source.to_string();
        let scope = match &shared.covers.scope {
            Scope::Game(game) => crate::media_setup::scrape_scope(Some(game), &shared.core_version),
            _ => Ok(None),
        };
        (scope, shared.covers.systems.clone())
    };
    crate::settings::save(ctx, app);
    let Ok(scope) = scope else {
        crate::router::report_action_error(ctx, app, "media_scrape", "");
        return;
    };
    let whole = keeps_covers(ctx) && scope.is_none() && systems.is_empty();
    if whole {
        crate::device_setup::covers_from(ctx, app, source);
    }
    let params = MediaScrapeParams {
        scraper_id: source.to_string(),
        // Core refuses a scope beside systems, an empty list too.
        systems: if scope.is_some() { Vec::new() } else { systems },
        scope,
        force: false,
        queue: true,
    };
    let client = ctx.store.client();
    let (ctx2, weak) = (ctx.clone(), app.as_weak());
    let wait = crate::cue::begin(ctx, app, crate::AppCue::Starting, "", "");
    ctx.handle.spawn(async move {
        if let Some(old) = old {
            if let Err(e) = client.media_scrape_cancel_one(&old).await {
                tracing::warn!("cancel {old} failed: {}", e.message);
            }
        }
        let result = client.media_scrape(params).await;
        let _ = weak.upgrade_in_event_loop(move |app| {
            crate::cue::end(&ctx2, &app, wait);
            let again =
                whole && crate::device_setup::covers_asked(&ctx2, &app, result.as_ref().err());
            if let (Err(e), false) = (result, again) {
                tracing::warn!("covers failed to start: {}", e.message);
                crate::router::report_action_error(&ctx2, &app, "media_scrape", "");
            }
            crate::settings::refresh(&ctx2, &app);
        });
    });
}
