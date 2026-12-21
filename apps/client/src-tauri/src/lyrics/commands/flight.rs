//! Share only overlapping requests within the same native profile. Weak
//! entries never retain lrc.red text after the final waiter is gone.
use std::{
    collections::HashMap,
    sync::{Arc, Mutex, OnceLock, Weak},
};

use tokio::sync::OnceCell;

use super::*;

#[derive(Eq, Hash, PartialEq)]
struct Key {
    owner: Uuid,
    recording: Option<Uuid>,
    query: String,
}

type Cell = OnceCell<foreground::Result>;
type Flights = Mutex<HashMap<Key, Weak<Cell>>>;
static FLIGHTS: OnceLock<Flights> = OnceLock::new();

pub(super) async fn resolve(
    auth: &AuthClient,
    service: &LyricsService,
    recording: Option<Uuid>,
    query: &LyricsQuery,
) -> foreground::Result {
    let scope = LyricsProfile::open(auth, None)
        .await
        .map_err(|_| LyricsError::LyricsUnavailable)?
        .scope
        .clone();
    let json = serde_json::to_string(query).map_err(|_| LyricsError::LyricsUnavailable)?;
    if json.len() > 4096 {
        return Err(LyricsError::LyricsUnavailable);
    }
    let key = Key {
        owner: scope.import_scope(),
        recording,
        query: json,
    };
    let cell = get(FLIGHTS.get_or_init(Default::default), key)?;
    // Dropping a cancelled leader releases the initializer and permits a
    // remaining waiter to take over; there is no detached fetch task.
    let result = cell
        .get_or_init(|| foreground::resolve(auth, service, &scope, recording, query))
        .await
        .clone();
    if LyricsProfile::open(auth, Some(&scope)).await.is_ok() {
        result
    } else {
        Err(LyricsError::LyricsUnavailable)
    }
}

fn get(flights: &Flights, key: Key) -> Result<Arc<Cell>, LyricsError> {
    let mut pending = flights.lock().map_err(|_| LyricsError::LyricsUnavailable)?;
    pending.retain(|_, cell| cell.strong_count() != 0);
    if let Some(existing) = pending.get(&key).and_then(Weak::upgrade) {
        return Ok(existing);
    }
    if pending.len() >= 64 {
        return Err(LyricsError::LyricsUnavailable);
    }
    let cell = Arc::new(Cell::new());
    pending.insert(key, Arc::downgrade(&cell));
    Ok(cell)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn scopes_and_releases_active_lookup() {
        let flights = Flights::default();
        let key = |query: &str| Key {
            owner: Uuid::nil(),
            recording: None,
            query: query.into(),
        };
        let first = get(&flights, key("track")).unwrap();
        let same = get(&flights, key("track")).unwrap();
        let other = get(&flights, key("other")).unwrap();
        assert!(Arc::ptr_eq(&first, &same));
        assert!(!Arc::ptr_eq(&first, &other));
        let weak = Arc::downgrade(&first);
        drop(first);
        drop(same);
        assert!(weak.upgrade().is_none());
    }

    #[tokio::test]
    async fn overlapping_waiters_initialize_only_once_and_cancelled_init_can_retry() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let cell = Cell::new();
        let calls = AtomicUsize::new(0);
        let load = || async {
            calls.fetch_add(1, Ordering::Relaxed);
            tokio::task::yield_now().await;
            Err(LyricsError::LyricsNotFound)
        };
        let (a, b) = tokio::join!(cell.get_or_init(load), cell.get_or_init(load));
        assert_eq!(
            (a, b),
            (
                &Err(LyricsError::LyricsNotFound),
                &Err(LyricsError::LyricsNotFound)
            )
        );
        assert_eq!(calls.load(Ordering::Relaxed), 1);

        let abandoned = Cell::new();
        assert!(tokio::time::timeout(
            std::time::Duration::ZERO,
            abandoned.get_or_init(std::future::pending)
        )
        .await
        .is_err());
        assert_eq!(
            abandoned.get_or_init(load).await,
            &Err(LyricsError::LyricsNotFound)
        );
        assert_eq!(calls.load(Ordering::Relaxed), 2);
    }
}
