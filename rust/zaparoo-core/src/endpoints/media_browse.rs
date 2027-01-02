// Zaparoo Frontend
// Copyright (c) 2026 Wizzo Pty Ltd and the Zaparoo Project contributors.
// SPDX-License-Identifier: LicenseRef-PolyForm-Noncommercial-1.0.0
//
// `MediaBrowseEndpoint` — directory listing for the games view. Cache key
// includes path, sorted systems/tags and visibility so callers asking for the same
// scoped path share one fetch task. The frontend only uses this Endpoint
// for the *initial* page of a browse target; cursor-driven follow-up
// pages bypass the cache and call `Client::media_browse` directly,
// because each follow-up has a different cursor.

use crate::client::{Client, ClientError};
use crate::media_types::{merged_root_view, MediaBrowseParams, MediaBrowseResult};
use crate::store::{Endpoint, Tag};
use futures_util::future::BoxFuture;
use std::sync::Arc;

#[derive(Debug, Clone, Eq, PartialEq, Hash)]
pub struct BrowseArgs {
    /// Empty string means "system roots" — caller pairs it with a
    /// non-empty `systems` list and Core returns launcher routes for
    /// those systems.
    pub path: String,
    /// Sorted on construction so cache keys are deterministic across
    /// callers that build the list in different orders.
    pub systems: Vec<String>,
    /// Sorted tag scope. Empty means unfiltered browsing.
    pub tags: Vec<String>,
    /// Initial page size. Part of the cache key so two singletons
    /// asking for the same path with different page sizes don't share
    /// a fetch (in practice each screen has a fixed page size, so
    /// duplicates inside one process are rare).
    pub max_results: u32,
    /// Visibility is part of the cache identity, not a client-side filter.
    pub include_hidden: bool,
    /// Read `path` straight from disk (`media.browse` `live`). A live
    /// browse carries no systems, tags or visibility; `with_live` clears
    /// them so the key and the request agree.
    pub live: bool,
    /// List every match at or below `path` in one flat list.
    pub recursive: bool,
}

impl BrowseArgs {
    pub fn new(
        path: String,
        mut systems: Vec<String>,
        max_results: u32,
        mut tags: Vec<String>,
    ) -> Self {
        systems.sort();
        systems.dedup();
        tags.sort();
        tags.dedup();
        Self {
            path,
            systems,
            tags,
            max_results,
            include_hidden: false,
            live: false,
            recursive: false,
        }
    }

    /// A live browse of `path`: no systems, tags or visibility, which Core
    /// rejects or ignores there.
    #[must_use]
    pub fn live(path: String, max_results: u32) -> Self {
        Self {
            live: true,
            ..Self::new(path, Vec::new(), max_results, Vec::new())
        }
    }

    #[must_use]
    pub fn with_hidden(mut self, include_hidden: bool) -> Self {
        self.include_hidden = include_hidden;
        self
    }

    /// Whether the browse lists everything below `path` in one flat list.
    #[must_use]
    pub fn with_recursive(mut self, recursive: bool) -> Self {
        self.recursive = recursive;
        self
    }

    /// Core's merged system-root view for this scope. Derived, not stored:
    /// the cache key already carries `path` and `systems`, so the view can
    /// never drift from the key it was fetched under.
    pub fn root_view(&self) -> Option<String> {
        if self.live {
            return None;
        }
        merged_root_view(&self.path, &self.systems)
    }
}

#[derive(Debug)]
pub struct MediaBrowseEndpoint;

impl Endpoint for MediaBrowseEndpoint {
    type Args = BrowseArgs;
    type Output = MediaBrowseResult;
    const NAME: &'static str = "MediaBrowse";

    fn cache_bytes(output: &Self::Output) -> Option<usize> {
        Some(super::retained::bytes(output))
    }

    fn fetch(
        client: Arc<Client>,
        args: Self::Args,
    ) -> BoxFuture<'static, Result<Self::Output, ClientError>> {
        Box::pin(async move {
            let root_view = args.root_view();
            client
                .media_browse(MediaBrowseParams {
                    path: args.path,
                    systems: args.systems,
                    include_hidden: (!args.live).then_some(args.include_hidden),
                    max_results: Some(args.max_results),
                    cursor: None,
                    offset: None,
                    anchor_path: None,
                    tags: args.tags,
                    letter: None,
                    sort: None,
                    root_view,
                    live: args.live,
                    recursive: args.recursive,
                })
                .await
        })
    }

    /// Titles, tags and cover flags change when an index or metadata
    /// import finishes, so the cached first page joins `Tag::MEDIA_DB`.
    fn provides(args: &Self::Args, output: &Self::Output) -> Vec<Tag> {
        let mut tags = vec![
            Tag::specific(
                Self::NAME,
                format!(
                    "{}::{}::{}{}{}",
                    args.path,
                    args.systems.join(","),
                    args.tags.join(","),
                    if args.live { "::live" } else { "" },
                    if args.recursive { "::recursive" } else { "" }
                ),
            ),
            Tag::MEDIA_DB,
        ];
        if output.entries.iter().any(|entry| entry.multi_disc) {
            tags.push(Tag::DISC_SETS);
        }
        tags
    }
}

