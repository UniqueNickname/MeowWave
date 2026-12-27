//! Bounded native counters. Never store a query, media ID, URL or listening event.
use std::{
    collections::{BTreeMap, VecDeque},
    sync::{LazyLock, Mutex},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use meowwave_native_music::{MusicError, MusicProvider};
use serde::Serialize;
use sqlx::{Connection, SqliteConnection};
use uuid::Uuid;

use super::windows::token;
use crate::library::local_profile::ProfileScope;

const LIMIT: usize = 2048;
const WINDOW: i64 = 24 * 60 * 60 * 1000;
static STATE: LazyLock<Mutex<History>> = LazyLock::new(|| Mutex::new(History::default()));

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Operation {
    Search,
    Check,
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Outcome {
    Success,
    NoMatch,
    Canceled,
    Disabled,
    Unsupported,
    Timeout,
    RateLimited,
    Unavailable,
    Authentication,
}

impl Outcome {
    pub(crate) fn music(error: MusicError) -> Self {
        match error {
            MusicError::ProviderTimeout => Self::Timeout,
            MusicError::DiscoveryBusy => Self::RateLimited,
            MusicError::ProviderAuthenticationRequired | MusicError::AuthRequired => {
                Self::Authentication
            }
            _ => Self::Unavailable,
        }
    }

    fn skipped(self) -> bool {
        matches!(self, Self::Disabled | Self::Unsupported | Self::Canceled)
    }
}

struct Event {
    id: Uuid,
    provider: MusicProvider,
    operation: Operation,
    outcome: Outcome,
    at: i64,
    ms: u64,
}

#[derive(Default)]
struct History {
    scope: Option<Uuid>,
    events: VecDeque<Event>,
}

#[derive(Default, Serialize)]
struct Summary {
    outcomes: BTreeMap<Outcome, u32>,
    attempts: u32,
    successes: u32,
    failures: u32,
    mean_ms: Option<u64>,
    last_error: Option<Outcome>,
    last_error_at_ms: Option<i64>,
    samples: u32,
    #[serde(skip)]
    total_ms: u64,
}

impl History {
    fn select(&mut self, scope: Uuid) {
        if self.scope != Some(scope) {
            self.scope = Some(scope);
            self.events.clear();
        }
    }

    fn trim(&mut self, now: i64) {
        self.events
            .retain(|entry| entry.at > now.saturating_sub(WINDOW));
    }

    fn record(&mut self, scope: Uuid, entry: Event) {
        if self.scope != Some(scope) {
            return;
        }
        self.trim(entry.at);
        if let Some(index) = self.events.iter().position(|old| {
            old.id == entry.id && old.provider == entry.provider && old.operation == entry.operation
        }) {
            // One terminal result per provider operation. A later success
            // wins over an earlier unsuccessful attempt.
            let old = &self.events[index];
            if old.outcome == Outcome::Success
                || (entry.outcome.skipped() && !old.outcome.skipped())
            {
                return;
            }
            self.events.remove(index);
        }
        if self.events.len() == LIMIT {
            self.events.pop_front();
        }
        self.events.push_back(entry);
    }

    fn report(&mut self, now: i64) -> serde_json::Value {
        self.trim(now);
        let mut groups = BTreeMap::<_, BTreeMap<_, Summary>>::new();
        for event in &self.events {
            let row = groups
                .entry(event.provider.as_str())
                .or_default()
                .entry(event.operation)
                .or_default();
            *row.outcomes.entry(event.outcome).or_default() += 1;
            if event.outcome.skipped() {
                continue;
            }
            row.attempts += 1;
            if event.outcome == Outcome::Success {
                row.successes += 1;
                row.samples += 1;
                row.total_ms = row.total_ms.saturating_add(event.ms);
            } else {
                row.failures += 1;
                row.last_error = Some(event.outcome);
                row.last_error_at_ms = Some(event.at);
            }
        }
        for row in groups.values_mut().flat_map(BTreeMap::values_mut) {
            if row.samples >= 3 {
                row.mean_ms = Some(row.total_ms / u64::from(row.samples));
            }
        }
        serde_json::json!(groups)
    }
}

pub(crate) fn select(scope: &ProfileScope) {
    if let Ok(mut history) = STATE.lock() {
        history.select(token(scope));
    }
}

pub(crate) fn record(
    scope: &ProfileScope,
    id: Uuid,
    provider: MusicProvider,
    operation: Operation,
    outcome: Outcome,
    started: Instant,
) {
    if let Ok(mut history) = STATE.lock() {
        history.record(
            token(scope),
            Event {
                id,
                provider,
                operation,
                outcome,
                at: now_ms(),
                ms: elapsed_ms(started.elapsed()),
            },
        );
    }
}

fn elapsed_ms(duration: Duration) -> u64 {
    duration.as_millis().try_into().unwrap_or(u64::MAX)
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
        .try_into()
        .unwrap_or(i64::MAX)
}

#[derive(sqlx::FromRow, Serialize)]
struct InventoryRow {
    origin: String,
    files: i64,
    bytes: i64,
}

async fn inventory(db: &mut SqliteConnection) -> Result<Vec<InventoryRow>, sqlx::Error> {
    sqlx::query_as(
        "SELECT CASE
             WHEN json_extract(provenance,'$.origin.provider') IN ('youtube','soundcloud','hitmos_fm','bandcamp','netease','khinsider','vk_music')
                THEN json_extract(provenance,'$.origin.provider')
             WHEN json_extract(provenance,'$.downloaded_via')='manual' THEN 'manual'
             WHEN json_extract(provenance,'$.downloaded_via')='local_import' THEN 'import'
             WHEN legacy_source_provider IS NOT NULL THEN legacy_source_provider
             WHEN provenance IS NULL AND catalog_payload IS NOT NULL THEN 'import'
             ELSE 'unknown' END AS origin,
             count(*) AS files, sum(CASE WHEN copy_number=1 THEN size_bytes ELSE 0 END) AS bytes
         FROM (SELECT *, row_number() OVER (PARTITION BY sha256 ORDER BY saved_at, recording_id) AS copy_number
               FROM managed_audio) GROUP BY origin ORDER BY files DESC, origin",
    )
    .fetch_all(db)
    .await
}

pub(super) async fn snapshot(
    auth: &crate::auth::AuthClient,
    db: &mut SqliteConnection,
    scope: &ProfileScope,
) -> Result<serde_json::Value, &'static str> {
    let unavailable = |_| "SOURCE_SETTINGS_IO";
    let mut snapshot = db.begin().await.map_err(unavailable)?;
    let mut files = inventory(&mut snapshot).await.map_err(unavailable)?;
    let linked = crate::library::local_audio::linked_inventory::LinkedInventory::read(
        &mut snapshot,
        &scope.path,
    )
    .await
    .map_err(|_| "SOURCE_SETTINGS_IO")?;
    snapshot.commit().await.map_err(unavailable)?;
    let (linked_files, linked_bytes) =
        tauri::async_runtime::spawn_blocking(move || linked.totals())
            .await
            .map_err(|_| "SOURCE_SETTINGS_IO")?;
    if linked_files > 0 {
        if let Some(import) = files.iter_mut().find(|row| row.origin == "import") {
            import.files = import.files.saturating_add(linked_files);
            import.bytes = import.bytes.saturating_add(linked_bytes);
        } else {
            files.push(InventoryRow {
                origin: "import".to_owned(),
                files: linked_files,
                bytes: linked_bytes,
            });
        }
        files.sort_by(|a, b| b.files.cmp(&a.files).then_with(|| a.origin.cmp(&b.origin)));
    }
    let _lease = crate::library::local_profile::hold_profile_scope(auth, scope)
        .await
        .map_err(|_| "SOURCE_SETTINGS_PROFILE")?;
    let mut history = STATE.lock().map_err(|_| "SOURCE_SETTINGS_IO")?;
    history.select(token(scope));
    Ok(serde_json::json!({
        "files": files,
        "operations": history.report(now_ms()),
        "window_hours": WINDOW / 3_600_000,
        "event_limit": LIMIT,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_terminal_operations_not_retries_and_discards_old_or_other_profile_events() {
        let mut history = History::default();
        let account = Uuid::new_v4();
        let other = Uuid::new_v4();
        history.select(account);
        let id = Uuid::new_v4();
        let item = |id, outcome, at| Event {
            id,
            provider: MusicProvider::Soundcloud,
            operation: Operation::Search,
            outcome,
            at,
            ms: 12,
        };
        history.record(account, item(id, Outcome::Timeout, 20));
        history.record(account, item(id, Outcome::Success, 23));
        history.record(account, item(Uuid::new_v4(), Outcome::Canceled, 25));
        history.record(other, item(Uuid::new_v4(), Outcome::Unavailable, 26));
        let summary = &history.report(26)["soundcloud"]["search"];
        assert_eq!(summary["attempts"], 1);
        assert_eq!(summary["successes"], 1);
        assert_eq!(summary["outcomes"]["canceled"], 1);
        assert!(summary["mean_ms"].is_null());
        assert_eq!(history.report(30 + WINDOW), serde_json::json!({}));
        for _ in 0..=LIMIT {
            history.record(account, item(Uuid::new_v4(), Outcome::Success, 30 + WINDOW));
        }
        assert_eq!(history.events.len(), LIMIT);
        assert_eq!(
            history.report(30 + WINDOW)["soundcloud"]["search"]["mean_ms"],
            12
        );
        history.select(other);
        assert!(history.events.is_empty());
    }

    #[tokio::test]
    async fn inventory_is_grouped_by_origin_and_preserves_unknown_files() {
        let mut db = SqliteConnection::connect("sqlite::memory:").await.unwrap();
        sqlx::raw_sql(
            "CREATE TABLE managed_audio (size_bytes INTEGER NOT NULL, provenance TEXT, legacy_source_provider TEXT, catalog_payload TEXT);
             INSERT INTO managed_audio VALUES (20,NULL,NULL,NULL), (5,'{\"downloaded_via\":\"manual\"}',NULL,NULL),
             (10,'{\"downloaded_via\":\"local_import\"}',NULL,NULL), (40,'{\"origin\":{\"provider\":\"youtube\"},\"downloaded_via\":\"storage\"}',NULL,NULL),
             (60,NULL,NULL,'{}'), (25,NULL,'soundcloud',NULL);
             WITH RECURSIVE n(x) AS (SELECT 1 UNION ALL SELECT x+1 FROM n WHERE x<10000)
             INSERT INTO managed_audio SELECT 10,NULL,NULL,NULL FROM n;
             ALTER TABLE managed_audio ADD COLUMN sha256 BLOB;
             ALTER TABLE managed_audio ADD COLUMN saved_at INTEGER;
             ALTER TABLE managed_audio ADD COLUMN recording_id TEXT;
             UPDATE managed_audio SET sha256=randomblob(32), saved_at=rowid, recording_id=cast(rowid AS TEXT);
             INSERT INTO managed_audio SELECT size_bytes, NULL, NULL, NULL, sha256, 20000, 'alias'
                 FROM managed_audio WHERE size_bytes=40;",
        ).execute(&mut db).await.unwrap();
        let grouped = inventory(&mut db).await.unwrap();
        assert_eq!(grouped.len(), 5);
        assert!(grouped
            .iter()
            .any(|row| row.origin == "import" && row.files == 2 && row.bytes == 70));
        assert!(grouped
            .iter()
            .any(|row| row.origin == "soundcloud" && row.files == 1 && row.bytes == 25));
        assert_eq!(
            (
                grouped[0].origin.as_str(),
                grouped[0].files,
                grouped[0].bytes
            ),
            ("unknown", 10002, 100020)
        );
        assert!(grouped
            .iter()
            .any(|row| row.origin == "youtube" && row.bytes == 40));
    }
}

#[cfg(test)]
mod migration_tests;
