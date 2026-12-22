use std::future::Future;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use tokio::sync::Mutex as AsyncMutex;

use crate::error::AppResult;

struct CacheSlot<T> {
    epoch: u64,
    entry: Option<(Instant, T)>,
}

impl<T> Default for CacheSlot<T> {
    fn default() -> Self {
        Self {
            epoch: 0,
            entry: None,
        }
    }
}

/// In-memory TTL cache with epoch-guarded writes and single-flight coalescing across misses.
pub struct TtlCache<T> {
    inner: Mutex<CacheSlot<T>>,
    load_lock: AsyncMutex<()>,
}

impl<T: Clone> Default for TtlCache<T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T: Clone> TtlCache<T> {
    pub fn new() -> Self {
        Self {
            inner: Mutex::new(CacheSlot::default()),
            load_lock: AsyncMutex::new(()),
        }
    }

    pub fn get_fresh(&self, ttl: Duration) -> Option<T> {
        let guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let (stored_at, val) = guard.entry.as_ref()?;
        (stored_at.elapsed() < ttl).then(|| val.clone())
    }

    pub fn get_stale(&self) -> Option<T> {
        self.inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .entry
            .as_ref()
            .map(|(_, val)| val.clone())
    }

    pub fn set(&self, val: T) {
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        guard.epoch = guard.epoch.wrapping_add(1);
        guard.entry = Some((Instant::now(), val));
    }

    pub fn invalidate(&self) {
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        guard.epoch = guard.epoch.wrapping_add(1);
        guard.entry = None;
    }

    #[cfg(test)]
    pub(crate) fn age_entry_for_test(&self, age: Duration) {
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((stored_at, _)) = guard.entry.as_mut() {
            if let Some(aged) = Instant::now().checked_sub(age) {
                *stored_at = aged;
            }
        }
    }

    fn current_epoch(&self) -> u64 {
        self.inner.lock().unwrap_or_else(|e| e.into_inner()).epoch
    }

    fn store_if_epoch(&self, start_epoch: u64, val: T) -> bool {
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if guard.epoch != start_epoch {
            return false;
        }
        guard.entry = Some((Instant::now(), val));
        true
    }

    pub fn update_in_place<F, R>(&self, f: F) -> Option<R>
    where
        F: FnOnce(&mut T) -> Option<R>,
    {
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let (_, val) = guard.entry.as_mut()?;
        let out = f(val)?;
        guard.epoch = guard.epoch.wrapping_add(1);
        Some(out)
    }

    pub async fn get_or_try_load<F, Fut>(&self, ttl: Duration, loader: F) -> AppResult<T>
    where
        F: FnOnce() -> Fut,
        Fut: Future<Output = AppResult<T>>,
    {
        if let Some(hit) = self.get_fresh(ttl) {
            return Ok(hit);
        }
        let _guard = self.load_lock.lock().await;
        if let Some(hit) = self.get_fresh(ttl) {
            return Ok(hit);
        }
        let start_epoch = self.current_epoch();
        let fresh = loader().await?;
        let _ = self.store_if_epoch(start_epoch, fresh.clone());
        Ok(fresh)
    }

    pub async fn get_or_load<F, Fut>(&self, ttl: Duration, loader: F) -> T
    where
        F: FnOnce() -> Fut,
        Fut: Future<Output = T>,
    {
        if let Some(hit) = self.get_fresh(ttl) {
            return hit;
        }
        let _guard = self.load_lock.lock().await;
        if let Some(hit) = self.get_fresh(ttl) {
            return hit;
        }
        let start_epoch = self.current_epoch();
        let fresh = loader().await;
        let _ = self.store_if_epoch(start_epoch, fresh.clone());
        fresh
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    use super::*;

    #[tokio::test]
    async fn ttl_cache_coalesces_concurrent_misses_respects_ttl_and_invalidates() {
        let cache = Arc::new(TtlCache::<u32>::new());
        let calls = Arc::new(AtomicUsize::new(0));

        let mut handles = Vec::new();
        for _ in 0..10 {
            let c = Arc::clone(&cache);
            let n = Arc::clone(&calls);
            handles.push(tokio::spawn(async move {
                c.get_or_try_load(Duration::from_secs(5), || async move {
                    let count = n.fetch_add(1, Ordering::SeqCst) + 1;
                    tokio::time::sleep(Duration::from_millis(20)).await;
                    Ok(count as u32)
                })
                .await
                .unwrap()
            }));
        }
        for h in handles {
            assert_eq!(h.await.unwrap(), 1);
        }
        assert_eq!(calls.load(Ordering::SeqCst), 1);

        cache.invalidate();
        assert!(cache.get_stale().is_none());
        let v2 = cache
            .get_or_load(Duration::from_millis(25), || async {
                calls.fetch_add(1, Ordering::SeqCst) as u32 + 1
            })
            .await;
        assert_eq!(v2, 2);
        tokio::time::sleep(Duration::from_millis(40)).await;
        assert!(cache.get_fresh(Duration::from_millis(25)).is_none());
        assert_eq!(cache.get_stale(), Some(2));
        let v3 = cache
            .get_or_load(Duration::from_millis(25), || async {
                calls.fetch_add(1, Ordering::SeqCst) as u32 + 1
            })
            .await;
        assert_eq!(v3, 3);
    }

    #[tokio::test]
    async fn invalidate_during_inflight_load_blocks_stale_writeback() {
        let cache = Arc::new(TtlCache::<u32>::new());
        let started = Arc::new(tokio::sync::Notify::new());
        let proceed = Arc::new(tokio::sync::Notify::new());

        let (c1, s1, p1) = (
            Arc::clone(&cache),
            Arc::clone(&started),
            Arc::clone(&proceed),
        );
        let h1 = tokio::spawn(async move {
            c1.get_or_try_load(Duration::from_secs(60), || async move {
                s1.notify_one();
                p1.notified().await;
                Ok(10)
            })
            .await
            .unwrap()
        });
        started.notified().await;
        cache.invalidate();
        proceed.notify_one();
        assert_eq!(h1.await.unwrap(), 10);
        assert!(cache.get_stale().is_none());

        let (c2, s2, p2) = (
            Arc::clone(&cache),
            Arc::clone(&started),
            Arc::clone(&proceed),
        );
        let h2 = tokio::spawn(async move {
            c2.get_or_try_load(Duration::from_secs(60), || async move {
                s2.notify_one();
                p2.notified().await;
                Ok(20)
            })
            .await
            .unwrap()
        });
        started.notified().await;
        cache.set(99);
        proceed.notify_one();
        assert_eq!(h2.await.unwrap(), 20);
        assert_eq!(cache.get_fresh(Duration::from_secs(60)), Some(99));
    }

    #[test]
    fn update_in_place_preserves_staleness_and_bumps_epoch() {
        let cache = TtlCache::<u32>::new();
        cache.set(1);
        let stale_epoch = cache.current_epoch();
        cache.age_entry_for_test(Duration::from_secs(61));
        assert!(cache.get_fresh(Duration::from_secs(60)).is_none());

        let patched = cache.update_in_place(|v| {
            *v = 42;
            Some(*v)
        });
        assert_eq!(patched, Some(42));
        assert!(cache.get_fresh(Duration::from_secs(60)).is_none());
        assert_eq!(cache.get_stale(), Some(42));
        assert!(!cache.store_if_epoch(stale_epoch, 7));
        assert_eq!(cache.get_stale(), Some(42));
    }
}
