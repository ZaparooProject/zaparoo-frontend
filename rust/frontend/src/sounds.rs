// Zaparoo Frontend
// Copyright (c) 2026 Wizzo Pty Ltd and the Zaparoo Project contributors.
// SPDX-License-Identifier: LicenseRef-PolyForm-Noncommercial-1.0.0

//! Menu sounds, played by this frontend on the machine it runs on. The
//! rules (which press makes which sound) are `zaparoo_app::sounds`; the
//! `triggers` module reads the screen for them. Everything slow happens on
//! one worker thread: the event loop only ever sends it a message.

#[cfg(not(feature = "hosted"))]
mod device;
mod triggers;

pub(crate) use triggers::focus_key;
pub(crate) use triggers::{
    accepting, before_accept, during, expect, opening, paging, press_of, settle, while_accepting,
};

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};
use zaparoo_app::sounds::{self as rules, Frame, Level, Sound, Source};

/// The built-in set, `resources/sounds/` (made by its `generate.py`).
const fn built_in(sound: Sound) -> &'static [u8] {
    match sound {
        Sound::Move => include_bytes!("../../../resources/sounds/move.wav"),
        Sound::Select => include_bytes!("../../../resources/sounds/select.wav"),
        Sound::Back => include_bytes!("../../../resources/sounds/back.wav"),
        Sound::SwitchOn => include_bytes!("../../../resources/sounds/switch_on.wav"),
        Sound::SwitchOff => include_bytes!("../../../resources/sounds/switch_off.wav"),
        Sound::Success => include_bytes!("../../../resources/sounds/success.wav"),
        Sound::Error => include_bytes!("../../../resources/sounds/error.wav"),
    }
}

/// Where the worker's sounds go. Made on the worker thread and only used
/// there, so an implementation may block for as long as its device does.
pub(crate) trait Output {
    /// Something else began to play, which sounds may have to join.
    fn joining(&mut self) {}
    fn start(&mut self, sound: Arc<[Frame]>) -> Result<(), String>;
    /// Move what is playing along. Returns how long until it needs to run
    /// again, or `None` when nothing is playing.
    fn run(&mut self) -> Result<Option<Duration>, String>;
    /// Fall silent at once and let go of the device.
    fn stop(&mut self);
    /// Add to what is being said.
    #[cfg(feature = "voice")]
    fn say(&mut self, _speech: &[Frame]) -> Result<(), String> {
        Ok(())
    }
    /// Stop talking at once; menu sounds play on.
    #[cfg(feature = "voice")]
    fn hush(&mut self) {}
    /// Frames of speech still to play.
    #[cfg(feature = "voice")]
    fn speech_left(&self) -> usize {
        0
    }
}

/// Plays menu sounds for an embedding host: called on the sound thread with
/// one whole sound, stereo at [`zaparoo_app::sounds::RATE`], already at the
/// user's level. The host mixes it with whatever else it plays, and should
/// return without waiting for it to end.
#[cfg(any(feature = "hosted", test))]
#[derive(Clone)]
pub struct SoundPlayer(Arc<PlayFn>);

#[cfg(any(feature = "hosted", test))]
type PlayFn = dyn Fn(&[Frame]) + Send + Sync;

#[cfg(any(feature = "hosted", test))]
impl SoundPlayer {
    pub fn new(play: impl Fn(&[Frame]) + Send + Sync + 'static) -> Self {
        Self(Arc::new(play))
    }
}

#[cfg(any(feature = "hosted", test))]
impl std::fmt::Debug for SoundPlayer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SoundPlayer").finish_non_exhaustive()
    }
}

#[cfg(any(feature = "hosted", test))]
impl Output for SoundPlayer {
    fn start(&mut self, sound: Arc<[Frame]>) -> Result<(), String> {
        (self.0)(&sound);
        Ok(())
    }

    fn run(&mut self) -> Result<Option<Duration>, String> {
        Ok(None)
    }

    fn stop(&mut self) {}
}

enum Message {
    Play(Sound, Instant),
    Level(Level),
    Joining,
    Stop,
    /// More of an utterance, by its number.
    #[cfg(feature = "voice")]
    Speech(u64, Vec<Frame>),
    #[cfg(feature = "voice")]
    Hush,
}

