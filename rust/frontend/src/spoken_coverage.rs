// Zaparoo Frontend
// Copyright (c) 2026 Wizzo Pty Ltd and the Zaparoo Project contributors.
// SPDX-License-Identifier: LicenseRef-PolyForm-Noncommercial-1.0.0

//! Nothing drawn may be silent by accident.
//!
//! The screen reader says what `SpokenWords` in `ui/app.slint` composes, and
//! only that. This reads the `.slint` files, follows `SpokenWords` through
//! every function it calls, and fails for a text, a state, an open panel or a
//! row's field that it never reaches. Each is either said, or listed in
//! [`SILENT`] with the reason a listener does not need it.
//!
//! It cannot see a sentence written straight into a view. `docs/content-style.md`
//! ("Spoken text") has the rules for those.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

/// What is drawn and never said, by reason. `Global.property` or
/// `Struct.field`; `*` stands for any owner.
const SILENT: &[(&str, &[&str])] = &[
    (
        "how it is drawn, laid out or keyed",
        &[
            "*.key-kind",
            "*.rail-letter",
            "*.rail-letters",
            "CoreUiView.stand-in",
            "ControllerSlot.bar",
            "CreditsBlock.heading",
            "GameInfoView.manual-fit",
            "GamesView.detail-stand-in",
            "GridCell.cover-exact",
            "GridCell.fetched",
            "GridCell.glyph-key",
            "GridCell.has-cover",
            "GridCell.has-cover-focus",
            "GridCell.has-placeholder",
            "GridCell.is-empty",
            "GridCell.stand-in",
            "GridCell.wordmark",
            "HubItemsView.detail-glyph",
            "HubView.focused-is-category",
            "HubView.label-visible",
            "KeyCell.row",
            "KeyCell.span",
            "KeyCell.start",
            "MusicView.visualizer-style",
            "OnlineListRow.id",
            "Overlays.card-write-key",
            "PressFeedback.owner",
            "SettingsRow.glyph",
            "SettingsView.outgoing-page",
            "Shell.browse-showcase",
            "Shell.crt-standard",
            "Shell.detail-pane-side",
            "Shell.orientation",
            "UpdateRow.depth",
            "UpdateRow.folder",
        ],
    ),
    (
        "a heading, or what sets one apart: the focus never rests on it",
        &["GridCell.heading", "SettingsRow.kind"],
    ),
    (
        "said already, from another property",
        &[
            // The line, title and position of the focused item.
            "GamesView.detail-title",
            "SystemsView.detail-title",
            "MusicView.focused-opens",
            // `HubView.label-badge` and `GamesView.label-system`.
            "GridCell.badge",
            "GridCell.top-label",
            // The row that Game Info reads from its details table.
            "GameInfoView.modal-path",
            "GameInfoView.modal-system",
            // The status under it, in `SettingsLabels.action-status`.
            "SettingsRow.busy",
            // The help bar, which is the hint said once per screen.
            "Buttons.cancel",
            "Buttons.confirm",
            "Buttons.menu",
            "Buttons.options",
            "FileBrowserView.focused-picks",
            "UpdateHelp.button",
            "UpdateHelp.label",
            // The screen's own title says what is being chosen.
            "FileBrowserView.mode",
            "GamePickerView.purpose",
            // The line the desktop's screen reader is handed.
            "Speech.live",
        ],
    ),
    (
        "the detail pane beside a list: too much to hear for each row, and \
         Game Info reads it",
        &["DetailRow.key", "DetailRow.value", "GamesView.detail-path"],
    ),
    (
        "the header's corner, which never takes the focus; what of it is news \
         is a notice of its own",
        &[
            "HeaderPad.charging",
            "HeaderPad.fill",
            "HeaderPad.low",
            "HeaderPad.marks-before",
            "Shell.clock-sample",
            "Shell.clock-text",
            "Shell.kiosk-lock",
            "Shell.music-track",
            "Shell.profile-name",
            "Shell.status-keys",
        ],
    ),
    (
        "progress, which is not read step by step",
        &[
            "CoreUiView.download-done",
            "CoreUiView.download-total",
            "MusicView.duration-text",
            "MusicView.position-text",
            "UpdateView.linux-phase",
            "UpdateView.status-arg",
            "UpdateView.status-kind",
            "UpdateView.transition",
        ],
    ),
    (
        "extra to what the screen says of itself",
        &[
            "AboutView.build-date",
            "MusicView.album",
            "MusicView.up-next",
            "UpdateCounts.database-errors",
            "UpdateCounts.duplicated",
            "UpdateCounts.folder-errors",
            "UpdateCounts.not-overwritten",
            "UpdateCounts.zip-errors",
            "UpdateMembership.info",
            "UpdateView.version",
            "UpdateRow.file-count",
            "UpdateView.linux-current-version",
            "UpdateView.linux-new-version",
        ],
    ),
    (
        "worded only by the module that draws the Update screen; the outcome \
         is said",
        &["UpdateView.error", "UpdateView.error-arg"],
    ),
    (
        "nothing is said under the screensaver",
        &[
            "Saver.bouncing",
            "Saver.pass-title",
            "Saver.score-left",
            "Saver.score-right",
            "Saver.slide-title",
            "Saver.style",
            "SaverSprite.look",
        ],
    ),
];

