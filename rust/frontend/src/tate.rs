// Zaparoo Frontend
// Copyright (c) 2026 Wizzo Pty Ltd and the Zaparoo Project contributors.
// SPDX-License-Identifier: LicenseRef-PolyForm-Noncommercial-1.0.0
//
// The TATE vertical filter's adapter: whether a request over some systems
// applies it (`zaparoo_app::tate` holds the rule), and Core's vertical
// count per system, watched while the filter is on so the Systems screen
// and Search's system picker count what a list will show.

use std::collections::HashMap;

use slint::ComponentHandle;
use zaparoo_app::tate as rules;
use zaparoo_core::collections::UserList;
use zaparoo_core::endpoints::systems_tagged::{tagged_args, SystemsTaggedEndpoint};
use zaparoo_core::remote_resource::ResourceStatus;

use crate::router::{lock, Ctx, Shared};
use crate::App;

/// The vertical counts and the watch that keeps them current.
#[derive(Debug, Default)]
pub struct TateState {
    /// Core's vertical count per system; `None` until Core answers, and
    /// while the filter is off.
    counts: Option<HashMap<String, u32>>,
    /// The counts subscription while the filter is on.
    watch: crate::scoped_task::ScopedTask,
    watching: bool,
}

/// Whether the filter is on: the screen is rotated and Settings > Display
/// > Vertical games only is on.
pub fn active(shared: &Shared) -> bool {
    rules::active(
        crate::games::rotated(shared),
        shared.persist.settings.vertical_games_only,
    )
}

/// Whether a request over `systems` applies the filter: it is on and every
/// system is an arcade system the catalog knows. No systems means every
/// system, which never applies.
pub fn applies(shared: &Shared, systems: &[String]) -> bool {
    rules::applies(
        active(shared),
        systems.iter().map(|id| {
            shared
                .systems
                .iter()
                .find(|system| system.id == *id)
                .map(|system| system.category.as_str())
        }),
    )
}

/// The tags for a request: `tags`, then the vertical pair when `applies`.
pub fn request_tags(tags: Vec<String>, applies: bool) -> Vec<String> {
    rules::with_vertical(tags, applies)
}

/// The tags of a built-in list narrowed to vertical games, for its
/// per-system counts.
pub fn list_tags(list: UserList) -> Vec<String> {
    tagged_args(rules::with_vertical(vec![list.tag().to_string()], true))
}

/// The count a system shows: its vertical count for an arcade system while
/// the filter is on (unknown until Core answers), else `total`.
pub fn count(shared: &Shared, id: &str, category: &str, total: Option<u32>) -> Option<u32> {
    let counts = if !active(shared) {
        rules::Counts::Off
    } else if let Some(counts) = &shared.tate.counts {
        rules::Counts::Ready(counts)
    } else {
        rules::Counts::Loading
    };
    rules::count(counts, id, category, total)
}

/// Core's counts from a tagged `systems` answer.
pub fn counts_of(result: &zaparoo_core::media_types::SystemsResult) -> HashMap<String, u32> {
    rules::counts_by_id(
        result
            .systems
            .iter()
            .map(|system| (system.id.as_str(), system.media_count)),
    )
}

/// Start watching the vertical counts when the filter turns on, and drop
/// them when it turns off. Called once the catalog is in and whenever the
/// setting or the orientation changes.
pub fn sync(ctx: &Ctx, app: &App) {
    {
        let mut shared = lock(&ctx.shared);
        let on = active(&shared);
        if on == shared.tate.watching {
            return;
        }
        shared.tate.watching = on;
        if !on {
            shared.tate.watch.cancel();
            shared.tate.counts = None;
            return;
        }
    }
    let args = tagged_args(rules::with_vertical(Vec::new(), true));
    let resource = ctx.store.subscribe::<SystemsTaggedEndpoint>(args);
    let mut rx = resource.subscribe();
    let weak = app.as_weak();
    let ctx2 = ctx.clone();
    let task = ctx.handle.spawn(async move {
        // The resource lives as long as the watch, so an index or scrape
        // that finishes refetches it in place.
        let _resource = resource;
        loop {
            let snapshot = rx.borrow_and_update().clone();
            match snapshot {
                ResourceStatus::Ready(result) => {
                    let counts = counts_of(&result);
                    let ctx3 = ctx2.clone();
                    let _ = weak.upgrade_in_event_loop(move |app| {
                        {
                            let mut shared = lock(&ctx3.shared);
                            if !shared.tate.watching {
                                return;
                            }
                            shared.tate.counts = Some(counts);
                        }
                        on_counts(&ctx3, &app);
                    });
                }
                ResourceStatus::Errored { message, .. } => {
                    tracing::warn!("tate: vertical counts failed: {message}");
                }
                ResourceStatus::Idle | ResourceStatus::Loading => {}
            }
            if rx.changed().await.is_err() {
                return;
            }
        }
    });
    lock(&ctx.shared).tate.watch.replace(task);
}

/// The filter turned on or off (the setting, or the orientation): the
/// counts follow, and a list behind the change reloads under the new rule.
pub fn changed(ctx: &Ctx, app: &App) {
    sync(ctx, app);
    crate::deck_filter::sync(ctx, app);
    crate::systems::reproject(ctx, app);
    crate::games::refresh_visibility(ctx, app);
}

/// New counts: the Systems screen recounts its tiles, drawn when on show
/// and kept for Back when another screen sits over it; an open Search
/// system picker updates its rows.
fn on_counts(ctx: &Ctx, app: &App) {
    crate::search::refresh_system_counts(ctx, app);
    if crate::navigation::active() {
        return;
    }
    if app.global::<crate::Shell>().get_active_screen() == crate::Screen::Systems {
        crate::systems::reproject(ctx, app);
    } else if lock(&ctx.shared).systems_model.mode == crate::SystemsMode::Category {
        let _ = crate::systems::reproject_rows(ctx, app);
    }
}