/// What the speech thread and the sound thread share: which utterance is
/// wanted, and how much speech has yet to be heard.
#[cfg(feature = "voice")]
#[derive(Debug, Default)]
pub(crate) struct Spoken {
    utterance: std::sync::atomic::AtomicU64,
    /// Frames on their way to the sound thread.
    coming: std::sync::atomic::AtomicUsize,
    /// Frames the output has and has not played.
    playing: std::sync::atomic::AtomicUsize,
}

#[cfg(feature = "voice")]
impl Spoken {
    pub(crate) fn wanted(&self, utterance: u64) -> bool {
        self.utterance.load(Ordering::Acquire) == utterance
    }

    /// Frames handed over and not played yet.
    pub(crate) fn waiting(&self) -> usize {
        self.coming.load(Ordering::Acquire) + self.playing.load(Ordering::Acquire)
    }
}

#[derive(Debug)]
enum Way {
    /// Nothing can play here; Settings hides its row.
    None,
    Worker(mpsc::Sender<Message>),
    /// What would have played, for the tests.
    #[cfg(all(test, feature = "mister"))]
    Recorded(Mutex<Vec<Sound>>),
}

#[derive(Debug)]
struct Inner {
    way: Way,
    level: Mutex<Level>,
    suspended: AtomicBool,
    #[cfg(feature = "voice")]
    spoken: Arc<Spoken>,
    /// The screen reader is on.
    #[cfg(feature = "voice")]
    speaks: AtomicBool,
}

/// The frontend's menu sounds. Cheap to clone; all clones are one player.
#[derive(Debug, Clone)]
pub struct Sounds(Arc<Inner>);

impl Sounds {
    fn with(way: Way, level: Level) -> Self {
        Self(Arc::new(Inner {
            way,
            level: Mutex::new(level),
            suspended: AtomicBool::new(false),
            #[cfg(feature = "voice")]
            spoken: Arc::default(),
            #[cfg(feature = "voice")]
            speaks: AtomicBool::new(false),
        }))
    }

    /// The screen reader was turned on or off.
    #[cfg(feature = "voice")]
    pub(crate) fn speaks(&self, on: bool) {
        self.0.speaks.store(on, Ordering::Relaxed);
    }

    /// Stop talking, and number the next utterance: pieces of any other are
    /// dropped wherever they have got to.
    #[cfg(feature = "voice")]
    pub(crate) fn hush(&self) -> u64 {
        let next = self.0.spoken.utterance.fetch_add(1, Ordering::AcqRel) + 1;
        if let Way::Worker(tx) = &self.0.way {
            let _ = tx.send(Message::Hush);
        }
        next
    }

    /// Add to an utterance. The menu sounds' level does not touch it.
    #[cfg(feature = "voice")]
    pub(crate) fn say(&self, utterance: u64, speech: Vec<Frame>) {
        if self.0.suspended.load(Ordering::Relaxed) || !self.0.spoken.wanted(utterance) {
            return;
        }
        if let Way::Worker(tx) = &self.0.way {
            self.0
                .spoken
                .coming
                .fetch_add(speech.len(), Ordering::AcqRel);
            let _ = tx.send(Message::Speech(utterance, speech));
        }
    }

    #[cfg(feature = "voice")]
    pub(crate) fn spoken(&self) -> Arc<Spoken> {
        self.0.spoken.clone()
    }

    /// No way to play anything.
    pub fn none() -> Self {
        Self::with(Way::None, Level::Off)
    }

    /// The machine's own output.
    #[cfg(not(feature = "hosted"))]
    pub fn open(level: Level, files: Files) -> Self {
        Self::spawn(level, files, device::open)
    }

    /// The host's player, or no sounds without one.
    #[cfg(feature = "hosted")]
    pub fn hosted(player: Option<SoundPlayer>, level: Level, files: Files) -> Self {
        match player {
            Some(player) => Self::spawn(level, files, move || Box::new(player) as Box<dyn Output>),
            None => Self::none(),
        }
    }

