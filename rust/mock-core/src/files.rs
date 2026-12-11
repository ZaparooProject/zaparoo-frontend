// Zaparoo Frontend
// Copyright (c) 2026 Wizzo Pty Ltd and the Zaparoo Project contributors.
// SPDX-License-Identifier: LicenseRef-PolyForm-Noncommercial-1.0.0
//
// `files.browse` and `files.image` for purpose `image`: one root holding a
// few images and a folder of deck covers, enough to pick a deck's cover
// with Choose cover image…. Shapes follow Core's files methods.

use serde_json::{json, Value};

use crate::fixtures;

/// The one image root: its opaque id and its folder on the "Core host".
pub const ROOT_ID: &str = "r-images";
pub const ROOT_NAME: &str = "/mock/images";

/// Every entry under the root, by its path under it, and whether it is a
/// folder. Folders first, then files, each by name, as Core lists them.
const ENTRIES: &[(&str, bool)] = &[
    ("decks", true),
    ("arcade.png", false),
    ("console.png", false),
    ("handheld.jpg", false),
    ("decks/action.png", false),
    ("decks/puzzle.png", false),
];

fn parent(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(parent, _)| parent)
}

fn is_image(path: &str) -> bool {
    ENTRIES.iter().any(|(entry, dir)| *entry == path && !dir)
}

/// The files methods; `None` for any other.
pub fn route(method: &str, params: &Value) -> Option<Result<Value, String>> {
    match method {
        "files.browse" => Some(browse(params)),
        "files.image" => Some(image(params)),
        _ => None,
    }
}

/// `files.browse`: the roots without `root`, else one page of a folder.
pub fn browse(params: &Value) -> Result<Value, String> {
    let text = |key: &str| params.get(key).and_then(Value::as_str).unwrap_or("");
    match text("purpose") {
        "image" => {}
        "audio" => return Err("audio browsing needs an admin client".into()),
        _ => return Err("invalid params: purpose must be image or audio".into()),
    }
    let root = text("root");
    let path = text("path").trim_matches('/');
    if root.is_empty() {
        if !path.is_empty() {
            return Err("invalid params: path needs root".into());
        }
        return Ok(json!({
            "path": "",
            "roots": [{ "id": ROOT_ID, "name": ROOT_NAME }],
            "entries": [],
            "total": 0,
            "truncated": false,
        }));
    }
    if root != ROOT_ID {
        return Err("unknown root".into());
    }
    if !path.is_empty() && !ENTRIES.iter().any(|(entry, dir)| *entry == path && *dir) {
        return Err("folder not found".into());
    }
    let offset = params.get("offset").and_then(Value::as_u64).unwrap_or(0) as usize;
    let limit = params.get("limit").and_then(Value::as_u64).unwrap_or(100) as usize;
    let listed: Vec<Value> = ENTRIES
        .iter()
        .filter(|(entry, _)| parent(entry) == path)
        .map(|(entry, dir)| {
            json!({
                "name": entry.rsplit('/').next().unwrap_or(entry),
                "path": entry,
                "isDir": dir,
                "size": if *dir { 0 } else { 4096 },
                "modified": "2026-01-01T00:00:00Z",
            })
        })
        .collect();
    let total = listed.len();
    let page: Vec<Value> = listed.into_iter().skip(offset).take(limit).collect();
    Ok(json!({
        "root": root,
        "path": path,
        "entries": page,
        "total": total,
        "truncated": false,
    }))
}

/// `files.image`: one image `files.browse` listed, in the `media.image`
/// shape, drawn as the mock's placeholder art for its path.
pub fn image(params: &Value) -> Result<Value, String> {
    let text = |key: &str| params.get(key).and_then(Value::as_str).unwrap_or("");
    let (root, path) = (text("root"), text("path"));
    if root.is_empty() || path.is_empty() {
        return Err("invalid params: root and path are required".into());
    }
    if root != ROOT_ID || !is_image(path) {
        return Err("image not found".into());
    }
    let mut request = json!({ "system": "Files", "path": format!("{ROOT_NAME}/{path}") });
    if let Some(max_size) = params.get("maxSize") {
        request["maxSize"] = max_size.clone();
    }
    let mut result = fixtures::media_image_response(&request)?;
    result["delivery"] = json!("inline");
    result["typeTag"] = json!("file:image");
    Ok(result)
}

/// Whether a `browse` cover names an image this root holds.
pub fn has_image(root: &str, path: &str) -> bool {
    root == ROOT_ID && is_image(path)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "tests")]

    use super::*;

    #[test]
    fn the_roots_then_a_folder_then_its_subfolder() {
        let roots = browse(&json!({ "purpose": "image" })).unwrap();
        assert_eq!(roots["roots"][0]["id"], ROOT_ID);
        assert_eq!(roots["entries"], json!([]));
        let top = browse(&json!({ "purpose": "image", "root": ROOT_ID })).unwrap();
        assert_eq!(top["total"], 4);
        assert_eq!(top["entries"][0]["isDir"], true);
        assert_eq!(top["entries"][1]["path"], "arcade.png");
        let decks =
            browse(&json!({ "purpose": "image", "root": ROOT_ID, "path": "decks" })).unwrap();
        assert_eq!(decks["entries"][0]["name"], "action.png");
        let paged =
            browse(&json!({ "purpose": "image", "root": ROOT_ID, "offset": 3, "limit": 2 }))
                .unwrap();
        assert_eq!(paged["entries"].as_array().unwrap().len(), 1);
        assert!(browse(&json!({ "purpose": "image", "root": "nope" })).is_err());
    }

    #[test]
    fn an_image_answers_only_for_a_listed_file() {
        let image =
            image(&json!({ "root": ROOT_ID, "path": "decks/action.png", "maxSize": 64 })).unwrap();
        assert_eq!(image["typeTag"], "file:image");
        assert!(super::image(&json!({ "root": ROOT_ID, "path": "decks" })).is_err());
        assert!(has_image(ROOT_ID, "arcade.png"));
        assert!(!has_image(ROOT_ID, "missing.png"));
    }
}
