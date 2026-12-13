// Zaparoo Frontend
// Copyright (c) 2026 Wizzo Pty Ltd and the Zaparoo Project contributors.
// SPDX-License-Identifier: LicenseRef-PolyForm-Noncommercial-1.0.0

//! `files.browse` and `files.image`: folders and image files on the Core
//! host, under roots Core chooses, for picking an image Core then reads
//! itself (a deck's cover). Paths under a root use forward slashes.

use serde::{Deserialize, Serialize};

/// What `files.browse` lists: image files.
pub const FILES_PURPOSE_IMAGE: &str = "image";

/// Core's largest `files.browse` page.
pub const FILES_PAGE_MAX: u32 = 500;

/// `files.browse`: the roots without `root`, else one page of a folder
/// under it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FilesBrowseParams {
    pub purpose: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub root: String,
    /// The folder under `root`; empty for the root itself.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub path: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub offset: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub limit: Option<u32>,
}

/// One browse root.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FilesRoot {
    /// Opaque, stable for a folder between requests.
    pub id: String,
    /// The folder's path on the Core host.
    pub name: String,
}

/// One folder or file of a listing.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FilesEntry {
    pub name: String,
    /// Under the root, with forward slashes.
    pub path: String,
    #[serde(default)]
    pub is_dir: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FilesBrowseResult {
    /// Only when the request named no root.
    #[serde(default)]
    pub roots: Vec<FilesRoot>,
    #[serde(default)]
    pub path: String,
    #[serde(default)]
    pub entries: Vec<FilesEntry>,
    /// The folder's entries across every page.
    #[serde(default)]
    pub total: u32,
    /// The folder was too large to read whole.
    #[serde(default)]
    pub truncated: bool,
}

/// `files.image`: one image `files.browse` listed. The result has the
/// `media.image` shape.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FilesImageParams {
    pub root: String,
    pub path: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_size: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub delivery: Option<String>,
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "tests")]

    use super::*;
    use serde_json::json;

    #[test]
    fn a_browse_names_only_what_it_asks() {
        let roots = FilesBrowseParams {
            purpose: FILES_PURPOSE_IMAGE.into(),
            ..FilesBrowseParams::default()
        };
        assert_eq!(
            serde_json::to_value(roots).unwrap(),
            json!({ "purpose": "image" })
        );
        let folder = FilesBrowseParams {
            purpose: FILES_PURPOSE_IMAGE.into(),
            root: "r3f9".into(),
            path: "covers".into(),
            offset: Some(500),
            limit: Some(FILES_PAGE_MAX),
        };
        assert_eq!(
            serde_json::to_value(folder).unwrap(),
            json!({ "purpose": "image", "root": "r3f9", "path": "covers",
                    "offset": 500, "limit": 500 })
        );
    }

    #[test]
    fn a_listing_reads_roots_or_entries() {
        let roots: FilesBrowseResult = serde_json::from_value(json!({
            "path": "", "roots": [{ "id": "r1", "name": "/media/fat" }],
            "entries": [], "total": 0, "truncated": false
        }))
        .unwrap();
        assert_eq!(roots.roots[0].name, "/media/fat");
        let folder: FilesBrowseResult = serde_json::from_value(json!({
            "root": "r1", "path": "covers",
            "entries": [
                { "name": "sub", "path": "covers/sub", "isDir": true, "size": 0,
                  "modified": "2026-01-01T00:00:00Z" },
                { "name": "a.png", "path": "covers/a.png", "isDir": false, "size": 9,
                  "modified": "2026-01-01T00:00:00Z" }
            ],
            "total": 2, "truncated": false
        }))
        .unwrap();
        assert!(folder.roots.is_empty());
        assert!(folder.entries[0].is_dir);
        assert_eq!(folder.entries[1].path, "covers/a.png");
        assert_eq!(folder.total, 2);
    }

    #[test]
    fn an_image_asks_by_root_and_path() {
        let params = FilesImageParams {
            root: "r1".into(),
            path: "covers/a.png".into(),
            max_size: Some(256),
            delivery: None,
        };
        assert_eq!(
            serde_json::to_value(params).unwrap(),
            json!({ "root": "r1", "path": "covers/a.png", "maxSize": 256 })
        );
    }
}
