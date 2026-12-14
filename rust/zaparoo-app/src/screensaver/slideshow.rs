// Zaparoo Frontend
// Copyright (c) 2026 Wizzo Pty Ltd and the Zaparoo Project contributors.
// SPDX-License-Identifier: LicenseRef-PolyForm-Noncommercial-1.0.0

//! The Artwork slideshow's sequence: which candidate loads next, when a
//! loaded one takes the screen, when to ask Core for another batch, and
//! how long to wait after a failed one.
//!
//! The adapter owns the images and the requests. It steps the sequence on
//! a timer, tells it how the loading candidate is doing, and carries out
//! the actions it returns. One slide shows at a time and only the next one
//! loads, so the run holds at most two images. A slide stays up for
//! `SLIDE_SECS`, longer when the next one is late; the screen is never
//! cleared mid-run, and the caption swaps corners on every slide.

use std::collections::VecDeque;

/// Seconds each slide stays up.
pub const SLIDE_SECS: f32 = 15.0;
/// Games asked for in one batch.
pub const BATCH: u32 = 10;
/// Below this many candidates waiting, the next batch is asked for.
pub const LOW_WATER: usize = 3;
/// Seconds a candidate's image may take to load before it is skipped.
pub const LOAD_TIMEOUT: f32 = 10.0;
/// The wait after the first failed batch, doubled on each failure after.
pub const BACKOFF_FIRST: f32 = 2.0;
/// The longest wait between failed batches.
pub const BACKOFF_MAX: f32 = 30.0;
/// Shown games remembered so a batch leaves them out (Core caps its
/// exclusion list at 500).
pub const RECENT_CAP: usize = 500;

/// How the loading candidate's image is doing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Load {
    Pending,
    Ready,
    /// Core has no such image: skip the candidate.
    Missing,
}

/// Which bottom corner the caption sits in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Corner {
    Left,
    Right,
}

/// What the adapter does after a step.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action<T> {
    /// Start loading this candidate's image.
    Load(T),
    /// Put this candidate on screen with its caption in the corner.
    Show(T, Corner),
    /// Ask for the next batch, leaving out these game ids.
    Fetch(Vec<i64>),
}

/// One run's sequence of slides.
#[derive(Debug, Clone)]
pub struct Slideshow<T> {
    queue: VecDeque<T>,
    /// The candidate loading or loaded, and seconds since it started.
    next: Option<(T, f32)>,
    /// Seconds the current slide has been up; None before the first.
    shown: Option<f32>,
    corner: Corner,
    fetching: bool,
    /// Seconds until a batch may be asked for again.
    wait: f32,
    backoff: f32,
    recent: VecDeque<i64>,
    /// The recent list was cleared since the last batch that brought
    /// games, so an empty answer means the library has no more.
    cycled: bool,
}

impl<T: Clone> Slideshow<T> {
    /// A sequence starting with `first` (already shown games' ids in
    /// `ids` are left out of the batches that follow) and the caption in
    /// `corner` for the first slide.
    pub fn new(first: Vec<T>, ids: impl IntoIterator<Item = i64>, corner: Corner) -> Self {
        let mut show = Self {
            queue: first.into(),
            next: None,
            shown: None,
            corner,
            fetching: false,
            wait: 0.0,
            backoff: BACKOFF_FIRST,
            recent: VecDeque::new(),
            cycled: false,
        };
        show.remember(ids);
        show
    }

    fn remember(&mut self, ids: impl IntoIterator<Item = i64>) {
        for id in ids {
            if self.recent.contains(&id) {
                continue;
            }
            if self.recent.len() == RECENT_CAP {
                self.recent.pop_front();
            }
            self.recent.push_back(id);
        }
    }

