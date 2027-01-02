// Zaparoo Frontend
// Copyright (c) 2026 Wizzo Pty Ltd and the Zaparoo Project contributors.
// SPDX-License-Identifier: LicenseRef-PolyForm-Noncommercial-1.0.0
//
// The in-process cover cache. Its load-bearing rules:
// - memory only, never disk: Core is the canonical store and the
//   frontend re-fetches after a cold start;
// - strict bytes cap with LRU eviction (MiSTer shares <512 MB with
//   Core, the wrapper, and the active core);
// - one fetch driver with at most `PARALLEL_FETCHES` `media.image` RPCs
//   in flight, so a page fill cannot flood Core;
// - the queue is most recent first and deduplicated: what the user is
//   looking at now is fetched before what scrolled past, and a browse
//   view can drop queued covers it no longer shows;
// - negative results memoized for the process lifetime.
//
// Images are stored decoded (RGBA8) because the LRU cap must account
// for what actually occupies RAM; `slint::Image` construction happens
// on the event loop thread at apply time.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use tokio::sync::mpsc::{unbounded_channel, UnboundedSender};
use tokio::sync::Notify;
use zaparoo_app::artwork_prefs::{self, ArtworkPrefs};
use zaparoo_app::covers::Fit;
use zaparoo_core::client::Client;
use zaparoo_core::collections::DeckImageParams;
use zaparoo_core::files_types::FilesImageParams;
use zaparoo_core::media_types::MediaImageParams;

/// Hard ceiling on the decoded bytes the cache holds. The prepared
/// backgrounds' own budget comes out of the same 128 MiB.
const CACHE_CAP_BYTES: usize = 128 * 1024 * 1024 - crate::background::CACHE_BYTES;
const NEGATIVE_CAP: usize = 4096;

/// Cache key: `media_id` when Core provided one, otherwise the canonical
/// `(system, path)` pair, with the requested bounding-box size baked in.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct MediaKey {
    pub media_id: Option<i64>,
    pub system: String,
    pub path: String,
    /// A multi-disc folder: Core is asked by `(system, path)` together
    /// with `media_id`, the disc the folder launches, and answers the
    /// folder's own art before that disc's.
    pub folder: bool,
    pub max_size: u32,
    /// The painted box the decoded image is resized to before it is
    /// cached; `max_size` stays the size Core is asked for.
    pub fit: Fit,
    /// Explicit carousel slot; None retains the browse artwork preference ladder.
    pub image_type: Option<String>,
    /// The folder's or system's preferred artwork (`zaparoo_app::artwork_prefs`),
    /// leading the ladder in place of the global setting. Part of the key,
    /// so a changed choice asks again for that folder's covers only.
    pub prefer: Option<String>,
}

/// The `system` of a key for deck art (`decks.image`) rather than a
/// game's. No system id starts with a control character.
const DECK_ART_SYSTEM: &str = "\u{1}deck";

/// The `system` of a key for an image `files.browse` listed
/// (`files.image`); its `path` is the root's id and the path under it,
/// split by a NUL, which neither holds.
const FILES_IMAGE_SYSTEM: &str = "\u{1}files";

impl MediaKey {
    /// A deck's cover, or a card item's art with `item_id`. `revision` is
    /// the deck's `updatedAt`, so a changed cover is a new key and the old
    /// one ages out of the cache.
    pub fn deck_art(
        deck_id: &str,
        item_id: Option<i64>,
        revision: i64,
        max_size: u32,
        fit: Fit,
    ) -> Self {
        let item = item_id.map_or_else(String::new, |id| id.to_string());
        Self {
            media_id: None,
            system: DECK_ART_SYSTEM.to_string(),
            path: format!("{deck_id}/{item}/{revision}"),
            max_size,
            fit,
            image_type: None,
            folder: false,
            prefer: None,
        }
    }

    /// The deck this key is the cover of; none for the art of an item in it.
    pub(crate) fn deck_cover_id(&self) -> Option<&str> {
        if self.system != DECK_ART_SYSTEM {
            return None;
        }
        let mut parts = self.path.splitn(3, '/');
        let deck_id = parts.next()?;
        parts.next()?.is_empty().then_some(deck_id)
    }

    /// The `decks.image` request a deck art key stands for.
    fn deck_art_params(&self) -> Option<DeckImageParams> {
        if self.system != DECK_ART_SYSTEM {
            return None;
        }
        let mut parts = self.path.splitn(3, '/');
        let deck_id = parts.next()?.to_string();
        let item_id = parts.next().and_then(|item| item.parse().ok());
        Some(DeckImageParams {
            deck_id,
            item_id,
            max_size: (self.max_size > 0).then_some(self.max_size),
            delivery: None,
        })
    }

    /// An image file `files.browse` listed, by its root's id and its path
    /// under that root: the deck cover picker's previews.
    pub fn files_image(root: &str, path: &str, max_size: u32, fit: Fit) -> Self {
        Self {
            media_id: None,
            system: FILES_IMAGE_SYSTEM.to_string(),
            path: format!("{root}\u{0}{path}"),
            max_size,
            fit,
            image_type: None,
            folder: false,
            prefer: None,
        }
    }

    /// An image `files.browse` listed, rather than a game's art.
    pub fn is_files_image(&self) -> bool {
        self.system == FILES_IMAGE_SYSTEM
    }

    /// The `files.image` request a files image key stands for.
    fn files_image_params(&self) -> Option<FilesImageParams> {
        if self.system != FILES_IMAGE_SYSTEM {
            return None;
        }
        let (root, path) = self.path.split_once('\u{0}')?;
        Some(FilesImageParams {
            root: root.to_string(),
            path: path.to_string(),
            max_size: (self.max_size > 0).then_some(self.max_size),
            delivery: None,
        })
    }

    pub fn color_preview(&self) -> Self {
        Self {
            max_size: zaparoo_app::covers::COLOR_PREVIEW_MAX_SIZE,
            fit: Fit::SOURCE,
            ..self.clone()
        }
    }
}

/// Decoded pixels stored directly as a Slint pixel buffer: it is
/// refcounted and Send, so the one unavoidable memcpy happens here on
/// the fetch-driver thread and every UI-side `Image` wrap is a cheap
/// refcount clone - patching a cover mid-animation costs no copy on
/// the render thread.
#[derive(Debug, Clone)]
pub struct DecodedImage {
    pub buffer: slint::SharedPixelBuffer<slint::Rgba8Pixel>,
}

impl DecodedImage {
    fn byte_size(&self) -> usize {
        self.buffer.width() as usize * self.buffer.height() as usize * 4
    }
}

#[derive(Debug)]
struct CachedImage {
    image: DecodedImage,
    average_color: Option<[u8; 3]>,
    /// Recency stamp: the cache's tick at the last read or insert.
    used: u64,
    /// The tick it was inserted at, which no other image has.
    id: u64,
    /// Set by `clear`: the image stays paintable, but Core is asked for
    /// it again the next time it is wanted.
    stale: bool,
    /// The thumbnail file Core named for this image, when it delivered one.
    local_path: Option<String>,
}

