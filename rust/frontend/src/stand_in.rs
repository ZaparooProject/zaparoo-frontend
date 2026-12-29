// Zaparoo Frontend
// Copyright (c) 2026 Wizzo Pty Ltd and the Zaparoo Project contributors.
// SPDX-License-Identifier: LicenseRef-PolyForm-Noncommercial-1.0.0
//
// What fills the art slot of a game, movie or app Core has no art for: the
// user's own `custom/covers/` image, the system's logo on lists that mix
// systems, or a stand-in icon. The order is
// `zaparoo_app::media_list::missing_art`.

use crate::customization::{self, Art};
use crate::router::Shared;
use zaparoo_app::customization::DEFAULT_COVER;
use zaparoo_app::media_list::{missing_art, MissingArt, StandIn};

pub(crate) enum Filled<L> {
    /// The user's image.
    Image(slint::Image),
    Logo(L),
    Icon(StandIn),
    /// The image or logo is still being read: the slot stays blank.
    Pending,
}

/// `logo` answers `Logo`, `Pending` while it loads, or nothing for a system
/// without one. It is only asked where a logo is wanted (`mixed_systems`).
pub(crate) fn resolve<L>(
    shared: &Shared,
    system: &str,
    size: u32,
    mixed_systems: bool,
    logo: impl Fn() -> Option<Filled<L>>,
) -> Filled<L> {
    for step in missing_art(mixed_systems) {
        let id = match step {
            MissingArt::SystemCover => system,
            MissingArt::DefaultCover => DEFAULT_COVER,
            MissingArt::Logo => {
                if let Some(logo) = logo() {
                    return logo;
                }
                continue;
            }
            MissingArt::Icon => break,
        };
        match customization::cover_image(id, size) {
            Art::Ready(image) => return Filled::Image(image),
            Art::Pending => return Filled::Pending,
            Art::None => {}
        }
    }
    Filled::Icon(of_system(shared, system))
}

/// The same with no logo in the running.
pub(crate) fn resolve_plain(shared: &Shared, system: &str, size: u32) -> Filled<()> {
    resolve(shared, system, size, false, || None)
}

/// The icon for something that launches from this system.
fn of_system(shared: &Shared, system: &str) -> StandIn {
    let category = shared
        .systems
        .iter()
        .find(|entry| entry.id.eq_ignore_ascii_case(system))
        .map_or("", |entry| entry.category.as_str());
    StandIn::for_category(category)
}
