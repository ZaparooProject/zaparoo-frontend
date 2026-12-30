// Zaparoo Frontend
// Copyright (c) 2026 Wizzo Pty Ltd and the Zaparoo Project contributors.
// SPDX-License-Identifier: LicenseRef-PolyForm-Noncommercial-1.0.0

//! The built-in Hub tile icons: a curated set of Lucide icons in folders,
//! and the embedded system logos, both offered by Change icon… beside the
//! user's own images.
//!
//! A tile stores its pick in `frontend.toml` as `icon:<name>` or
//! `system:<logo stem>`, never as a place in the browser, so an icon that
//! moves to another folder keeps every tile that uses it. The browser walks
//! the set through virtual folders (`icons:`, `icons:/<folder>`, `logos:`)
//! that the file browser's path helpers join and split like disk paths.

use std::sync::OnceLock;

const MANIFEST: &str = include_str!("data/icon_library.txt");

/// A tile `icon` value naming a built-in icon.
pub const ICON_PREFIX: &str = "icon:";
/// A tile `icon` value naming an embedded system logo by its stem.
pub const SYSTEM_PREFIX: &str = "system:";
/// The glyph key prefix the frontend rasterizes a built-in icon under.
pub const GLYPH_PREFIX: &str = "library/";
/// The Icons Place: its folders.
pub const ICONS_ROOT: &str = "icons:";
/// The System logos Place: every logo.
pub const LOGOS_ROOT: &str = "logos:";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Folder {
    /// Stable id the view words (`play`, `adventure`, …).
    pub id: &'static str,
    pub icons: Vec<&'static str>,
}

/// The manifest's folders and icons, in its order. A line in `[brackets]`
/// opens a folder, `#` starts a comment, blank lines are skipped.
fn parse(text: &'static str) -> Vec<Folder> {
    let mut folders: Vec<Folder> = Vec::new();
    for line in text.lines().map(str::trim) {
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some(id) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            folders.push(Folder {
                id: id.trim(),
                icons: Vec::new(),
            });
        } else if let Some(folder) = folders.last_mut() {
            folder.icons.push(line);
        }
    }
    folders
}

/// Every built-in folder, in browse order.
pub fn folders() -> &'static [Folder] {
    static FOLDERS: OnceLock<Vec<Folder>> = OnceLock::new();
    FOLDERS.get_or_init(|| parse(MANIFEST))
}

/// Every built-in icon name, folder by folder.
pub fn names() -> impl Iterator<Item = &'static str> {
    folders()
        .iter()
        .flat_map(|folder| folder.icons.iter().copied())
}

/// The folder holding the built-in icon `name`.
pub fn folder_of(name: &str) -> Option<&'static Folder> {
    folders().iter().find(|folder| folder.icons.contains(&name))
}

/// The glyph key for the built-in icon `name`.
pub fn glyph_key(name: &str) -> String {
    format!("{GLYPH_PREFIX}{name}")
}

/// What a tile's `icon` value picks from the built-in set.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Choice<'a> {
    Icon(&'a str),
    System(&'a str),
}

/// An `icon:` or `system:` value; `None` for a file name or path.
pub fn parse_value(icon: &str) -> Option<Choice<'_>> {
    if let Some(name) = icon.strip_prefix(ICON_PREFIX) {
        Some(Choice::Icon(name))
    } else {
        icon.strip_prefix(SYSTEM_PREFIX).map(Choice::System)
    }
}

/// Whether `dir` is one of the built-in set's virtual folders.
pub fn is_virtual(dir: &str) -> bool {
    dir.starts_with(ICONS_ROOT) || dir.starts_with(LOGOS_ROOT)
}

/// Whether `dir` is a virtual folder the browser can list: Icons, one of
/// its folders, or System logos.
pub fn is_folder(dir: &str) -> bool {
    dir == ICONS_ROOT || dir == LOGOS_ROOT || folder_id(dir).is_some()
}

/// Whether an embedded logo is offered as a tile icon. `DevErr` is Core's
/// developer system, drawn with a bug glyph, not a system's mark.
pub fn offers_logo(stem: &str) -> bool {
    stem != "DevErr"
}

/// The browser's folder for an icon folder id.
pub fn folder_dir(id: &str) -> String {
    format!("{ICONS_ROOT}/{id}")
}

/// The folder id `dir` names, when it is one of the icon folders.
pub fn folder_id(dir: &str) -> Option<&'static str> {
    let id = dir.strip_prefix(ICONS_ROOT)?.strip_prefix('/')?;
    folders()
        .iter()
        .find(|folder| folder.id == id)
        .map(|folder| folder.id)
}

/// The browser path of a logo by its stem.
pub fn logo_path(stem: &str) -> String {
    format!("{LOGOS_ROOT}/{stem}")
}

/// The browser path of a built-in icon in its folder.
pub fn icon_path(folder: &str, name: &str) -> String {
    format!("{}/{name}", folder_dir(folder))
}