/// Looks and measurements, with nothing in them to say.
const LOOKS: &[&str] = &[
    "Theme",
    "Sizing",
    "Layout",
    "Motion",
    "GlyphSource",
    "Brand",
];

/// The functions of `App` whose text it passes to `SpokenWords`.
const HANDED: &[&str] = &["screen-title", "header-cue", "context-accept-label"];

type Tokens = Vec<String>;

/// The identifiers and punctuation of a `.slint` file, without its comments.
/// A string's text is dropped: an identifier in one is not a read.
fn tokens(text: &str) -> Tokens {
    let mut out = Vec::new();
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '/' && chars.peek() == Some(&'/') {
            for c in chars.by_ref() {
                if c == '\n' {
                    break;
                }
            }
        } else if c == '/' && chars.peek() == Some(&'*') {
            let mut star = false;
            for c in chars.by_ref().skip(1) {
                if star && c == '/' {
                    break;
                }
                star = c == '*';
            }
        } else if c == '"' {
            let mut escaped = false;
            for c in chars.by_ref() {
                if c == '"' && !escaped {
                    break;
                }
                escaped = c == '\\' && !escaped;
            }
            out.push("\"\"".into());
        } else if c.is_alphanumeric() || c == '_' {
            let mut word = String::from(c);
            while let Some(&c) = chars.peek() {
                if !(c.is_alphanumeric() || c == '_' || c == '-') {
                    break;
                }
                word.push(c);
                chars.next();
            }
            out.push(word);
        } else if !c.is_whitespace() {
            out.push(c.into());
        }
    }
    out
}

/// The index after the bracket that closes the one at `open`.
fn close(tokens: &[String], open: usize) -> usize {
    let mut depth = 0usize;
    for (i, token) in tokens.iter().enumerate().skip(open) {
        match token.as_str() {
            "{" | "(" | "[" => depth += 1,
            "}" | ")" | "]" => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return i + 1;
                }
            }
            _ => {}
        }
    }
    tokens.len()
}

fn is_word(token: &str) -> bool {
    token.starts_with(|c: char| c.is_alphabetic() || c == '_')
}

/// A function's body, or a property's binding.
#[derive(Default)]
struct Body {
    params: HashMap<String, String>,
    returns: String,
    code: Tokens,
}

/// Every global, component, struct and enum of `ui/`.
#[derive(Default)]
struct Ui {
    globals: BTreeSet<String>,
    /// `(owner, property or field)` to its type; `[T]` for a model.
    types: BTreeMap<(String, String), String>,
    structs: BTreeSet<String>,
    /// An enum's variants.
    enums: HashMap<String, Vec<String>>,
    bodies: HashMap<(String, String), Body>,
}

