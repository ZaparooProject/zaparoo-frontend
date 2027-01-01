// Zaparoo Frontend
// Copyright (c) 2026 Wizzo Pty Ltd and the Zaparoo Project contributors.
// SPDX-License-Identifier: LicenseRef-PolyForm-Noncommercial-1.0.0
//
// The display settings to go back to when a change leaves no picture. The
// patched Main_MiSTer writes the same file for changes made in its own menu
// (`support/zaparoo/crt_settings.cpp`), so the format belongs to both.

use crate::config::{crt_mode_id, normalize_crt_aspect};

/// The settings that can cost the user their picture. A resolution of `None`
/// means the record does not say: Main has no such setting.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DisplaySettings {
    pub crt_enabled: bool,
    pub crt_standard: &'static str,
    pub crt_aspect: &'static str,
    pub hd_crt: bool,
    pub resolution: Option<String>,
}

impl DisplaySettings {
    /// Main's CRT state file, `zaparoo_launcher_crt.bin`: on, standard, shape.
    #[must_use]
    pub fn crt_state(&self) -> [u8; 3] {
        [
            u8::from(self.crt_enabled),
            crt_mode_id(self.crt_standard),
            u8::from(self.crt_aspect == "16:9"),
        ]
    }

    /// Whether these settings show the picture `current` does. A resolution
    /// this record does not carry is not a difference.
    #[must_use]
    pub fn matches(&self, current: &Self) -> bool {
        self.crt_state() == current.crt_state()
            && self.hd_crt == current.hd_crt
            && (self.resolution.is_none() || self.resolution == current.resolution)
    }

    /// Whether going from `current` to these settings needs Main to set the
    /// output up again, not only a frontend restart.
    #[must_use]
    pub fn needs_main(&self, current: &Self) -> bool {
        self.crt_state() != current.crt_state() || self.hd_crt != current.hd_crt
    }
}

/// Settings and the boot they were in use in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Record {
    pub boot: String,
    pub settings: DisplaySettings,
}

/// The standard a state byte names, as Main reads it.
const fn standard_name(id: u8) -> &'static str {
    match id {
        1 => "480i",
        2 => "pal",
        _ => "ntsc",
    }
}

/// Read `zaparoo_launcher_crt.bin` into (on, standard, shape). Files from
/// before a byte existed are shorter and read as off, NTSC and 4:3.
#[must_use]
pub fn parse_crt_state(bytes: &[u8]) -> (bool, &'static str, &'static str) {
    let byte = |at: usize| bytes.get(at).copied().unwrap_or(0);
    (
        byte(0) != 0,
        standard_name(byte(1)),
        if byte(2) == 1 { "16:9" } else { "4:3" },
    )
}

/// `resolution` is empty for Automatic, which needs a word of its own in a
/// line-based file.
const AUTOMATIC: &str = "auto";

impl Record {
    #[must_use]
    pub fn to_text(&self) -> String {
        let [on, standard, aspect] = self.settings.crt_state();
        let mut text = format!(
            "boot {}\ncrt {on} {standard} {aspect}\nhd {}\n",
            self.boot,
            u8::from(self.settings.hd_crt)
        );
        if let Some(resolution) = &self.settings.resolution {
            let value = if resolution.is_empty() {
                AUTOMATIC
            } else {
                resolution
            };
            text.push_str("resolution ");
            text.push_str(value);
            text.push('\n');
        }
        text
    }

    /// `None` for a record cut short by a power loss: nothing in it can be
    /// trusted.
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        let mut boot = None;
        let mut crt = None;
        let mut hd = None;
        let mut resolution = None;
        for line in text.split_inclusive('\n') {
            // A line without its end was still being written.
            let line = line.strip_suffix('\n')?;
            let mut words = line.split_whitespace();
            match words.next() {
                Some("boot") => boot = words.next().map(str::to_string),
                Some("crt") => {
                    let bytes = words.map(str::parse).collect::<Result<Vec<u8>, _>>().ok()?;
                    if bytes.len() != 3 {
                        return None;
                    }
                    crt = Some(parse_crt_state(&bytes));
                }
                Some("hd") => hd = Some(words.next()? == "1"),
                Some("resolution") => {
                    let value = words.next()?;
                    resolution = Some(if value == AUTOMATIC {
                        String::new()
                    } else {
                        value.to_string()
                    });
                }
                _ => {}
            }
        }
        let (crt_enabled, crt_standard, crt_aspect) = crt?;
        Some(Self {
            boot: boot?,
            settings: DisplaySettings {
                crt_enabled,
                crt_standard,
                crt_aspect: normalize_crt_aspect(crt_aspect),
                hd_crt: hd?,
                resolution,
            },
        })
    }
}

