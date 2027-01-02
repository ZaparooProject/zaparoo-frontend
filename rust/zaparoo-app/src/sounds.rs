// Zaparoo Frontend
// Copyright (c) 2026 Wizzo Pty Ltd and the Zaparoo Project contributors.
// SPDX-License-Identifier: LicenseRef-PolyForm-Noncommercial-1.0.0
//
//! Menu sounds: which press makes which sound, how loud it is, and the
//! samples it plays.
//!
//! Every output takes the same thing, 16-bit stereo at [`RATE`], so a user's
//! own file is converted once when it is loaded and never while it plays.

use std::collections::VecDeque;
use std::sync::Arc;

/// The rate every sound is played at, in frames a second. It is what the
/// `MiSTer` audio queue runs at, so nothing is resampled there.
pub const RATE: u32 = 48_000;

/// The longest sound a user can supply, in milliseconds.
pub const MAX_MS: u32 = 2_000;

/// The largest file worth opening: [`MAX_MS`] of 16-bit stereo at 192 kHz,
/// with room for the tags editors add.
pub const MAX_FILE_BYTES: u64 = 2 * 1024 * 1024;

/// How long a held direction keeps ticking. Past it the list is scrolling,
/// and a tick per row would be a buzz.
pub const HOLD_TICK_MS: u64 = 400;

/// A sound that could not start within this long of its press is dropped:
/// late feedback reads as feedback for something else.
pub const LATE_MS: u64 = 100;

/// One stereo frame.
pub type Frame = [i16; 2];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Sound {
    Move,
    Select,
    Back,
    SwitchOn,
    SwitchOff,
    Success,
    Error,
}

impl Sound {
    pub const ALL: [Self; 7] = [
        Self::Move,
        Self::Select,
        Self::Back,
        Self::SwitchOn,
        Self::SwitchOff,
        Self::Success,
        Self::Error,
    ];

    /// The `[custom.sounds]` key, and the built-in file's name.
    pub const fn key(self) -> &'static str {
        match self {
            Self::Move => "move",
            Self::Select => "select",
            Self::Back => "back",
            Self::SwitchOn => "switch_on",
            Self::SwitchOff => "switch_off",
            Self::Success => "success",
            Self::Error => "error",
        }
    }

    /// The sound a toggle makes when it lands on `on`.
    pub const fn switch(on: bool) -> Self {
        if on {
            Self::SwitchOn
        } else {
            Self::SwitchOff
        }
    }
}

/// The Menu sounds setting.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Level {
    Off,
    Quiet,
    #[default]
    Normal,
    Loud,
}

/// The setting's options, in the order the picker lists them.
pub const LEVELS: &[&str] = &["off", "quiet", "normal", "loud"];

impl Level {
    /// Anything unknown is Normal, which is also the default.
    pub fn parse(token: &str) -> Self {
        match token.trim() {
            "off" => Self::Off,
            "quiet" => Self::Quiet,
            "loud" => Self::Loud,
            _ => Self::Normal,
        }
    }

    pub const fn token(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Quiet => "quiet",
            Self::Normal => "normal",
            Self::Loud => "loud",
        }
    }

    /// The gain over the file's own level, or `None` for silence: -8 dB for
    /// Quiet and +6 dB for Loud.
    pub const fn gain(self) -> Option<f32> {
        match self {
            Self::Off => None,
            Self::Quiet => Some(0.398_107),
            Self::Normal => Some(1.0),
            Self::Loud => Some(1.995_262),
        }
    }
}

/// What a press asked for, as far as sound is concerned.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Press {
    /// A direction, a page or a letter step.
    Move,
    Accept,
    Back,
    /// Options, View or any other button that opens something.
    Open,
}

/// What a press did.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Outcome {
    /// Another item is focused, or another surface has the focus.
    pub focus_changed: bool,
    /// Another surface has the focus: a screen, a page, a menu, a panel.
    pub surface_changed: bool,
    /// The focused control acknowledged being pressed.
    pub pressed: bool,
    /// How long the key had been held when a repeat fired; 0 for a fresh
    /// press.
    pub held_ms: u64,
}

/// The sound a press makes, or none: a press that did nothing is silent.
pub fn for_press(press: Press, outcome: Outcome) -> Option<Sound> {
    match press {
        Press::Move => {
            (outcome.focus_changed && outcome.held_ms <= HOLD_TICK_MS).then_some(Sound::Move)
        }
        Press::Accept => (outcome.pressed || outcome.surface_changed).then_some(Sound::Select),
        Press::Back => outcome.focus_changed.then_some(Sound::Back),
        Press::Open => outcome.surface_changed.then_some(Sound::Select),
    }
}