impl Ui {
    fn read(&mut self, file: &[String]) {
        let mut i = 0;
        while i + 1 < file.len() {
            let (kind, name) = (file[i].as_str(), file[i + 1].clone());
            let declared = matches!(kind, "global" | "component" | "struct" | "enum")
                && is_word(&name)
                && (i == 0 || file[i - 1] != ".");
            let Some(open) = declared
                .then(|| file[i..].iter().position(|token| token == "{"))
                .flatten()
            else {
                i += 1;
                continue;
            };
            let end = close(file, i + open);
            let body = &file[i + open + 1..end - 1];
            match kind {
                "enum" => {
                    let variants = body.iter().filter(|token| is_word(token));
                    self.enums.insert(name, variants.cloned().collect());
                }
                "struct" => {
                    for (at, token) in body.iter().enumerate() {
                        if token == ":" && at > 0 {
                            let of: String = body[at + 1..]
                                .iter()
                                .take_while(|token| *token != ",")
                                .map(String::as_str)
                                .collect();
                            self.types.insert((name.clone(), body[at - 1].clone()), of);
                        }
                    }
                    self.structs.insert(name);
                }
                _ => {
                    self.members(&name, body);
                    if kind == "global" {
                        self.globals.insert(name);
                    }
                }
            }
            i = end;
        }
    }

    fn members(&mut self, owner: &str, body: &[String]) {
        let mut i = 0;
        while i < body.len() {
            if body[i] == "property" && body.get(i + 1).is_some_and(|token| token == "<") {
                let end = i + body[i..].iter().position(|t| t == ">").unwrap_or(0);
                let name = (owner.to_string(), body[end + 1].clone());
                self.types.insert(name.clone(), body[i + 2..end].concat());
                if body[end + 2] == ":" {
                    let code: Tokens = body[end + 3..]
                        .iter()
                        .take_while(|token| *token != ";")
                        .cloned()
                        .collect();
                    let code = Body {
                        code,
                        ..Body::default()
                    };
                    self.bodies.entry(name).or_insert(code);
                }
                i = end;
            } else if body[i] == "function" {
                let name = (owner.to_string(), body[i + 1].clone());
                let after = close(body, i + 2);
                let params = body[i + 3..after - 1]
                    .split(|token| token == ",")
                    .filter(|param| param.len() > 2)
                    .map(|param| (param[0].clone(), param[2..].concat()))
                    .collect();
                let open = after + body[after..].iter().position(|t| t == "{").unwrap_or(0);
                let end = close(body, open);
                let function = Body {
                    params,
                    // Between the arrow's two characters and the body.
                    returns: body[after..open].iter().skip(2).cloned().collect(),
                    code: body[open + 1..end - 1].to_vec(),
                };
                self.bodies.insert(name, function);
                i = end;
            }
            i += 1;
        }
    }
}

/// What is reached from `SpokenWords`.
struct Reads<'a> {
    ui: &'a Ui,
    members: HashSet<(String, String)>,
    walked: HashSet<(String, String)>,
}

