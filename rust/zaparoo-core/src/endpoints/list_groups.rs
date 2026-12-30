// Zaparoo Frontend
// Copyright (c) 2026 Wizzo Pty Ltd and the Zaparoo Project contributors.
// SPDX-License-Identifier: LicenseRef-PolyForm-Noncommercial-1.0.0
//
// `ListGroupsEndpoint`: one built-in list's values of a tag type, each with
// how many of the list's games carry it, and how many carry none (scoped
// `media.tags`), for a list grouped by publisher, developer, genre or year.

use crate::client::{Client, ClientError};
use crate::collections::UserList;
use crate::media_types::{MediaTagsParams, TagInfo};
use crate::store::{Endpoint, Tag};
use futures_util::future::BoxFuture;
use std::sync::Arc;

#[derive(Debug, Clone, Eq, PartialEq, Hash)]
pub struct ListGroupsArgs {
    pub list: UserList,
    /// The tag type the list is grouped by.
    pub tag_type: String,
    /// Count values under their first segment (genre); the values
    /// themselves come back too, which a group's games filter needs.
    pub rollup: bool,
    /// Tags the list's own flag is narrowed by (the TATE vertical pair).
    pub tags: Vec<String>,
}

/// A list's groups as Core counted them.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ListGroupsResult {
    /// Each value with its game count, rolled up when asked.
    pub counted: Vec<TagInfo>,
    /// Every value the list's games carry, not rolled up. Empty unless
    /// `rollup` was asked.
    pub values: Vec<String>,
    /// How many of the list's games carry no value of the type.
    pub unknown: i64,
}

fn params(args: &ListGroupsArgs, rollup: bool) -> MediaTagsParams {
    MediaTagsParams {
        tags: std::iter::once(args.list.tag().to_string())
            .chain(args.tags.iter().cloned())
            .collect(),
        types: vec![args.tag_type.clone()],
        rollup,
        ..MediaTagsParams::default()
    }
}

#[derive(Debug)]
pub struct ListGroupsEndpoint;

impl Endpoint for ListGroupsEndpoint {
    type Args = ListGroupsArgs;
    type Output = ListGroupsResult;
    const NAME: &'static str = "ListGroups";

    fn cache_bytes(output: &Self::Output) -> Option<usize> {
        Some(super::retained::bytes(output))
    }

    fn fetch(
        client: Arc<Client>,
        args: Self::Args,
    ) -> BoxFuture<'static, Result<Self::Output, ClientError>> {
        Box::pin(async move {
            let counted = client.media_tags(params(&args, args.rollup)).await?;
            let values = if args.rollup {
                client
                    .media_tags(params(&args, false))
                    .await?
                    .tags
                    .into_iter()
                    .filter(|tag| tag.tag_type == args.tag_type)
                    .map(|tag| tag.tag)
                    .collect()
            } else {
                Vec::new()
            };
            Ok(ListGroupsResult {
                unknown: counted.untagged.get(&args.tag_type).copied().unwrap_or(0),
                counted: counted
                    .tags
                    .into_iter()
                    .filter(|tag| tag.tag_type == args.tag_type)
                    .collect(),
                values,
            })
        })
    }

    fn provides(_args: &Self::Args, _output: &Self::Output) -> Vec<Tag> {
        vec![Tag::any(Self::NAME), Tag::MEDIA_DB]
    }
}

#[cfg(test)]
mod tests {
    use super::{params, ListGroupsArgs};
    use crate::collections::UserList;

    #[test]
    fn scopes_tags_to_the_list_and_the_grouped_type() {
        let args = ListGroupsArgs {
            list: UserList::Liked,
            tag_type: "genre".into(),
            rollup: true,
            tags: vec!["~search:tate:cw".into()],
        };
        let rolled = params(&args, true);
        assert_eq!(rolled.tags, vec!["user:liked", "~search:tate:cw"]);
        assert_eq!(rolled.types, vec!["genre"]);
        assert!(rolled.rollup);
        assert!(rolled.systems.is_empty() && rolled.untagged.is_empty());
        let json = serde_json::to_value(params(&args, false)).unwrap_or_default();
        assert!(json.get("rollup").is_none());
        assert!(json.get("untagged").is_none());
    }
}
