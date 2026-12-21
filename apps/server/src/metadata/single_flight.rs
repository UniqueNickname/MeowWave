//! Bounded lock stripes coalesce the same cache miss. Always recheck the cache
//! after acquiring; cancellation releases the guard without publishing data.
use std::{
    collections::hash_map::DefaultHasher,
    hash::{Hash, Hasher},
    time::Duration,
};

use tokio::sync::{Mutex, MutexGuard};

use super::MetadataError;

const STRIPES: usize = 64;

pub(crate) struct SingleFlight {
    locks: [Mutex<()>; STRIPES],
}

impl Default for SingleFlight {
    fn default() -> Self {
        Self {
            locks: std::array::from_fn(|_| Mutex::new(())),
        }
    }
}

impl SingleFlight {
    fn stripe(&self, key: &str) -> &Mutex<()> {
        let mut hash = DefaultHasher::new();
        key.hash(&mut hash);
        let slot = hash.finish() as usize % STRIPES;
        &self.locks[slot]
    }

    pub(crate) fn try_enter(&self, key: &str) -> Option<MutexGuard<'_, ()>> {
        self.stripe(key).try_lock().ok()
    }

    pub(crate) async fn enter(&self, key: &str) -> Result<MutexGuard<'_, ()>, MetadataError> {
        tokio::time::timeout(Duration::from_secs(12), self.stripe(key).lock())
            .await
            .map_err(|_| MetadataError::Busy)
    }
}
