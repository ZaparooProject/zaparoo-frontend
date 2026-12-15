// Zaparoo Frontend
// Copyright (c) 2026 Wizzo Pty Ltd and the Zaparoo Project contributors.
// SPDX-License-Identifier: LicenseRef-PolyForm-Noncommercial-1.0.0

//! Group by for the list screens (Favorites, Liked, Play later, Disliked
//! and Top played): none, by system, or by one tag type. A tag grouping
//! opens on its groups, one per value of the type, with an Unknown group
//! for the games that carry none. A game sits in every group it has a
//! value for. Genre groups by its top-level value: a game tagged
//! `genre:action:platformer` is in Action.

/// How a list is grouped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ListGrouping {
    None,
    System,
    Publisher,
    Developer,
    Genre,
    Year,
}

impl ListGrouping {
    /// The choices in the order the Group by picker lists them.
    pub const ALL: [Self; 6] = [
        Self::None,
        Self::System,
        Self::Publisher,
        Self::Developer,
        Self::Genre,
        Self::Year,
    ];

    /// The value the config keeps.
    pub const fn token(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::System => "system",
            Self::Publisher => "publisher",
            Self::Developer => "developer",
            Self::Genre => "genre",
            Self::Year => "year",
        }
    }

    /// A kept value. Empty and unknown values read as no grouping, so a
    /// value a newer version wrote opens the plain list.
    pub fn from_token(kept: &str) -> Self {
        let kept = kept.trim();
        Self::ALL
            .into_iter()
            .find(|grouping| grouping.token() == kept)
            .unwrap_or(Self::None)
    }

    /// The tag type a tag grouping groups by.
    pub const fn tag_type(self) -> Option<&'static str> {
        match self {
            Self::None | Self::System => None,
            Self::Publisher => Some("publisher"),
            Self::Developer => Some("developer"),
            Self::Genre => Some("genre"),
            Self::Year => Some("year"),
        }
    }

    /// Groups by a tag type.
    pub const fn by_tag(self) -> bool {
        self.tag_type().is_some()
    }

    /// Values group under their first segment (`action:platformer` under
    /// `action`).
    pub const fn rolls_up(self) -> bool {
        matches!(self, Self::Genre)
    }

    /// The `Labels.menu-value` key naming the grouping.
    pub const fn label_key(self) -> &'static str {
        match self {
            Self::None => "group:none",
            Self::System => "group:system",
            Self::Publisher => "group:publisher",
            Self::Developer => "group:developer",
            Self::Genre => "group:genre",
            Self::Year => "group:year",
        }
    }
}

/// The prefix of an Unknown group's key.
const UNTAGGED: &str = "untagged";

/// Which group: one value of a type, or the games with no value of it.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum GroupKey {
    Value { kind: String, value: String },
    Unknown { kind: String },
}

impl GroupKey {
    pub fn value(kind: &str, value: &str) -> Self {
        Self::Value {
            kind: kind.trim().to_string(),
            value: value.trim().to_string(),
        }
    }

    pub fn unknown(kind: &str) -> Self {
        Self::Unknown {
            kind: kind.trim().to_string(),
        }
    }

    /// The value the state file keeps: `publisher:capcom`, or
    /// `untagged:publisher` for Unknown.
    pub fn token(&self) -> String {
        match self {
            Self::Value { kind, value } => format!("{kind}:{value}"),
            Self::Unknown { kind } => format!("{UNTAGGED}:{kind}"),
        }
    }

    /// A kept key; `None` for one that is empty or malformed.
    pub fn from_token(kept: &str) -> Option<Self> {
        let (kind, value) = kept.trim().split_once(':')?;
        let (kind, value) = (kind.trim(), value.trim());
        if kind.is_empty() || value.is_empty() {
            return None;
        }
        if kind == UNTAGGED {
            return (!value.contains(':')).then(|| Self::unknown(value));
        }
        Some(Self::value(kind, value))
    }

    /// The tag type the group belongs to.
    pub fn kind(&self) -> &str {
        match self {
            Self::Value { kind, .. } | Self::Unknown { kind } => kind,
        }
    }

