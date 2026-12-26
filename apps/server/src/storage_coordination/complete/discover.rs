//! Register independently discovered descriptors only for a live audio lease.
use super::{
    authenticate_node, json, now_ms, respond, search_identity, target, Lease, StorageState,
};
use crate::auth::{local_peer, AuthFailure};
use axum::{
    extract::{rejection::JsonRejection, ConnectInfo, State},
    http::{HeaderMap, StatusCode},
    response::Response,
    Json,
};
use meowwave_native_music::{
    provider_registry::central::{SourceOperation, SourceSurface},
    source_resolution::{descriptor_provider, storage_search_plan},
    ExternalTrack,
};
use serde::Deserialize;
use sqlx::{Sqlite, Transaction};
use std::{net::SocketAddr, sync::Arc};
use uuid::Uuid;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Input {
    lease: Lease,
    candidate: ExternalTrack,
    measured_duration_ms: i64,
}

fn bounded_text(value: &str) -> bool {
    value.len() <= 1024 && !value.chars().any(char::is_control)
}

fn matches(
    artist: &str,
    title: &str,
    duration_ms: i64,
    aliases: &[String],
    candidate: &ExternalTrack,
    measured: i64,
) -> bool {
    (1..=1_205_000).contains(&measured)
        && duration_ms.abs_diff(measured) <= 5000
        && candidate.provider.valid_id(&candidate.external_id)
        && descriptor_provider(candidate.provider.as_str(), &candidate.external_id).is_some()
        && bounded_text(&candidate.title)
        && candidate.channel.as_deref().is_none_or(bounded_text)
        && candidate.artists.len() <= 16
        && candidate.artists.iter().all(|artist| bounded_text(artist))
        && u64::try_from(duration_ms)
            .ok()
            .and_then(|duration| storage_search_plan(artist, title, duration, aliases))
            .is_some_and(|plan| plan.matches(candidate))
}

// The global descriptor key is unique. Never reassign it to another recording,
// even if an untrusted adapter reports matching metadata for the leased item.
async fn record_source(
    tx: &mut Transaction<'_, Sqlite>,
    recording: &str,
    candidate: &ExternalTrack,
    measured: i64,
    now: i64,
) -> Result<Option<String>, AuthFailure> {
    sqlx::query(
        "INSERT INTO recording_sources (id, recording_id, provider, external_key)
         VALUES (?, ?, ?, ?) ON CONFLICT(provider, external_key) DO NOTHING",
    )
    .bind(Uuid::new_v4().to_string())
    .bind(recording)
    .bind(candidate.provider.as_str())
    .bind(&candidate.external_id)
    .execute(&mut **tx)
    .await?;
    let id: Option<String> = sqlx::query_scalar(
        "WITH RECURSIVE linked(id) AS (
           SELECT ?1 UNION SELECT r.id FROM recordings r JOIN linked ON r.merged_to=linked.id
         )
         SELECT s.id FROM recording_sources s JOIN linked ON linked.id=s.recording_id
         WHERE s.provider=?2 AND s.external_key=?3",
    )
    .bind(recording)
    .bind(candidate.provider.as_str())
    .bind(&candidate.external_id)
    .fetch_optional(&mut **tx)
    .await?;
    if let Some(id) = &id {
        sqlx::query(
            "INSERT INTO storage_source_observations (source_id, duration_ms, observed_at)
             VALUES (?, ?, ?) ON CONFLICT(source_id) DO UPDATE SET
             duration_ms=excluded.duration_ms, observed_at=excluded.observed_at",
        )
        .bind(id)
        .bind(measured)
        .bind(now)
        .execute(&mut **tx)
        .await?;
    }
    Ok(id)
}