#[cfg(test)]
mod tests {
    use super::BrowseArgs;

    #[test]
    fn browse_args_sorts_systems() {
        let args = BrowseArgs::new(
            String::new(),
            vec!["NES".into(), "SNES".into(), "GBC".into()],
            15,
            Vec::new(),
        );
        assert_eq!(args.systems, vec!["GBC", "NES", "SNES"]);
    }

    #[test]
    fn browse_args_dedups_systems() {
        let args = BrowseArgs::new(
            String::new(),
            vec!["SNES".into(), "SNES".into()],
            15,
            Vec::new(),
        );
        assert_eq!(args.systems, vec!["SNES"]);
    }

    #[test]
    fn browse_args_equal_for_equivalent_inputs_in_any_order() {
        let a = BrowseArgs::new(
            "/roms/shared".into(),
            vec!["SNES".into(), "NES".into()],
            15,
            Vec::new(),
        );
        let b = BrowseArgs::new(
            "/roms/shared".into(),
            vec!["NES".into(), "SNES".into()],
            15,
            Vec::new(),
        );
        assert_eq!(a, b);
    }

    #[test]
    fn browse_args_distinct_for_different_page_sizes() {
        let a = BrowseArgs::new(String::new(), vec!["NES".into()], 15, Vec::new());
        let b = BrowseArgs::new(String::new(), vec!["NES".into()], 30, Vec::new());
        assert_ne!(a, b);
    }

    #[test]
    fn a_recursive_listing_is_cached_apart_from_the_folder() {
        let args = || {
            BrowseArgs::new(
                "/roms/Arcade".into(),
                vec!["Arcade".into()],
                15,
                vec!["genre:shmup".into()],
            )
        };
        assert_ne!(args(), args().with_recursive(true));
        assert_eq!(args(), args().with_recursive(false));
    }

    #[test]
    fn browse_args_normalize_and_distinguish_tag_scope() {
        let unfiltered = BrowseArgs::new(String::new(), vec!["NES".into()], 15, Vec::new());
        let filtered = BrowseArgs::new(
            String::new(),
            vec!["NES".into()],
            15,
            vec!["user:favorite".into(), "user:favorite".into()],
        );
        assert_ne!(unfiltered, filtered);
        assert_eq!(filtered.tags, vec!["user:favorite"]);
    }

    #[test]
    fn browse_cache_identity_distinguishes_hidden_visibility() {
        let visible = BrowseArgs::new(String::new(), vec!["SNES".into()], 100, Vec::new());
        let hidden = visible.clone().with_hidden(true);
        assert_ne!(visible, hidden);
        assert!(!visible.include_hidden);
        assert!(hidden.include_hidden);
        assert_eq!(visible, hidden.with_hidden(false));
    }

    #[test]
    fn a_live_browse_has_its_own_key_and_no_root_view() {
        let indexed = BrowseArgs::new("/media/fat/_Fav".into(), Vec::new(), 100, Vec::new());
        let live = BrowseArgs::live("/media/fat/_Fav".into(), 100);
        assert_ne!(indexed, live);
        assert!(live.systems.is_empty() && live.tags.is_empty());
        assert_eq!(BrowseArgs::live(String::new(), 100).root_view(), None);
    }

    #[test]
    fn browse_args_root_view_is_contents_for_single_system_root() {
        let args = BrowseArgs::new(String::new(), vec!["SNES".into()], 100, Vec::new());
        assert_eq!(args.root_view(), Some("contents".to_string()));
    }

    #[test]
    fn browse_args_root_view_is_none_for_path_browse() {
        let args = BrowseArgs::new("/roms/SNES".into(), vec!["SNES".into()], 100, Vec::new());
        assert_eq!(args.root_view(), None);
    }

    #[test]
    fn browse_args_root_view_is_none_for_multi_system() {
        let args = BrowseArgs::new(
            String::new(),
            vec!["SNES".into(), "NES".into()],
            100,
            Vec::new(),
        );
        assert_eq!(args.root_view(), None);
    }
}