    pub fn is_unknown(&self) -> bool {
        matches!(self, Self::Unknown { .. })
    }
}

/// One tag value with how many of the list's games carry it, as Core's
/// scoped `media.tags` answers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TagCount {
    pub value: String,
    /// Core's display label for the value; empty when it has none.
    pub label: String,
    pub count: u32,
}

/// One group of a list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Group {
    pub key: GroupKey,
    /// Core's label for the value; empty for Unknown and unlabelled values.
    pub label: String,
    /// How many of the list's games it holds.
    pub count: u32,
    /// The `media.search` tags that pick its games out of the list: the
    /// value itself, or for a rolled-up value an OR of it and each value
    /// under it. Empty for Unknown, which filters by `untagged`.
    pub tags: Vec<String>,
}

impl Group {
    /// The `untagged` types a search for the group's games sends.
    pub fn untagged(&self) -> Vec<String> {
        match &self.key {
            GroupKey::Unknown { kind } => vec![kind.clone()],
            GroupKey::Value { .. } => Vec::new(),
        }
    }
}

/// The most tags one search takes in Core.
const CORE_MAX_TAGS: usize = 50;

/// The most tags one group's filter sends: Core's limit less the list's own
/// tag and the vertical filter. Genre's largest parent (sports, with 44
/// subgenres) fits whole.
pub const MAX_GROUP_TAGS: usize = CORE_MAX_TAGS - 1 - crate::tate::VERTICAL_TAGS.len();

/// A value's first segment, the group it rolls up into.
fn parent(value: &str) -> &str {
    value.split_once(':').map_or(value, |(head, _)| head).trim()
}

/// A list's groups from Core's counts: `counted` is each value with its
/// game count (rolled up for a rolling grouping), `values` every value the
/// list's games carry without the rollup (only read for a rolling
/// grouping), and `unknown` how many games carry no value. Unknown is left
/// out when it holds nothing. Unordered; see `order`.
pub fn build(
    grouping: ListGrouping,
    counted: &[TagCount],
    values: &[String],
    unknown: u32,
) -> Vec<Group> {
    let Some(kind) = grouping.tag_type() else {
        return Vec::new();
    };
    let mut groups: Vec<Group> = counted
        .iter()
        .filter(|tag| tag.count > 0 && !tag.value.trim().is_empty())
        .map(|tag| {
            let value = tag.value.trim();
            Group {
                key: GroupKey::value(kind, value),
                label: tag.label.trim().to_string(),
                count: tag.count,
                tags: if grouping.rolls_up() {
                    rolled_tags(kind, value, values)
                } else {
                    vec![format!("{kind}:{value}")]
                },
            }
        })
        .collect();
    if unknown > 0 {
        groups.push(Group {
            key: GroupKey::unknown(kind),
            label: String::new(),
            count: unknown,
            tags: Vec::new(),
        });
    }
    groups
}

/// A rolled-up value's filter: the value alone, or an OR of it and every
/// value under it the list holds, capped at `MAX_GROUP_TAGS`.
fn rolled_tags(kind: &str, value: &str, values: &[String]) -> Vec<String> {
    let mut members: Vec<&str> = vec![value];
    for candidate in values {
        let candidate = candidate.trim();
        if candidate != value && parent(candidate) == value && !members.contains(&candidate) {
            members.push(candidate);
        }
    }
    if members.len() == 1 {
        return vec![format!("{kind}:{value}")];
    }
    members
        .into_iter()
        .take(MAX_GROUP_TAGS)
        .map(|member| format!("~{kind}:{member}"))
        .collect()
}

/// Order groups for the screen: Year by number, oldest first; the rest by
/// their shown name, ignoring case; Unknown last. `name` is a group's name
/// as shown.
pub fn order(groups: &mut [Group], name: impl Fn(&Group) -> String) {
    let year = |group: &Group| match &group.key {
        GroupKey::Value { kind, value } if kind == "year" => value.trim().parse::<i64>().ok(),
        _ => None,
    };
    groups.sort_by_cached_key(|group| {
        (
            group.key.is_unknown(),
            year(group).is_none(),
            year(group).unwrap_or(0),
            name(group).to_lowercase(),
            group.key.token(),
        )
    });
}