/// Whether a failed action's alert makes a sound. Core plays its own for a
/// launch, and the startup config alert answers nothing the user did.
pub fn alert_sounds(kind: &str) -> bool {
    !matches!(kind, "launch" | "launch_repair" | "config_file")
}

/// Where one sound comes from, as `[custom.sounds]` names it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Source<'a> {
    BuiltIn,
    /// The user turned this one sound off.
    Silent,
    /// A plain file name, inside `custom/sounds/`.
    Named(&'a str),
    /// A full path, used as it is.
    Path(&'a str),
}

impl<'a> Source<'a> {
    pub fn parse(value: Option<&'a str>) -> Self {
        match value.map(str::trim) {
            None | Some("") => Self::BuiltIn,
            Some(v) if v.eq_ignore_ascii_case("none") => Self::Silent,
            Some(v) if std::path::Path::new(v).is_absolute() => Self::Path(v),
            Some(v) => Self::Named(v),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WavError {
    NotWav,
    /// Compressed, floating point, or not 16-bit.
    Format {
        format: u16,
        bits: u16,
    },
    Channels(u16),
    Rate(u32),
    Empty,
    TooLong,
}

impl std::fmt::Display for WavError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotWav => write!(f, "not a WAV file"),
            Self::Format { format, bits } => {
                write!(f, "not 16-bit PCM (format {format}, {bits}-bit)")
            }
            Self::Channels(n) => write!(f, "{n} channels; it must be mono or stereo"),
            Self::Rate(rate) => write!(f, "unsupported sample rate {rate} Hz"),
            Self::Empty => write!(f, "it has no audio"),
            Self::TooLong => write!(f, "longer than {} seconds", MAX_MS / 1000),
        }
    }
}

impl std::error::Error for WavError {}

fn u16_at(bytes: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(bytes.get(at..at + 2)?.try_into().ok()?))
}

fn u32_at(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?))
}

const PCM: u16 = 1;
/// The header form some editors write even for plain PCM; the real format is
/// the first two bytes of its sub-format.
const EXTENSIBLE: u16 = 0xFFFE;

/// Read a WAV file into frames at [`RATE`].
pub fn read_wav(bytes: &[u8]) -> Result<Vec<Frame>, WavError> {
    if bytes.get(..4) != Some(b"RIFF") || bytes.get(8..12) != Some(b"WAVE") {
        return Err(WavError::NotWav);
    }
    let mut at = 12;
    let mut layout: Option<(u16, u32)> = None;
    while let (Some(id), Some(size)) = (bytes.get(at..at + 4), u32_at(bytes, at + 4)) {
        let start = at + 8;
        let end = start.saturating_add(size as usize);
        match id {
            b"fmt " => {
                let field = |offset| u16_at(bytes, start + offset).ok_or(WavError::NotWav);
                let bits = field(14)?;
                let mut format = field(0)?;
                if format == EXTENSIBLE {
                    format = field(24)?;
                }
                if format != PCM || bits != 16 {
                    return Err(WavError::Format { format, bits });
                }
                let channels = field(2)?;
                if !(1..=2).contains(&channels) {
                    return Err(WavError::Channels(channels));
                }
                let rate = u32_at(bytes, start + 4).ok_or(WavError::NotWav)?;
                if !(8_000..=192_000).contains(&rate) {
                    return Err(WavError::Rate(rate));
                }
                layout = Some((channels, rate));
            }
            b"data" => {
                let (channels, rate) = layout.ok_or(WavError::NotWav)?;
                // A file cut short, or one whose writer never filled the
                // size in, still plays what it holds.
                let data = bytes.get(start..end.min(bytes.len())).unwrap_or(&[]);
                return frames(data, channels, rate);
            }
            _ => {}
        }
        // Chunks are padded to an even length.
        at = end.saturating_add(size as usize & 1);
    }
    Err(WavError::NotWav)
}