#[derive(Debug, Default)]
struct CacheInner {
    map: HashMap<MediaKey, CachedImage>,
    /// Advances on every read and insert; the entry with the lowest
    /// stamp is the least recently used.
    tick: u64,
    bytes: usize,
    negatives: HashSet<MediaKey>,
    negative_order: VecDeque<MediaKey>,
    /// Every key waiting in `pending` or in flight.
    queued: HashSet<MediaKey>,
    /// Keys waiting for a fetch slot, most recent first.
    pending: VecDeque<MediaKey>,
    /// The covers the browse view last asked for (`request_wanted`).
    /// Only these can be dropped from `pending` by its next request.
    wanted: HashSet<MediaKey>,
    /// Bumped by `clear`. A fetch that started under an older generation
    /// may carry art from before the run that cleared the cache, so its
    /// result is dropped and the key fetched again.
    generation: u64,
    /// Invalidates deferred disk seeds on either a data reset or memory trim.
    seed_epoch: u64,
}

impl CacheInner {
    fn stamp(&mut self) -> u64 {
        self.tick += 1;
        self.tick
    }

    /// Put `key` at the front of the queue. False when there is nothing
    /// to fetch: it is cached and current, known missing, or already in
    /// flight.
    fn push_front(&mut self, key: MediaKey) -> bool {
        if self.map.get(&key).is_some_and(|entry| !entry.stale) || self.negatives.contains(&key) {
            return false;
        }
        if self.queued.contains(&key) {
            // Waiting: move it up. In flight: nothing to do.
            let Some(at) = self.pending.iter().position(|k| *k == key) else {
                return false;
            };
            if at > 0 {
                if let Some(moved) = self.pending.remove(at) {
                    self.pending.push_front(moved);
                }
            }
            return true;
        }
        self.queued.insert(key.clone());
        self.pending.push_front(key);
        true
    }

    fn insert(&mut self, key: MediaKey, image: DecodedImage, local_path: Option<String>) {
        self.queued.remove(&key);
        let used = self.stamp();
        self.bytes += image.byte_size();
        let average_color = zaparoo_app::covers::average_cover_color(
            image.buffer.as_bytes(),
            image.buffer.width() as usize,
            image.buffer.height() as usize,
        );
        if let Some(replaced) = self.map.insert(
            key,
            CachedImage {
                image,
                average_color,
                used,
                id: used,
                stale: false,
                local_path,
            },
        ) {
            self.bytes -= replaced.image.byte_size();
        }
        self.evict_to_cap();
    }

    fn insert_negative(&mut self, key: MediaKey) {
        self.queued.remove(&key);
        // Art kept through a rescan that Core no longer has.
        if let Some(removed) = self.map.remove(&key) {
            self.bytes -= removed.image.byte_size();
        }
        if self.negatives.insert(key.clone()) {
            self.negative_order.push_back(key);
            while self.negative_order.len() > NEGATIVE_CAP {
                if let Some(old) = self.negative_order.pop_front() {
                    self.negatives.remove(&old);
                }
            }
        }
    }

    /// Evict least recently used images until the cap holds. The scan is
    /// linear, but only runs when an insert overflows the cap.
    fn evict_to_cap(&mut self) {
        while self.bytes > CACHE_CAP_BYTES {
            let Some(oldest) = self
                .map
                .iter()
                .min_by_key(|(_, entry)| entry.used)
                .map(|(key, _)| key.clone())
            else {
                break;
            };
            if let Some(evicted) = self.map.remove(&oldest) {
                self.bytes -= evicted.image.byte_size();
            }
        }
    }
}

#[derive(Debug)]
pub struct MediaCache {
    inner: Mutex<CacheInner>,
    /// Wakes the fetch driver when `pending` gains a key.
    wake: Notify,
    /// User-preferred artwork type ("Preferred artwork" setting):
    /// prepended to the request ladder when set. "auto"/empty keeps
    /// the default order.
    preferred_type: Mutex<String>,
    /// Preferred artwork per system and folder, from `frontend.toml`.
    artwork: Mutex<ArtworkPrefs>,
    /// The Hub tile's painted art box, packed width over height. Held
    /// here because the Hub and its cold-boot seeds both key covers by it.
    hub_fit: std::sync::atomic::AtomicU64,
}

fn lock_inner(inner: &Mutex<CacheInner>) -> MutexGuard<'_, CacheInner> {
    inner.lock().unwrap_or_else(PoisonError::into_inner)
}

