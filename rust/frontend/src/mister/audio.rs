// Zaparoo Frontend
// Copyright (c) 2026 Wizzo Pty Ltd and the Zaparoo Project contributors.
// SPDX-License-Identifier: LicenseRef-PolyForm-Noncommercial-1.0.0

//! Menu sounds on the `MiSTer`'s one audio queue.
//!
//! `/dev/MrAudio` is a 512 KB ring of 48 kHz stereo the FPGA plays from and
//! every program appends to. It has no mixer, so a sound written behind
//! Core's music would wait for the music queued ahead of it, and would push
//! the rest of it back. So:
//!
//! - with nothing else playing, sounds are written to the device a few
//!   milliseconds at a time;
//! - with something playing, they are added to the samples already queued,
//!   just ahead of the play position, through `/dev/mem`.
//!
//! The driver does not say where the ring is in memory. `find` works it out
//! by reading alone, and nothing is ever written through `/dev/mem` without
//! its answer.

use std::fs::{File, OpenOptions};
use std::io::{Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::fs::OpenOptionsExt;
use std::sync::mpsc;
use std::sync::Arc;
use std::time::{Duration, Instant};
use zaparoo_app::sounds::{add, Frame, Mixer, LATE_MS};

const DEVICE: &str = "/dev/MrAudio";
/// The ring's size, and its alignment in memory.
const RING: u32 = 512 * 1024;
const FRAME: u32 = 4;
/// 48 kHz stereo at 16 bits.
const BYTES_PER_MS: u32 = 192;

/// How far ahead of the play position a sound joins queued music. 10 ms was
/// enough on hardware with a list scrolling; this leaves room above it.
const LEAD: u32 = 15 * BYTES_PER_MS;
/// How much is laid down past the lead each time, and so how late a run may
/// come before a sound has a gap in it.
const AHEAD: u32 = 12 * BYTES_PER_MS;
/// Closer than this to the play position, a write could miss it.
const CLOSEST: u32 = 2 * BYTES_PER_MS;
/// How much is kept queued while sounds have the device to themselves.
const OWN_QUEUE: u32 = 24 * BYTES_PER_MS;
/// How often a playing sound is moved along.
const PERIOD: Duration = Duration::from_millis(8);
/// What an empty queue still reports.
const EMPTY: u32 = 4 * FRAME;

/// Where the FPGA is reading and the next write goes, in bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Position {
    read: u32,
    write: u32,
}

impl Position {
    /// `rptr: 123456, wptr: 234567, len: 111111, comp: 0`
    fn parse(text: &str) -> Option<Self> {
        let field = |name: &str| {
            let rest = &text[text.find(name)? + name.len()..];
            let end = rest.find(',').unwrap_or(rest.len());
            rest[..end].trim().parse::<u32>().ok()
        };
        let position = Self {
            read: field("rptr:")?,
            write: field("wptr:")?,
        };
        (position.read < RING && position.write < RING).then_some(position)
    }

    fn queued(self) -> u32 {
        distance(self.read, self.write)
    }
}

/// How far `to` is ahead of `from` around the ring.
fn distance(from: u32, to: u32) -> u32 {
    (to + RING - from) % RING
}

/// Whether `to` is ahead of `from`, taking the shorter way around.
fn is_ahead(from: u32, to: u32) -> bool {
    distance(from, to) < RING / 2
}

/// The stretch of queued music to mix into now: from where the last run
/// stopped (`cursor`) to a little past the lead, never past what is queued.
/// Empty when the queue is too short to reach.
fn stretch(position: Position, cursor: Option<u32>) -> (u32, u32) {
    let start = cursor
        // Fallen behind: the FPGA is about to read there, or has.
        .filter(|&at| is_ahead(position.read, at) && distance(position.read, at) >= CLOSEST)
        .unwrap_or((position.read + LEAD) % RING)
        / FRAME
        * FRAME;
    let end = distance(position.read, start)
        .max(LEAD + AHEAD)
        .min(position.queued() / FRAME * FRAME);
    let room = end.saturating_sub(distance(position.read, start));
    (start, room)
}

/// The driver formats every reading into one shared buffer, so another
/// reader can garble this one: ask again.
fn position() -> Result<Position, String> {
    let mut last = String::new();
    for _ in 0..20 {
        match read_position() {
            Ok(Some(position)) => return Ok(position),
            Ok(None) => last = "unreadable status".into(),
            Err(e) => last = e.to_string(),
        }
    }
    Err(format!("{DEVICE}: {last}"))
}

