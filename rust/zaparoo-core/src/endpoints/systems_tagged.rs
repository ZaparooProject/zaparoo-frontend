// Zaparoo Frontend
// Copyright (c) 2026 Wizzo Pty Ltd and the Zaparoo Project contributors.
// SPDX-License-Identifier: LicenseRef-PolyForm-Noncommercial-1.0.0
//
// `SystemsTaggedEndpoint`: standard `systems` narrowed by tags, for the
// per-system counts of a filtered library (the TATE vertical filter's
// counts, alone or with a built-in list's flag). Core answers only the
// systems with a match, each with its exact count.

use crate::client::{Client, ClientError};
use crate::media_types::{SystemsParams, SystemsResult};
use crate::store::{Endpoint, Tag};
use futures_util::future::BoxFuture;
use std::sync::Arc;

#[derive(Debug)]
pub struct SystemsTaggedEndpoint;

/// The request's tags in one order, so the same set shares a cache entry.
#[must_use]
pub fn tagged_args(mut tags: Vec<String>) -> Vec<String> {
    tags.retain(|tag| !tag.is_empty());
    tags.sort();
    tags.dedup();
    tags
}

impl Endpoint for SystemsTaggedEndpoint {
    type Args = Vec<String>;
    type Output = SystemsResult;
    const NAME: &'static str = "SystemsTagged";

    fn cache_bytes(output: &Self::Output) -> Option<usize> {
        Some(super::retained::bytes(output))
    }

    fn fetch(
        client: Arc<Client>,
        tags: Self::Args,
    ) -> BoxFuture<'static, Result<Self::Output, ClientError>> {
        Box::pin(async move {
            client
                .systems(SystemsParams {
                    tags,
                    ..SystemsParams::default()
                })
                .await
        })
    }

    fn provides(_args: &Self::Args, _output: &Self::Output) -> Vec<Tag> {
        vec![Tag::any(Self::NAME), Tag::MEDIA_DB]
    }
}

#[cfg(test)]
mod tests {
    use super::tagged_args;

    #[test]
    fn one_tag_set_is_one_key() {
        assert_eq!(
            tagged_args(vec!["b".into(), "a".into(), "b".into(), String::new()]),
            tagged_args(vec!["a".into(), "b".into()]),
        );
    }
}