    /// Advance by `dt` seconds. `probe` reports how a candidate's image
    /// is doing; it is asked only about the one loading.
    pub fn step(&mut self, dt: f32, mut probe: impl FnMut(&T) -> Load) -> Vec<Action<T>> {
        let mut actions = Vec::new();
        self.wait = (self.wait - dt).max(0.0);
        if let Some(shown) = &mut self.shown {
            *shown += dt;
        }
        if let Some((_, waited)) = &mut self.next {
            *waited += dt;
        }
        // A cached image answers at once, so a few candidates may be
        // tried in one step; each try either shows, waits or drops one.
        for _ in 0..=LOW_WATER {
            if self.next.is_none() {
                let Some(candidate) = self.queue.pop_front() else {
                    break;
                };
                actions.push(Action::Load(candidate.clone()));
                self.next = Some((candidate, 0.0));
            }
            let Some((candidate, waited)) = &self.next else {
                break;
            };
            match probe(candidate) {
                Load::Ready => {
                    if self.shown.is_some_and(|s| s < SLIDE_SECS) {
                        break;
                    }
                    if let Some((candidate, _)) = self.next.take() {
                        actions.push(Action::Show(candidate, self.corner));
                    }
                    self.corner = match self.corner {
                        Corner::Left => Corner::Right,
                        Corner::Right => Corner::Left,
                    };
                    self.shown = Some(0.0);
                }
                Load::Missing => self.next = None,
                Load::Pending if *waited >= LOAD_TIMEOUT => self.next = None,
                Load::Pending => break,
            }
        }
        if self.queue.len() < LOW_WATER && !self.fetching && self.wait <= 0.0 {
            self.fetching = true;
            actions.push(Action::Fetch(self.recent.iter().copied().collect()));
        }
        actions
    }

    /// A batch came back: `Some` with its candidates and their game ids,
    /// `None` when the request failed. An empty batch clears the shown
    /// list once and asks again at once, so a small library cycles; when
    /// that also comes back empty, or a request fails, the next waits.
    pub fn batch(&mut self, result: Option<Vec<(i64, T)>>) {
        self.fetching = false;
        match result {
            Some(items) if !items.is_empty() => {
                self.remember(items.iter().map(|(id, _)| *id));
                self.queue.extend(items.into_iter().map(|(_, item)| item));
                self.backoff = BACKOFF_FIRST;
                self.cycled = false;
            }
            Some(_) if !self.cycled && !self.recent.is_empty() => {
                self.recent.clear();
                self.cycled = true;
            }
            _ => {
                self.wait = self.backoff;
                self.backoff = (self.backoff * 2.0).min(BACKOFF_MAX);
            }
        }
    }

    /// A slide went up outside the sequence (the run's first, which the
    /// scene shows): the next one waits its full time.
    pub fn slide_up(&mut self) {
        self.shown = Some(0.0);
    }