impl Reads<'_> {
    fn walk(&mut self, owner: &str, name: &str) {
        let key = (owner.to_string(), name.to_string());
        if !self.walked.insert(key.clone()) {
            return;
        }
        if let Some(body) = self.ui.bodies.get(&key) {
            self.scan(owner, &body.code, &body.params.clone());
        }
    }

    fn scan(&mut self, owner: &str, code: &[String], known: &HashMap<String, String>) {
        let mut known = known.clone();
        let mut i = 0;
        while i < code.len() {
            let named = code[i] == "let" && code.get(i + 2).is_some_and(|token| token == "=");
            if named {
                let (of, next) = self.path(owner, code, i + 3, &known);
                if code.get(next).is_some_and(|token| token == ";") {
                    known.insert(code[i + 1].clone(), of);
                }
                i = next.max(i + 3);
            } else if is_word(&code[i]) && (i == 0 || code[i - 1] != ".") {
                i = self.path(owner, code, i, &known).1.max(i + 1);
            } else {
                i += 1;
            }
        }
    }

    /// Follows `Global.property[index].field`, and says what type it ends in
    /// and where.
    fn path(
        &mut self,
        owner: &str,
        code: &[String],
        start: usize,
        known: &HashMap<String, String>,
    ) -> (String, usize) {
        let head = code[start].as_str();
        let mut of = match head {
            "root" | "self" => owner.to_string(),
            _ => known.get(head).cloned().unwrap_or_else(|| head.to_string()),
        };
        let mut i = start + 1;
        while i < code.len() {
            match code[i].as_str() {
                "." if code.get(i + 1).is_some_and(|token| is_word(token)) => {
                    let member = (of.clone(), code[i + 1].clone());
                    self.walk(&member.0, &member.1);
                    of = match (self.ui.types.get(&member), self.ui.bodies.get(&member)) {
                        (Some(of), _) => of.clone(),
                        (None, Some(function)) => function.returns.clone(),
                        (None, None) => String::new(),
                    };
                    self.members.insert(member);
                    i += 2;
                }
                bracket @ ("[" | "(") => {
                    let end = close(code, i);
                    self.scan(owner, &code[i + 1..end - 1], known);
                    if bracket == "[" {
                        of = of.trim_matches(['[', ']']).to_string();
                    }
                    i = end;
                }
                _ => break,
            }
        }
        (of, i)
    }

    /// What `speech.rs` looks up for itself: `get_info_rows()`, `row.value`.
    fn rust(&mut self, source: &str) {
        let source = source
            .split("#[cfg(test)]\nmod ")
            .next()
            .unwrap_or_default();
        for ((owner, member), of) in &self.ui.types {
            if !self.ui.globals.contains(owner)
                || !(source.contains(&format!("::<crate::{owner}>()"))
                    || source.contains(&format!("::<{owner}>()")))
                || !source.contains(&format!("get_{}()", member.replace('-', "_")))
            {
                continue;
            }
            self.members.insert((owner.clone(), member.clone()));
            let of = of.trim_matches(['[', ']']);
            for (row, field) in self.ui.types.keys().filter(|(row, _)| row == of) {
                if source.contains(&format!(".{}", field.replace('-', "_"))) {
                    self.members.insert((row.clone(), field.clone()));
                }
            }
        }
    }
}

/// What a person could be told: all of a row, and a global's texts, closed
/// states, open panels and facts of the focused item.
fn worth_saying(ui: &Ui) -> Vec<(String, String)> {
    let plain = |of: &str| matches!(of, "string" | "[string]") || ui.enums.contains_key(of);
    let shown: HashSet<&str> = ui
        .types
        .iter()
        .filter(|((owner, _), _)| ui.globals.contains(owner))
        .map(|(_, of)| of.trim_matches(['[', ']']))
        .collect();
    ui.types
        .iter()
        .filter(|((owner, name), of)| {
            let fact = matches!(of.as_str(), "bool" | "int");
            if ui.structs.contains(owner) {
                return shown.contains(owner.as_str()) && (fact || plain(of));
            }
            ui.globals.contains(owner)
                && !LOOKS.contains(&owner.as_str())
                && (plain(of)
                    || fact
                        && (name == "open"
                            || name.ends_with("-open")
                            || name.starts_with("label-")
                            || name.starts_with("focused-")))
        })
        .map(|(name, _)| name.clone())
        .collect()
}

fn ui() -> Ui {
    let mut ui = Ui::default();
    let folder = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("ui");
    let files = std::fs::read_dir(folder).into_iter().flatten().flatten();
    for file in files.filter(|file| file.path().extension().is_some_and(|ext| ext == "slint")) {
        let text = std::fs::read_to_string(file.path()).unwrap_or_default();
        ui.read(&tokens(&text));
    }
    ui
}

fn unsaid(ui: &Ui) -> Vec<(String, String)> {
    let mut reads = Reads {
        ui,
        members: HashSet::new(),
        walked: HashSet::new(),
    };
    let own = ui.bodies.keys().filter(|(owner, _)| owner == "SpokenWords");
    for (owner, name) in own {
        reads.walk(owner, name);
    }
    // What `App` hands it.
    for name in HANDED {
        reads.walk("App", name);
    }
    reads.rust(include_str!("speech.rs"));
    let mut unsaid = worth_saying(ui);
    unsaid.retain(|name| !reads.members.contains(name));
    unsaid
}

fn is_silent(owner: &str, name: &str) -> bool {
    SILENT.iter().flat_map(|(_, names)| *names).any(|silent| {
        silent
            .split_once('.')
            .is_some_and(|(of, is)| is == name && (of == owner || of == "*"))
    })
}

