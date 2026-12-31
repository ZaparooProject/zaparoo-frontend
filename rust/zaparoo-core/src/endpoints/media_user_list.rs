// Zaparoo Frontend
// Copyright (c) 2026 Wizzo Pty Ltd and the Zaparoo Project contributors.
// SPDX-License-Identifier: LicenseRef-PolyForm-Noncommercial-1.0.0
//
// `MediaUserListEndpoint`: first page of one built-in list (Favorites,
// Liked, Disliked, Play later), the media tagged with its `user:*` flag.

use crate::client::{Client, ClientError};
use crate::collections::UserList;
use crate::media_types::{MediaSearchParams, MediaSearchResult};
use crate::store::{Endpoint, Tag};
use futures_util::future::BoxFuture;
use std::sync::Arc;

#[derive(Debug, Clone, Eq, PartialEq, Hash)]
pub struct UserListArgs {
    pub list: UserList,
    pub max_results: u32,
    pub sort: Option<String>,
    pub systems: Vec<String>,
    /// Tags the list's own flag is narrowed by (a group's tags, the TATE
    /// vertical pair).
    pub tags: Vec<String>,
    /// Tag types the list's games must carry none of (its Unknown group).
    pub untagged: Vec<String>,
}

impl UserListArgs {
    #[must_use]
    pub fn new(
        list: UserList,
        max_results: u32,
        sort: Option<String>,
        mut systems: Vec<String>,
    ) -> Self {
        systems.retain(|system| !system.is_empty());
        systems.sort();
        systems.dedup();
        Self {
            list,
            max_results,
            sort,
            systems,
            tags: Vec::new(),
            untagged: Vec::new(),
        }
    }

    /// Narrow the list by `tags` as well as its own flag.
    #[must_use]
    pub fn with_tags(mut self, tags: Vec<String>) -> Self {
        self.tags = tags;
        self
    }

    /// Keep only the games carrying no tag of each of `types`.
    #[must_use]
    pub fn with_untagged(mut self, types: Vec<String>) -> Self {
        self.untagged = types;
        self
    }
}

#[derive(Debug)]
pub struct MediaUserListEndpoint;

impl Endpoint for MediaUserListEndpoint {
    type Args = UserListArgs;
    type Output = MediaSearchResult;
    const NAME: &'static str = "MediaUserList";

    fn cache_bytes(output: &Self::Output) -> Option<usize> {
        Some(super::retained::bytes(output))
    }

    fn fetch(
        client: Arc<Client>,
        args: Self::Args,
    ) -> BoxFuture<'static, Result<Self::Output, ClientError>> {
        Box::pin(async move {
            client
                .media_search(MediaSearchParams {
                    systems: args.systems,
                    max_results: Some(args.max_results),
                    tags: std::iter::once(args.list.tag().to_string())
                        .chain(args.tags)
                        .collect(),
                    sort: args.sort,
                    untagged: args.untagged,
                    ..MediaSearchParams::default()
                })
                .await
        })
    }

    fn provides(_args: &Self::Args, output: &Self::Output) -> Vec<Tag> {
        let mut tags = vec![Tag::any(Self::NAME), Tag::MEDIA_DB];
        if output.results.iter().any(|item| item.multi_disc) {
            tags.push(Tag::DISC_SETS);
        }
        tags
    }
}

#[cfg(test)]
mod tests {
    use super::UserListArgs;
    use crate::collections::UserList;

    #[test]
    fn cache_identity_includes_list_sort_and_system_scope() {
        let fav = UserList::Favorite;
        let default = UserListArgs::new(fav, 25, None, Vec::new());
        let sorted = UserListArgs::new(fav, 25, Some("name-asc".into()), Vec::new());
        let scoped = UserListArgs::new(fav, 25, None, vec!["SNES".into()]);
        let liked = UserListArgs::new(UserList::Liked, 25, None, Vec::new());
        assert_ne!(default, sorted);
        assert_ne!(default, scoped);
        assert_ne!(default, liked);
        assert_ne!(
            default,
            UserListArgs::new(fav, 25, None, Vec::new()).with_tags(vec!["~search:tate:cw".into()])
        );
        assert_ne!(
            default,
            UserListArgs::new(fav, 25, None, Vec::new()).with_untagged(vec!["genre".into()])
        );
        assert_eq!(
            UserListArgs::new(
                fav,
                25,
                None,
                vec!["SNES".into(), "NES".into(), "SNES".into()]
            ),
            UserListArgs::new(fav, 25, None, vec!["NES".into(), "SNES".into()]),
        );
    }
}