/// The groups one game of a fixed list falls in, from its tags as
/// (type, value) pairs: each value of the grouping's type, rolled up when
/// the grouping rolls up, once each; Unknown when it has none.
pub fn keys_of<'a>(
    grouping: ListGrouping,
    tags: impl IntoIterator<Item = (&'a str, &'a str)>,
) -> Vec<GroupKey> {
    let Some(kind) = grouping.tag_type() else {
        return Vec::new();
    };
    let mut keys: Vec<GroupKey> = Vec::new();
    for (tag_type, value) in tags {
        if !tag_type.trim().eq_ignore_ascii_case(kind) {
            continue;
        }
        let value = if grouping.rolls_up() {
            parent(value)
        } else {
            value.trim()
        };
        if value.is_empty() {
            continue;
        }
        let key = GroupKey::value(kind, value);
        if !keys.contains(&key) {
            keys.push(key);
        }
    }
    if keys.is_empty() {
        keys.push(GroupKey::unknown(kind));
    }
    keys
}

/// A fixed list's groups (Top played's ranked games), counted in Rust from
/// each game's tags. A rolled-up value's label is its own when a game
/// carries the value itself. Unordered; see `order`.
pub fn groups_of<'a, G, T>(grouping: ListGrouping, games: G) -> Vec<Group>
where
    G: IntoIterator<Item = T>,
    T: IntoIterator<Item = (&'a str, &'a str, &'a str)>,
{
    let mut groups: Vec<Group> = Vec::new();
    for game in games {
        let tags: Vec<(&str, &str, &str)> = game.into_iter().collect();
        for key in keys_of(
            grouping,
            tags.iter().map(|(kind, value, _)| (*kind, *value)),
        ) {
            let label = match &key {
                GroupKey::Value { value, .. } => tags
                    .iter()
                    .find(|(kind, tag, _)| {
                        key.kind().eq_ignore_ascii_case(kind.trim()) && tag.trim() == value
                    })
                    .map(|(_, _, label)| label.trim().to_string())
                    .unwrap_or_default(),
                GroupKey::Unknown { .. } => String::new(),
            };
            match groups.iter_mut().find(|group| group.key == key) {
                Some(group) => {
                    group.count += 1;
                    if group.label.is_empty() {
                        group.label = label;
                    }
                }
                None => groups.push(Group {
                    key,
                    label,
                    count: 1,
                    tags: Vec::new(),
                }),
            }
        }
    }
    groups
}

/// Whether a game of a fixed list is in a group, from its tags.
pub fn holds<'a>(
    grouping: ListGrouping,
    key: &GroupKey,
    tags: impl IntoIterator<Item = (&'a str, &'a str)>,
) -> bool {
    keys_of(grouping, tags).contains(key)
}

/// Where the cursor lands on a list's groups: the kept group, or when it
/// is gone, the group that now sorts where it was (the one after it, or the
/// last). `None` when there are no groups.
pub fn landing(
    groups: &[Group],
    kept: Option<&GroupKey>,
    name: impl Fn(&Group) -> String,
) -> Option<usize> {
    if groups.is_empty() {
        return None;
    }
    let Some(kept) = kept else {
        return Some(0);
    };
    if let Some(index) = groups.iter().position(|group| &group.key == kept) {
        return Some(index);
    }
    let gone = Group {
        key: kept.clone(),
        label: String::new(),
        count: 0,
        tags: Vec::new(),
    };
    let mut probe: Vec<Group> = groups.to_vec();
    probe.push(gone);
    order(&mut probe, name);
    let at = probe
        .iter()
        .position(|group| &group.key == kept)
        .unwrap_or(0);
    Some(at.min(groups.len() - 1))
}