#[test]
fn everything_shown_is_said_or_has_a_reason_not_to_be() {
    let missing: Vec<String> = unsaid(&ui())
        .into_iter()
        .filter(|(owner, name)| !is_silent(owner, name))
        .map(|(owner, name)| format!("{owner}.{name}"))
        .collect();
    assert!(
        missing.is_empty(),
        "the screen reader never says these. Say each one in `SpokenWords` \
         (ui/app.slint), or add it to `SILENT` in this file with the reason a \
         listener does not need it. See docs/content-style.md, \"Spoken text\":\n  {}",
        missing.join("\n  ")
    );
}

/// An exception outlives neither the property nor the silence.
#[test]
fn every_reason_to_be_silent_is_still_needed() {
    let unsaid = unsaid(&ui());
    let stale: Vec<&str> = SILENT
        .iter()
        .flat_map(|(_, names)| *names)
        .copied()
        .filter(|silent| {
            !unsaid.iter().any(|(owner, name)| {
                silent
                    .split_once('.')
                    .is_some_and(|(of, is)| is == name && (of == owner || of == "*"))
            })
        })
        .collect();
    assert!(stale.is_empty(), "said, or gone: {stale:?}");
}

/// The words of every screen and panel are heard in `route_motion/speech.rs`,
/// a new one's too.
#[test]
fn every_screen_and_panel_is_listened_to() {
    const HEARD: &str = include_str!("route_motion/speech.rs");
    let ui = ui();
    let screens = HEARD
        .split("const SCREENS: &[Screen] = &[")
        .nth(1)
        .and_then(|list| list.split("];").next())
        .unwrap_or_default();
    let missing: Vec<&String> = ui.enums["Screen"]
        .iter()
        // `about` is the screen the test comes from, and is heard first.
        .filter(|screen| !matches!(screen.as_str(), "about" | "none"))
        .filter(|screen| !screens.contains(&format!("Screen::{},", camel(screen))))
        .collect();
    assert!(missing.is_empty(), "add to `SCREENS`: {missing:?}");
    let missing: Vec<String> = ui
        .types
        .iter()
        .filter(|((owner, name), of)| {
            ui.globals.contains(owner)
                && *of == "bool"
                && (name == "open" || name.ends_with("-open"))
        })
        .filter(|((_, name), _)| {
            let set = format!("set_{}(true)", name.replace('-', "_"));
            !HEARD.contains(&set)
        })
        .map(|((owner, name), _)| format!("{owner}.{name}"))
        .collect();
    assert!(missing.is_empty(), "add to `panels()`: {missing:?}");
    // A panel can open by its page or its phase instead: `closed`, or not.
    let missing: Vec<&String> = ui
        .enums
        .iter()
        .filter(|(name, pages)| {
            pages.iter().any(|page| page == "closed")
                && !pages
                    .iter()
                    .filter(|page| *page != "closed")
                    .any(|page| HEARD.contains(&format!("{name}::{}", camel(page))))
        })
        .map(|(name, _)| name)
        .collect();
    assert!(missing.is_empty(), "add a page to `panels()`: {missing:?}");
}

/// `hub-items` as Rust has it: `HubItems`.
fn camel(name: &str) -> String {
    name.split('-')
        .map(|part| {
            let (first, rest) = part.split_at(1);
            first.to_uppercase() + rest
        })
        .collect()
}

/// The check itself sees a fact nobody words.
#[test]
fn a_fact_without_words_is_found() {
    let mut ui = Ui::default();
    ui.read(&tokens(
        "struct Row { name: string, owner: string }
         enum Mood { calm, busy }
         global Labels { public pure function row(row: Row) -> string { return row.name; } }
         global View {
             in-out property <[Row]> rows;
             in-out property <int> index;
             in-out property <string> title;
             in-out property <string> maker; // View.maker
             in-out property <Mood> mood;
             in-out property <bool> panel-open;
             in-out property <length> width;
         }
         component SpokenWords {
             property <string> line: root.words();
             pure function words() -> string {
                 let at = View.index;
                 return View.title + Labels.row(View.rows[at]) + \"View.mood\";
             }
         }",
    ));
    let found: Vec<String> = unsaid(&ui)
        .into_iter()
        .map(|(owner, name)| format!("{owner}.{name}"))
        .collect();
    assert_eq!(
        found,
        ["Row.owner", "View.maker", "View.mood", "View.panel-open"]
    );
}