fn read_position() -> std::io::Result<Option<Position>> {
    // The text is made on open, so each reading needs its own.
    let mut file = File::open(DEVICE)?;
    let mut text = [0; 128];
    let len = file.read(&mut text)?;
    Ok(std::str::from_utf8(&text[..len])
        .ok()
        .and_then(Position::parse))
}

fn append(frames: &[Frame]) -> Result<(), String> {
    let bytes: Vec<u8> = frames
        .iter()
        .flatten()
        .flat_map(|sample| sample.to_le_bytes())
        .collect();
    OpenOptions::new()
        .write(true)
        .open(DEVICE)
        .and_then(|mut file| file.write_all(&bytes))
        .map_err(|e| format!("{DEVICE}: {e}"))
}

/// One ring-sized block of physical memory, one word at a time: it is not
/// cached, and `memcpy` may make accesses such memory faults on.
struct Block {
    ptr: *mut u32,
}

impl Block {
    fn map(address: u32, write: bool) -> std::io::Result<Self> {
        let mem = OpenOptions::new()
            .read(true)
            .write(write)
            .custom_flags(libc::O_SYNC | libc::O_CLOEXEC)
            .open("/dev/mem")?;
        let access = if write {
            libc::PROT_READ | libc::PROT_WRITE
        } else {
            libc::PROT_READ
        };
        let offset = libc::off_t::from(address);
        // SAFETY: a fresh shared mapping of RING bytes at an address the
        // kernel picks; the descriptor is open and the result is checked.
        let ptr = unsafe {
            libc::mmap(
                std::ptr::null_mut(),
                RING as usize,
                access,
                libc::MAP_SHARED,
                mem.as_raw_fd(),
                offset,
            )
        };
        if ptr == libc::MAP_FAILED {
            return Err(std::io::Error::last_os_error());
        }
        Ok(Self { ptr: ptr.cast() })
    }

    /// The word holding byte `at`, wrapping around the ring.
    fn word(&self, at: u32) -> *mut u32 {
        // SAFETY: the remainder keeps the word inside the RING bytes mapped
        // for as long as this block lives.
        unsafe { self.ptr.add((at % RING / FRAME) as usize) }
    }

    fn read(&self, at: u32) -> u32 {
        // SAFETY: `word` is inside the mapping and aligned.
        unsafe { self.word(at).read_volatile() }
    }

    /// Only for a block mapped to be written. What is there already is
    /// played at `gain`.
    fn mix(&self, at: u32, frame: Frame, gain: f32) {
        let word = self.word(at);
        // SAFETY: `word` is inside the mapping and aligned; the caller
        // mapped it writable.
        unsafe {
            let there = under(split(word.read_volatile()), gain);
            word.write_volatile(join(add(there, frame)));
        }
    }
}

impl Drop for Block {
    fn drop(&mut self) {
        // SAFETY: this unmaps exactly what `map` mapped, once.
        unsafe {
            libc::munmap(self.ptr.cast(), RING as usize);
        }
    }
}

/// `frame` turned down to `gain`, which is at most 1.
fn under(frame: Frame, gain: f32) -> Frame {
    if gain >= 1.0 {
        return frame;
    }
    frame.map(|s| (f32::from(s) * gain) as i16)
}

fn split(word: u32) -> Frame {
    let [a, b, c, d] = word.to_le_bytes();
    [i16::from_le_bytes([a, b]), i16::from_le_bytes([c, d])]
}

fn join([left, right]: Frame) -> u32 {
    let ([a, b], [c, d]) = (left.to_le_bytes(), right.to_le_bytes());
    u32::from_le_bytes([a, b, c, d])
}

/// Every place in `/proc/iomem`'s memory the ring could be.
fn candidates(iomem: &str) -> Vec<u32> {
    let mut out = Vec::new();
    for line in iomem.lines() {
        // Indented lines are what is inside a range already listed.
        let Some((range, "System RAM")) = line.split_once(" : ") else {
            continue;
        };
        let Some((low, high)) = range.split_once('-').and_then(|(low, high)| {
            Some((
                u64::from_str_radix(low, 16).ok()?,
                u64::from_str_radix(high, 16).ok()?,
            ))
        }) else {
            continue;
        };
        let ring = u64::from(RING);
        let mut at = low.next_multiple_of(ring);
        while at + ring - 1 <= high {
            out.extend(u32::try_from(at).ok());
            at += ring;
        }
    }
    out
}

