//! Byte-budgeted Least-Recently-Used (LRU) cache for decoded media frames, PDF page rasters,
//! and high-resolution images.
//!
//! Designed with zero external dependencies so it can be shared across desktop apps without
//! bloating compile times or risking unbounded `VmRSS` growth when users scrub pages/frames.

use std::collections::{HashMap, VecDeque};
use std::hash::Hash;

/// Runtime telemetry snapshot for a [`ByteBudgetLruCache`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct LruCacheStats {
    pub entries: usize,
    pub used_bytes: usize,
    pub max_bytes: usize,
    pub max_entries: usize,
    pub hits: u64,
    pub misses: u64,
    pub evictions: u64,
}

impl LruCacheStats {
    /// Cache hit ratio in `0.0..=1.0`. Returns `0.0` if no lookups have occurred yet.
    pub fn hit_ratio(&self) -> f64 {
        let total = self.hits + self.misses;
        if total == 0 {
            0.0
        } else {
            self.hits as f64 / total as f64
        }
    }
}

#[derive(Debug)]
struct CacheEntry<V> {
    value: V,
    bytes: usize,
}

/// Byte-budgeted and entry-count-bounded LRU cache.
///
/// Evicts the least-recently-used entries whenever inserting a new entry would exceed
/// `max_bytes` or `max_entries`. If a single item's `bytes` exceeds `max_bytes`, all existing
/// entries are evicted and the oversized item is still retained alone so callers do not thrash
/// on a single high-DPI page or 4K image.
#[derive(Debug)]
pub struct ByteBudgetLruCache<K, V> {
    max_bytes: usize,
    max_entries: usize,
    used_bytes: usize,
    entries: HashMap<K, CacheEntry<V>>,
    /// Oldest key at front, most recently used key at back.
    order: VecDeque<K>,
    hits: u64,
    misses: u64,
    evictions: u64,
}

impl<K: Eq + Hash + Clone, V> ByteBudgetLruCache<K, V> {
    pub fn new(max_bytes: usize, max_entries: usize) -> Self {
        Self {
            max_bytes: max_bytes.max(1),
            max_entries: max_entries.max(1),
            used_bytes: 0,
            entries: HashMap::new(),
            order: VecDeque::new(),
            hits: 0,
            misses: 0,
            evictions: 0,
        }
    }

    /// Look up `key` and promote it to most-recently-used on hit.
    pub fn get(&mut self, key: &K) -> Option<&V> {
        if self.entries.contains_key(key) {
            self.hits += 1;
            self.touch_key(key);
            self.entries.get(key).map(|e| &e.value)
        } else {
            self.misses += 1;
            None
        }
    }

    /// Insert or replace `key` with its estimated memory footprint in `bytes`.
    pub fn insert(&mut self, key: K, value: V, bytes: usize) {
        if let Some(prev) = self.entries.remove(&key) {
            self.used_bytes = self.used_bytes.saturating_sub(prev.bytes);
            self.remove_from_order(&key);
        }

        while !self.order.is_empty()
            && (self.used_bytes.saturating_add(bytes) > self.max_bytes
                || self.entries.len() >= self.max_entries)
        {
            if let Some(oldest) = self.order.pop_front()
                && let Some(removed) = self.entries.remove(&oldest)
            {
                self.used_bytes = self.used_bytes.saturating_sub(removed.bytes);
                self.evictions += 1;
            }
        }

        self.used_bytes = self.used_bytes.saturating_add(bytes);
        self.order.push_back(key.clone());
        self.entries.insert(key, CacheEntry { value, bytes });
    }

    /// Clear all cached entries while preserving cumulative hit/miss/eviction counters.
    pub fn clear(&mut self) {
        self.entries.clear();
        self.order.clear();
        self.used_bytes = 0;
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn stats(&self) -> LruCacheStats {
        LruCacheStats {
            entries: self.entries.len(),
            used_bytes: self.used_bytes,
            max_bytes: self.max_bytes,
            max_entries: self.max_entries,
            hits: self.hits,
            misses: self.misses,
            evictions: self.evictions,
        }
    }

    fn touch_key(&mut self, key: &K) {
        self.remove_from_order(key);
        self.order.push_back(key.clone());
    }

    fn remove_from_order(&mut self, key: &K) {
        if let Some(pos) = self.order.iter().position(|k| k == key) {
            self.order.remove(pos);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn evicts_least_recently_used_by_byte_budget() {
        let mut cache = ByteBudgetLruCache::new(100, 10);
        cache.insert("a", vec![1u8; 40], 40);
        cache.insert("b", vec![2u8; 40], 40);
        // Touch "a" so "b" becomes least-recently-used.
        assert!(cache.get(&"a").is_some());
        // Inserting "c" (40 bytes) exceeds 100 bytes -> must evict "b", keeping "a" and "c".
        cache.insert("c", vec![3u8; 40], 40);

        assert!(cache.get(&"b").is_none());
        assert!(cache.get(&"a").is_some());
        assert!(cache.get(&"c").is_some());

        let stats = cache.stats();
        assert_eq!(stats.entries, 2);
        assert_eq!(stats.used_bytes, 80);
        assert_eq!(stats.evictions, 1);
        assert_eq!(stats.hits, 3);
        assert_eq!(stats.misses, 1);
    }

    #[test]
    fn evicts_by_max_entries_and_handles_oversized_item() {
        let mut cache = ByteBudgetLruCache::new(1024, 2);
        cache.insert(1, "one", 10);
        cache.insert(2, "two", 10);
        cache.insert(3, "three", 10);
        assert_eq!(cache.len(), 2);
        assert!(cache.get(&1).is_none());

        // Single oversized item (> max_bytes) evicts existing items and stays stored alone.
        cache.insert(4, "huge", 4096);
        assert_eq!(cache.len(), 1);
        assert_eq!(cache.get(&4), Some(&"huge"));
        assert_eq!(cache.stats().used_bytes, 4096);
    }

    #[test]
    fn replacing_existing_key_updates_bytes_without_false_eviction() {
        let mut cache = ByteBudgetLruCache::new(100, 4);
        cache.insert("k", 1, 60);
        cache.insert("k", 2, 70);
        assert_eq!(cache.len(), 1);
        assert_eq!(cache.stats().used_bytes, 70);
        assert_eq!(cache.stats().evictions, 0);
        assert_eq!(cache.get(&"k"), Some(&2));
    }
}