impl MediaCache {
    /// Create the cache; `spawn_driver` then fetches what it queues.
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            inner: Mutex::new(CacheInner::default()),
            wake: Notify::new(),
            preferred_type: Mutex::new(String::new()),
            artwork: Mutex::new(ArtworkPrefs::default()),
            hub_fit: std::sync::atomic::AtomicU64::new(0),
        })
    }

    pub fn set_hub_fit(&self, fit: Fit) {
        let packed = (u64::from(fit.width) << 32) | u64::from(fit.height);
        self.hub_fit
            .store(packed, std::sync::atomic::Ordering::Relaxed);
    }

    pub fn hub_fit(&self) -> Fit {
        let packed = self.hub_fit.load(std::sync::atomic::Ordering::Relaxed);
        Fit {
            width: (packed >> 32) as u32,
            height: packed as u32,
            crisp: false,
        }
    }

    /// Set the preferred artwork type for new fetches. A caller changing
    /// it mid-session follows with `clear`, so cached covers of the old
    /// type are asked for again.
    pub fn set_preferred_image_type(&self, value: &str) {
        let mut preferred = self
            .preferred_type
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        *preferred = value.to_string();
    }

    pub(crate) fn preferred_image_type(&self) -> String {
        self.preferred_type
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    pub fn set_artwork_prefs(&self, prefs: ArtworkPrefs) {
        *self.artwork.lock().unwrap_or_else(PoisonError::into_inner) = prefs;
    }

    /// A copy of every folder and system choice, for the picker to edit.
    pub(crate) fn artwork_prefs(&self) -> ArtworkPrefs {
        self.artwork
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// The folder or system choice for a game or folder: the `prefer` of
    /// its cover key. `relative` is Core's launcher-relative path; empty
    /// falls back to the system's choice.
    pub fn artwork_for(&self, system: &str, relative: &str) -> Option<String> {
        self.artwork
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .resolve(system, relative)
            .map(ToString::to_string)
    }

    /// The type a cover keyed with `prefer` leads with.
    pub(crate) fn effective_image_type(&self, prefer: Option<&str>) -> String {
        prefer.map_or_else(|| self.preferred_image_type(), ToString::to_string)
    }

    /// Cached image for `key`, touching LRU recency.
    pub fn get(&self, key: &MediaKey) -> Option<DecodedImage> {
        self.get_with_id(key).map(|(_, image)| image)
    }

    /// The same with an id that changes when the key gets another image.
    pub(crate) fn get_with_id(&self, key: &MediaKey) -> Option<(u64, DecodedImage)> {
        let mut inner = lock_inner(&self.inner);
        let stamp = inner.stamp();
        let entry = inner.map.get_mut(key)?;
        entry.used = stamp;
        Some((entry.id, entry.image.clone()))
    }

    /// The average is prepared once with cache insertion, never while painting.
    /// It shares the image's LRU lifetime and memory-pressure invalidation.
    pub fn average_color(&self, key: &MediaKey) -> Option<[u8; 3]> {
        let mut inner = lock_inner(&self.inner);
        let stamp = inner.stamp();
        let entry = inner.map.get_mut(key)?;
        entry.used = stamp;
        entry.average_color
    }

    /// Core answered "no image" for this key earlier in the process.
    pub fn is_negative(&self, key: &MediaKey) -> bool {
        lock_inner(&self.inner).negatives.contains(key)
    }

    /// Queue a fetch ahead of everything already waiting, unless the key
    /// is cached, memoized-negative, or in flight. A key that is already
    /// waiting moves to the front.
    pub fn enqueue(&self, key: MediaKey) {
        let queued = lock_inner(&self.inner).push_front(key);
        if queued {
            self.wake.notify_one();
        }
    }

    /// The browse view's covers, in priority order. They go to the front
    /// of the queue in that order, and whatever its previous request
    /// queued that is not in this one is dropped before it is fetched:
    /// covers that scrolled past are not worth a round trip. Keys queued
    /// through `enqueue` alone are never dropped here.
    pub fn request_wanted(&self, keys: Vec<MediaKey>) {
        let queued = {
            let mut inner = lock_inner(&self.inner);
            let wanted: HashSet<MediaKey> = keys.iter().cloned().collect();
            let stale: HashSet<MediaKey> = inner.wanted.difference(&wanted).cloned().collect();
            if !stale.is_empty() {
                let CacheInner {
                    pending, queued, ..
                } = &mut *inner;
                pending.retain(|key| {
                    let keep = !stale.contains(key);
                    if !keep {
                        queued.remove(key);
                    }
                    keep
                });
            }
            inner.wanted = wanted;
            let mut any = false;
            for key in keys.into_iter().rev() {
                any |= inner.push_front(key);
            }
            any
        };
        if queued {
            self.wake.notify_one();
        }
    }

    /// The next key to fetch, waiting until there is one.
    async fn next_pending(&self) -> MediaKey {
        loop {
            let woken = self.wake.notified();
            let next = {
                let mut inner = lock_inner(&self.inner);
                // A full cover must not overtake its tiny color preview when
                // several fetch slots are free. Other ready work can proceed.
                let ready = inner.pending.iter().position(|key| {
                    key.image_type.is_some()
                        || key.max_size <= zaparoo_app::covers::COLOR_PREVIEW_MAX_SIZE
                        || !inner.queued.contains(&key.color_preview())
                });
                ready.and_then(|index| inner.pending.remove(index))
            };
            if let Some(key) = next {
                return key;
            }
            woken.await;
        }
    }

    /// True when the key already has an image in memory.
    pub fn is_cached(&self, key: &MediaKey) -> bool {
        lock_inner(&self.inner).map.contains_key(key)
    }

    /// True when the key has an image in memory that `clear` has not since
    /// marked out of date.
    fn is_current(&self, key: &MediaKey) -> bool {
        lock_inner(&self.inner)
            .map
            .get(key)
            .is_some_and(|entry| !entry.stale)
    }

    /// The browse view's current covers that Core delivered as files, the
    /// most recently painted first, with the file each one came from.
    pub(crate) fn wanted_local_paths(&self, limit: usize) -> Vec<(MediaKey, String)> {
        let inner = lock_inner(&self.inner);
        let mut found: Vec<(u64, &MediaKey, &String)> = inner
            .wanted
            .iter()
            .filter(|key| key.image_type.is_none())
            .filter_map(|key| {
                let entry = inner.map.get(key)?;
                // A stale file may be the old preferred type's, or art
                // an index has since replaced.
                if entry.stale {
                    return None;
                }
                Some((entry.used, key, entry.local_path.as_ref()?))
            })
            .collect();
        found.sort_unstable_by_key(|entry| std::cmp::Reverse(entry.0));
        found
            .into_iter()
            .take(limit)
            .map(|(_, key, path)| (key.clone(), path.clone()))
            .collect()
    }

    /// Put an in-flight request back on the queue, behind the dormancy
    /// gate or a reconnect. Its queued identity remains set, so no
    /// duplicate can join it while it waits; it waits behind newer work.
    fn requeue(&self, key: MediaKey) {
        lock_inner(&self.inner).pending.push_back(key);
        self.wake.notify_one();
    }

    /// A request ended without a result to store; its key may queue again.
    fn forget_queued(&self, key: &MediaKey) {
        lock_inner(&self.inner).queued.remove(key);
        self.wake.notify_one();
    }

    /// Release decoded image storage before `MiSTer` hands RAM to a
    /// launched core. Negative results and queued identities remain so
    /// a frontend that survives the handoff can continue cleanly.
    pub fn clear_decoded(&self) {
        let mut inner = lock_inner(&self.inner);
        inner.map.clear();
        inner.bytes = 0;
        inner.seed_epoch = inner.seed_epoch.wrapping_add(1);
    }

    /// Stop trusting every image and every "no image" answer. An index or
    /// a metadata import can add, replace or remove art for any game, and
    /// a remembered answer would otherwise hold for the whole session.
    /// Images stay paintable until Core answers again, so a tile whose art
    /// did not change never goes back to its placeholder. Queued requests
    /// stay queued; one already in flight is fetched again when it lands
    /// (see `store_fetched`).
    pub fn clear(&self) {
        let mut inner = lock_inner(&self.inner);
        for entry in inner.map.values_mut() {
            entry.stale = true;
        }
        inner.negatives.clear();
        inner.negative_order.clear();
        inner.generation = inner.generation.wrapping_add(1);
        inner.seed_epoch = inner.seed_epoch.wrapping_add(1);
    }

    /// Ask again for the games that had no image, and keep the ones that had
    /// one. For a run still bringing art in, where `clear` would fetch
    /// everything on screen again each time.
    pub fn forget_missing(&self) {
        let mut inner = lock_inner(&self.inner);
        inner.negatives.clear();
        inner.negative_order.clear();
        inner.generation = inner.generation.wrapping_add(1);
    }

    fn generation(&self) -> u64 {
        lock_inner(&self.inner).generation
    }

    /// Store what a fetch that began under `generation` found: an image,
    /// or `None` for no image. When `clear` ran since, the answer may
    /// predate it, so it is dropped and the still-queued key goes back on
    /// the queue. Returns whether the result was stored.
    fn store_fetched(
        &self,
        key: MediaKey,
        generation: u64,
        image: Option<DecodedImage>,
        local_path: Option<String>,
    ) -> bool {
        {
            let mut inner = lock_inner(&self.inner);
            if inner.generation == generation {
                match image {
                    Some(image) => inner.insert(key, image, local_path),
                    None => inner.insert_negative(key),
                }
                self.wake.notify_one();
                return true;
            }
        }
        self.requeue(key);
        false
    }

    #[cfg(test)]
    pub fn seed(&self, key: MediaKey, image: DecodedImage) {
        self.insert(key, image);
    }

    #[cfg(test)]
    pub(crate) fn seed_with_path(&self, key: MediaKey, image: DecodedImage, local_path: &str) {
        lock_inner(&self.inner).insert(key, image, Some(local_path.to_string()));
    }

    pub(crate) fn seed_epoch(&self) -> u64 {
        lock_inner(&self.inner).seed_epoch
    }

    /// Disk seeding must not overwrite newer Core results or repopulate art
    /// after a memory trim/rescan canceled its generation.
    pub(crate) fn seed_current(
        &self,
        key: MediaKey,
        image: DecodedImage,
        local_path: &str,
        epoch: u64,
    ) -> bool {
        let mut inner = lock_inner(&self.inner);
        if inner.seed_epoch != epoch
            || inner.map.contains_key(&key)
            || inner.negatives.contains(&key)
        {
            return false;
        }
        inner.insert(key, image, Some(local_path.to_string()));
        true
    }

    #[cfg(test)]
    fn insert(&self, key: MediaKey, image: DecodedImage) {
        lock_inner(&self.inner).insert(key, image, None);
        self.wake.notify_one();
    }

    /// Every request so far was answered.
    #[cfg(all(test, feature = "mister"))]
    pub(crate) fn settle_pending(&self) {
        let mut inner = lock_inner(&self.inner);
        inner.pending.clear();
        inner.queued.clear();
    }

    #[cfg(test)]
    pub(crate) fn pending_keys(&self) -> Vec<MediaKey> {
        lock_inner(&self.inner).pending.iter().cloned().collect()
    }

    #[cfg(test)]
    pub(crate) fn insert_negative(&self, key: MediaKey) {
        lock_inner(&self.inner).insert_negative(key);
    }
}

/// Latched once a Core that does not know the delivery field rejects
/// it: the session stops asking rather than paying a failed round trip
/// per cover.
static LOCAL_PATH_DISABLED: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);
/// Whether Core runs on this machine, so the paths it names are ours to
/// open. Updated when the host replaces the active transport.
static CORE_IS_LOCAL: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static READS_CORE_FILES: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Record the runtime facts the local-path fast path depends on:
/// whether this frontend can open files Core names, and whether Core is
/// local.
pub fn configure_local_path(reads_core_files: bool, is_local: bool) {
    use std::sync::atomic::Ordering;
    READS_CORE_FILES.store(reads_core_files, Ordering::Release);
    CORE_IS_LOCAL.store(is_local, Ordering::Release);
}