pub(super) async fn register(
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    State(state): State<Arc<StorageState>>,
    headers: HeaderMap,
    input: Result<Json<Input>, JsonRejection>,
) -> Result<Response, AuthFailure> {
    local_peer(peer)?;
    let Json(input) = input.map_err(|_| AuthFailure::Validation)?;
    let mut tx = state.database.begin_with("BEGIN IMMEDIATE").await?;
    let node = authenticate_node(&mut tx, &headers, input.lease.generation).await?;
    let now = now_ms().ok_or(AuthFailure::Unavailable)?;
    let item = target(&mut tx, &input.lease, &node, now).await?;
    let recording = item
        .recording_id
        .as_deref()
        .ok_or(AuthFailure::Validation)?;
    if !matches!(item.kind.as_str(), "resolve" | "audio") {
        return Err(AuthFailure::Validation);
    }
    if let Some(selected) = item.manual_youtube_id.as_deref() {
        // This is the explicitly chosen descriptor, not a discovery result.
        // A duration override is available only on this exact fenced job.
        if input.candidate.provider != meowwave_native_music::MusicProvider::Youtube
            || input.candidate.external_id != selected
            || !input.candidate.provider.valid_id(selected)
            || !(1..=1_205_000).contains(&input.measured_duration_ms)
            || (!item.manual_ignore_duration
                && !item
                    .duration_ms
                    .is_some_and(|expected| expected.abs_diff(input.measured_duration_ms) <= 5000))
        {
            return Err(AuthFailure::Validation);
        }
    } else {
        let identity = search_identity(&mut tx, Some(recording)).await?;
        let artist = identity.artist.as_deref().ok_or(AuthFailure::Validation)?;
        let title = item.title.as_deref().ok_or(AuthFailure::Validation)?;
        let duration = item.duration_ms.ok_or(AuthFailure::Validation)?;
        if !matches(
            artist,
            title,
            duration,
            &identity.aliases,
            &input.candidate,
            input.measured_duration_ms,
        ) {
            return Err(AuthFailure::Validation);
        }
    }
    let policy = crate::source_policy::for_surface(&mut tx, SourceSurface::Storage).await?;
    if !policy.allows(SourceOperation::Download, input.candidate.provider.into())
        || !super::source_preferences::allows(&item, input.candidate.provider)?
    {
        return Err(AuthFailure::Forbidden);
    }
    let id = record_source(
        &mut tx,
        recording,
        &input.candidate,
        input.measured_duration_ms,
        now,
    )
    .await?;
    tx.commit().await?;
    Ok(respond(StatusCode::OK, Some(json!({"source_id": id}))))
}

#[cfg(test)]
mod tests {
    use super::*;
    use meowwave_native_music::MusicProvider;
    use sqlx::{Connection, SqliteConnection};

    fn candidate() -> ExternalTrack {
        ExternalTrack {
            provider: MusicProvider::Soundcloud,
            external_id: "123".into(),
            title: "Synthetic Song".into(),
            channel: None,
            artists: vec!["Synthetic Artist".into()],
            duration_ms: Some(180_000),
        }
    }

    #[test]
    fn registration_requires_identity_and_measured_duration() {
        let good = candidate();
        let admit = |track: &ExternalTrack, measured| {
            matches(
                "Synthetic Artist",
                "Synthetic Song",
                180_000,
                &["Approved Alias".into()],
                track,
                measured,
            )
        };
        assert!(admit(&good, 180_000));
        assert!(!admit(&good, 186_000));
        let mut alias = good.clone();
        alias.artists = vec!["Approved Alias".into()];
        assert!(admit(&alias, 180_000));
        let mut wrong = good.clone();
        wrong.title.push_str(" (Remix)");
        assert!(!admit(&wrong, 180_000));
        let mut wrong = good.clone();
        wrong.artists = vec!["Different Artist".into()];
        assert!(!admit(&wrong, 180_000));
        let mut wrong = good;
        wrong.external_id = "http://example.test/anything".into();
        assert!(!admit(&wrong, 180_000));
    }

    #[tokio::test]
    async fn repeated_registration_preserves_descriptor_and_never_steals_it() {
        let mut db = SqliteConnection::connect("sqlite::memory:").await.unwrap();
        sqlx::raw_sql(
            "CREATE TABLE recordings (id TEXT PRIMARY KEY, merged_to TEXT);
             CREATE TABLE recording_sources (id TEXT PRIMARY KEY, recording_id TEXT,
               provider TEXT, external_key TEXT, UNIQUE(provider, external_key));
             CREATE TABLE storage_source_observations (source_id TEXT PRIMARY KEY,
               duration_ms INT, observed_at INT);
             INSERT INTO recordings VALUES ('a',NULL), ('b',NULL), ('old','a');",
        )
        .execute(&mut db)
        .await
        .unwrap();
        let mut tx = db.begin().await.unwrap();
        let track = candidate();
        let first = record_source(&mut tx, "old", &track, 180_000, 10)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            record_source(&mut tx, "a", &track, 179_000, 20)
                .await
                .unwrap(),
            Some(first.clone())
        );
        assert!(record_source(&mut tx, "b", &track, 181_000, 30)
            .await
            .unwrap()
            .is_none());
        let row: (String, i64, i64) = sqlx::query_as(
            "SELECT s.recording_id, o.duration_ms, o.observed_at
             FROM recording_sources s JOIN storage_source_observations o ON o.source_id=s.id
             WHERE s.id=?",
        )
        .bind(first)
        .fetch_one(&mut *tx)
        .await
        .unwrap();
        assert_eq!(row, ("old".into(), 179_000, 20));
    }
}
