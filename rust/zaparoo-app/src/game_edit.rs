// Zaparoo Frontend
// Copyright (c) 2026 Wizzo Pty Ltd and the Zaparoo Project contributors.
// SPDX-License-Identifier: LicenseRef-PolyForm-Noncommercial-1.0.0

//! Editing a game's details from Game Info: which fields there are, what
//! each one offers, and what a typed or ticked value becomes. Core keeps
//! the values and has the last word on them; these rules only stop an edit
//! it would certainly refuse. The Zaparoo App edits the same fields.

use crate::form_list::Role;

/// The longest name Core takes, in characters.
pub const NAME_MAX_CHARS: usize = 255;
/// The longest developer or publisher the keyboard takes.
pub const COMPANY_MAX_CHARS: usize = 255;
/// A year is four digits.
pub const YEAR_MAX_CHARS: usize = 4;
/// The years Core's vocabulary holds.
const YEARS: std::ops::RangeInclusive<u16> = 1950..=2099;

/// The `Labels.menu` id of the Edit button, as the kiosk lock knows it.
pub const EDIT_ROW: &str = "edit_details";

/// The images the page edits, the kinds the App offers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ImageKind {
    Main,
    BoxArt,
    Screenshot,
    TitleScreen,
    Logo,
}

impl ImageKind {
    /// Core's name for the kind.
    pub fn id(self) -> &'static str {
        match self {
            Self::Main => "image",
            Self::BoxArt => "boxart",
            Self::Screenshot => "screenshot",
            Self::TitleScreen => "titleshot",
            Self::Logo => "wheel",
        }
    }
}

/// One thing about a game the user can set.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Field {
    Name,
    Year,
    Developer,
    Publisher,
    Genre,
    Players,
    Description,
    Image(ImageKind),
}

impl Field {
    /// Every field, in the page's order.
    pub const ALL: [Field; 12] = [
        Self::Name,
        Self::Year,
        Self::Developer,
        Self::Publisher,
        Self::Genre,
        Self::Players,
        Self::Description,
        Self::Image(ImageKind::Main),
        Self::Image(ImageKind::BoxArt),
        Self::Image(ImageKind::Screenshot),
        Self::Image(ImageKind::TitleScreen),
        Self::Image(ImageKind::Logo),
    ];

    /// The tag type Core keeps the field under, for a field that is a tag.
    pub fn tag_type(self) -> Option<&'static str> {
        match self {
            Self::Year => Some("year"),
            Self::Developer => Some("developer"),
            Self::Publisher => Some("publisher"),
            Self::Genre => Some("genre"),
            Self::Players => Some("players"),
            Self::Name | Self::Description | Self::Image(_) => None,
        }
    }

    /// The field as Core lists it in `userEdited`.
    pub fn edited_key(self) -> String {
        match self {
            Self::Name => "name".to_string(),
            Self::Description => "description".to_string(),
            Self::Image(kind) => format!("images.{}", kind.id()),
            _ => format!("tags.{}", self.tag_type().unwrap_or_default()),
        }
    }

    /// Typed on the keyboard, and the longest value it takes there.
    pub fn typed(self) -> Option<usize> {
        match self {
            Self::Name => Some(NAME_MAX_CHARS),
            Self::Year => Some(YEAR_MAX_CHARS),
            Self::Developer | Self::Publisher => Some(COMPANY_MAX_CHARS),
            _ => None,
        }
    }

    pub fn reach(self) -> Reach {
        match self {
            Self::Image(_) => Reach::ThisVersion,
            _ => Reach::EveryVersion,
        }
    }

    /// Ticked from the values Core knows.
    pub fn ticked(self) -> bool {
        matches!(self, Self::Genre | Self::Players)
    }
}

/// What an edit reaches: Core keeps the text with the title, and images
/// with the one file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reach {
    EveryVersion,
    ThisVersion,
}

/// A row of the edit page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Row {
    /// Hands the edit over to the App.
    WithApp,
    /// Heads the fields that share a reach; focus passes over it.
    Header(Reach),
    Field(Field),
}

/// What a row can do. A row with one thing to do does it at once; one with
/// more lists them on a page of its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Change,
    WithApp,
    /// Drop the user's value: Core puts back the name from the filename,
    /// or looks the field up again.
    Reset,
}

/// The page's rows. `with_app` is false where the frontend already
/// runs inside the App. A description is only ever written in the
/// App, so its row is there to send it, or to reset it.
pub fn rows(with_app: bool, edited: impl Fn(Field) -> bool) -> Vec<Row> {
    let mut rows = Vec::with_capacity(Field::ALL.len() + 3);
    if with_app {
        rows.push(Row::WithApp);
    }
    let mut reach = None;
    for field in Field::ALL {
        if actions(field, with_app, edited(field)).is_empty() {
            continue;
        }
        if reach != Some(field.reach()) {
            reach = Some(field.reach());
            rows.push(Row::Header(field.reach()));
        }
        rows.push(Row::Field(field));
    }
    rows
}

/// The rows as the list cursor sees them.
pub fn roles(rows: &[Row]) -> Vec<Role> {
    rows.iter()
        .map(|row| match row {
            Row::Header(_) => Role::Header,
            Row::WithApp | Row::Field(_) => Role::Option,
        })
        .collect()
}