/// Whether a request for `max_size` may ask Core for a path.
pub fn should_request_local_path(max_size: u32) -> bool {
    use std::sync::atomic::Ordering;
    zaparoo_app::covers::local_path_request_allowed(
        max_size,
        READS_CORE_FILES.load(Ordering::Acquire),
        CORE_IS_LOCAL.load(Ordering::Acquire),
        LOCAL_PATH_DISABLED.load(Ordering::Acquire),
    )
}

/// Read a thumbnail Core named, with the byte cap that keeps a
/// mis-sized file from taking the machine down with it.
pub fn read_local_image_file(path: &str, max_bytes: usize) -> Result<Vec<u8>, String> {
    use std::io::Read as _;

    let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let metadata = file.metadata().map_err(|e| e.to_string())?;
    if !metadata.is_file() {
        return Err("thumbnail path is not a regular file".to_string());
    }
    let length = usize::try_from(metadata.len())
        .map_err(|_| "thumbnail file size does not fit memory limits".to_string())?;
    if length == 0 {
        return Err("thumbnail file was empty".to_string());
    }
    if length > max_bytes {
        return Err(format!(
            "thumbnail file exceeds {max_bytes}-byte read limit"
        ));
    }
    let mut bytes = Vec::with_capacity(length);
    file.take(max_bytes.saturating_add(1) as u64)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.is_empty() {
        return Err("thumbnail file was empty".to_string());
    }
    if bytes.len() > max_bytes {
        return Err(format!(
            "thumbnail file exceeds {max_bytes}-byte read limit"
        ));
    }
    Ok(bytes)
}

/// Decode bytes Core delivered as a file into the cache's image form.
fn decode_bytes(bytes: &[u8], fit: Fit, capture: bool) -> Option<DecodedImage> {
    let decoded = image::load_from_memory(bytes).ok()?;
    Some(fitted(decoded, fit, capture))
}

/// Resize a decoded cover to its painted box and take the cache's image
/// form. The software renderer samples bitmaps nearest-neighbor, so the
/// filtering has to happen here, off the event loop. Art that already
/// fits is left alone, except a `capture` (a screenshot or title screen)
/// on a surface that enlarges them: it is grown by a whole multiple with
/// hard edges and only the remainder is smoothed, so its pixels stay
/// sharp and even at any box.
pub fn fitted(decoded: image::DynamicImage, fit: Fit, capture: bool) -> DecodedImage {
    use image::imageops::FilterType;
    let (source_width, source_height) = (decoded.width(), decoded.height());
    let enlarged = if capture {
        fit.enlarged(source_width, source_height)
    } else {
        None
    };
    let shrunk = |from: &image::RgbaImage, width: u32, height: u32| {
        let (w, h) = from.dimensions();
        let px = crate::showcase::art::resize_rgba(from, w, h, width, height);
        image::RgbaImage::from_raw(width, height, px).unwrap_or_default()
    };
    let rgba = if let Some((width, height)) = fit.size_for(source_width, source_height) {
        shrunk(&decoded.into_rgba8(), width, height)
    } else if let Some(plan) = enlarged {
        let whole = image::imageops::resize(
            &decoded.into_rgba8(),
            source_width * plan.factor,
            source_height * plan.factor,
            FilterType::Nearest,
        );
        if whole.dimensions() == (plan.width, plan.height) {
            whole
        } else {
            shrunk(&whole, plan.width, plan.height)
        }
    } else {
        decoded.into_rgba8()
    };
    let (width, height) = rgba.dimensions();
    DecodedImage {
        buffer: slint::SharedPixelBuffer::<slint::Rgba8Pixel>::clone_from_slice(
            &rgba, width, height,
        ),
    }
}

/// Build one Core request. A game is asked for by its media id alone, a
/// multi-disc folder by its path and its launch disc together, anything
/// else by path. Artwork preference leads the fallback ladder unless a
/// carousel slot names one type.
fn request_params(cache: &MediaCache, key: &MediaKey) -> MediaImageParams {
    let image_types = match &key.image_type {
        Some(kind) => vec![kind.clone()],
        None => artwork_prefs::ladder(&cache.effective_image_type(key.prefer.as_deref())),
    };
    let delivery = should_request_local_path(key.max_size)
        .then(|| zaparoo_core::media_types::MEDIA_IMAGE_DELIVERY_LOCAL_PATH.to_string());
    if key.media_id.is_some() && !key.folder {
        MediaImageParams {
            media_id: key.media_id,
            system: String::new(),
            path: String::new(),
            image_types,
            max_size: (key.max_size > 0).then_some(key.max_size),
            delivery,
        }
    } else {
        MediaImageParams {
            media_id: key.media_id.filter(|_| key.folder),
            system: key.system.clone(),
            path: key.path.clone(),
            image_types,
            max_size: (key.max_size > 0).then_some(key.max_size),
            delivery,
        }
    }
}

/// Requests allowed in flight at once. Core serves them concurrently, so a
/// page of tiles fills in about this many times faster than one at a time,
/// while a long list still cannot flood the connection.
const PARALLEL_FETCHES: usize = 4;

/// Spawn the fetch driver. `on_settled` runs on a driver task for every
/// key that got an image or a remembered "no image"; it is expected to
/// marshal onto the UI event loop itself (see `Landings`).
pub fn spawn_driver(
    cache: Arc<MediaCache>,
    client: Arc<Client>,
    handle: &tokio::runtime::Handle,
    dormant: tokio::sync::watch::Receiver<bool>,
    on_settled: impl Fn(MediaKey) + Send + 'static,
) {
    // Fetches finish in any order; one task hands them to `on_settled`,
    // so the callback keeps its single caller.
    let (done_tx, mut done_rx) = unbounded_channel::<MediaKey>();
    handle.spawn(async move {
        while let Some(key) = done_rx.recv().await {
            on_settled(key);
        }
    });
    let permits = Arc::new(tokio::sync::Semaphore::new(PARALLEL_FETCHES));
    let spawner = handle.clone();
    handle.spawn(async move {
        loop {
            // Take the slot first, then the key: the queue's order is
            // decided when a fetch can actually start, so anything queued
            // while every slot was busy still goes first.
            let Ok(permit) = permits.clone().acquire_owned().await else {
                return;
            };
            let key = cache.next_pending().await;
            let cache = cache.clone();
            let client = client.clone();
            let dormant = dormant.clone();
            let done = done_tx.clone();
            spawner.spawn(async move {
                let _permit = permit;
                fetch_one(&cache, &client, key, dormant, &done).await;
            });
        }
    });
}

