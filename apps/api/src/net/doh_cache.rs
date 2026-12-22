use std::collections::HashMap;

const STALE_GRACE_SECS: u64 = 300;
pub const DEFAULT_MAX_WIRE_BYTES: usize = 512 * 1024;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct CacheKey {
    pub qname: String,
    pub qtype: u16,
    pub qclass: u16,
}

#[derive(Debug, Clone)]
pub struct CacheHit {
    pub wire: Vec<u8>,
    pub stale: bool,
    pub prefetch: bool,
}

#[derive(Debug, Clone)]
struct CacheEntry {
    wire: Box<[u8]>,
    ttl_s: u64,
    expires_at_s: u64,
    stale_until_s: u64,
    last_used_seq: u64,
}

#[derive(Debug)]
pub struct LruDnsCache {
    capacity: usize,
    max_wire_bytes: usize,
    wire_bytes: usize,
    seq: u64,
    entries: HashMap<CacheKey, CacheEntry>,
}

impl LruDnsCache {
    pub fn new(capacity: usize) -> Self {
        Self::with_byte_budget(capacity, DEFAULT_MAX_WIRE_BYTES)
    }

    pub fn with_byte_budget(capacity: usize, max_wire_bytes: usize) -> Self {
        Self {
            capacity: capacity.max(1),
            max_wire_bytes,
            wire_bytes: 0,
            seq: 0,
            entries: HashMap::new(),
        }
    }

    pub fn get(&mut self, key: &CacheKey, now_s: u64) -> Option<Vec<u8>> {
        let hit = self.lookup(key, now_s)?;
        (!hit.stale).then_some(hit.wire)
    }

    pub fn lookup(&mut self, key: &CacheKey, now_s: u64) -> Option<CacheHit> {
        let seq = self.next_seq();
        if let Some(entry) = self.entries.get_mut(key) {
            if entry.expires_at_s > now_s {
                entry.last_used_seq = seq;
                let remaining = entry.expires_at_s.saturating_sub(now_s);
                let prefetch = entry.ttl_s >= 30 && remaining.saturating_mul(5) <= entry.ttl_s;
                return Some(CacheHit {
                    wire: entry.wire.to_vec(),
                    stale: false,
                    prefetch,
                });
            }
            if entry.stale_until_s > now_s {
                entry.last_used_seq = seq;
                return Some(CacheHit {
                    wire: entry.wire.to_vec(),
                    stale: true,
                    prefetch: true,
                });
            }
        }
        if let Some(removed) = self.entries.remove(key) {
            self.wire_bytes = self.wire_bytes.saturating_sub(removed.wire.len());
        }
        None
    }

    pub fn insert(&mut self, key: CacheKey, wire: Vec<u8>, ttl_s: u64, now_s: u64) {
        let clamped_ttl = ttl_s.clamp(15, 3600);
        let expires_at_s = now_s.saturating_add(clamped_ttl);
        let stale_until_s = expires_at_s.saturating_add(STALE_GRACE_SECS);
        self.insert_entry(key, wire, clamped_ttl, expires_at_s, stale_until_s);
    }

    pub fn insert_negative(&mut self, key: CacheKey, wire: Vec<u8>, ttl_s: u64, now_s: u64) {
        let clamped_ttl = ttl_s.clamp(15, 300);
        let expires_at_s = now_s.saturating_add(clamped_ttl);
        // Negative (NXDOMAIN) entries are not served stale past TTL.
        self.insert_entry(key, wire, clamped_ttl, expires_at_s, expires_at_s);
    }

    fn insert_entry(
        &mut self,
        key: CacheKey,
        wire: Vec<u8>,
        ttl_s: u64,
        expires_at_s: u64,
        stale_until_s: u64,
    ) {
        let wire: Box<[u8]> = wire.into_boxed_slice();
        let wire_len = wire.len();
        if let Some(old) = self.entries.remove(&key) {
            self.wire_bytes = self.wire_bytes.saturating_sub(old.wire.len());
        }
        if wire_len > self.max_wire_bytes {
            return;
        }
        let seq = self.next_seq();
        while self.entries.len() >= self.capacity
            || self.wire_bytes.saturating_add(wire_len) > self.max_wire_bytes
        {
            if !self.evict_lru_except(None) {
                break;
            }
        }
        self.wire_bytes += wire_len;
        self.entries.insert(
            key,
            CacheEntry {
                wire,
                ttl_s,
                expires_at_s,
                stale_until_s,
                last_used_seq: seq,
            },
        );
    }

    fn evict_lru_except(&mut self, keep: Option<&CacheKey>) -> bool {
        let evict_key = self
            .entries
            .iter()
            .filter(|(k, _)| keep.is_none_or(|skip| *k != skip))
            .min_by_key(|(_, e)| e.last_used_seq)
            .map(|(k, _)| k.clone());
        if let Some(k) = evict_key {
            if let Some(removed) = self.entries.remove(&k) {
                self.wire_bytes = self.wire_bytes.saturating_sub(removed.wire.len());
                return true;
            }
        }
        false
    }