/// A group known by its kept key alone, as a restore has it before the
/// groups load: its own value's filter and no count. A rolled-up value
/// stands for itself only until Core names its subvalues.
pub fn stand_in(key: GroupKey) -> Group {
    let tags = match &key {
        GroupKey::Value { kind, value } => vec![format!("{kind}:{value}")],
        GroupKey::Unknown { .. } => Vec::new(),
    };
    Group {
        key,
        label: String::new(),
        count: 0,
        tags,
    }
}

/// What a group is called: its value's name (genre values through the
/// tag vocabulary, Core's label when it sent one), or Unknown.
pub fn name(group: &Group) -> crate::game_details::Name {
    match &group.key {
        GroupKey::Unknown { .. } => crate::game_details::Name {
            key: "unknown".to_string(),
            ..crate::game_details::Name::default()
        },
        GroupKey::Value { kind, value } => crate::game_details::values(&crate::game_details::Tag {
            tag_type: kind,
            tag: value,
            label: &group.label,
        })
        .into_iter()
        .next()
        .map_or_else(
            || crate::game_details::Name {
                text: value.clone(),
                ..crate::game_details::Name::default()
            },
            |first| first.name,
        ),
    }
}

/// The `ZapScript` that launches a random game from one group of a list:
/// the list's tag and the group's. `None` for Unknown, and for a group
/// whose values a `ZapScript` tag list cannot hold (a comma).
pub fn random_launch_text(list_tag: &str, group: &Group) -> Option<String> {
    if group.key.is_unknown() || group.tags.is_empty() {
        return None;
    }
    let mut tags = vec![list_tag.trim().to_string()];
    tags.extend(group.tags.iter().cloned());
    if tags.iter().any(|tag| tag.contains(',')) {
        return None;
    }
    let mut escaped = String::new();
    for (index, tag) in tags.iter().enumerate() {
        if index > 0 {
            escaped.push(',');
        }
        for ch in tag.chars() {
            if matches!(ch, '^' | '?' | '&' | '|') {
                escaped.push('^');
            }
            escaped.push(ch);
        }
    }
    Some(format!("**launch.random:all?tags={escaped}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn counted(value: &str, count: u32) -> TagCount {
        TagCount {
            value: value.to_string(),
            label: String::new(),
            count,
        }
    }

    #[test]
    fn kept_groupings_read_back_and_unknown_ones_read_as_none() {
        for grouping in ListGrouping::ALL {
            assert_eq!(ListGrouping::from_token(grouping.token()), grouping);
        }
        assert_eq!(ListGrouping::from_token(""), ListGrouping::None);
        assert_eq!(ListGrouping::from_token(" genre "), ListGrouping::Genre);
        assert_eq!(ListGrouping::from_token("series"), ListGrouping::None);
        assert_eq!(ListGrouping::System.tag_type(), None);
        assert_eq!(ListGrouping::Year.tag_type(), Some("year"));
        assert!(ListGrouping::Developer.by_tag() && !ListGrouping::System.by_tag());
        assert!(ListGrouping::Genre.rolls_up() && !ListGrouping::Publisher.rolls_up());
        assert_eq!(ListGrouping::Publisher.label_key(), "group:publisher");
    }

    #[test]
    fn group_keys_round_trip_through_their_tokens() {
        let capcom = GroupKey::value("publisher", "capcom");
        assert_eq!(capcom.token(), "publisher:capcom");
        assert_eq!(GroupKey::from_token("publisher:capcom"), Some(capcom));
        let unknown = GroupKey::unknown("genre");
        assert_eq!(unknown.token(), "untagged:genre");
        assert_eq!(GroupKey::from_token("untagged:genre"), Some(unknown));
        assert_eq!(
            GroupKey::from_token("genre:action:platformer"),
            Some(GroupKey::value("genre", "action:platformer"))
        );
        assert_eq!(GroupKey::from_token(""), None);
        assert_eq!(GroupKey::from_token("publisher:"), None);
        assert_eq!(GroupKey::from_token("capcom"), None);
        assert_eq!(GroupKey::from_token("untagged:a:b"), None);
    }

    #[test]
    fn groups_filter_by_their_value_and_unknown_only_shows_when_it_holds_games() {
        let groups = build(
            ListGrouping::Publisher,
            &[
                counted("capcom", 3),
                counted("sega", 0),
                counted("konami", 1),
            ],
            &[],
            0,
        );
        assert_eq!(groups.len(), 2);
        assert_eq!(groups[0].tags, vec!["publisher:capcom".to_string()]);
        assert!(groups[0].untagged().is_empty());
        let groups = build(ListGrouping::Year, &[counted("1991", 2)], &[], 4);
        let unknown = groups.last();
        assert_eq!(unknown.map(|g| &g.key), Some(&GroupKey::unknown("year")));
        assert_eq!(unknown.map(|g| g.count), Some(4));
        assert!(unknown.is_some_and(|g| g.tags.is_empty()));
        assert_eq!(unknown.map(Group::untagged), Some(vec!["year".to_string()]));
        assert!(build(ListGrouping::System, &[counted("x", 1)], &[], 1).is_empty());
    }

    #[test]
    fn a_rolled_up_genre_filters_by_itself_or_any_genre_under_it() {
        let values: Vec<String> = [
            "action",
            "action:platformer",
            "action:shooter",
            "puzzle",
            "actionrpg",
        ]
        .iter()
        .map(ToString::to_string)
        .collect();
        let groups = build(
            ListGrouping::Genre,
            &[
                counted("action", 5),
                counted("puzzle", 1),
                counted("sports", 2),
            ],
            &values,
            0,
        );
        assert_eq!(
            groups[0].tags,
            vec![
                "~genre:action".to_string(),
                "~genre:action:platformer".to_string(),
                "~genre:action:shooter".to_string()
            ]
        );
        assert_eq!(groups[1].tags, vec!["genre:puzzle".to_string()]);
        assert_eq!(groups[2].tags, vec!["genre:sports".to_string()]);
        let many: Vec<String> = (0..60).map(|n| format!("action:sub{n}")).collect();
        let groups = build(ListGrouping::Genre, &[counted("action", 60)], &many, 0);
        assert_eq!(groups[0].tags.len(), MAX_GROUP_TAGS);
    }

    #[test]
    fn the_largest_genre_filters_whole_with_the_list_and_vertical_tags() {
        let sports: Vec<String> = (0..44).map(|n| format!("sports:sub{n}")).collect();
        let groups = build(ListGrouping::Genre, &[counted("sports", 44)], &sports, 0);
        assert_eq!(groups[0].tags.len(), 45);
        let request = crate::tate::with_vertical(
            std::iter::once("user:favorite".to_string())
                .chain(groups[0].tags.clone())
                .collect(),
            true,
        );
        assert!(request.len() <= CORE_MAX_TAGS, "{}", request.len());
    }

    #[test]
    fn groups_sort_by_name_years_by_number_and_unknown_last() {
        let mut groups = build(
            ListGrouping::Publisher,
            &[
                counted("sega", 1),
                counted("Capcom", 1),
                counted("atari", 1),
            ],
            &[],
            2,
        );
        order(&mut groups, |group| group.key.token());
        let tokens: Vec<String> = groups.iter().map(|group| group.key.token()).collect();
        assert_eq!(
            tokens,
            [
                "publisher:atari",
                "publisher:Capcom",
                "publisher:sega",
                "untagged:publisher"
            ]
        );
        let mut years = build(
            ListGrouping::Year,
            &[
                counted("2001", 1),
                counted("199x", 1),
                counted("987", 1),
                counted("1991", 1),
            ],
            &[],
            1,
        );
        order(&mut years, |group| group.key.token());
        let tokens: Vec<String> = years.iter().map(|group| group.key.token()).collect();
        assert_eq!(
            tokens,
            [
                "year:987",
                "year:1991",
                "year:2001",
                "year:199x",
                "untagged:year"
            ]
        );
    }

    #[test]
    fn a_fixed_list_counts_each_game_once_per_group() {
        let games = [
            vec![
                ("genre", "action", "Action"),
                ("genre", "action:platformer", ""),
                ("publisher", "capcom", ""),
            ],
            vec![("genre", "action:shooter", ""), ("genre", "puzzle", "")],
            vec![("publisher", "sega", "")],
        ];
        let mut groups = groups_of(
            ListGrouping::Genre,
            games.iter().map(|tags| tags.iter().copied()),
        );
        order(&mut groups, |group| group.key.token());
        let summary: Vec<(String, u32, String)> = groups
            .iter()
            .map(|group| (group.key.token(), group.count, group.label.clone()))
            .collect();
        assert_eq!(
            summary,
            vec![
                ("genre:action".to_string(), 2, "Action".to_string()),
                ("genre:puzzle".to_string(), 1, String::new()),
                ("untagged:genre".to_string(), 1, String::new()),
            ]
        );
        let shooter = [("genre", "action:shooter")];
        assert!(holds(
            ListGrouping::Genre,
            &GroupKey::value("genre", "action"),
            shooter
        ));
        assert!(!holds(
            ListGrouping::Genre,
            &GroupKey::unknown("genre"),
            shooter
        ));
        assert!(holds(
            ListGrouping::Publisher,
            &GroupKey::unknown("publisher"),
            shooter
        ));
    }

    #[test]
    fn a_gone_group_lands_on_the_one_that_now_sorts_in_its_place() {
        let mut groups = build(
            ListGrouping::Publisher,
            &[counted("atari", 1), counted("sega", 1)],
            &[],
            0,
        );
        order(&mut groups, |group| group.key.token());
        let name = |group: &Group| group.key.token();
        assert_eq!(landing(&groups, None, name), Some(0));
        let sega = GroupKey::value("publisher", "sega");
        assert_eq!(landing(&groups, Some(&sega), name), Some(1));
        let capcom = GroupKey::value("publisher", "capcom");
        assert_eq!(landing(&groups, Some(&capcom), name), Some(1));
        let zoom = GroupKey::value("publisher", "zoom");
        assert_eq!(landing(&groups, Some(&zoom), name), Some(1));
        assert_eq!(landing(&[], Some(&zoom), name), None);
    }

    #[test]
    fn random_launch_scopes_to_the_list_and_the_group() {
        let groups = build(
            ListGrouping::Genre,
            &[counted("action", 2), counted("a&b", 1), counted("x,y", 1)],
            &["action".to_string(), "action:shooter".to_string()],
            1,
        );
        assert_eq!(
            random_launch_text("user:favorite", &groups[0]).as_deref(),
            Some("**launch.random:all?tags=user:favorite,~genre:action,~genre:action:shooter")
        );
        assert_eq!(
            random_launch_text("user:liked", &groups[1]).as_deref(),
            Some("**launch.random:all?tags=user:liked,genre:a^&b")
        );
        assert_eq!(random_launch_text("user:liked", &groups[2]), None);
        assert_eq!(random_launch_text("user:liked", &groups[3]), None);
    }

    #[test]
    fn a_group_is_named_by_its_value_or_unknown() {
        let group = |key: GroupKey, label: &str| Group {
            key,
            label: label.to_string(),
            count: 1,
            tags: Vec::new(),
        };
        assert_eq!(
            name(&group(GroupKey::unknown("publisher"), "")).key,
            "unknown"
        );
        assert_eq!(
            name(&group(GroupKey::value("genre", "action"), "")).key,
            "v:genre.action"
        );
        let capcom = name(&group(GroupKey::value("publisher", "capcom"), "Capcom"));
        assert_eq!((capcom.key.as_str(), capcom.text.as_str()), ("", "Capcom"));
        let year = name(&group(GroupKey::value("year", "1994"), ""));
        assert!(year.key.is_empty() || year.text.is_empty());
    }

    #[test]
    fn a_kept_key_stands_in_with_its_own_filter() {
        let capcom = stand_in(GroupKey::value("publisher", "capcom"));
        assert_eq!(capcom.tags, ["publisher:capcom"]);
        assert_eq!(capcom.count, 0);
        let unknown = stand_in(GroupKey::unknown("genre"));
        assert!(unknown.tags.is_empty());
        assert_eq!(unknown.untagged(), ["genre"]);
    }
}