/// Keys settled on the driver side and not yet delivered to the UI. The
/// first key of a batch schedules one delivery; keys that settle before
/// it runs join that same delivery, so a page of covers landing together
/// repaints once, not once per cover.
#[derive(Debug, Default)]
pub struct Landings {
    inner: Mutex<(Vec<MediaKey>, bool)>,
}

impl Landings {
    /// Record a settled key. True when the caller must schedule the
    /// delivery that will `take` it.
    pub fn push(&self, key: MediaKey) -> bool {
        let mut inner = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        if !inner.0.contains(&key) {
            inner.0.push(key);
        }
        !std::mem::replace(&mut inner.1, true)
    }

    /// Everything settled since the last delivery; the next key schedules
    /// a new one.
    pub fn take(&self) -> Vec<MediaKey> {
        let mut inner = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        inner.1 = false;
        std::mem::take(&mut inner.0)
    }
}

/// One cover request, from the dormancy gate to a decoded image or a
/// remembered "no image".
#[allow(
    clippy::too_many_lines,
    reason = "one request from start to finish, and each step drops out early"
)]
async fn fetch_one(
    cache: &Arc<MediaCache>,
    client: &Client,
    key: MediaKey,
    mut dormant: tokio::sync::watch::Receiver<bool>,
    done: &UnboundedSender<MediaKey>,
) {
    // Preserve queued work while a local game owns the screen.
    // One RPC already in flight may finish; the next one waits.
    while *dormant.borrow_and_update() {
        if dormant.changed().await.is_err() {
            return;
        }
    }
    // A key can be enqueued, then satisfied by a seed before we get to
    // it. Art `clear` marked out of date is still to be fetched.
    if cache.is_current(&key) {
        cache.forget_queued(&key);
        return;
    }
    // When this frontend can open Core's files (a colocated MiSTer, or an
    // embedding host running Core as the same app), request the path
    // instead of making Core base64 a local file.
    let params = request_params(cache, &key);
    let generation = cache.generation();
    let asked_for_path = params.delivery.is_some();
    let deck_art = key.deck_art_params();
    let files_image = key.files_image_params();
    let ask = |delivery: Option<String>| {
        let params = MediaImageParams {
            delivery: delivery.clone(),
            ..params.clone()
        };
        let deck_art = deck_art.clone().map(|deck| DeckImageParams {
            delivery: delivery.clone(),
            ..deck
        });
        let files_image = files_image
            .clone()
            .map(|file| FilesImageParams { delivery, ..file });
        async move {
            match (deck_art, files_image) {
                (Some(deck), _) => client.deck_image(deck).await,
                (None, Some(file)) => client.files_image(file).await,
                (None, None) => client.media_image(params).await,
            }
        }
    };
    let mut outcome = ask(params.delivery.clone()).await;
    if let Err(e) = &outcome {
        if asked_for_path && zaparoo_app::covers::is_unsupported_delivery_error(&e.message) {
            // This Core predates the delivery field; stop
            // asking for the rest of the session and retry the
            // ordinary way.
            LOCAL_PATH_DISABLED.store(true, std::sync::atomic::Ordering::Release);
            tracing::info!("core does not support localPath delivery; using inline images");
            outcome = ask(None).await;
        }
    }
    match outcome {
        Ok(result) => {
            // Finish the asynchronous read and decode before taking the
            // dormancy guard.
            let local_bytes =
                if result.delivery == zaparoo_core::media_types::MEDIA_IMAGE_DELIVERY_LOCAL_PATH {
                    match result.local_path.as_deref().filter(|p| !p.is_empty()) {
                        Some(path) => read_local(path.to_string()).await,
                        None => None,
                    }
                } else {
                    None
                };
            // A carousel slot names its type; anywhere else Core picked
            // one from the ladder and says which.
            let capture = zaparoo_app::covers::is_capture_type(
                key.image_type.as_deref().unwrap_or(&result.type_tag),
            );
            let local =
                result.delivery == zaparoo_core::media_types::MEDIA_IMAGE_DELIVERY_LOCAL_PATH;
            if *dormant.borrow() {
                cache.requeue(key);
                return;
            }
            let read = local_bytes.is_some();
            let (data, fit) = (result.data, key.fit);
            let image = off_the_side(move || {
                if local {
                    local_bytes
                        .as_deref()
                        .and_then(|bytes| decode_bytes(bytes, fit, capture))
                } else {
                    decode(&data, fit, capture)
                }
            })
            .await;
            // Holding the watch read guard makes this result atomic
            // with set_dormant's send_replace. Either this finishes
            // first and clear_decoded removes it, or dormancy wins and
            // the request goes back through the gate.
            let dormant_guard = dormant.borrow_and_update();
            if *dormant_guard {
                drop(dormant_guard);
                cache.requeue(key);
                return;
            }
            let local_path = result.local_path.filter(|path| !path.is_empty() && read);
            if cache.store_fetched(key.clone(), generation, image, local_path) {
                let _ = done.send(key);
            }
        }
        Err(e) => {
            // Scoped so the read guard is not held across the
            // reconnect wait below.
            let is_dormant = *dormant.borrow_and_update();
            if is_dormant {
                cache.requeue(key);
                return;
            }
            // No link is not Core saying there is no image: a
            // tile asked for before Core was reachable (every Hub
            // tile on a cold Android start) would stay blank for
            // the whole session. Ask again once Core is connected.
            if e.is_transport() {
                tracing::debug!(path = %key.path, "media.image waits for Core: {}", e.message);
                wait_until_connected(client).await;
                cache.requeue(key);
                return;
            }
            tracing::debug!(path = %key.path, "media.image failed: {}", e.message);
            if cache.store_fetched(key.clone(), generation, None, None) {
                let _ = done.send(key);
            }
        }
    }
}

/// Runs a decode on threads of its own, behind everything that keeps the
/// screen moving and Core answering: a page of covers is up to a second of
/// work on the `MiSTer`, and the runtime's threads share a core with the one
/// that draws.
async fn off_the_side(
    work: impl FnOnce() -> Option<DecodedImage> + Send + 'static,
) -> Option<DecodedImage> {
    type Job = Box<dyn FnOnce() + Send>;
    /// One for each of the `MiSTer`'s cores, or for each request in flight.
    const THREADS: usize = if cfg!(feature = "mister") {
        2
    } else {
        PARALLEL_FETCHES
    };
    static JOBS: std::sync::OnceLock<std::sync::mpsc::Sender<Job>> = std::sync::OnceLock::new();
    let jobs = JOBS.get_or_init(|| {
        let (sender, jobs) = std::sync::mpsc::channel::<Job>();
        let jobs = Arc::new(Mutex::new(jobs));
        for _ in 0..THREADS {
            let jobs = jobs.clone();
            let spawned = std::thread::Builder::new()
                .name("covers".into())
                .spawn(move || {
                    crate::cpu::spare_time();
                    loop {
                        let job = {
                            let jobs = jobs.lock().unwrap_or_else(PoisonError::into_inner);
                            jobs.recv()
                        };
                        let Ok(job) = job else { return };
                        // One bad image must not take the thread with it.
                        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(job));
                    }
                });
            if let Err(error) = spawned {
                tracing::warn!(%error, "cover thread did not start");
            }
        }
        sender
    });
    let (done, image) = tokio::sync::oneshot::channel();
    let job: Job = Box::new(move || {
        let _ = done.send(work());
    });
    if let Err(std::sync::mpsc::SendError(job)) = jobs.send(job) {
        // No thread could be started: decode here rather than lose the cover.
        job();
    }
    image.await.ok().flatten()
}

