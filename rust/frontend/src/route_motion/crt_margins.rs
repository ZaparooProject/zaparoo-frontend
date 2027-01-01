// Zaparoo Frontend
// Copyright (c) 2026 Wizzo Pty Ltd and the Zaparoo Project contributors.
// SPDX-License-Identifier: LicenseRef-PolyForm-Noncommercial-1.0.0
//
// The Screen position page's margins, from the arrows to the layout.

#![allow(clippy::expect_used, reason = "a failed file operation fails the test")]

use super::*;
use crate::router::lock;
use crate::{CrtAdjust, Overlays};

#[test]
fn margins_move_the_layout_once_the_pattern_closes_and_are_saved() {
    assert!(slint::platform::set_platform(Box::new(ProbePlatform)).is_ok());
    let dir = tempfile::tempdir().expect("a directory for the config");
    let (app, window) = boot();
    let (_runtime, mut ctx) = offline_ctx();
    ctx.crt_enabled = true;
    ctx.config_path = dir.path().join("frontend.toml");
    app.global::<crate::Theme>().set_crt(true);
    let sizing = app.global::<Sizing>();
    sizing.set_crt(true);
    settle(&window);
    let scene = || (sizing.get_screen_width(), sizing.get_screen_height());
    let (w, h) = (W as f32, H as f32);
    // The tuned safe area: 6 px a side and 5% top and bottom.
    assert_eq!(scene(), (w - 12.0, h - 18.0));

    let press = |action| crate::router::handle_action(&ctx, &app, action);
    let overlays = app.global::<Overlays>();
    crate::router::open_crt_calibration(&ctx, &app);
    press("context_menu");
    assert_eq!(overlays.get_crt_adjust(), CrtAdjust::Width);
    press("context_menu");
    assert_eq!(overlays.get_crt_adjust(), CrtAdjust::Margins);
    for action in ["left", "left", "left", "right", "down", "up", "up"] {
        press(action);
    }
    settle(&window);
    assert_eq!(
        (overlays.get_crt_margin_h(), overlays.get_crt_margin_v()),
        (2, -1)
    );
    // The picture's own position and width are not touched.
    {
        let shared = lock(&ctx.shared);
        let s = &shared.persist.settings;
        assert_eq!((s.crt_h_offset, s.crt_v_offset, s.crt_h_size), (0, 0, 0));
    }
    assert_eq!(
        scene(),
        (w - 12.0, h - 18.0),
        "the layout waits for the page"
    );

    press("accept");
    settle(&window);
    assert!(!overlays.get_crt_calibration_open());
    assert_eq!(scene(), (w - 16.0, h - 16.0));
    let saved = std::fs::read_to_string(&ctx.config_path).expect("config");
    assert!(saved.contains("crt_margin_h = 2"), "{saved}");
    assert!(saved.contains("crt_margin_v = -1"), "{saved}");

    // The page opens on what was saved, on the first adjustment.
    crate::router::open_crt_calibration(&ctx, &app);
    assert_eq!(overlays.get_crt_adjust(), CrtAdjust::Position);
    assert_eq!(
        (overlays.get_crt_margin_h(), overlays.get_crt_margin_v()),
        (2, -1)
    );

    // Rotated, left and right still move the edges beside the viewer, which
    // are the picture's top and bottom.
    app.global::<Shell>()
        .set_orientation(crate::Orientation::Cw);
    press("context_menu");
    press("context_menu");
    press("left");
    press("up");
    assert_eq!(
        (overlays.get_crt_margin_h(), overlays.get_crt_margin_v()),
        (1, 0)
    );
}