fn frames(data: &[u8], channels: u16, rate: u32) -> Result<Vec<Frame>, WavError> {
    let sample = |pair: &[u8]| i16::from_le_bytes([pair[0], pair[1]]);
    let source: Vec<Frame> = if channels == 1 {
        data.chunks_exact(2).map(|c| [sample(c); 2]).collect()
    } else {
        data.chunks_exact(4)
            .map(|c| [sample(&c[..2]), sample(&c[2..])])
            .collect()
    };
    if source.is_empty() {
        return Err(WavError::Empty);
    }
    if source.len() as u64 * 1000 > u64::from(MAX_MS) * u64::from(rate) {
        return Err(WavError::TooLong);
    }
    Ok(resample(source, rate, RATE))
}

/// `frames`, which run at [`RATE`], for an output that runs at `rate`.
pub fn at_rate(frames: &[Frame], rate: u32) -> Vec<Frame> {
    resample(frames.to_vec(), RATE, rate)
}

/// Linear interpolation: a menu sound is far too short and simple for a
/// better filter to be heard.
fn resample(source: Vec<Frame>, from: u32, to: u32) -> Vec<Frame> {
    if from == to || from == 0 || to == 0 || source.is_empty() {
        return source;
    }
    let (from, to) = (u64::from(from), u64::from(to));
    let len = (source.len() as u64 * to / from).max(1);
    let last = source.len() - 1;
    (0..len)
        .map(|i| {
            let at = i * from;
            let index = ((at / to) as usize).min(last);
            let part = (at % to) as f32 / to as f32;
            let (a, b) = (source[index], source[(index + 1).min(last)]);
            [0, 1].map(|c| {
                let (a, b) = (f32::from(a[c]), f32::from(b[c]));
                (a + (b - a) * part).round() as i16
            })
        })
        .collect()
}

/// The same change of rate for a stream that arrives in pieces: the pieces
/// join without a step between them.
#[derive(Debug, Clone)]
pub struct Resampler {
    from: u32,
    to: u32,
    /// How far the next frame out is past `last`, in `to`ths of a frame in.
    at: u32,
    last: Option<Frame>,
}

impl Resampler {
    /// A rate of 0 passes everything through as it is.
    pub fn new(from: u32, to: u32) -> Self {
        Self {
            from,
            to,
            at: 0,
            last: None,
        }
    }

    pub fn push(&mut self, frames: &[Frame]) -> Vec<Frame> {
        if self.from == self.to || self.from == 0 || self.to == 0 {
            return frames.to_vec();
        }
        let mut out = Vec::new();
        for frame in frames {
            if let Some(last) = self.last {
                while self.at < self.to {
                    let part = self.at as f32 / self.to as f32;
                    out.push([0, 1].map(|c| {
                        let (a, b) = (f32::from(last[c]), f32::from(frame[c]));
                        (a + (b - a) * part).round() as i16
                    }));
                    self.at += self.from;
                }
                self.at -= self.to;
            }
            self.last = Some(*frame);
        }
        out
    }
}

/// `frames` at `gain`, held inside 16 bits.
pub fn scaled(frames: &[Frame], gain: f32) -> Arc<[Frame]> {
    frames
        .iter()
        .map(|frame| {
            frame.map(|s| {
                (f32::from(s) * gain)
                    .round()
                    .clamp(f32::from(i16::MIN), f32::from(i16::MAX)) as i16
            })
        })
        .collect()
}

/// Two frames sounding at once.
pub fn add(a: Frame, b: Frame) -> Frame {
    [a[0].saturating_add(b[0]), a[1].saturating_add(b[1])]
}

/// The most sounds that overlap. A new one past it replaces the oldest,
/// which is the closest to its end.
const VOICES: usize = 4;

/// The sounds playing now, summed into whatever buffer an output fills, so
/// a tick can land on the tail of the sound before it.
#[derive(Debug)]
pub struct Mixer {
    voices: Vec<(Arc<[Frame]>, usize)>,
    /// What is being said, which grows at the end while it is spoken.
    speech: VecDeque<Frame>,
    /// How long other music stays turned down after the last word.
    hold: u32,
    music: f32,
}

impl Default for Mixer {
    fn default() -> Self {
        Self {
            voices: Vec::new(),
            speech: VecDeque::new(),
            hold: 0,
            music: 1.0,
        }
    }
}

/// How loud other music stays while something is said over it.
const MUSIC_UNDER_SPEECH: f32 = 0.3;

/// Long enough to bridge the pauses inside what is said.
const MUSIC_HOLD_FRAMES: u32 = RATE * 2 / 5;

/// A full turn down or up takes about 40 ms, too slow to click.
const MUSIC_STEP: f32 = 1.0 / (RATE as f32 * 0.04);

