//! The decoded pictures kept for back-scrolling: a byte budget, evicting
//! the least recently asked for first.
//!
//! A row that scrolls back into view is a ten-thousandth of a second here
//! against a JPEG decode, so a folder scrolled end to end and back is
//! instant while the budget holds. A picture bigger than the whole budget
//! is not kept at all: one huge preview would otherwise empty the cache to
//! make room for itself.
//!
//! The ordering is a `BTreeMap` of a monotonic tick: promotion stamps the
//! entry with a fresh tick, which is O(log n) and keeps the eviction order
//! exact, where a scan for the oldest would walk the whole map per insert.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use crate::images::Picture;

/// What a cached picture is of: the frame (or detection) id and the long
/// edge it was decoded for. Two sizes of one frame are two entries.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Key {
    /// The frame id, or a detection's id in the crop cache.
    pub id: i64,
    /// The long edge the picture was decoded for; `0` is native size.
    pub px: u32,
}

impl Key {
    /// The entry for `id` at `px`.
    pub const fn new(id: i64, px: u32) -> Key {
        Key { id, px }
    }
}

/// A byte-budgeted cache of decoded pictures, least recently used out.
pub struct Lru {
    entries: HashMap<Key, (u64, Arc<Picture>)>,
    order: BTreeMap<u64, Key>,
    budget: usize,
    bytes: usize,
    tick: u64,
}

impl Lru {
    /// A cache holding at most `budget` bytes of pixels.
    pub fn new(budget: usize) -> Lru {
        Lru {
            entries: HashMap::new(),
            order: BTreeMap::new(),
            budget,
            bytes: 0,
            tick: 0,
        }
    }

    /// The picture for `key`, marked most recent.
    pub fn get(&mut self, key: Key) -> Option<Arc<Picture>> {
        let (tick, picture) = self.entries.remove(&key)?;
        self.order.remove(&tick);
        self.stamp(key, picture.clone());
        Some(picture)
    }

    /// Keep `picture` as `key`'s, evicting the oldest until it fits.
    pub fn put(&mut self, key: Key, picture: Arc<Picture>) {
        let bytes = picture.bytes();
        if bytes > self.budget {
            return;
        }
        if let Some((old_tick, old)) = self.entries.remove(&key) {
            self.order.remove(&old_tick);
            self.bytes -= old.bytes();
        }
        self.stamp(key, picture);
        self.bytes += bytes;
        while self.bytes > self.budget {
            let Some((_, oldest)) = self.order.pop_first() else {
                break;
            };
            if let Some((_, evicted)) = self.entries.remove(&oldest) {
                self.bytes -= evicted.bytes();
            }
        }
    }

    /// Drop `key`'s picture, if held.
    pub fn forget(&mut self, key: Key) {
        if let Some((tick, old)) = self.entries.remove(&key) {
            self.order.remove(&tick);
            self.bytes -= old.bytes();
        }
    }

    /// Drop `id`'s pictures at every size.
    pub fn forget_frame(&mut self, id: i64) {
        let keys: Vec<Key> = self
            .entries
            .keys()
            .filter(|key| key.id == id)
            .copied()
            .collect();
        for key in keys {
            self.forget(key);
        }
    }

    /// Drop every picture.
    pub fn clear(&mut self) {
        self.entries.clear();
        self.order.clear();
        self.bytes = 0;
    }

    /// The pixels held, in bytes.
    pub fn bytes(&self) -> usize {
        self.bytes
    }

    /// The byte budget.
    pub fn budget(&self) -> usize {
        self.budget
    }

    /// How many pictures are held.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Whether nothing is held.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Whether `key` is held, without changing its recency.
    pub fn contains(&self, key: Key) -> bool {
        self.entries.contains_key(&key)
    }

    fn stamp(&mut self, key: Key, picture: Arc<Picture>) {
        self.tick += 1;
        let tick = self.tick;
        self.entries.insert(key, (tick, picture));
        self.order.insert(tick, key);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn picture(bytes: usize) -> Arc<Picture> {
        debug_assert_eq!(bytes % 4, 0);
        let pixels = bytes / 4;
        Arc::new(Picture::new(pixels as u32, 1, vec![0; pixels * 3]))
    }

    #[test]
    fn the_least_recently_asked_for_is_evicted_first() {
        let mut lru = Lru::new(300);
        lru.put(Key::new(1, 320), picture(100));
        lru.put(Key::new(2, 320), picture(100));
        lru.put(Key::new(3, 320), picture(100));
        assert_eq!(lru.bytes(), 300);
        assert_eq!(lru.len(), 3);
        // Frame 1 asked for: frame 2 becomes the oldest.
        assert!(lru.get(Key::new(1, 320)).is_some());
        lru.put(Key::new(4, 320), picture(100));
        assert_eq!(lru.bytes(), 300);
        assert!(lru.get(Key::new(2, 320)).is_none(), "frame 2 was oldest");
        assert!(lru.get(Key::new(1, 320)).is_some());
        assert!(lru.get(Key::new(3, 320)).is_some());
        assert!(lru.get(Key::new(4, 320)).is_some());
    }

    #[test]
    fn one_frame_at_two_sizes_is_two_entries() {
        let mut lru = Lru::new(1000);
        lru.put(Key::new(7, 320), picture(60));
        lru.put(Key::new(7, 640), picture(120));
        assert_eq!(lru.len(), 2);
        assert_eq!(lru.get(Key::new(7, 320)).unwrap().bytes(), 60);
        assert_eq!(lru.get(Key::new(7, 640)).unwrap().bytes(), 120);
    }

    #[test]
    fn replacing_a_key_keeps_the_byte_count_honest() {
        let mut lru = Lru::new(300);
        lru.put(Key::new(1, 320), picture(200));
        lru.put(Key::new(1, 320), picture(52));
        assert_eq!(lru.bytes(), 52);
        assert_eq!(lru.len(), 1);
        assert_eq!(lru.get(Key::new(1, 320)).unwrap().bytes(), 52);
        lru.forget(Key::new(1, 320));
        assert!(lru.is_empty());
        assert_eq!(lru.bytes(), 0);
        // Forgetting what is not held is nothing, not a panic.
        lru.forget(Key::new(1, 320));
        lru.clear();
        assert_eq!(lru.bytes(), 0);
    }

    #[test]
    fn a_picture_larger_than_the_budget_is_not_kept() {
        let mut lru = Lru::new(100);
        lru.put(Key::new(1, 320), picture(100));
        lru.put(Key::new(2, 0), picture(300));
        assert!(lru.get(Key::new(2, 0)).is_none(), "it would not fit");
        assert!(
            lru.get(Key::new(1, 320)).is_some(),
            "and did not empty the cache"
        );
        assert_eq!(lru.bytes(), 100);
        assert_eq!(lru.budget(), 100);
    }

    #[test]
    fn eviction_keeps_the_budget_however_the_sizes_fall() {
        let mut lru = Lru::new(1000);
        for id in 0..200 {
            lru.put(Key::new(id, 320), picture(32 + (id as usize % 7) * 16));
            assert!(lru.bytes() <= 1000, "over budget at {id}");
        }
        // The newest is always in, the oldest are not.
        assert!(lru.get(Key::new(199, 320)).is_some());
        assert!(lru.get(Key::new(0, 320)).is_none());
    }
}
