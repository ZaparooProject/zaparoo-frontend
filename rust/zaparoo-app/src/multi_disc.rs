// Zaparoo Frontend
// Copyright (c) 2026 Wizzo Pty Ltd and the Zaparoo Project contributors.
// SPDX-License-Identifier: LicenseRef-PolyForm-Noncommercial-1.0.0

//! A folder of one game's discs: Core lists it as one row that launches a
//! single disc, and the row's menu offers the rest. The Core calls stay in
//! the shell.

/// Browse cap for a game's disc folder.
pub const MAX_DISCS: u32 = 100;

/// The folder a disc of a multi-disc set is in, which stands for the game:
/// the set's discs are always its direct contents. None for a path with no
/// folder to name.
pub fn folder_of(disc_path: &str) -> Option<&str> {
    let (folder, _) = disc_path.rsplit_once('/')?;
    (!folder.trim_end_matches('/').is_empty() && !folder.ends_with('/')).then_some(folder)
}

/// How one disc reads in the list of them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Label {
    /// Core's disc number; the view words it.
    Disc(String),
    /// Core tagged no disc, so the file's own name tells it apart: the
    /// discs of one game all carry the game's title.
    File(String),
}

/// The label for one disc file of a disc folder, from its `(type, value)` tags.
pub fn label<'a>(
    tags: impl IntoIterator<Item = (&'a str, &'a str)>,
    path: &str,
    name: &str,
) -> Label {
    tags.into_iter()
        .find(|(tag_type, value)| *tag_type == "disc" && !value.trim().is_empty())
        .map_or_else(
            || Label::File(crate::media_list::file_stem_or_name(path, name, false)),
            |(_, value)| Label::Disc(value.trim().to_string()),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_disc_leads_to_the_folder_that_stands_for_its_game() {
        assert_eq!(
            folder_of("/g/PSX/Saga/Saga (Disc 2).chd"),
            Some("/g/PSX/Saga")
        );
        assert_eq!(
            folder_of("source://romm/PSX/Saga/Saga%20(Disc%202).chd"),
            Some("source://romm/PSX/Saga")
        );
        for path in ["", "Saga (Disc 2).chd", "/Saga.chd", "romm://Saga.chd"] {
            assert_eq!(folder_of(path), None, "{path}");
        }
    }

    #[test]
    fn a_disc_is_named_by_its_number_and_otherwise_by_its_file() {
        assert_eq!(
            label(
                [("region", "us"), ("disc", " 2 ")],
                "/g/Chrono Cross/Chrono Cross (Disc 2).cue",
                "Chrono Cross"
            ),
            Label::Disc("2".into())
        );
        assert_eq!(
            label(
                [("region", "us"), ("disc", "")],
                "/g/Chrono Cross/Chrono Cross (Disc 2).bin",
                "Chrono Cross"
            ),
            Label::File("Chrono Cross (Disc 2)".into())
        );
    }
}