    fn spawn(
        level: Level,
        files: Files,
        output: impl FnOnce() -> Box<dyn Output> + Send + 'static,
    ) -> Self {
        let (tx, rx) = mpsc::channel();
        let sounds = Self::with(Way::Worker(tx), level);
        #[cfg(feature = "voice")]
        let spoken = sounds.spoken();
        let started = std::thread::Builder::new()
            .name("menu-sounds".into())
            .spawn(move || {
                work(
                    &rx,
                    level,
                    &files,
                    output().as_mut(),
                    #[cfg(feature = "voice")]
                    &spoken,
                );
            });
        match started {
            Ok(_) => sounds,
            Err(e) => {
                tracing::warn!("menu sounds are off: no thread for them: {e}");
                Self::none()
            }
        }
    }

    #[cfg(all(test, feature = "mister"))]
    pub(crate) fn recorded(level: Level) -> Self {
        Self::with(Way::Recorded(Mutex::new(Vec::new())), level)
    }

    /// What has played since the last call.
    #[cfg(all(test, feature = "mister"))]
    pub(crate) fn heard(&self) -> Vec<Sound> {
        match &self.0.way {
            Way::Recorded(heard) => {
                std::mem::take(&mut *heard.lock().unwrap_or_else(PoisonError::into_inner))
            }
            _ => Vec::new(),
        }
    }

    /// Whether this build has something to play sounds with.
    pub fn available(&self) -> bool {
        !matches!(self.0.way, Way::None)
    }

    /// Whether a sound asked for now would be heard.
    fn audible(&self) -> bool {
        self.available()
            && !self.0.suspended.load(Ordering::Relaxed)
            && *self.0.level.lock().unwrap_or_else(PoisonError::into_inner) != Level::Off
    }

    pub fn play(&self, sound: Sound) {
        triggers::spoke();
        if !self.audible() {
            return;
        }
        match &self.0.way {
            Way::None => {}
            Way::Worker(tx) => {
                let _ = tx.send(Message::Play(sound, Instant::now()));
            }
            #[cfg(all(test, feature = "mister"))]
            Way::Recorded(heard) => heard
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(sound),
        }
    }

    /// Core's music is playing, so the next sound has to join it: an output
    /// that must prepare for that does it now rather than on a press.
    pub fn music_playing(&self) {
        #[cfg(feature = "voice")]
        let joins = self.audible() || self.0.speaks.load(Ordering::Relaxed);
        #[cfg(not(feature = "voice"))]
        let joins = self.audible();
        if let (true, Way::Worker(tx)) = (joins, &self.0.way) {
            let _ = tx.send(Message::Joining);
        }
    }

    /// Change the level and play one sound at it, so it can be judged.
    pub fn set_level(&self, level: Level) {
        *self.0.level.lock().unwrap_or_else(PoisonError::into_inner) = level;
        if let Way::Worker(tx) = &self.0.way {
            let _ = tx.send(Message::Level(level));
        }
        self.play(Sound::Select);
    }

    /// A game has the screen, or gave it back: nothing plays over it, and
    /// the output is released.
    pub fn suspend(&self, suspended: bool) {
        self.0.suspended.store(suspended, Ordering::Relaxed);
        if suspended {
            if let Way::Worker(tx) = &self.0.way {
                let _ = tx.send(Message::Stop);
            }
        }
    }
}

/// The user's own sounds: `[custom.sounds]`, and the folder its plain names
/// are looked up in.
#[derive(Debug, Clone, Default)]
pub struct Files {
    pub dir: PathBuf,
    pub names: HashMap<String, String>,
}

impl Files {
    /// `sound`'s samples, or `None` when the user silenced it. A file that
    /// cannot be used is logged and the built-in sound stays.
    fn load(&self, sound: Sound) -> Option<Vec<Frame>> {
        let path = match Source::parse(self.names.get(sound.key()).map(String::as_str)) {
            Source::BuiltIn => return standard(sound),
            Source::Silent => return None,
            Source::Named(name) => self.dir.join(name),
            Source::Path(path) => PathBuf::from(path),
        };
        match read_file(&path) {
            Ok(frames) => Some(frames),
            Err(e) => {
                tracing::warn!(
                    "[custom.sounds] {}: cannot use {}: {e}",
                    sound.key(),
                    path.display()
                );
                standard(sound)
            }
        }
    }

    fn load_all(&self) -> Vec<(Sound, Vec<Frame>)> {
        for key in self.names.keys() {
            if !Sound::ALL.iter().any(|sound| sound.key() == key) {
                tracing::warn!("[custom.sounds] {key}: there is no such sound");
            }
        }
        Sound::ALL
            .into_iter()
            .filter_map(|sound| Some((sound, self.load(sound)?)))
            .collect()
    }
}