    /// Candidates waiting, not counting the one loading.
    pub fn queued(&self) -> usize {
        self.queue.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shows(actions: &[Action<u32>]) -> Vec<(u32, Corner)> {
        actions
            .iter()
            .filter_map(|a| match a {
                Action::Show(c, corner) => Some((*c, *corner)),
                _ => None,
            })
            .collect()
    }

    fn fetched(actions: &[Action<u32>]) -> Option<Vec<i64>> {
        actions.iter().find_map(|a| match a {
            Action::Fetch(ids) => Some(ids.clone()),
            _ => None,
        })
    }

    #[test]
    fn a_ready_first_slide_shows_at_once_and_each_stays_its_time() {
        let mut show = Slideshow::new(vec![1, 2, 3, 4, 5], [1], Corner::Left);
        let a = show.step(0.0, |_| Load::Ready);
        assert_eq!(shows(&a), [(1, Corner::Left)]);
        assert!(a.contains(&Action::Load(2)), "the next loads right away");
        let mut t = 0.0;
        while t < SLIDE_SECS - 0.5 {
            let a = show.step(0.5, |_| Load::Ready);
            assert!(shows(&a).is_empty(), "nothing replaces it early at {t}");
            t += 0.5;
        }
        let a = show.step(0.5, |_| Load::Ready);
        assert_eq!(shows(&a), [(2, Corner::Right)], "the caption swaps sides");
        for _ in 0..30 {
            show.step(0.5, |_| Load::Ready);
        }
        let a = show.step(0.0, |_| Load::Ready);
        assert!(shows(&a).is_empty());
    }

    #[test]
    fn a_slide_put_up_by_the_scene_gets_its_full_time() {
        let mut show = Slideshow::new(vec![2], [], Corner::Right);
        show.slide_up();
        assert!(shows(&show.step(0.0, |_| Load::Ready)).is_empty());
        let a = show.step(SLIDE_SECS, |_| Load::Ready);
        assert_eq!(shows(&a), [(2, Corner::Right)]);
    }

    #[test]
    fn a_late_slide_keeps_the_current_one_up() {
        let mut show = Slideshow::new(vec![1, 2, 3], [], Corner::Right);
        let mut late = true;
        let probe = |c: &u32, late: bool| match c {
            1 => Load::Ready,
            3 if !late => Load::Ready,
            _ => Load::Pending,
        };
        show.step(0.0, |c| probe(c, late));
        // Slide 2 never loads and is dropped; slide 3 is slow.
        let a = show.step(LOAD_TIMEOUT, |c| probe(c, late));
        assert!(a.contains(&Action::Load(3)));
        let a = show.step(SLIDE_SECS - LOAD_TIMEOUT + 1.0, |c| probe(c, late));
        assert!(shows(&a).is_empty(), "slide 1 stays past its time");
        late = false;
        let a = show.step(0.5, |c| probe(c, late));
        assert_eq!(shows(&a), [(3, Corner::Left)]);
    }

    #[test]
    fn missing_and_slow_images_are_skipped() {
        let mut show = Slideshow::new(vec![1, 2, 3], [], Corner::Left);
        let a = show.step(0.0, |c| if *c == 1 { Load::Missing } else { Load::Ready });
        assert_eq!(shows(&a), [(2, Corner::Left)]);
        // Slide 3 never loads: after the timeout it is dropped.
        let mut probe = |_: &u32| Load::Pending;
        for _ in 0..19 {
            show.step(0.5, &mut probe);
        }
        assert_eq!(show.next.as_ref().map(|(c, _)| *c), Some(3));
        show.step(0.5, &mut probe);
        assert!(show.next.is_none(), "given up after {LOAD_TIMEOUT} s");
    }

    #[test]
    fn a_batch_is_asked_for_below_the_low_water_mark_leaving_shown_games_out() {
        let mut show = Slideshow::new(vec![1, 2, 3, 4, 5, 6], [10, 11], Corner::Left);
        let a = show.step(0.0, |_| Load::Ready);
        assert_eq!(fetched(&a), None, "four still waiting");
        show.batch(Some(vec![(12, 7)]));
        let mut asked = None;
        for _ in 0..200 {
            let a = show.step(0.5, |_| Load::Ready);
            if let Some(ids) = fetched(&a) {
                asked = Some(ids);
                break;
            }
        }
        assert_eq!(asked, Some(vec![10, 11, 12]));
        // One request at a time.
        assert_eq!(fetched(&show.step(0.5, |_| Load::Ready)), None);
        show.batch(Some(vec![(12, 7), (13, 8)]));
        assert_eq!(show.recent, [10, 11, 12, 13]);
    }

    #[test]
    fn failed_batches_back_off_and_an_empty_library_cycles() {
        let mut show: Slideshow<u32> = Slideshow::new(Vec::new(), [5], Corner::Left);
        assert!(fetched(&show.step(0.0, |_| Load::Ready)).is_some());
        show.batch(Some(Vec::new()));
        assert!(show.recent.is_empty(), "the shown list starts over");
        assert_eq!(
            fetched(&show.step(0.0, |_| Load::Ready)),
            Some(Vec::new()),
            "and asks again at once"
        );
        let mut waits = Vec::new();
        for _ in 0..6 {
            show.batch(None);
            let mut waited = 0.0;
            while fetched(&show.step(0.5, |_| Load::Ready)).is_none() {
                waited += 0.5;
            }
            waits.push(waited + 0.5);
        }
        assert_eq!(waits, [2.0, 4.0, 8.0, 16.0, 30.0, 30.0]);
        show.batch(Some(vec![(1, 1)]));
        assert!(
            (show.backoff - BACKOFF_FIRST).abs() < f32::EPSILON,
            "a good batch resets the wait"
        );
    }

    #[test]
    fn the_shown_list_is_capped() {
        let show: Slideshow<u32> = Slideshow::new(Vec::new(), 0..600, Corner::Left);
        assert_eq!(show.recent.len(), RECENT_CAP);
        assert_eq!(show.recent.front(), Some(&100));
    }
}
