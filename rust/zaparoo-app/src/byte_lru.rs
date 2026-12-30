// Zaparoo Frontend
// Copyright (c) 2026 Wizzo Pty Ltd and the Zaparoo Project contributors.
// SPDX-License-Identifier: LicenseRef-PolyForm-Noncommercial-1.0.0

//! A byte-capped least-recently-used map, for rasters made on demand from
//! art that is always at hand: past the cap the oldest is dropped and made
//! again if it is wanted again.

use std::collections::HashMap;
use std::hash::Hash;

#[derive(Debug)]
pub struct ByteLru<K, V> {
    cap: usize,
    bytes: usize,
    tick: u64,
    entries: HashMap<K, (V, usize, u64)>,
}

impl<K: Hash + Eq + Clone, V: Clone> ByteLru<K, V> {
    pub fn new(cap: usize) -> Self {
        Self {
            cap,
            bytes: 0,
            tick: 0,
            entries: HashMap::new(),
        }
    }

    pub fn get(&mut self, key: &K) -> Option<V> {
        self.tick = self.tick.wrapping_add(1);
        let tick = self.tick;
        self.entries.get_mut(key).map(|(value, _, used)| {
            *used = tick;
            value.clone()
        })
    }

    /// Keep `value`, evicting the least recently used past the cap. A value
    /// larger than the whole cap is not kept.
    pub fn put(&mut self, key: K, value: V, bytes: usize) {
        if bytes > self.cap {
            return;
        }
        self.tick = self.tick.wrapping_add(1);
        if let Some((_, old, _)) = self.entries.insert(key, (value, bytes, self.tick)) {
            self.bytes -= old;
        }
        self.bytes += bytes;
        while self.bytes > self.cap {
            let Some(oldest) = self
                .entries
                .iter()
                .min_by_key(|(_, (_, _, used))| *used)
                .map(|(key, _)| key.clone())
            else {
                break;
            };
            if let Some((_, bytes, _)) = self.entries.remove(&oldest) {
                self.bytes -= bytes;
            }
        }
    }

    pub fn bytes(&self) -> usize {
        self.bytes
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_least_recently_used_goes_first_and_bytes_stay_under_the_cap() {
        let mut lru = ByteLru::new(10);
        lru.put("a", 1, 4);
        lru.put("b", 2, 4);
        assert_eq!(lru.get(&"a"), Some(1));
        lru.put("c", 3, 4);
        assert_eq!(lru.get(&"b"), None);
        assert_eq!(lru.get(&"a"), Some(1));
        assert_eq!(lru.get(&"c"), Some(3));
        assert_eq!(lru.bytes(), 8);
        assert_eq!(lru.len(), 2);
    }

    #[test]
    fn a_value_over_the_cap_is_not_kept_and_a_replaced_one_is_recounted() {
        let mut lru = ByteLru::new(10);
        lru.put("big", 0, 11);
        assert!(lru.is_empty());
        lru.put("a", 1, 6);
        lru.put("a", 2, 3);
        assert_eq!(lru.bytes(), 3);
        assert_eq!(lru.get(&"a"), Some(2));
    }
}