impl Mixer {
    pub fn start(&mut self, sound: Arc<[Frame]>) {
        if self.voices.len() == VOICES {
            self.voices.remove(0);
        }
        self.voices.push((sound, 0));
    }

    /// Add to what is being said.
    pub fn say(&mut self, speech: &[Frame]) {
        self.speech.extend(speech);
    }

    /// Stop talking at once. Menu sounds play on.
    pub fn hush(&mut self) {
        self.speech.clear();
    }

    /// Drop the menu sounds. What is being said goes on.
    pub fn clear_sounds(&mut self) {
        self.voices.clear();
    }

    /// Frames of speech still to play.
    pub fn speech_left(&self) -> usize {
        self.speech.len()
    }

    pub fn clear(&mut self) {
        self.voices.clear();
        self.hush();
        self.hold = 0;
        self.music = 1.0;
    }

    pub fn is_idle(&self) -> bool {
        self.voices.is_empty() && self.speech.is_empty()
    }

    /// Nothing left to play, and other music is back at its own level.
    pub fn is_settled(&self) -> bool {
        self.is_idle() && self.hold == 0 && self.music >= 1.0
    }

    /// The level for the music under the next frame, for an output that
    /// mixes into it. Called once for every frame.
    pub fn music_gain(&mut self) -> f32 {
        if self.speech.is_empty() {
            self.hold = self.hold.saturating_sub(1);
        } else {
            self.hold = MUSIC_HOLD_FRAMES;
        }
        self.music = if self.hold > 0 {
            (self.music - MUSIC_STEP).max(MUSIC_UNDER_SPEECH)
        } else {
            (self.music + MUSIC_STEP).min(1.0)
        };
        self.music
    }

    /// The next frame of everything playing.
    pub fn next_frame(&mut self) -> Frame {
        let mut out = [0; 2];
        let mut ended = false;
        for (sound, at) in &mut self.voices {
            if let Some(frame) = sound.get(*at) {
                out = add(out, *frame);
            }
            *at += 1;
            ended |= *at >= sound.len();
        }
        if ended {
            self.voices.retain(|(sound, at)| *at < sound.len());
        }
        match self.speech.pop_front() {
            Some(frame) => add(out, frame),
            None => out,
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, reason = "a test may panic")]
mod tests {
    use super::*;

    fn wav(format: u16, channels: u16, rate: u32, bits: u16, data: &[i16]) -> Vec<u8> {
        let mut out = b"RIFF\0\0\0\0WAVE".to_vec();
        // An odd-length chunk ahead of the format, as editors leave behind.
        out.extend(b"LIST\x03\0\0\0abc\0");
        out.extend(b"fmt \x10\0\0\0");
        out.extend(format.to_le_bytes());
        out.extend(channels.to_le_bytes());
        out.extend(rate.to_le_bytes());
        out.extend((rate * u32::from(channels) * 2).to_le_bytes());
        out.extend((channels * 2).to_le_bytes());
        out.extend(bits.to_le_bytes());
        out.extend(b"data");
        out.extend((data.len() as u32 * 2).to_le_bytes());
        out.extend(data.iter().flat_map(|s| s.to_le_bytes()));
        out
    }

    #[test]
    fn a_stream_in_pieces_joins_into_the_same_sound() {
        let ramp: Vec<Frame> = (0..160).map(|i| [i * 100, -i * 100]).collect();
        let whole = Resampler::new(16_000, 48_000).push(&ramp);
        let mut pieces = Resampler::new(16_000, 48_000);
        let joined: Vec<Frame> = ramp.chunks(7).flat_map(|c| pieces.push(c)).collect();
        assert_eq!(joined, whole);
        assert_eq!(whole.len(), 159 * 3);
        assert_eq!(&whole[..4], &[[0, 0], [33, -33], [67, -67], [100, -100]]);
        // Down, to a rate that does not divide evenly.
        let down = Resampler::new(48_000, 44_100).push(&vec![[5, 5]; 48_000]);
        assert!((44_098..=44_100).contains(&down.len()), "{}", down.len());
    }

    #[test]
    fn speech_is_cut_off_without_the_sounds_around_it() {
        let mut mixer = Mixer::default();
        mixer.start(vec![[1, 1]; 3].into());
        mixer.say(&[[10, 10]; 5]);
        mixer.say(&[[20, 20]; 5]);
        assert_eq!(mixer.speech_left(), 10);
        assert_eq!(mixer.next_frame(), [11, 11]);
        mixer.hush();
        assert_eq!(mixer.next_frame(), [1, 1]);
        assert!(!mixer.is_idle());
        mixer.next_frame();
        assert!(mixer.is_idle());
    }