/// Resolve once the client has a live link. A session that just ended can
/// still read as connected for a moment, so a short pause keeps a request
/// that failed on it from spinning.
async fn wait_until_connected(client: &Client) {
    let mut state = client.connection.subscribe();
    let _ = state
        .wait_for(|s| *s == zaparoo_core::client::ConnectionState::Connected)
        .await;
    tokio::time::sleep(std::time::Duration::from_millis(250)).await;
}

/// Read a Core-named thumbnail off the event loop.
async fn read_local(path: String) -> Option<Vec<u8>> {
    let read = tokio::task::spawn_blocking(move || {
        read_local_image_file(&path, zaparoo_app::covers::MAX_LOCAL_IMAGE_BYTES)
    })
    .await;
    match read {
        Ok(Ok(bytes)) => Some(bytes),
        Ok(Err(e)) => {
            tracing::debug!("local thumbnail read failed: {e}");
            None
        }
        Err(e) => {
            tracing::debug!("local thumbnail read task failed: {e}");
            None
        }
    }
}

/// A cover Core sent inline outside the cache's own requests (the music
/// player's `media.active.image`), fitted to its painted box.
pub(crate) fn decode_inline(data_b64: &str, fit: Fit) -> Option<DecodedImage> {
    decode(data_b64, fit, false)
}

/// Base64 payload -> decoded RGBA8. Returns None for empty payloads
/// or undecodable data (both memoized as negatives by the caller).
fn decode(data_b64: &str, fit: Fit, capture: bool) -> Option<DecodedImage> {
    use base64::Engine as _;
    if data_b64.is_empty() {
        return None;
    }
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(data_b64)
        .ok()?;
    let decoded = image::load_from_memory(&bytes).ok()?;
    Some(fitted(decoded, fit, capture))
}

#[cfg(test)]
#[allow(clippy::expect_used, reason = "test fixtures fail fast")]
mod tests {
    use super::*;

    fn key(id: i64) -> MediaKey {
        MediaKey {
            media_id: Some(id),
            system: String::new(),
            path: format!("/g/{id}"),
            max_size: 256,
            fit: Fit::SOURCE,
            folder: false,
            image_type: None,
            prefer: None,
        }
    }

    #[test]
    fn a_folder_choice_leads_the_ladder_and_a_carousel_slot_still_wins() {
        let cache = MediaCache::new();
        cache.set_preferred_image_type("boxart");
        let plain = key(1);
        assert_eq!(request_params(&cache, &plain).image_types[0], "boxart");
        let chosen = MediaKey {
            prefer: Some("titleshot".into()),
            ..plain.clone()
        };
        assert_ne!(plain, chosen, "a changed choice is a new key");
        let types = request_params(&cache, &chosen).image_types;
        assert_eq!(types[0], "titleshot");
        assert!(
            types.iter().any(|t| t == "boxart"),
            "the ladder still falls back"
        );
        let slot = MediaKey {
            image_type: Some("map".into()),
            ..chosen
        };
        assert_eq!(
            request_params(&cache, &slot).image_types,
            vec!["map".to_string()]
        );
    }

    #[test]
    fn artwork_for_resolves_folder_then_system() {
        let cache = MediaCache::new();
        cache.set_artwork_prefs(ArtworkPrefs::from_entries([
            ("Arcade", "screenshot"),
            ("Arcade/_Arcade/_Organized", "titleshot"),
        ]));
        assert_eq!(
            cache
                .artwork_for("Arcade", "_Arcade/_Organized/_A/pacman.mra")
                .as_deref(),
            Some("titleshot")
        );
        assert_eq!(
            cache.artwork_for("Arcade", "").as_deref(),
            Some("screenshot")
        );
        assert_eq!(cache.artwork_for("NES", "NES/Game.nes"), None);
    }

    #[tokio::test]
    async fn full_art_waits_for_its_preview_without_blocking_other_ready_work() {
        use std::future::Future;
        use std::task::{Context, Poll, Waker};
        let cache = MediaCache::new();
        let full = key(1);
        let preview = full.color_preview();
        let other = key(2);
        cache.request_wanted(vec![preview.clone(), full.clone(), other.clone()]);
        assert_eq!(
            cache.pending_keys(),
            [preview.clone(), full.clone(), other.clone()]
        );
        assert_eq!(cache.next_pending().await, preview);
        assert_eq!(cache.next_pending().await, other);
        let mut next = std::pin::pin!(cache.next_pending());
        let mut context = Context::from_waker(Waker::noop());
        assert!(matches!(next.as_mut().poll(&mut context), Poll::Pending));
        // A failed preview must release the dependency too: the full art can
        // still succeed, and no synthetic color is stored for the failure.
        assert!(cache.store_fetched(preview.clone(), cache.generation(), None, None));
        assert!(matches!(next.as_mut().poll(&mut context), Poll::Ready(key) if key == full));
        assert_eq!(cache.average_color(&preview), None);
    }

    #[tokio::test]
    async fn preview_colors_share_image_invalidation_and_stale_fetch_rules() {
        let cache = MediaCache::new();
        let full = key(1);
        let preview = full.color_preview();
        let image = || DecodedImage {
            buffer: slint::SharedPixelBuffer::clone_from_slice(&[20_u8, 60, 100, 255], 1, 1),
        };
        cache.request_wanted(vec![preview.clone(), full.clone()]);
        assert_eq!(cache.next_pending().await, preview);
        let generation = cache.generation();
        cache.clear();
        assert!(!cache.store_fetched(preview.clone(), generation, Some(image()), None));
        assert_eq!(cache.average_color(&preview), None);
        assert_eq!(
            cache.next_pending().await,
            preview,
            "stale preview retries before full cover"
        );
        assert!(cache.store_fetched(preview.clone(), cache.generation(), Some(image()), None));
        assert_eq!(cache.average_color(&preview), Some([20, 60, 100]));
        assert_eq!(cache.next_pending().await, full);
        cache.clear_decoded();
        assert_eq!(cache.average_color(&preview), None);
    }

    #[test]
    fn carousel_types_do_not_alias_each_other_or_browse_art() {
        let cache = MediaCache::new();
        let browse = key(1);
        let boxart = MediaKey {
            image_type: Some("boxart".into()),
            ..browse.clone()
        };
        let screenshot = MediaKey {
            image_type: Some("screenshot".into()),
            ..browse.clone()
        };
        cache.seed(boxart.clone(), img(16));
        assert!(cache.get(&boxart).is_some());
        assert!(cache.get(&browse).is_none());
        assert!(cache.get(&screenshot).is_none());
        cache.insert_negative(screenshot.clone());
        assert!(cache.is_negative(&screenshot));
        assert!(!cache.is_negative(&boxart));
        assert!(!cache.is_negative(&browse));
    }

