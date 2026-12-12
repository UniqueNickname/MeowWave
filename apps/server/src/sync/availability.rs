use serde_json::json;

use super::*;
use crate::auth::{iso_time, now_ms, ActiveAccount};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Report {
    state: FileState,
    download: Option<DownloadObservation>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DownloadObservation {
    provider: String,
    external_key: String,
    duration_ms: i64,
    placement: Option<DownloadPlacement>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct DownloadPlacement {
    artist: Option<String>,
    album: Option<String>,
    release_date: Option<String>,
    disc: Option<i64>,
    track: Option<i64>,
    artwork_url: Option<String>,
    artist_artwork_url: Option<String>,
}

fn valid_artwork_url(raw: &str) -> bool {
    if raw.len() > 1024 {
        return false;
    }
    reqwest::Url::parse(raw).is_ok_and(|url| {
        url.scheme() == "https"
            && url.host_str() == Some("cdn-images.dzcdn.net")
            && url.port_or_known_default() == Some(443)
            && url.username().is_empty()
            && url.password().is_none()
            && url.path().starts_with("/images/")
            && url.query().is_none()
            && url.fragment().is_none()
    })
}

impl DownloadPlacement {
    fn valid(&self) -> bool {
        [&self.artist, &self.album].into_iter().all(|field| {
            field.as_ref().is_none_or(|value| {
                !value.trim().is_empty()
                    && value.chars().count() <= 300
                    && !value.chars().any(char::is_control)
            })
        }) && self
            .release_date
            .as_ref()
            .is_none_or(|value| value.len() == 4 && value.bytes().all(|byte| byte.is_ascii_digit()))
            && [self.disc, self.track]
                .into_iter()
                .all(|value| value.is_none_or(|number| (1..=99999).contains(&number)))
            && [&self.artwork_url, &self.artist_artwork_url]
                .into_iter()
                .all(|value| value.as_deref().is_none_or(valid_artwork_url))
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum FileState {
    Available,
    Missing,
    Removed,
}

#[derive(sqlx::FromRow)]
struct Row {
    device_id: String,
    recording_id: String,
    state: String,
    version: i64,
    checked_at: i64,
}

#[derive(Serialize, Deserialize)]
pub(super) struct Availability {
    device_id: String,
    pub(super) recording_id: String,
    state: String,
    updated_at: String,
}

impl Row {
    fn availability(self) -> Result<Availability, AuthFailure> {
        Ok(Availability {
            device_id: self.device_id,
            recording_id: self.recording_id,
            state: self.state,
            updated_at: iso_time(self.checked_at)?,
        })
    }
}

pub(super) async fn snapshot_rows(
    database: &mut SqliteConnection,
    user: &str,
    limit: i64,
) -> Result<Vec<(i64, Availability)>, AuthFailure> {
    sqlx::query_as::<_, Row>(
        "SELECT device_id, recording_id, state, version, checked_at
         FROM device_availability WHERE user_id = ? ORDER BY device_id, recording_id LIMIT ?",
    )
    .bind(user)
    .bind(limit)
    .fetch_all(database)
    .await?
    .into_iter()
    .map(|row| Ok((row.version, row.availability()?)))
    .collect()
}

pub(super) async fn list(
    ConnectInfo(source): ConnectInfo<SocketAddr>,
    State(sync): State<Arc<SyncState>>,
    headers: HeaderMap,
    query: Result<Query<PageQuery>, QueryRejection>,
) -> Result<Response, AuthFailure> {
    local_peer(source)?;
    let Query(query) = query.map_err(|_| AuthFailure::Validation)?;
    let limit = query.limit()?;
    let mut transaction = sync.database.begin().await?;
    let account = require_active(&mut *transaction, &headers).await?;
    let context = format!("availability/{}", account.user_id);
    let (device, recording): (String, String) = query
        .cursor
        .as_deref()
        .map(|cursor| sync.decode(cursor, context.as_bytes()))
        .transpose()?
        .unwrap_or_default();
    let mut rows: Vec<Row> = sqlx::query_as(
        "SELECT device_id, recording_id, state, version, checked_at
         FROM device_availability WHERE user_id = ? AND (device_id, recording_id) > (?, ?)
         ORDER BY device_id, recording_id LIMIT ?",
    )
    .bind(account.user_id)
    .bind(device)
    .bind(recording)
    .bind(i64::from(limit) + 1)
    .fetch_all(&mut *transaction)
    .await?;
    transaction.commit().await?;
    let has_more = rows.len() > usize::from(limit);
    rows.truncate(usize::from(limit));
    let next_cursor = if has_more {
        let last = rows.last().ok_or(AuthFailure::Unavailable)?;
        Some(sync.encode((&last.device_id, &last.recording_id), context.as_bytes())?)
    } else {
        None
    };
    let items = rows
        .into_iter()
        .map(Row::availability)
        .collect::<Result<Vec<_>, _>>()?;
    let mut page = json!({"items":items, "has_more":has_more});
    if let Some(cursor) = next_cursor {
        page["next_cursor"] = json!(cursor);
    }
    Ok(([(header::CACHE_CONTROL, "no-store")], Json(page)).into_response())
}

pub(super) enum Outcome {
    Applied(i64, Availability),
    Duplicate(i64, Availability),
    Conflict(i64, Option<Availability>),
}

// The report records successful acquisition of a known exact source, not a
// permission grant. Prioritize a fresh download over speculative intents.
async fn observe_download(
    database: &mut SqliteConnection,
    recording: &str,
    report: &DownloadObservation,
) -> Result<(), AuthFailure> {
    if !(1..=1_205_000).contains(&report.duration_ms)
        || report
            .placement
            .as_ref()
            .is_some_and(|value| !value.valid())
    {
        return Err(AuthFailure::Validation);
    }
    let source: String = sqlx::query_scalar(
        "WITH RECURSIVE linked(id) AS (
             SELECT ?1 UNION SELECT r.id FROM recordings r JOIN linked ON r.merged_to = linked.id
         )
         SELECT s.id FROM recording_sources s JOIN linked ON linked.id = s.recording_id
         WHERE s.provider = ?2 AND s.external_key = ?3",
    )
    .bind(recording)
    .bind(&report.provider)
    .bind(&report.external_key)
    .fetch_optional(&mut *database)
    .await?
    .ok_or(AuthFailure::Validation)?;
    let now = now_ms().ok_or(AuthFailure::Unavailable)?;
    let placement = report
        .placement
        .as_ref()
        .map(serde_json::to_string)
        .transpose()
        .map_err(|_| AuthFailure::Validation)?;
    sqlx::query(
        "INSERT INTO storage_source_observations (source_id, duration_ms, observed_at, placement)
         VALUES (?, ?, ?, ?) ON CONFLICT(source_id) DO UPDATE SET
             duration_ms = excluded.duration_ms, observed_at = excluded.observed_at,
             placement = coalesce(excluded.placement, storage_source_observations.placement)",
    )
    .bind(source)
    .bind(report.duration_ms)
    .bind(now)
    .bind(placement)
    .execute(&mut *database)
    .await?;
    sqlx::query(
        "INSERT INTO storage_recording_intents VALUES (?, ?)
         ON CONFLICT(recording_id) DO NOTHING",
    )
    .bind(recording)
    .bind(now)
    .execute(&mut *database)
    .await?;
    sqlx::query(
        "INSERT INTO storage_jobs (id, recording_id, kind, created_at, priority)
         SELECT lower(hex(randomblob(16))), ?1, 'resolve', ?2, 10
         WHERE NOT EXISTS (
             SELECT 1 FROM storage_jobs WHERE recording_id = ?1
                 AND status = 'cancelled' AND error_code = 'OWNER_CANCELLED'
         ) AND NOT EXISTS (
             SELECT 1 FROM storage_jobs WHERE recording_id = ?1
                 AND kind IN ('resolve', 'audio') AND status IN ('queued', 'running', 'retry')
         ) AND NOT EXISTS (
             SELECT 1 FROM audio_assets a JOIN storage_audio_objects l ON l.asset_id = a.id
             JOIN storage_objects o ON (o.node_id, o.object_key) = (l.node_id, l.object_key)
             JOIN storage_asset_permissions p ON p.asset_id = a.id
             JOIN storage_nodes n ON n.id = o.node_id
             WHERE n.enabled = 1 AND n.revoked_at IS NULL AND a.recording_id = ?1 AND a.verification_state = 'verified' AND o.status = 'ready'
         ) ON CONFLICT DO NOTHING",
    )
    .bind(recording)
    .bind(now)
    .execute(&mut *database)
    .await?;
    sqlx::query(
        "UPDATE storage_jobs SET priority = max(priority, 10)
         WHERE recording_id = ? AND kind IN ('resolve', 'audio') AND status IN ('queued', 'retry')",
    )
    .bind(recording)
    .execute(database)
    .await?;
    Ok(())
}

pub(super) async fn apply(
    database: &mut SqliteConnection,
    account: &ActiveAccount,
    recording: &str,
    base_version: i64,
    report: Report,
) -> Result<Outcome, AuthFailure> {
    if base_version < 0 {
        return Err(AuthFailure::Validation);
    }
    let exists: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM recordings WHERE id = ?)")
        .bind(recording)
        .fetch_one(&mut *database)
        .await?;
    if !exists {
        return Err(AuthFailure::TrackNotFound);
    }
    let state = match report.state {
        FileState::Available => "available",
        FileState::Missing => "missing",
        FileState::Removed => "removed",
    };
    if report.download.is_some() && state != "available" {
        return Err(AuthFailure::Validation);
    }
    let previous: Option<Row> = sqlx::query_as(
        "SELECT device_id, recording_id, state, version, checked_at
         FROM device_availability WHERE user_id = ? AND device_id = ? AND recording_id = ?",
    )
    .bind(&account.user_id)
    .bind(&account.device_id)
    .bind(recording)
    .fetch_optional(&mut *database)
    .await?;
    let version = previous.as_ref().map_or(0, |row| row.version);
    match previous {
        Some(row) if row.state == state => {
            if let Some(download) = &report.download {
                observe_download(database, recording, download).await?;
            }
            return Ok(Outcome::Duplicate(version, row.availability()?));
        }
        previous if version != base_version => {
            return Ok(Outcome::Conflict(
                version,
                previous.map(Row::availability).transpose()?,
            ));
        }
        _ => {}
    }
    if let Some(download) = &report.download {
        observe_download(database, recording, download).await?;
    }
    let version = version.checked_add(1).ok_or(AuthFailure::Unavailable)?;
    let checked_at = now_ms().ok_or(AuthFailure::Unavailable)?;
    sqlx::query(
        "INSERT INTO device_availability (user_id, device_id, recording_id, state, version, checked_at)
         VALUES (?, ?, ?, ?, ?, ?) ON CONFLICT (device_id, recording_id)
         DO UPDATE SET state = excluded.state, version = excluded.version, checked_at = excluded.checked_at",
    )
    .bind(&account.user_id)
    .bind(&account.device_id)
    .bind(recording)
    .bind(state)
    .bind(version)
    .bind(checked_at)
    .execute(&mut *database)
    .await?;
    let availability = Availability {
        device_id: account.device_id.clone(),
        recording_id: recording.to_owned(),
        state: state.to_owned(),
        updated_at: iso_time(checked_at)?,
    };
    sqlx::query(
        "INSERT INTO change_log (audience_id, scope, kind, entity_key, version, payload, operation, created_at)
         VALUES (?, 'personal', 'availability', ?, ?, ?, 'upsert', ?)",
    )
    .bind(&account.user_id)
    .bind(recording)
    .bind(version)
    .bind(serde_json::to_string(&availability).map_err(|_| AuthFailure::Unavailable)?)
    .bind(checked_at)
    .execute(&mut *database)
    .await?;
    Ok(Outcome::Applied(version, availability))
}