    #[test]
    fn music_goes_down_under_speech_and_comes_back_after_a_while() {
        let mut mixer = Mixer::default();
        assert!((mixer.music_gain() - 1.0).abs() < f32::EPSILON);
        // A menu sound alone leaves the music as it is.
        mixer.start(vec![[1, 1]; 10].into());
        assert!((mixer.music_gain() - 1.0).abs() < f32::EPSILON);
        mixer.clear();
        mixer.say(&vec![[1, 1]; RATE as usize / 10]);
        while mixer.speech_left() > 0 {
            mixer.next_frame();
            mixer.music_gain();
        }
        assert!((mixer.music_gain() - MUSIC_UNDER_SPEECH).abs() < 0.01);
        assert!(mixer.is_idle() && !mixer.is_settled());
        // A short pause does not bring it back.
        for _ in 0..RATE / 5 {
            mixer.music_gain();
        }
        assert!((mixer.music_gain() - MUSIC_UNDER_SPEECH).abs() < 0.01);
        for _ in 0..RATE {
            mixer.music_gain();
        }
        assert!(mixer.is_settled());
    }

    fn did(focus: bool, surface: bool, pressed: bool, held_ms: u64) -> Outcome {
        Outcome {
            focus_changed: focus || surface,
            surface_changed: surface,
            pressed,
            held_ms,
        }
    }

    #[test]
    fn a_move_ticks_only_when_focus_moves() {
        let sound = |outcome| for_press(Press::Move, outcome);
        assert_eq!(sound(did(true, false, false, 0)), Some(Sound::Move));
        assert_eq!(sound(did(false, true, false, 0)), Some(Sound::Move));
        assert_eq!(sound(did(false, false, false, 0)), None, "a dead end");
    }

    #[test]
    fn a_hold_ticks_for_its_first_rows_then_goes_quiet() {
        use crate::input::{REPEAT_INITIAL_MS, REPEAT_TICK_MS};
        let ticks = (0..20)
            .map(|i| REPEAT_INITIAL_MS + i * REPEAT_TICK_MS)
            .filter(|held| for_press(Press::Move, did(true, false, false, *held)).is_some())
            .count();
        assert_eq!(ticks, 3, "with the press itself, four");
    }

    #[test]
    fn accept_sounds_when_something_was_pressed_or_opened() {
        let sound = |outcome| for_press(Press::Accept, outcome);
        assert_eq!(sound(did(false, false, true, 0)), Some(Sound::Select));
        assert_eq!(sound(did(false, true, false, 0)), Some(Sound::Select));
        assert_eq!(sound(did(false, false, false, 0)), None);
    }

    #[test]
    fn back_and_open_sound_only_when_they_did_something() {
        assert_eq!(
            for_press(Press::Back, did(false, true, false, 0)),
            Some(Sound::Back)
        );
        assert_eq!(
            for_press(Press::Back, did(true, false, false, 0)),
            Some(Sound::Back)
        );
        assert_eq!(for_press(Press::Back, Outcome::default()), None);
        assert_eq!(
            for_press(Press::Open, did(false, true, false, 0)),
            Some(Sound::Select)
        );
        assert_eq!(for_press(Press::Open, did(true, false, false, 0)), None);
    }

    #[test]
    fn launches_and_the_startup_alert_are_silent() {
        for kind in ["launch", "launch_repair", "config_file"] {
            assert!(!alert_sounds(kind), "{kind}");
        }
        for kind in ["favorite", "deck_update", "kiosk_refused", "generic"] {
            assert!(alert_sounds(kind), "{kind}");
        }
    }

    #[test]
    fn levels_round_trip_and_unknown_is_normal() {
        for token in LEVELS {
            assert_eq!(Level::parse(token).token(), *token);
        }
        assert_eq!(Level::parse("deafening"), Level::Normal);
        assert_eq!(Level::parse(""), Level::Normal);
        assert_eq!(Level::Off.gain(), None);
        assert!(Level::Quiet.gain() < Level::Normal.gain());
        assert!(Level::Normal.gain() < Level::Loud.gain());
    }

