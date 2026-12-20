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
    pub(crate) async fn enter(&self, key: &str) -> Result<MutexGuard<'_, ()>, MetadataError> {
        let mut hash = DefaultHasher::new();
        key.hash(&mut hash);
        let slot = hash.finish() as usize % STRIPES;
        tokio::time::timeout(Duration::from_secs(12), self.locks[slot].lock())
            .await
            .map_err(|_| MetadataError::Busy)
    }
}