    #[test]
    fn a_decoded_cover_is_resized_to_its_painted_box() {
        let source = || image::DynamicImage::new_rgba8(256, 512);
        let fit = fitted(source(), Fit::new(100, 120), false);
        assert_eq!((fit.buffer.width(), fit.buffer.height()), (60, 120));
        // Smaller art and a missing box both keep the decoded size.
        let small = fitted(
            image::DynamicImage::new_rgba8(40, 60),
            Fit::new(100, 120),
            false,
        );
        assert_eq!((small.buffer.width(), small.buffer.height()), (40, 60));
        let unboxed = fitted(source(), Fit::SOURCE, false);
        assert_eq!(
            (unboxed.buffer.width(), unboxed.buffer.height()),
            (256, 512)
        );
    }

    #[test]
    fn a_small_capture_fills_a_crisp_box_with_its_pixels_kept_sharp() {
        let size = |image: &DecodedImage| (image.buffer.width(), image.buffer.height());
        // One white pixel on black, so a smoothed enlargement would show
        // as grays inside the pixel.
        let capture = || {
            let mut source = image::RgbaImage::from_pixel(4, 4, image::Rgba([0, 0, 0, 255]));
            source.put_pixel(1, 1, image::Rgba([255, 255, 255, 255]));
            image::DynamicImage::ImageRgba8(source)
        };
        let crisp = Fit::new(8, 8).crisp();
        let doubled = fitted(capture(), crisp, true);
        assert_eq!(size(&doubled), (8, 8));
        let pixels = doubled.buffer.as_slice();
        for (x, y) in [(2, 2), (3, 2), (2, 3), (3, 3)] {
            assert_eq!(pixels[y * 8 + x].r, 255, "({x}, {y}) is the white pixel");
        }
        assert_eq!(pixels[8 + 1].r, 0);
        assert_eq!(pixels[4 * 8 + 4].r, 0);
        // A remainder is smoothed onto the whole multiple.
        assert_eq!(
            size(&fitted(capture(), Fit::new(10, 10).crisp(), true)),
            (10, 10)
        );
        // Box art on the same surface, and a capture on a tile, keep the
        // decoded size.
        assert_eq!(size(&fitted(capture(), crisp, false)), (4, 4));
        assert_eq!(size(&fitted(capture(), Fit::new(8, 8), true)), (4, 4));
        // A capture larger than its box shrinks like any cover.
        assert_eq!(
            size(&fitted(capture(), Fit::new(2, 2).crisp(), true)),
            (2, 2)
        );
    }

    #[test]
    fn the_hub_fit_round_trips() {
        let cache = MediaCache::new();
        assert_eq!(cache.hub_fit(), Fit::SOURCE);
        cache.set_hub_fit(Fit::new(135, 181));
        assert_eq!(cache.hub_fit(), Fit::new(135, 181));
    }

    fn img(bytes: usize) -> DecodedImage {
        let px = (bytes / 4).max(1) as u32;
        DecodedImage {
            buffer: slint::SharedPixelBuffer::<slint::Rgba8Pixel>::new(px, 1),
        }
    }

    #[test]
    fn lru_evicts_oldest_when_over_cap() {
        let cache = MediaCache::new();
        // Three entries of ~half the cap: inserting the third must
        // evict the first (oldest).
        let half = CACHE_CAP_BYTES / 2;
        cache.insert(key(1), img(half));
        cache.insert(key(2), img(half));
        cache.insert(key(3), img(half));
        assert!(cache.get(&key(1)).is_none());
        assert!(cache.get(&key(2)).is_some());
        assert!(cache.get(&key(3)).is_some());
    }

    #[test]
    fn read_recency_protects_from_eviction() {
        let cache = MediaCache::new();
        let half = CACHE_CAP_BYTES / 2;
        cache.insert(key(1), img(half));
        cache.insert(key(2), img(half));
        // Touch 1 so 2 becomes the LRU victim.
        assert!(cache.get(&key(1)).is_some());
        cache.insert(key(3), img(half));
        assert!(cache.get(&key(1)).is_some());
        assert!(cache.get(&key(2)).is_none());
    }

    #[test]
    fn clear_decoded_releases_images_but_keeps_negative_memo() {
        let cache = MediaCache::new();
        cache.seed(key(1), img(64));
        cache.insert_negative(key(2));

        cache.clear_decoded();

        assert!(!cache.is_cached(&key(1)));
        assert!(cache.is_negative(&key(2)));
        let inner = lock_inner(&cache.inner);
        assert!(inner.map.is_empty());
        assert_eq!(inner.bytes, 0);
    }

    fn pending(cache: &MediaCache) -> Vec<i64> {
        lock_inner(&cache.inner)
            .pending
            .iter()
            .filter_map(|k| k.media_id)
            .collect()
    }

    fn pop(cache: &MediaCache) -> Option<MediaKey> {
        lock_inner(&cache.inner).pending.pop_front()
    }

    #[test]
    fn a_fetch_that_lands_after_clear_is_fetched_again() {
        let cache = MediaCache::new();
        cache.enqueue(key(1));
        cache.enqueue(key(2));
        // Both are in flight.
        assert!(pop(&cache).is_some());
        assert!(pop(&cache).is_some());
        let before = cache.generation();

        cache.clear();

        // Both answers predate the clear: neither is stored, and each key
        // goes back on the queue instead of staying stuck queued.
        assert!(!cache.store_fetched(key(1), before, Some(img(64)), None));
        assert!(!cache.store_fetched(key(2), before, None, None));
        assert!(!cache.is_cached(&key(1)));
        assert!(!cache.is_negative(&key(2)));
        let mut again = pending(&cache);
        again.sort_unstable();
        assert_eq!(again, vec![1, 2]);

        // The retry runs under the new generation and lands.
        let current = cache.generation();
        assert!(cache.store_fetched(key(1), current, Some(img(64)), None));
        assert!(cache.store_fetched(key(2), current, None, None));
        assert!(cache.is_cached(&key(1)));
        assert!(cache.is_negative(&key(2)));
    }

    #[test]
    fn a_cleared_cover_stays_paintable_and_is_asked_for_again() {
        let cache = MediaCache::new();
        cache.seed(key(1), img(64));
        cache.enqueue(key(1));
        assert!(pending(&cache).is_empty(), "a current cover is not fetched");

        cache.clear();

        assert!(cache.get(&key(1)).is_some(), "the old art stays on screen");
        assert!(
            !cache.is_current(&key(1)),
            "its fetch is not skipped as already done"
        );
        cache.enqueue(key(1));
        assert_eq!(pending(&cache), vec![1]);
        assert_eq!(pop(&cache), Some(key(1)));

        // Core's answer replaces it in place, and it is current again.
        let fresh = img(128);
        let bytes = fresh.byte_size();
        assert!(cache.store_fetched(key(1), cache.generation(), Some(fresh), None));
        assert_eq!(lock_inner(&cache.inner).bytes, bytes);
        cache.enqueue(key(1));
        assert!(pending(&cache).is_empty());
    }

    #[test]
    fn a_cleared_cover_core_no_longer_has_is_dropped() {
        let cache = MediaCache::new();
        cache.seed(key(1), img(64));
        cache.clear();
        cache.enqueue(key(1));
        assert_eq!(pop(&cache), Some(key(1)));

        assert!(cache.store_fetched(key(1), cache.generation(), None, None));

        assert!(!cache.is_cached(&key(1)));
        assert!(cache.is_negative(&key(1)));
        assert_eq!(lock_inner(&cache.inner).bytes, 0);
    }