    #[test]
    fn a_source_is_built_in_silent_named_or_a_path() {
        assert_eq!(Source::parse(None), Source::BuiltIn);
        assert_eq!(Source::parse(Some("  ")), Source::BuiltIn);
        assert_eq!(Source::parse(Some("None")), Source::Silent);
        assert_eq!(Source::parse(Some(" tick.wav ")), Source::Named("tick.wav"));
        assert_eq!(
            Source::parse(Some("/media/usb/a.wav")),
            Source::Path("/media/usb/a.wav")
        );
    }

    #[test]
    fn keys_are_distinct() {
        let mut keys: Vec<_> = Sound::ALL.iter().map(|s| s.key()).collect();
        keys.sort_unstable();
        keys.dedup();
        assert_eq!(keys.len(), Sound::ALL.len());
    }

    #[test]
    fn wav_reads_mono_and_stereo() {
        assert_eq!(
            read_wav(&wav(1, 2, RATE, 16, &[1, 2, 3, 4])),
            Ok(vec![[1, 2], [3, 4]])
        );
        assert_eq!(
            read_wav(&wav(1, 1, RATE, 16, &[5, -6])),
            Ok(vec![[5, 5], [-6, -6]])
        );
    }

    #[test]
    fn wav_converts_other_rates() {
        let up = read_wav(&wav(1, 1, 24_000, 16, &[0, 100, 200])).unwrap();
        assert_eq!(
            up.iter().map(|f| f[0]).collect::<Vec<_>>(),
            [0, 50, 100, 150, 200, 200]
        );
        let down = read_wav(&wav(1, 1, 96_000, 16, &[0, 1, 2, 3])).unwrap();
        assert_eq!(down, [[0, 0], [2, 2]]);
    }

    #[test]
    fn wav_refuses_what_it_cannot_play() {
        let long = vec![0; (RATE * 2 + 1) as usize];
        for (bytes, error) in [
            (b"ID3 not a wav file".to_vec(), WavError::NotWav),
            (Vec::new(), WavError::NotWav),
            (b"RIFF\0\0\0\0WAVE".to_vec(), WavError::NotWav),
            (
                wav(3, 2, RATE, 32, &[0; 4]),
                WavError::Format {
                    format: 3,
                    bits: 32,
                },
            ),
            (
                wav(1, 1, RATE, 8, &[0]),
                WavError::Format { format: 1, bits: 8 },
            ),
            (wav(1, 6, RATE, 16, &[0; 6]), WavError::Channels(6)),
            (wav(1, 1, 100, 16, &[0]), WavError::Rate(100)),
            (wav(1, 2, RATE, 16, &[]), WavError::Empty),
            (wav(1, 1, RATE, 16, &long), WavError::TooLong),
        ] {
            assert_eq!(read_wav(&bytes), Err(error));
        }
        assert!(read_wav(&wav(1, 1, RATE, 16, &long[1..])).is_ok());
    }

    #[test]
    fn a_cut_short_file_never_panics() {
        let whole = wav(1, 2, RATE, 16, &[1, 2, 3, 4]);
        for len in 0..whole.len() {
            let _ = read_wav(&whole[..len]);
        }
        let mut lying = whole;
        let at = lying.len() - 12;
        lying[at..at + 4].copy_from_slice(&u32::MAX.to_le_bytes());
        assert_eq!(read_wav(&lying), Ok(vec![[1, 2], [3, 4]]));
    }

    #[test]
    fn loud_never_wraps() {
        assert_eq!(*scaled(&[[30_000, -30_000]], 2.0), [[i16::MAX, i16::MIN]]);
        assert_eq!(
            add([30_000, -30_000], [10_000, -10_000]),
            [i16::MAX, i16::MIN]
        );
    }

    #[test]
    fn overlapping_sounds_add_and_then_end() {
        let mut mixer = Mixer::default();
        assert!(mixer.is_idle());
        mixer.start(Arc::from([[1, 1], [2, 2], [3, 3]]));
        assert_eq!(mixer.next_frame(), [1, 1]);
        mixer.start(Arc::from([[10, 10]]));
        assert_eq!(mixer.next_frame(), [12, 12]);
        assert_eq!(mixer.next_frame(), [3, 3]);
        assert!(mixer.is_idle());
        assert_eq!(mixer.next_frame(), [0, 0]);
    }

    #[test]
    fn a_burst_drops_the_oldest() {
        let mut mixer = Mixer::default();
        mixer.start(Arc::from([[1000, 0], [1000, 0]]));
        for _ in 0..VOICES {
            mixer.start(Arc::from([[1, 0]]));
        }
        assert_eq!(mixer.next_frame(), [VOICES as i16, 0]);
    }
}