/// What a row does, in the order its page lists it.
pub fn actions(field: Field, with_app: bool, edited: bool) -> Vec<Action> {
    let mut actions = Vec::new();
    if field == Field::Description {
        if with_app {
            actions.push(Action::WithApp);
        }
    } else {
        actions.push(Action::Change);
    }
    if edited {
        actions.push(Action::Reset);
    }
    actions
}

/// Whether `typed` can be saved as `field`. Blank clears a year, developer
/// or publisher; a game always has a name.
pub fn can_save(field: Field, typed: &str) -> bool {
    let typed = typed.trim();
    match field {
        Field::Name => !typed.is_empty(),
        Field::Year => {
            typed.is_empty()
                || (typed.len() == 4
                    && typed.bytes().all(|b| b.is_ascii_digit())
                    && typed.parse().is_ok_and(|year: u16| YEARS.contains(&year)))
        }
        _ => true,
    }
}

/// The values a typed tag field stands for: its text, or none.
pub fn typed_values(typed: &str) -> Vec<String> {
    let typed = typed.trim();
    if typed.is_empty() {
        Vec::new()
    } else {
        vec![typed.to_string()]
    }
}

/// Whether `typed` says what the keyboard `opened` with.
pub fn same_text(opened: &str, typed: &str) -> bool {
    opened.trim() == typed.trim()
}

/// Tick or untick `value`.
pub fn toggle(ticked: &[String], value: &str) -> Vec<String> {
    if ticked.iter().any(|v| v == value) {
        ticked.iter().filter(|v| *v != value).cloned().collect()
    } else {
        ticked
            .iter()
            .cloned()
            .chain(std::iter::once(value.to_string()))
            .collect()
    }
}

/// Whether two sets of ticks are the same, whatever order they were made in.
pub fn same_values(a: &[String], b: &[String]) -> bool {
    a.len() == b.len() && a.iter().all(|value| b.contains(value))
}

/// Where a value sorts on a checklist: counts by size, then names.
pub fn sort_key(value: &str, name: &str) -> (u8, u32, String) {
    value.parse().map_or_else(
        |_| (1, 0, name.to_lowercase()),
        |count| (0, count, String::new()),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fields_are_named_as_core_lists_them() {
        let keys: Vec<_> = Field::ALL.into_iter().map(Field::edited_key).collect();
        assert_eq!(
            keys,
            [
                "name",
                "tags.year",
                "tags.developer",
                "tags.publisher",
                "tags.genre",
                "tags.players",
                "description",
                "images.image",
                "images.boxart",
                "images.screenshot",
                "images.titleshot",
                "images.wheel",
            ]
        );
    }

    #[test]
    fn the_app_leads_and_goes_when_this_is_the_app() {
        let rows_with = rows(true, |_| false);
        assert_eq!(rows_with[0], Row::WithApp);
        assert_eq!(rows_with[1], Row::Header(Reach::EveryVersion));
        assert_eq!(rows_with[2], Row::Field(Field::Name));
        assert_eq!(rows_with.len(), Field::ALL.len() + 3);

        let hosted = rows(false, |_| false);
        assert!(!hosted.contains(&Row::WithApp));
        assert!(
            !hosted.contains(&Row::Field(Field::Description)),
            "nothing to do for a description but reset one"
        );
        assert!(rows(false, |f| f == Field::Description).contains(&Row::Field(Field::Description)));
    }

    #[test]
    fn only_an_edited_field_can_be_reset() {
        assert_eq!(actions(Field::Name, true, false), [Action::Change]);
        assert_eq!(
            actions(Field::Genre, true, true),
            [Action::Change, Action::Reset]
        );
        assert_eq!(
            actions(Field::Description, true, true),
            [Action::WithApp, Action::Reset]
        );
        assert_eq!(actions(Field::Description, false, true), [Action::Reset]);
    }

    #[test]
    fn a_name_is_required_and_a_year_is_one_core_knows() {
        assert!(!can_save(Field::Name, "  "));
        assert!(can_save(Field::Name, " Chrono Trigger "));
        for year in ["", " 1995 ", "1950", "2099"] {
            assert!(can_save(Field::Year, year), "{year}");
        }
        for year in ["95", "1949", "2100", "19a5", "+199"] {
            assert!(!can_save(Field::Year, year), "{year}");
        }
        assert!(can_save(Field::Developer, ""));
    }

    #[test]
    fn blank_text_is_no_value() {
        assert_eq!(typed_values(" Square "), ["Square"]);
        assert!(typed_values("  ").is_empty());
    }

    #[test]
    fn spaces_around_text_are_no_change() {
        assert!(same_text("Square", " Square "));
        assert!(same_text("", "  "));
        assert!(!same_text("Square", "square"));
    }

    #[test]
    fn ticks_toggle_and_compare_without_order() {
        let ticked = vec!["rpg".to_string()];
        let both = toggle(&ticked, "action");
        assert_eq!(both, ["rpg", "action"]);
        assert!(same_values(
            &both,
            &["action".to_string(), "rpg".to_string()]
        ));
        assert_eq!(toggle(&both, "rpg"), ["action"]);
        assert!(!same_values(&both, &ticked));
    }

    #[test]
    fn counts_come_before_names_in_order_of_size() {
        let mut values = [
            ("vs", "Versus"),
            ("10", ""),
            ("2", ""),
            ("alt", "Alternating"),
        ];
        values.sort_by_key(|(value, name)| sort_key(value, name));
        assert_eq!(values.map(|(value, _)| value), ["2", "10", "alt", "vs"]);
    }
}