fn standard(sound: Sound) -> Option<Vec<Frame>> {
    rules::read_wav(built_in(sound)).ok()
}

fn read_file(path: &Path) -> Result<Vec<Frame>, String> {
    use std::io::Read;

    let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let meta = file.metadata().map_err(|e| e.to_string())?;
    if !meta.is_file() {
        return Err("not a file".into());
    }
    if meta.len() > rules::MAX_FILE_BYTES {
        return Err("the file is too large".into());
    }
    let mut bytes = Vec::new();
    file.take(rules::MAX_FILE_BYTES)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    rules::read_wav(&bytes).map_err(|e| e.to_string())
}

/// Every sound at one level.
fn at_level(sounds: &[(Sound, Vec<Frame>)], level: Level) -> HashMap<Sound, Arc<[Frame]>> {
    let Some(gain) = level.gain() else {
        return HashMap::new();
    };
    sounds
        .iter()
        .map(|(sound, frames)| (*sound, rules::scaled(frames, gain)))
        .collect()
}

/// The sound thread. It sleeps in `recv` unless something is playing.
fn work(
    rx: &mpsc::Receiver<Message>,
    level: Level,
    files: &Files,
    output: &mut dyn Output,
    #[cfg(feature = "voice")] spoken: &Spoken,
) {
    let sounds = files.load_all();
    let mut ready = at_level(&sounds, level);
    let mut wait: Option<Duration> = None;
    let mut failed = false;
    loop {
        let first = match wait {
            Some(wait) => match rx.recv_timeout(wait) {
                Ok(message) => Some(message),
                Err(RecvTimeoutError::Timeout) => None,
                Err(RecvTimeoutError::Disconnected) => return,
            },
            None => match rx.recv() {
                Ok(message) => Some(message),
                Err(_) => return,
            },
        };
        let mut result = Ok(());
        for message in first.into_iter().chain(rx.try_iter()) {
            match message {
                Message::Play(sound, at) => {
                    if at.elapsed() > Duration::from_millis(rules::LATE_MS) {
                        tracing::debug!(sound = sound.key(), "menu sound dropped: too late");
                    } else if let Some(frames) = ready.get(&sound) {
                        result = result.and(output.start(frames.clone()));
                    }
                }
                Message::Level(level) => {
                    // Off cuts short what is playing, unless that would cut
                    // off speech too.
                    #[cfg(feature = "voice")]
                    let talking = output.speech_left() > 0;
                    #[cfg(not(feature = "voice"))]
                    let talking = false;
                    if level == Level::Off && !talking {
                        output.stop();
                    }
                    ready = at_level(&sounds, level);
                }
                Message::Joining => output.joining(),
                Message::Stop => output.stop(),
                #[cfg(feature = "voice")]
                Message::Speech(utterance, speech) => {
                    spoken.coming.fetch_sub(speech.len(), Ordering::AcqRel);
                    if spoken.wanted(utterance) {
                        result = result.and(output.say(&speech));
                    }
                }
                #[cfg(feature = "voice")]
                Message::Hush => output.hush(),
            }
        }
        match result.and_then(|()| output.run()) {
            Ok(next) => wait = next,
            Err(e) => {
                // Said once: with no working output every press would say it.
                if !failed {
                    tracing::warn!("menu sounds cannot play: {e}");
                }
                failed = true;
                output.stop();
                wait = None;
            }
        }
        #[cfg(feature = "voice")]
        spoken
            .playing
            .store(output.speech_left(), Ordering::Release);
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, reason = "a test may panic")]
mod tests {
    use super::*;

    #[test]
    fn every_built_in_sound_loads_as_it_is() {
        let files = Files::default();
        let all = files.load_all();
        assert_eq!(all.len(), Sound::ALL.len());
        for (sound, frames) in all {
            assert!(!frames.is_empty(), "{}", sound.key());
            assert!(
                frames.iter().any(|f| f[0].unsigned_abs() > 500),
                "{} is audible",
                sound.key()
            );
        }
    }