/// How far past the write position the search looks: about 256 ms, enough
/// time to read every candidate before the position gets there.
const LOOK: u32 = 256 * BYTES_PER_MS;
/// How many words it compares there.
const WORDS: u32 = 16;
/// How many times running the one block left has to change on cue.
const CONFIRMED: u32 = 3;

/// Find the ring while something plays: it is the one block that changes
/// exactly where the write position passes, every time. `None` when nothing
/// was playing for long enough, or no single block did.
fn find() -> Result<Option<u32>, String> {
    let iomem = std::fs::read_to_string("/proc/iomem").map_err(|e| format!("/proc/iomem: {e}"))?;
    let mut left = candidates(&iomem);
    let mut confirmed = 0;
    for _ in 0..8 {
        let at = (position()?.write / FRAME * FRAME + LOOK) % RING;
        let look = |address: u32| -> std::io::Result<Vec<u32>> {
            let block = Block::map(address, false)?;
            Ok((0..WORDS).map(|i| block.read(at + i * FRAME)).collect())
        };
        let before = left
            .iter()
            .map(|&address| look(address))
            .collect::<std::io::Result<Vec<_>>>()
            .map_err(|e| format!("/dev/mem: {e}"))?;
        if !is_ahead(position()?.write, at) {
            // Reading took longer than the music queued: look again.
            continue;
        }
        let asked = Instant::now();
        while !is_ahead(at + WORDS * FRAME, position()?.write) {
            if asked.elapsed() > Duration::from_secs(2) {
                return Ok(None);
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        let mut changed = Vec::new();
        for (&address, before) in left.iter().zip(&before) {
            if look(address).map_err(|e| format!("/dev/mem: {e}"))? != *before {
                changed.push(address);
            }
        }
        left = changed;
        match left[..] {
            [] => return Ok(None),
            [only] => {
                confirmed += 1;
                if confirmed == CONFIRMED {
                    return Ok(is_ring(only)?.then_some(only));
                }
            }
            _ => {}
        }
    }
    Ok(None)
}

/// How much has to be written for `is_ring` to judge by.
const WRITTEN: u32 = 64 * BYTES_PER_MS;

/// Whether the block at `address` is the ring, by reading all of it before
/// and after something is written. Memory that is merely busy can change on
/// cue, but not in that stretch alone.
fn is_ring(address: u32) -> Result<bool, String> {
    let read = || -> Result<Vec<u32>, String> {
        let block = Block::map(address, false).map_err(|e| format!("/dev/mem: {e}"))?;
        Ok((0..RING / FRAME).map(|i| block.read(i * FRAME)).collect())
    };
    let from = position()?.write;
    let before = read()?;
    let asked = Instant::now();
    while distance(from, position()?.write) < WRITTEN {
        if asked.elapsed() > Duration::from_secs(2) {
            return Ok(false);
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    let after = read()?;
    Ok(changed_only_within(
        &before,
        &after,
        from,
        position()?.write,
    ))
}

/// Whether what changed between two readings of a block all lies where the
/// write position went, and fills a fair share of it. Silence written over
/// silence changes nothing, and so proves nothing.
fn changed_only_within(before: &[u32], after: &[u32], from: u32, to: u32) -> bool {
    let written = distance(from, to);
    let mut changed = 0;
    for (at, _) in (0..RING)
        .step_by(FRAME as usize)
        .zip(before.iter().zip(after))
        .filter(|(_, (before, after))| before != after)
    {
        if distance(from, at) >= written {
            return false;
        }
        changed += FRAME;
    }
    changed > 0 && changed >= written / 4
}

/// Where the ring is, as far as it is known.
enum Ring {
    Unknown {
        /// When to look again.
        after: Option<Instant>,
    },
    Searching(mpsc::Receiver<Result<Option<u32>, String>>),
    Found(Block),
    /// This kernel does not let it be found or reached.
    Unreachable,
}

/// How long to wait before another search, after one that found nothing.
const SEARCH_AGAIN: Duration = Duration::from_secs(5);
/// How many times one search looks. Core says its music is playing before
/// the first of it is queued, seconds before while the machine boots.
const LOOKS: u32 = 15;
const LOOK_AGAIN: Duration = Duration::from_millis(if cfg!(test) { 1 } else { 1000 });

/// Look until the ring is found or the search has run its course.
fn search(mut look: impl FnMut() -> Result<Option<u32>, String>) -> Result<Option<u32>, String> {
    for _ in 0..LOOKS {
        if let Some(address) = look()? {
            return Ok(Some(address));
        }
        std::thread::sleep(LOOK_AGAIN);
    }
    Ok(None)
}

impl Ring {
    /// The ring, or `None` while it is not known. Asking starts the
    /// search, on a thread of its own at the lowest priority.
    fn get(&mut self) -> Option<&Block> {
        if let Self::Searching(answer) = self {
            match answer.try_recv() {
                Ok(Ok(Some(address))) => match Block::map(address, true) {
                    Ok(block) => {
                        tracing::info!("menu sounds: audio queue found at {address:#x}");
                        *self = Self::Found(block);
                    }
                    Err(e) => self.give_up(&format!("/dev/mem: {e}")),
                },
                Ok(Ok(None)) | Err(mpsc::TryRecvError::Disconnected) => {
                    tracing::debug!("menu sounds: audio queue not found this time");
                    *self = Self::Unknown {
                        after: Some(Instant::now() + SEARCH_AGAIN),
                    };
                }
                Ok(Err(e)) => self.give_up(&e),
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
        if matches!(self, Self::Unknown { after } if after.is_none_or(|at| Instant::now() >= at)) {
            let (tx, rx) = mpsc::channel();
            let search = std::thread::Builder::new()
                .name("audio-queue".into())
                .spawn(move || {
                    crate::cpu::spare_time();
                    let _ = tx.send(search(find));
                });
            match search {
                Ok(_) => *self = Self::Searching(rx),
                Err(e) => self.give_up(&e.to_string()),
            }
        }
        match self {
            Self::Found(block) => Some(block),
            _ => None,
        }
    }

    fn give_up(&mut self, why: &str) {
        tracing::warn!("menu sounds stay silent while music plays: {why}");
        *self = Self::Unreachable;
    }
}

/// What was in the queue at the last run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Way {
    /// Not playing.
    Idle,
    /// Ours alone, with the next write at this position, as of the last run.
    Direct { write: u32, at: Instant },
    /// Someone else's, mixed into up to this position.
    Mixing { cursor: Option<u32> },
}

/// How long words wait for a way into the music.
const SPEECH_WAITS: Duration = Duration::from_secs(2);

/// How long after the last run what is queued can still be ours.
const OURS_FOR: Duration = Duration::from_millis(100);

/// The `MiSTer`'s output.
pub(crate) struct Queue {
    mixer: Mixer,
    ring: Ring,
    way: Way,
    /// Since when something has been waiting for a queue it can join.
    waiting: Option<Instant>,
}

impl Queue {
    pub fn new() -> Self {
        Self {
            mixer: Mixer::default(),
            ring: Ring::Unknown { after: None },
            way: Way::Idle,
            waiting: None,
        }
    }

    /// Whether another program's audio is queued. A queue that is not
    /// moving is not playing: after a core loads, the driver reports a
    /// length left over from before until something is written.
    fn busy(now: Position) -> Result<bool, String> {
        if now.queued() <= EMPTY {
            return Ok(false);
        }
        std::thread::sleep(Duration::from_millis(1));
        Ok(position()?.read != now.read)
    }

    fn next_way(&self, now: Position) -> Result<Way, String> {
        Ok(match self.way {
            // Nobody else has written since: still ours. Long after that it
            // has run dry, and starts over.
            Way::Direct { write, at } if write == now.write && at.elapsed() < OURS_FOR => self.way,
            Way::Mixing { .. } if now.queued() > EMPTY => self.way,
            _ if Self::busy(now)? => Way::Mixing { cursor: None },
            _ => {
                // The first write after a core loads is lost: spend it on
                // silence, too short to notice when it is not.
                append(&[[0; 2]; 2])?;
                Way::Direct {
                    write: position()?.write,
                    at: Instant::now(),
                }
            }
        })
    }

    fn write_own(&mut self) -> Result<(), String> {
        let now = position()?;
        let want = OWN_QUEUE.saturating_sub(now.queued()) / FRAME;
        let mut frames = Vec::with_capacity(want as usize);
        while (frames.len() as u32) < want && !self.mixer.is_idle() {
            frames.push(self.mixer.next_frame());
        }
        let len = frames.len() as u32 * FRAME;
        if len > 0 {
            append(&frames)?;
        }
        self.way = Way::Direct {
            write: (now.write + len) % RING,
            at: Instant::now(),
        };
        Ok(())
    }

    fn mix_in(&mut self, cursor: Option<u32>) -> Result<(), String> {
        let Some(block) = self.ring.get() else {
            // Late is worse than silent, and no sound can be put on time.
            // Words can wait for the queue to be found.
            self.mixer.clear_sounds();
            give_up_late_speech(&mut self.mixer, &mut self.waiting);
            return Ok(());
        };
        let (start, room) = stretch(position()?, cursor);
        if room == 0 {
            // Hardly anything is queued: there may be in a moment.
            let since = *self.waiting.get_or_insert_with(Instant::now);
            if since.elapsed() > Duration::from_millis(LATE_MS) {
                self.mixer.clear_sounds();
            }
            give_up_late_speech(&mut self.mixer, &mut self.waiting);
            return Ok(());
        }
        self.waiting = None;
        let mut done = 0;
        while done < room && !self.mixer.is_settled() {
            let gain = self.mixer.music_gain();
            block.mix(start + done, self.mixer.next_frame(), gain);
            done += FRAME;
        }
        std::sync::atomic::fence(std::sync::atomic::Ordering::SeqCst);
        self.way = Way::Mixing {
            cursor: Some((start + done) % RING),
        };
        Ok(())
    }
}

/// Nothing can be said now: wait a while, then let it go.
fn give_up_late_speech(mixer: &mut Mixer, waiting: &mut Option<Instant>) {
    let since = *waiting.get_or_insert_with(Instant::now);
    if since.elapsed() > SPEECH_WAITS {
        mixer.hush();
    }
    if mixer.is_idle() {
        mixer.clear();
        *waiting = None;
    }
}

impl crate::sounds::Output for Queue {
    /// Look for the ring while there is time: the first presses would
    /// otherwise wait for it in silence.
    fn joining(&mut self) {
        self.ring.get();
    }

    fn start(&mut self, sound: Arc<[Frame]>) -> Result<(), String> {
        self.mixer.start(sound);
        Ok(())
    }

    fn say(&mut self, speech: &[Frame]) -> Result<(), String> {
        self.mixer.say(speech);
        Ok(())
    }

    fn hush(&mut self) {
        self.mixer.hush();
    }

    fn speech_left(&self) -> usize {
        self.mixer.speech_left()
    }

    fn run(&mut self) -> Result<Option<Duration>, String> {
        // Music that was turned down has to come back up.
        let done = if matches!(self.way, Way::Mixing { .. }) {
            self.mixer.is_settled()
        } else {
            self.mixer.is_idle()
        };
        if done {
            // The end of a sound is still queued. The next one joins it
            // rather than taking it for someone else's.
            if !matches!(self.way, Way::Direct { .. }) {
                self.way = Way::Idle;
            }
            self.waiting = None;
            return Ok(None);
        }
        self.way = self.next_way(position()?)?;
        match self.way {
            Way::Mixing { cursor } => self.mix_in(cursor)?,
            Way::Direct { .. } | Way::Idle => self.write_own()?,
        }
        Ok(Some(PERIOD))
    }

    /// What is queued already plays out: a few milliseconds of it.
    fn stop(&mut self) {
        self.mixer.clear();
        self.way = Way::Idle;
        self.waiting = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MS: u32 = BYTES_PER_MS;

    fn at(read: u32, write: u32) -> Position {
        Position { read, write }
    }

    #[test]
    fn the_drivers_status_reads_as_positions() {
        let text = "rptr:   1024, wptr: 524284, len: 523260, comp: 0\n";
        assert_eq!(Position::parse(text), Some(at(1024, 524_284)));
        // Two readers at once garble it, and a garbled number can be huge.
        for bad in ["", "rptr:", "rptr: 10, wp", "rptr: 1, wptr: 524288, len: 0"] {
            assert_eq!(Position::parse(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn only_the_ring_changes_just_where_it_was_written() {
        let words = (RING / FRAME) as usize;
        let before = vec![0; words];
        // Written across the end of the ring, with a quiet spot in it.
        let (from, to) = (RING - 40 * FRAME, 60 * FRAME);
        let mut ring = before.clone();
        ring[words - 40..].fill(7);
        ring[..50].fill(7);
        assert!(changed_only_within(&before, &ring, from, to));
        // Busy memory changes elsewhere too.
        let mut busy = ring.clone();
        busy[words / 2] = 7;
        assert!(!changed_only_within(&before, &busy, from, to));
        // One stray word, or none at all, is no music.
        let mut stray = before.clone();
        stray[10] = 7;
        assert!(!changed_only_within(&before, &stray, from, to));
        assert!(!changed_only_within(&before, &before, from, to));
    }

    #[test]
    fn a_sound_joins_the_end_of_the_last_one() {
        let mut queue = Queue::new();
        queue.way = Way::Direct {
            write: 100 * MS,
            at: Instant::now(),
        };
        assert_eq!(crate::sounds::Output::run(&mut queue), Ok(None));
        let tail = at(90 * MS, 100 * MS);
        assert_eq!(queue.next_way(tail), Ok(queue.way));
        assert!(matches!(queue.way, Way::Direct { .. }));
    }

    #[test]
    fn a_search_keeps_looking_until_the_music_is_queued() {
        let mut looks = 0;
        let found = search(|| {
            looks += 1;
            Ok((looks == 4).then_some(0x0210_0000))
        });
        assert_eq!((found, looks), (Ok(Some(0x0210_0000)), 4));
        assert_eq!(search(|| Ok(None)), Ok(None));
        // Memory that cannot be read at all is not asked again.
        let mut looks = 0;
        let refused = search(|| {
            looks += 1;
            Err("no".into())
        });
        assert_eq!((refused, looks), (Err("no".into()), 1));
    }

    #[test]
    fn distances_go_around_the_ring() {
        assert_eq!(at(RING - 100, 100).queued(), 200);
        assert!(is_ahead(RING - 4, 4));
        assert!(!is_ahead(4, RING - 4));
    }

    #[test]
    fn a_sound_joins_ahead_of_the_play_position() {
        let queue = at(1000 * FRAME, 1000 * FRAME + 100 * MS);
        assert_eq!(
            stretch(queue, None),
            (1000 * FRAME + LEAD, AHEAD),
            "a new sound starts at the lead"
        );
        // The next run carries on where the last one stopped.
        let moved = at(queue.read + 8 * MS, queue.write);
        let cursor = queue.read + LEAD + AHEAD;
        assert_eq!(stretch(moved, Some(cursor)), (cursor, 8 * MS));
        // Run again at once, it has nothing to add.
        assert_eq!(stretch(queue, Some(cursor)).1, 0);
    }

    #[test]
    fn a_late_run_skips_ahead_rather_than_writing_behind() {
        let cursor = 50 * MS;
        for read in [cursor, cursor + 30 * MS, cursor - MS] {
            let (start, room) = stretch(at(read, read + 100 * MS), Some(cursor));
            assert_eq!((start, room), (read + LEAD, AHEAD));
        }
    }

    #[test]
    fn a_short_queue_is_never_written_past() {
        for queued in [0, MS, LEAD, LEAD + FRAME, LEAD + 5 * MS, 40 * MS] {
            let (start, room) = stretch(at(0, queued), None);
            assert_eq!(start, LEAD);
            assert_eq!(room, queued.saturating_sub(LEAD).min(AHEAD), "{queued}");
        }
    }

    #[test]
    fn mixing_wraps_at_the_end_of_the_ring() {
        let read = RING - 10 * MS;
        let (start, room) = stretch(at(read, 90 * MS), None);
        assert_eq!((start, room), (5 * MS, AHEAD));
        let (start, _) = stretch(at(RING - 20 * MS, 90 * MS), None);
        assert_eq!(start, RING - 5 * MS, "the stretch itself may wrap");
    }

    #[test]
    fn samples_keep_their_channels_and_never_wrap() {
        let word = join([-2, 300]);
        assert_eq!(word, 0x012c_fffe);
        assert_eq!(split(word), [-2, 300]);
        assert_eq!(
            add(split(join([32_000, -32_000])), [2000, -2000]),
            [i16::MAX, i16::MIN]
        );
    }

    #[test]
    fn the_ring_is_looked_for_in_aligned_memory_only() {
        let iomem = "00000000-000fffff : System RAM\n\
                     00140000-0023ffff : System RAM\n\
                     \x20 00180000-001fffff : System RAM\n\
                     ff200000-ff3fffff : bridge\n";
        assert_eq!(candidates(iomem), [0, 0x8_0000, 0x18_0000]);
    }

    #[test]
    fn nothing_is_mixed_without_a_found_ring() {
        let mut queue = Queue::new();
        queue.ring = Ring::Unreachable;
        queue.mixer.start(vec![[1; 2]; 100].into());
        assert_eq!(queue.mix_in(None), Ok(()));
        assert!(queue.mixer.is_idle(), "the sound is dropped, not kept");
    }
}
