// Zaparoo Frontend
// Copyright (c) 2026 Wizzo Pty Ltd and the Zaparoo Project contributors.
// SPDX-License-Identifier: LicenseRef-PolyForm-Noncommercial-1.0.0

//! Display handover on the `kms` build. There is no compositor to put a game
//! in front of us: whoever holds the display is the only one that can draw,
//! so a dormant frontend has to let go of it and take it back on waking.

use std::cell::RefCell;
use std::time::Duration;

/// How often to ask for the display while the game is still letting go.
const RETRY: Duration = Duration::from_millis(50);

thread_local! {
    static RETAKE: RefCell<Option<slint::Timer>> = const { RefCell::new(None) };
}

/// Follow the dormant state. Runs on the event loop.
pub(crate) fn follow_dormant(dormant: bool) {
    RETAKE.take();
    if dormant {
        if let Err(e) = i_slint_backend_linuxkms::release_display() {
            tracing::error!("could not hand the display over: {e}");
        }
        return;
    }
    if retake() {
        return;
    }
    let timer = slint::Timer::default();
    timer.start(slint::TimerMode::Repeated, RETRY, || {
        if retake() {
            RETAKE.with_borrow(|timer| {
                if let Some(timer) = timer {
                    timer.stop();
                }
            });
        }
    });
    RETAKE.set(Some(timer));
}

fn retake() -> bool {
    match i_slint_backend_linuxkms::acquire_display() {
        Ok(()) => true,
        Err(e) => {
            tracing::debug!("the display is still taken: {e}");
            false
        }
    }
}