    fn next_seq(&mut self) -> u64 {
        self.seq = self.seq.wrapping_add(1);
        self.seq
    }

    pub fn clear_and_shrink(&mut self) {
        self.entries.clear();
        self.entries.shrink_to_fit();
        self.wire_bytes = 0;
    }

    pub fn wire_bytes(&self) -> usize {
        self.wire_bytes
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    #[cfg(test)]
    pub fn map_capacity(&self) -> usize {
        self.entries.capacity()
    }
}

pub fn patch_tx_id(wire: &mut [u8], id: u16) {
    if wire.len() >= 2 {
        let b = id.to_be_bytes();
        wire[0] = b[0];
        wire[1] = b[1];
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ck(qname: &str) -> CacheKey {
        CacheKey {
            qname: qname.into(),
            qtype: 1,
            qclass: 1,
        }
    }

    #[test]
    fn lru_cache_evicts_and_patches_tx_id() {
        let mut cache = LruDnsCache::new(2);
        let (k1, k2, k3) = (ck("a.example."), ck("b.example."), ck("c.example."));
        cache.insert(k1.clone(), vec![0x00, 0x01, 0x81, 0x80], 60, 10);
        cache.insert(k2.clone(), vec![0x00, 0x02, 0x81, 0x80], 60, 10);
        assert!(cache.get(&k1, 20).is_some());
        cache.insert(k3, vec![0x00, 0x03, 0x81, 0x80], 60, 20);
        assert_eq!(cache.len(), 2);
        assert!(cache.get(&k2, 25).is_none());
        let mut wire = cache.get(&k1, 25).unwrap();
        patch_tx_id(&mut wire, 0x1234);
        assert_eq!(&wire[0..2], &[0x12, 0x34]);
    }

    #[test]
    fn swr_prefetch_and_negative_caching_behave_as_specified() {
        let mut cache = LruDnsCache::new(16);
        let pos = ck("swr.example.");
        cache.insert(pos.clone(), vec![0xaa, 0xbb, 0x81, 0x80], 100, 1000);
        let fresh = cache.lookup(&pos, 1050).unwrap();
        assert!(!fresh.stale && !fresh.prefetch);

        // Within last 20% of TTL -> triggers background prefetch while fresh.
        let near_exp = cache.lookup(&pos, 1085).unwrap();
        assert!(!near_exp.stale && near_exp.prefetch);

        // Past TTL but inside 300s grace window -> stale-while-revalidate hit.
        let stale = cache.lookup(&pos, 1150).unwrap();
        assert!(stale.stale && stale.prefetch);

        // Past stale grace window -> evicted miss.
        assert!(cache.lookup(&pos, 1500).is_none());

        // Negative NXDOMAIN entry expires cleanly without stale grace.
        let neg = ck("missing.example.");
        cache.insert_negative(neg.clone(), vec![0x01, 0x02, 0x81, 0x83], 60, 1000);
        assert!(!cache.lookup(&neg, 1030).unwrap().stale);
        assert!(cache.lookup(&neg, 1061).is_none());
    }

    #[test]
    fn lazy_allocation_byte_budget_eviction_and_shrink() {
        let mut cache = LruDnsCache::with_byte_budget(4096, 1024);
        assert_eq!(cache.map_capacity(), 0, "new cache must not pre-allocate");
        assert_eq!(cache.wire_bytes(), 0);

        for i in 0..8u32 {
            cache.insert(ck(&format!("h{i}.example.")), vec![0xab; 300], 120, 10);
            assert!(
                cache.wire_bytes() <= 1024,
                "wire_bytes {} exceeded 1024 budget",
                cache.wire_bytes()
            );
        }
        // Only 3 x 300 = 900 bytes fit within 1024 B budget.
        assert_eq!((cache.len(), cache.wire_bytes()), (3, 900));
        assert!(cache.get(&ck("h0.example."), 20).is_none());
        assert!(cache.get(&ck("h7.example."), 20).is_some());

        // Oversized entry exceeding entire budget is rejected without evicting existing entries.
        let mut giant = ck("giant.example.");
        giant.qtype = 16;
        cache.insert(giant, vec![0xff; 2048], 120, 20);
        assert_eq!((cache.len(), cache.wire_bytes()), (3, 900));

        // Replacing an existing key with a larger payload evicts older peers to stay in budget.
        cache.insert(ck("h7.example."), vec![0xcd; 800], 120, 25);
        assert!(cache.wire_bytes() <= 1024);
        assert_eq!((cache.len(), cache.wire_bytes()), (1, 800));

        // clear_and_shrink releases entries and backing table capacity.
        cache.clear_and_shrink();
        assert!(cache.is_empty() && cache.wire_bytes() == 0 && cache.map_capacity() == 0);
    }
}
