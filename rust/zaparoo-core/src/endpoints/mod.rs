// Zaparoo Frontend
// Copyright (c) 2026 Wizzo Pty Ltd and the Zaparoo Project contributors.
// SPDX-License-Identifier: LicenseRef-PolyForm-Noncommercial-1.0.0
//
// One `Endpoint` (or `Mutation`) impl per file. See `crate::store` for
// the trait surface and how endpoints participate in the cache + tag
// invalidation system.

pub mod catalog;
pub mod decks;
pub mod launchers;
pub mod list_groups;
pub mod media_browse;
pub mod media_history;
pub mod media_history_top;
pub mod media_recommended;
pub mod media_search;
pub mod media_tags_update;
pub mod media_user_list;
pub mod readers_write;
mod retained;
pub mod run;
pub mod system_launcher_default;
pub mod systems_tagged;
pub mod systems_user_list;