    #[test]
    fn cleared_covers_still_count_toward_the_cap() {
        let cache = MediaCache::new();
        let half = CACHE_CAP_BYTES / 2;
        cache.seed(key(1), img(half));
        cache.seed(key(2), img(half));
        cache.clear();

        cache.seed(key(3), img(half));

        assert!(
            !cache.is_cached(&key(1)),
            "the oldest stale cover is evicted"
        );
        assert!(lock_inner(&cache.inner).bytes <= CACHE_CAP_BYTES);
    }

    #[test]
    fn wanted_local_paths_are_the_browse_window_most_recent_first() {
        let cache = MediaCache::new();
        cache.seed_with_path(key(1), img(16), "/thumbs/1");
        cache.seed_with_path(key(2), img(16), "/thumbs/2");
        cache.seed_with_path(key(3), img(16), "/thumbs/3");
        // Delivered inline: there is no file to point at.
        cache.seed(key(4), img(16));
        // Cached with a file, but not in the browse window.
        cache.seed_with_path(key(5), img(16), "/thumbs/5");
        cache.request_wanted(vec![key(1), key(2), key(3), key(4), key(6)]);
        // Painted last, so it leads.
        assert!(cache.get(&key(2)).is_some());

        let ids = |limit| -> Vec<(i64, String)> {
            cache
                .wanted_local_paths(limit)
                .into_iter()
                .filter_map(|(key, path)| Some((key.media_id?, path)))
                .collect()
        };
        assert_eq!(
            ids(8),
            vec![
                (2, "/thumbs/2".to_string()),
                (3, "/thumbs/3".to_string()),
                (1, "/thumbs/1".to_string()),
            ]
        );
        assert_eq!(ids(1), vec![(2, "/thumbs/2".to_string())]);

        // After a clear, every file may be the old preferred type's.
        cache.clear();
        assert!(ids(8).is_empty());
    }

    #[test]
    fn a_folder_is_asked_for_by_path_and_launch_disc_together() {
        let cache = MediaCache::new();
        let folder = MediaKey {
            media_id: Some(12),
            system: "PSX".into(),
            path: "/g/PSX/Game".into(),
            folder: true,
            ..key(0)
        };
        let params = request_params(&cache, &folder);
        assert_eq!(
            (
                params.media_id,
                params.system.as_str(),
                params.path.as_str()
            ),
            (Some(12), "PSX", "/g/PSX/Game")
        );
        let disc_two = MediaKey {
            media_id: Some(13),
            ..folder.clone()
        };
        assert_ne!(folder, disc_two, "each disc caches on its own");

        let game = MediaKey {
            media_id: Some(7),
            system: "NES".into(),
            path: "/g/Game.nes".into(),
            ..key(0)
        };
        let params = request_params(&cache, &game);
        assert_eq!(
            (
                params.media_id,
                params.system.as_str(),
                params.path.as_str()
            ),
            (Some(7), "", "")
        );
    }

    #[test]
    fn enqueue_dedupes_and_skips_negatives() {
        let cache = MediaCache::new();
        cache.enqueue(key(1));
        cache.enqueue(key(1));
        assert_eq!(pending(&cache), vec![1], "duplicate must not re-queue");

        cache.insert_negative(key(2));
        cache.enqueue(key(2));
        assert_eq!(pending(&cache), vec![1], "negative must not queue");

        // In flight: taken off the queue but not finished. Asking again
        // must not queue a second request for it.
        assert_eq!(pop(&cache), Some(key(1)));
        cache.enqueue(key(1));
        assert!(pending(&cache).is_empty());
    }

    #[test]
    fn the_most_recent_request_is_fetched_first() {
        let cache = MediaCache::new();
        cache.enqueue(key(1));
        cache.enqueue(key(2));
        cache.enqueue(key(3));
        assert_eq!(pending(&cache), vec![3, 2, 1]);
        // Asking again for a waiting key moves it up.
        cache.enqueue(key(1));
        assert_eq!(pending(&cache), vec![1, 3, 2]);
        // A requeued request waits behind newer work.
        let first = pop(&cache).expect("queued");
        cache.requeue(first);
        assert_eq!(pending(&cache), vec![3, 2, 1]);
    }

    #[test]
    fn a_browse_request_keeps_its_order_and_drops_what_scrolled_past() {
        let cache = MediaCache::new();
        // Queued outside the browse view (the detail pane, the Hub).
        cache.enqueue(key(99));
        cache.request_wanted(vec![key(1), key(2), key(3)]);
        assert_eq!(pending(&cache), vec![1, 2, 3, 99]);
        // One page on: 1 and 2 left the view before they were fetched.
        cache.request_wanted(vec![key(3), key(4)]);
        assert_eq!(pending(&cache), vec![3, 4, 99]);
        // A dropped key can be asked for again later.
        cache.request_wanted(vec![key(1)]);
        assert_eq!(pending(&cache), vec![1, 99]);
        // An empty request (a fast scroll) drops the whole browse queue
        // but never what was queued without it.
        cache.request_wanted(Vec::new());
        assert_eq!(pending(&cache), vec![99]);
    }

    #[test]
    fn the_driver_takes_the_newest_key() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .expect("runtime");
        let cache = MediaCache::new();
        cache.enqueue(key(1));
        cache.enqueue(key(2));
        let next = runtime.block_on(cache.next_pending());
        assert_eq!(next, key(2));
        // An empty queue waits for the next enqueue.
        let _ = runtime.block_on(cache.next_pending());
        let waiter = cache.clone();
        let late = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(20));
            waiter.enqueue(key(7));
        });
        assert_eq!(runtime.block_on(cache.next_pending()), key(7));
        late.join().expect("enqueue thread");
    }

    #[test]
    fn eviction_follows_recency_across_many_entries() {
        let cache = MediaCache::new();
        // Ten entries of a tenth of the cap each fill it exactly.
        let tenth = CACHE_CAP_BYTES / 10;
        for id in 0..10 {
            cache.insert(key(id), img(tenth));
        }
        // Touch the even ones; the odd ones are now the oldest.
        for id in (0..10).step_by(2) {
            assert!(cache.get(&key(id)).is_some());
        }
        for id in 10..13 {
            cache.insert(key(id), img(tenth));
        }
        for id in [1, 3, 5] {
            assert!(!cache.is_cached(&key(id)), "{id} was least recent");
        }
        for id in [0, 2, 4, 6, 7, 8, 9, 10, 11, 12] {
            assert!(cache.is_cached(&key(id)), "{id} must survive");
        }
        assert!(lock_inner(&cache.inner).bytes <= CACHE_CAP_BYTES);
        // Replacing an entry does not count its bytes twice.
        cache.insert(key(12), img(tenth));
        assert!(cache.is_cached(&key(0)));
    }

    #[test]
    fn landings_schedule_one_delivery_per_batch() {
        let landings = Landings::default();
        assert!(landings.push(key(1)), "the first key schedules");
        assert!(!landings.push(key(2)), "later keys join the batch");
        assert!(!landings.push(key(1)), "a repeat joins without a copy");
        assert_eq!(landings.take(), vec![key(1), key(2)]);
        assert!(landings.take().is_empty());
        assert!(
            landings.push(key(3)),
            "after a delivery the next key schedules again"
        );
    }

    #[test]
    fn empty_payload_decodes_to_none() {
        assert!(decode("", Fit::SOURCE, false).is_none());
        assert!(decode("bm90IGFuIGltYWdl", Fit::SOURCE, false).is_none());
    }
}