    fn wav(samples: &[i16]) -> Vec<u8> {
        let bytes = u32::try_from(samples.len() * 2).unwrap();
        let mut out = b"RIFF".to_vec();
        out.extend((36 + bytes).to_le_bytes());
        out.extend(b"WAVEfmt \x10\0\0\0\x01\0\x01\0");
        out.extend(48_000u32.to_le_bytes());
        out.extend(96_000u32.to_le_bytes());
        out.extend(b"\x02\0\x10\0data");
        out.extend(bytes.to_le_bytes());
        for s in samples {
            out.extend(s.to_le_bytes());
        }
        out
    }

    #[test]
    fn a_users_file_replaces_one_sound_and_a_bad_one_does_not() {
        let dir = std::env::temp_dir().join(format!("zaparoo-sounds-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("tick.wav"), wav(&[100, 200])).unwrap();
        std::fs::write(dir.join("song.mp3"), b"ID3").unwrap();
        let full = dir.join("tick.wav").display().to_string();
        let files = Files {
            dir: dir.clone(),
            names: [
                ("move", "tick.wav"),
                ("select", full.as_str()),
                ("back", "none"),
                ("error", "song.mp3"),
                ("success", "missing.wav"),
            ]
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .into(),
        };
        assert_eq!(files.load(Sound::Move), Some(vec![[100; 2], [200; 2]]));
        assert_eq!(files.load(Sound::Select), files.load(Sound::Move));
        assert_eq!(files.load(Sound::Back), None);
        assert_eq!(files.load(Sound::Error), standard(Sound::Error));
        assert_eq!(files.load(Sound::Success), standard(Sound::Success));
        assert_eq!(files.load(Sound::SwitchOn), standard(Sound::SwitchOn));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_host_gets_whole_sounds_at_the_level_and_none_while_a_game_runs() {
        let (tx, rx) = mpsc::channel();
        let player = SoundPlayer::new(move |frames| {
            let _ = tx.send(frames.to_vec());
        });
        let sounds = Sounds::spawn(Level::Normal, Files::default(), move || Box::new(player));
        let wait = Duration::from_secs(5);
        sounds.play(Sound::Back);
        assert_eq!(rx.recv_timeout(wait).ok(), standard(Sound::Back));
        sounds.set_level(Level::Quiet);
        let quiet = rules::scaled(
            &standard(Sound::Select).unwrap(),
            Level::Quiet.gain().unwrap(),
        );
        assert_eq!(rx.recv_timeout(wait).unwrap(), quiet.to_vec());
        sounds.suspend(true);
        sounds.play(Sound::Move);
        sounds.suspend(false);
        sounds.set_level(Level::Off);
        sounds.play(Sound::Move);
        sounds.set_level(Level::Normal);
        assert_eq!(
            rx.recv_timeout(wait).ok(),
            standard(Sound::Select),
            "only the last preview plays"
        );
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn a_failing_output_is_let_go_and_tried_again() {
        struct Broken(mpsc::Sender<&'static str>);
        impl Output for Broken {
            fn joining(&mut self) {
                let _ = self.0.send("joining");
            }
            fn start(&mut self, _: Arc<[Frame]>) -> Result<(), String> {
                let _ = self.0.send("start");
                Err("no device".into())
            }
            fn run(&mut self) -> Result<Option<Duration>, String> {
                Ok(None)
            }
            fn stop(&mut self) {
                let _ = self.0.send("stop");
            }
        }
        let (tx, rx) = mpsc::channel();
        let sounds = Sounds::spawn(Level::Normal, Files::default(), move || {
            Box::new(Broken(tx))
        });
        for _ in 0..2 {
            sounds.play(Sound::Move);
            for step in ["start", "stop"] {
                assert_eq!(rx.recv_timeout(Duration::from_secs(5)), Ok(step));
            }
        }
        // Music that starts reaches the output without a press.
        sounds.music_playing();
        assert_eq!(rx.recv_timeout(Duration::from_secs(5)), Ok("joining"));
        // Not while they are off: nothing will have to join it.
        sounds.set_level(Level::Off);
        // Off cuts short what is playing.
        assert_eq!(rx.recv_timeout(Duration::from_secs(5)), Ok("stop"));
        sounds.music_playing();
        assert!(rx.recv_timeout(Duration::from_millis(200)).is_err());
    }
}
