//! Bounded visual-event dedupe.
//!
//! Rollback netcode (M6) re-simulates ticks, which re-emits `VisualEvent`s with
//! ids that were already turned into effects. [`EventDedupe`] remembers the
//! last `capacity` ids in a FIFO ring and answers membership in O(1) through an
//! open-addressing hash set kept at <= 50% load (linear probing with
//! backward-shift deletion, so eviction leaves no tombstones). Memory is fixed
//! at construction; nothing grows or allocates afterwards.

pub struct EventDedupe {
    ring: Vec<u64>,
    head: usize,
    len: usize,
    table: Vec<u64>,
    mask: usize,
    /// Number of duplicates rejected (stats / tests).
    pub rejected: u64,
}

const EMPTY: u64 = u64::MAX;

#[inline]
fn hash(id: u64) -> u64 {
    let mut x = id.wrapping_add(0x9E37_79B9_7F4A_7C15);
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^ (x >> 31)
}

impl EventDedupe {
    /// `capacity` ids are remembered (rounded up to a power of two >= 16).
    pub fn new(capacity: usize) -> Self {
        let cap = capacity.max(16).next_power_of_two();
        let n = cap * 2;
        Self { ring: vec![EMPTY; cap], head: 0, len: 0, table: vec![EMPTY; n], mask: n - 1, rejected: 0 }
    }

    pub fn capacity(&self) -> usize {
        self.ring.len()
    }

    pub fn len(&self) -> usize {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    fn find(&self, id: u64) -> Option<usize> {
        let mut i = hash(id) as usize & self.mask;
        loop {
            let v = self.table[i];
            if v == id {
                return Some(i);
            }
            if v == EMPTY {
                return None;
            }
            i = (i + 1) & self.mask;
        }
    }

    pub fn contains(&self, id: u64) -> bool {
        id != EMPTY && self.find(id).is_some()
    }

    /// Remove `id` with backward-shift deletion (keeps probe chains intact).
    fn remove(&mut self, id: u64) {
        let Some(mut i) = self.find(id) else { return };
        let mut j = i;
        loop {
            j = (j + 1) & self.mask;
            let v = self.table[j];
            if v == EMPTY {
                break;
            }
            let k = hash(v) as usize & self.mask;
            // Entry j may move into the hole at i unless its home slot k lies
            // cyclically within (i, j].
            let stays = if i <= j { i < k && k <= j } else { i < k || k <= j };
            if !stays {
                self.table[i] = v;
                i = j;
            }
        }
        self.table[i] = EMPTY;
    }

    /// Returns `true` if `id` is new (and records it), `false` for a duplicate.
    pub fn insert(&mut self, id: u64) -> bool {
        if id == EMPTY {
            return true; // reserved sentinel: never deduped
        }
        if self.find(id).is_some() {
            self.rejected += 1;
            return false;
        }
        // Evict the oldest id when the ring is full.
        let old = self.ring[self.head];
        if old != EMPTY {
            self.remove(old);
        } else {
            self.len += 1;
        }
        self.ring[self.head] = id;
        self.head = (self.head + 1) & (self.ring.len() - 1);
        let mut i = hash(id) as usize & self.mask;
        while self.table[i] != EMPTY {
            i = (i + 1) & self.mask;
        }
        self.table[i] = id;
        true
    }

    pub fn clear(&mut self) {
        self.ring.fill(EMPTY);
        self.table.fill(EMPTY);
        self.head = 0;
        self.len = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_duplicates() {
        let mut d = EventDedupe::new(64);
        assert!(d.insert(1));
        assert!(d.insert(2));
        assert!(!d.insert(1));
        assert!(!d.insert(2));
        assert_eq!(d.rejected, 2);
        assert_eq!(d.len(), 2);
    }

    #[test]
    fn bounded_memory_and_exact_fifo_eviction() {
        let mut d = EventDedupe::new(64);
        let cap = d.capacity();
        let id = |i: u64| i * 7919 + 13;
        let total = cap as u64 * 50;
        for i in 0..total {
            assert!(d.insert(id(i)), "fresh ids are accepted");
        }
        assert_eq!(d.len(), cap);
        assert_eq!(d.capacity(), cap);
        // Exactly the last `cap` ids are remembered, nothing older.
        for i in (total - cap as u64)..total {
            assert!(d.contains(id(i)), "recent id {i} must be retained");
        }
        for i in 0..(total - cap as u64) {
            assert!(!d.contains(id(i)), "old id {i} must be evicted");
        }
    }

    #[test]
    fn rollback_replay_is_deduped() {
        // Simulate ticks 100..110, then roll back and re-emit the same events.
        let mut d = EventDedupe::new(1024);
        let ids: Vec<u64> = (100u64..110).flat_map(|t| (0..20u64).map(move |s| (t << 24) ^ s)).collect();
        for &id in &ids {
            assert!(d.insert(id));
        }
        let replayed = ids.iter().filter(|&&id| d.insert(id)).count();
        assert_eq!(replayed, 0, "replayed events must all be rejected");
        assert_eq!(d.rejected, ids.len() as u64);
    }

    #[test]
    fn heavy_churn_keeps_the_set_consistent() {
        // Pseudo-random ids with lots of eviction: the set must always match the ring.
        let mut d = EventDedupe::new(128);
        let mut x = 0x1234_5678_9abc_def0u64;
        let mut window: std::collections::VecDeque<u64> = Default::default();
        for _ in 0..20_000 {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            let id = x % 100_000;
            let dup = window.contains(&id);
            assert_eq!(d.insert(id), !dup);
            if !dup {
                window.push_back(id);
                if window.len() > d.capacity() {
                    window.pop_front();
                }
            }
        }
        for id in &window {
            assert!(d.contains(*id));
        }
    }

    #[test]
    fn clear_forgets() {
        let mut d = EventDedupe::new(32);
        d.insert(5);
        d.clear();
        assert!(d.insert(5));
    }
}
