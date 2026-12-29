// Zaparoo Frontend
// Copyright (c) 2026 Wizzo Pty Ltd and the Zaparoo Project contributors.
// SPDX-License-Identifier: LicenseRef-PolyForm-Noncommercial-1.0.0

//! What the tiles and the details pane show for items without art.

use super::*;
use crate::customization::{seed_cover, Art};
use crate::stand_in::{resolve, resolve_plain, Filled};
use zaparoo_app::media_list::StandIn;

fn system(id: &str, category: &str) -> zaparoo_core::media_types::SystemInfo {
    zaparoo_core::media_types::SystemInfo {
        id: id.into(),
        name: id.into(),
        category: category.into(),
        ..Default::default()
    }
}

fn picture(width: u32) -> slint::Image {
    slint::Image::from_rgba8(slint::SharedPixelBuffer::new(width, 4))
}

fn grid(ctx: &crate::router::Ctx, app: &App, mode: GamesMode, rows: Vec<crate::games::GameRow>) {
    crate::sizing::apply_scene(
        app,
        crate::sizing::Scene::of(app, f64::from(W), f64::from(H), false),
    );
    app.global::<Shell>().set_active_screen(mode.screen());
    {
        let mut shared = crate::router::lock(&ctx.shared);
        shared.games.mode = mode;
        shared.games.grid.set_item_count(rows.len());
        shared.games.rows = rows.into();
    }
    crate::games::render(ctx, app);
}

/// The first tiles' icons, and whether each is drawn as a stand-in.
fn icons(app: &App) -> Vec<(String, bool)> {
    app.global::<crate::GamesView>()
        .get_cells()
        .iter()
        .map(|cell| (cell.glyph_key.to_string(), cell.stand_in))
        .collect()
}

#[test]
fn a_users_image_wins_by_system_then_for_all_then_the_icon() {
    let (_runtime, ctx) = offline_ctx();
    let mut shared = crate::router::lock(&ctx.shared);
    shared.systems = vec![system("SNES", "Console"), system("Movie", "Media")];
    let logo = || Some(Filled::Logo(()));
    let icon = |shared: &crate::router::Shared, id: &str| match resolve_plain(shared, id, 64) {
        Filled::Icon(icon) => Some(icon),
        _ => None,
    };
    assert_eq!(icon(&shared, "SNES"), Some(StandIn::Game));
    assert_eq!(icon(&shared, "movie"), Some(StandIn::Media));
    assert_eq!(icon(&shared, "Unlisted"), Some(StandIn::Game));

    seed_cover("default", 64, Art::Ready(picture(8)));
    let width = |filled: Filled<()>| match filled {
        Filled::Image(image) => image.size().width,
        _ => 0,
    };
    assert_eq!(width(resolve_plain(&shared, "SNES", 64)), 8);
    // Beside other systems, whose game it is matters more.
    assert!(matches!(
        resolve(&shared, "SNES", 64, true, logo),
        Filled::Logo(())
    ));
    assert_eq!(width(resolve(&shared, "SNES", 64, true, || None)), 8);

    // Its own image wins there too, and nothing stands in while it is read.
    seed_cover("snes", 64, Art::Pending);
    assert!(matches!(
        resolve_plain(&shared, "SNES", 64),
        Filled::Pending
    ));
    seed_cover("snes", 64, Art::Ready(picture(16)));
    assert_eq!(width(resolve(&shared, "SNES", 64, true, logo)), 16);
    // One that cannot be read gives way.
    seed_cover("snes", 64, Art::None);
    assert_eq!(width(resolve_plain(&shared, "SNES", 64)), 8);
}

#[test]
fn games_without_art_show_a_small_icon_for_what_they_are() {
    assert!(slint::platform::set_platform(Box::new(ProbePlatform)).is_ok());
    let (app, _window) = boot();
    let (_runtime, ctx) = offline_ctx();
    crate::router::lock(&ctx.shared).systems =
        vec![system("SNES", "Console"), system("WebBrowser", "Software")];
    let mut rows = game_rows("Game", 2);
    rows[0].system_id = "SNES".into();
    rows[1].system_id = "WebBrowser".into();
    grid(&ctx, &app, GamesMode::Browse, rows);
    assert_eq!(
        icons(&app)[..2],
        [
            ("icons/Game".to_string(), true),
            ("categories/Software".to_string(), true)
        ]
    );
}

#[test]
#[allow(clippy::expect_used, reason = "the fixture deck is valid")]
fn a_decks_cards_and_scripts_have_their_own_icons() {
    assert!(slint::platform::set_platform(Box::new(ProbePlatform)).is_ok());
    let (app, _window) = boot();
    let (_runtime, ctx) = offline_ctx();
    let deck: zaparoo_core::collections::Deck = serde_json::from_value(serde_json::json!({
        "deckId": "abc", "name": "Couch", "itemCount": 4,
        "items": [
            {"id": 1, "position": 1, "kind": "card", "name": "Party"},
            {"id": 2, "position": 2, "kind": "script", "name": "Random",
             "zapscript": "**launch.random:genesis"},
            {"id": 3, "position": 3, "kind": "card", "name": "Metroid",
             "media": {"system": "SNES", "path": "SNES/Metroid.sfc", "available": false}},
            {"id": 4, "position": 4, "kind": "script", "name": "Zelda",
             "media": {"system": "NoLogo", "path": "NoLogo/Zelda.bin", "available": false}}
        ]
    }))
    .expect("deck");
    // Only the script that names a game waits for the user's image. A card
    // stays a card whatever it launches.
    seed_cover("default", 64, Art::Pending);
    grid(&ctx, &app, GamesMode::Deck, crate::decks::rows(&deck));
    assert_eq!(
        icons(&app)[..4],
        [
            ("icons/Card".to_string(), true),
            ("icons/Script".to_string(), true),
            ("icons/Card".to_string(), true),
            (String::new(), false)
        ]
    );
}

#[test]
fn a_pinned_game_without_art_is_not_a_blank_tile() {
    assert!(slint::platform::set_platform(Box::new(ProbePlatform)).is_ok());
    let (app, _window) = boot();
    let (_runtime, ctx) = offline_ctx();
    crate::sizing::apply_scene(
        &app,
        crate::sizing::Scene::of(&app, f64::from(W), f64::from(H), false),
    );
    hub_with_saved_search(&ctx, &app);
    crate::router::lock(&ctx.shared).hub.layout.items = vec![zaparoo_core::hub_layout::HubItem {
        kind_raw: "zapscript".into(),
        script: "@SNES/Metroid".into(),
        system: "SNES".into(),
        path: "SNES/Metroid.sfc".into(),
        ..Default::default()
    }];
    let tile = |app: &App| {
        app.global::<HubView>()
            .get_cells()
            .row_data(0)
            .unwrap_or_default()
    };
    crate::hub::rebuild(&ctx, &app);
    assert_eq!(tile(&app).glyph_key, "", "blank while it is asked for");
    for key in ctx.media.pending_keys() {
        ctx.media.insert_negative(key);
    }
    crate::hub::rebuild(&ctx, &app);
    let cell = tile(&app);
    assert_eq!(cell.glyph_key, "icons/Game");
    assert!(!cell.stand_in, "a Hub tile's icon is full size");
}