/// What a frontend that finds a record does with it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    /// Nothing changed since it was written.
    Discard,
    /// This is the first start on the new settings: ask whether to keep them.
    Ask,
    /// The power was cycled before anyone answered, which is what someone
    /// with no picture does.
    Restore,
}

#[must_use]
pub fn verdict(record: &Record, current: &DisplaySettings, boot: &str) -> Verdict {
    if record.settings.matches(current) {
        Verdict::Discard
    } else if record.boot == boot {
        Verdict::Ask
    } else {
        Verdict::Restore
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, reason = "a parse failure is the test failing")]
mod tests {
    use super::*;

    fn settings() -> DisplaySettings {
        DisplaySettings {
            crt_enabled: true,
            crt_standard: "pal",
            crt_aspect: "16:9",
            hd_crt: false,
            resolution: Some("1920x1080".into()),
        }
    }

    fn record() -> Record {
        Record {
            boot: "6b1f".into(),
            settings: settings(),
        }
    }

    #[test]
    fn a_record_reads_back_as_written() {
        let text = record().to_text();
        assert_eq!(text, "boot 6b1f\ncrt 1 2 1\nhd 0\nresolution 1920x1080\n");
        assert_eq!(Record::parse(&text), Some(record()));
        let mut automatic = record();
        automatic.settings.resolution = Some(String::new());
        assert_eq!(Record::parse(&automatic.to_text()), Some(automatic));
    }

    #[test]
    fn mains_record_has_no_resolution() {
        let parsed = Record::parse("boot 6b1f\ncrt 0 0 0\nhd 1\n").unwrap();
        assert_eq!(parsed.settings.resolution, None);
        assert!(parsed.settings.hd_crt);
        assert!(!parsed.settings.crt_enabled);
    }

    #[test]
    fn a_record_cut_short_is_no_record() {
        let text = record().to_text();
        for end in 0..text.len() {
            let cut = Record::parse(&text[..end]);
            // Losing only the last line is Main's form of the file.
            assert!(
                cut.as_ref().is_none_or(|r| r.settings.resolution.is_none()),
                "{:?}",
                &text[..end]
            );
            if !text[..end].ends_with('\n') {
                assert_eq!(cut, None, "{:?}", &text[..end]);
            }
        }
        assert_eq!(Record::parse("boot 6b1f\ncrt 1 x 0\nhd 0\n"), None);
        assert_eq!(Record::parse("boot 6b1f\ncrt 1 2\nhd 0\n"), None);
    }

    #[test]
    fn older_state_files_are_shorter() {
        assert_eq!(parse_crt_state(&[]), (false, "ntsc", "4:3"));
        assert_eq!(parse_crt_state(&[1]), (true, "ntsc", "4:3"));
        assert_eq!(parse_crt_state(&[1, 2]), (true, "pal", "4:3"));
        assert_eq!(parse_crt_state(&[0, 1, 1]), (false, "480i", "16:9"));
    }

    #[test]
    fn the_verdict_follows_the_boot_and_the_settings() {
        let mut now = settings();
        assert_eq!(verdict(&record(), &now, "6b1f"), Verdict::Discard);
        assert_eq!(verdict(&record(), &now, "other"), Verdict::Discard);
        now.crt_standard = "ntsc";
        assert_eq!(verdict(&record(), &now, "6b1f"), Verdict::Ask);
        assert_eq!(verdict(&record(), &now, "other"), Verdict::Restore);
        assert!(record().settings.needs_main(&now));

        let mut resolution = settings();
        resolution.resolution = Some(String::new());
        assert_eq!(verdict(&record(), &resolution, "6b1f"), Verdict::Ask);
        assert!(!record().settings.needs_main(&resolution));
        let mut mains = record();
        mains.settings.resolution = None;
        assert_eq!(verdict(&mains, &resolution, "6b1f"), Verdict::Discard);
    }
}
