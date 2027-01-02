// Zaparoo Frontend
// Copyright (c) 2026 Wizzo Pty Ltd and the Zaparoo Project contributors.
// SPDX-License-Identifier: LicenseRef-PolyForm-Noncommercial-1.0.0

//! Which of the `MiSTer`'s two cores a thread runs on, and who goes first.
//! `MiSTer_Zaparoo` starts the frontend on core 0 alone and runs itself on
//! core 1. The drawing thread keeps core 0 and goes ahead of everything
//! ordinary there, Core included; work that can wait may use what either
//! core has spare. A new thread starts as its parent stands, so every thread
//! the drawing one starts puts itself back first. Does nothing elsewhere.

#[cfg(feature = "mister")]
fn place(mask: usize, nice: libc::c_int) {
    // SAFETY: the mask is one word long, as given, and both calls change only
    // the calling thread.
    unsafe {
        libc::syscall(
            libc::SYS_sched_setaffinity,
            0,
            size_of::<usize>(),
            &raw const mask,
        );
        libc::setpriority(libc::PRIO_PROCESS, 0, nice);
    }
}

/// The thread that draws and handles input.
pub(crate) fn drawing() {
    #[cfg(feature = "mister")]
    place(1, -10);
}

/// The thread that takes half the rows of a moving view. No higher than
/// `MiSTer_Zaparoo`, whose core it shares.
pub(crate) fn helper() {
    #[cfg(feature = "mister")]
    place(2, 0);
}

/// Everything that is neither: as `MiSTer_Zaparoo` starts the frontend.
pub(crate) fn ordinary() {
    #[cfg(feature = "mister")]
    place(1, 0);
}

/// Work that can wait, on whichever core has time: art, covers, backgrounds.
pub(crate) fn spare_time() {
    #[cfg(feature = "mister")]
    place(3, 10);
}