/// Where the browser opens for a tile's current `icon`, and the entry it
/// lands on: the icon's folder, or System logos. `None` for anything else,
/// and for an icon no longer in the set.
pub fn browse_target(icon: &str) -> Option<(String, String)> {
    match parse_value(icon)? {
        Choice::Icon(name) => {
            let folder = folder_of(name)?;
            Some((folder_dir(folder.id), icon_path(folder.id, name)))
        }
        Choice::System(stem) if !stem.is_empty() => Some((LOGOS_ROOT.to_string(), logo_path(stem))),
        Choice::System(_) => None,
    }
}

/// The tile `icon` value a picked browser path stores.
pub fn value_for_path(path: &str) -> Option<String> {
    if let Some(stem) = path
        .strip_prefix(LOGOS_ROOT)
        .and_then(|rest| rest.strip_prefix('/'))
    {
        return (!stem.is_empty() && !stem.contains('/')).then(|| format!("{SYSTEM_PREFIX}{stem}"));
    }
    let rest = path.strip_prefix(ICONS_ROOT)?.strip_prefix('/')?;
    let (folder, name) = rest.split_once('/')?;
    folder_of(name)
        .filter(|found| found.id == folder)
        .map(|_| format!("{ICON_PREFIX}{name}"))
}

/// System logos as the browser lists them: `(stem, caption)` sorted by
/// caption under the letter its rail files it under, then by stem.
pub fn sorted_logos(mut logos: Vec<(String, String)>) -> Vec<(String, String)> {
    logos.sort_by_cached_key(|(stem, caption)| {
        (
            crate::file_browser::letter_key(caption),
            caption.to_lowercase(),
            stem.clone(),
        )
    });
    logos
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn the_manifest_has_eight_folders_and_every_icon_once() {
        let ids: Vec<&str> = folders().iter().map(|folder| folder.id).collect();
        assert_eq!(
            ids,
            [
                "play",
                "adventure",
                "sports",
                "animals",
                "media",
                "home",
                "tech",
                "symbols"
            ]
        );
        assert!(folders().iter().all(|folder| !folder.icons.is_empty()));
        let mut seen = HashSet::new();
        for name in names() {
            assert!(seen.insert(name), "{name} is listed twice");
            assert!(
                name.chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-'),
                "{name} is not a Lucide file name"
            );
        }
        assert_eq!(seen.len(), 162);
    }

    #[test]
    fn values_parse_and_glyph_keys_follow_the_name() {
        assert_eq!(parse_value("icon:trophy"), Some(Choice::Icon("trophy")));
        assert_eq!(
            parse_value("system:SNES.jp"),
            Some(Choice::System("SNES.jp"))
        );
        assert_eq!(parse_value("rpgs"), None);
        assert_eq!(parse_value("/media/fat/art.png"), None);
        assert_eq!(glyph_key("trophy"), "library/trophy");
    }

    #[test]
    fn a_pick_round_trips_through_its_browser_path() {
        assert_eq!(
            browse_target("icon:gamepad"),
            Some(("icons:/play".into(), "icons:/play/gamepad".into()))
        );
        assert_eq!(
            value_for_path("icons:/play/gamepad").as_deref(),
            Some("icon:gamepad")
        );
        assert_eq!(
            browse_target("system:SNES.jp"),
            Some(("logos:".into(), "logos:/SNES.jp".into()))
        );
        assert_eq!(
            value_for_path("logos:/SNES.jp").as_deref(),
            Some("system:SNES.jp")
        );
    }

    #[test]
    fn an_unknown_or_misplaced_icon_is_no_pick() {
        assert_eq!(browse_target("icon:not-an-icon"), None);
        assert_eq!(browse_target("system:"), None);
        assert_eq!(browse_target("rpgs"), None);
        assert_eq!(value_for_path("icons:/tech/gamepad"), None);
        assert_eq!(value_for_path("icons:/play"), None);
        assert_eq!(value_for_path("logos:"), None);
        assert_eq!(value_for_path("/media/fat/art.png"), None);
    }

    #[test]
    fn only_the_set_names_virtual_folders() {
        assert!(is_virtual("icons:") && is_virtual("icons:/play") && is_virtual("logos:"));
        assert!(!is_virtual("/media/fat"));
        assert_eq!(folder_id("icons:/media"), Some("media"));
        assert_eq!(folder_id("icons:/nope"), None);
        assert_eq!(folder_id("icons:"), None);
        assert!(is_folder("icons:") && is_folder("icons:/play") && is_folder("logos:"));
        assert!(!is_folder("icons:/nope") && !is_folder("logos:/SNES") && !is_folder("/"));
    }

    #[test]
    fn every_logo_but_core_s_developer_system_is_offered() {
        assert!(offers_logo("SNES") && offers_logo("SNES.jp"));
        assert!(!offers_logo("DevErr"));
    }

    #[test]
    fn logos_sort_by_caption_under_their_letter() {
        let sorted = sorted_logos(vec![
            ("SNES".into(), "Super Nintendo".into()),
            ("ThreeDO".into(), "3DO".into()),
            ("Amiga".into(), "amiga".into()),
            ("SNES.jp".into(), "Super Nintendo".into()),
        ]);
        let stems: Vec<&str> = sorted.iter().map(|(stem, _)| stem.as_str()).collect();
        assert_eq!(stems, ["ThreeDO", "Amiga", "SNES", "SNES.jp"]);
    }
}
