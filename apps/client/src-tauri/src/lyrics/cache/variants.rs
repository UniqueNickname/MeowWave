//! Bounded profile-local LRCLIB alternatives; the Storage sidecar still
//! reads only the backward-compatible current entry.
use super::*;

const KEEP: i64 = 3;

fn prefix() -> String {
    format!(
        "tournament-{}:%",
        meowwave_native_music::lyrics::tournament::REVISION
    )
}

pub(in crate::lyrics) async fn retain_variant(
    profile: &mut LyricsProfile<'_>,
    recording: Uuid,
    policy: &ProviderPolicy,
    query: &LyricsQuery,
    candidate: &ResolvedLyrics,
) -> Result<(), LyricsError> {
    retain(&mut profile.database, recording, policy, query, candidate).await
}

async fn retain(
    db: &mut SqliteConnection,
    recording: Uuid,
    policy: &ProviderPolicy,
    query: &LyricsQuery,
    candidate: &ResolvedLyrics,
) -> Result<(), LyricsError> {
    if policy.name != "lrclib" || !policy.can_read_offline() {
        return Ok(());
    }
    let Some(metadata) = candidate
        .metadata
        .as_ref()
        .filter(|m| m.valid(&policy.name, &candidate.text, query.duration_ms))
    else {
        return Ok(());
    };
    let id = metadata
        .external_id
        .as_deref()
        .filter(|id| id.bytes().all(|byte| byte.is_ascii_digit()))
        .unwrap_or("");
    let format = match candidate.text.format {
        super::super::LyricsFormat::Plain => "plain",
        super::super::LyricsFormat::Lrc => "lrc",
    };
    let version = format!(
        "tournament-{}:{}:{id}:{format}",
        meowwave_native_music::lyrics::tournament::REVISION,
        metadata.text_hash
    );
    write_version(&mut *db, recording, policy, query, candidate, &version).await?;
    sqlx::query(
        "DELETE FROM text_cache WHERE recording_id=?1 AND provider=?2 AND locale=?3 AND version LIKE ?4
         AND rowid NOT IN (SELECT rowid FROM text_cache WHERE recording_id=?1 AND provider=?2
           AND locale=?3 AND version LIKE ?4 ORDER BY rowid DESC LIMIT ?5)",
    )
    .bind(recording.to_string()).bind(&policy.name).bind(LOCALE).bind("tournament-%")
    .bind(KEEP).execute(&mut *db).await.map_err(|_| LyricsError::LyricsUnavailable)?;
    Ok(())
}

pub(in crate::lyrics) async fn read_variants(
    profile: &mut LyricsProfile<'_>,
    recording: Uuid,
    policy: &ProviderPolicy,
    query: &LyricsQuery,
) -> Vec<ResolvedLyrics> {
    read(&mut profile.database, recording, policy, query).await
}

async fn read(
    db: &mut SqliteConnection,
    recording: Uuid,
    policy: &ProviderPolicy,
    query: &LyricsQuery,
) -> Vec<ResolvedLyrics> {
    if policy.name != "lrclib" || !policy.can_read_offline() {
        return Vec::new();
    }
    let Ok(now) = now_ms() else { return Vec::new() };
    let rows: Vec<(String, Option<i64>, i64)> = sqlx::query_as(
        "SELECT payload,expires_at,offset_ms FROM text_cache WHERE recording_id=? AND provider=?
           AND locale=? AND version LIKE ? AND length(payload)<=? ORDER BY rowid DESC LIMIT ?",
    )
    .bind(recording.to_string())
    .bind(&policy.name)
    .bind(LOCALE)
    .bind(prefix())
    .bind(MAX_ENTRY as i64)
    .bind(KEEP)
    .fetch_all(&mut *db)
    .await
    .unwrap_or_default();
    rows.into_iter()
        .filter_map(|(payload, expires, offset)| {
            let expires = match expires {
                Some(expiry) => Some(u64::try_from(expiry).ok()?),
                None => None,
            };
            if expires.is_some_and(|expiry| expiry <= now)
                || !policy.cache_is_valid(expires, now)
                || payload.len() > MAX_ENTRY
            {
                return None;
            }
            let mut entry: Entry = serde_json::from_str(&payload).ok()?;
            if !entry.valid(Some(query)) || offset != entry.text.offset_ms {
                return None;
            }
            entry.retain_metadata(recording, &policy.name);
            entry.metadata.as_ref()?;
            Some(ResolvedLyrics {
                text: entry.text,
                original: entry.original,
                metadata: entry.metadata,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use meowwave_native_music::lyrics::{lrclib::LrclibAdapter, provider::LyricsProvider};
    use sqlx::Connection;

    #[tokio::test]
    async fn retains_only_bounded_authorized_variants_of_the_exact_query() {
        let mut db = SqliteConnection::connect("sqlite::memory:").await.unwrap();
        sqlx::raw_sql(include_str!("../../../migrations/0019_text_cache.sql"))
            .execute(&mut db)
            .await
            .unwrap();
        let id = Uuid::new_v4();
        let adapter = LrclibAdapter::new(true);
        let mut query = LyricsQuery {
            title: "Fixture".into(),
            artist: "Example".into(),
            duration_ms: Some(180_000),
            album: None,
            external_id: None,
            version_kind: None,
        };
        let response = |i| {
            serde_json::to_vec(&serde_json::json!([{
                "id":i,"trackName":"Fixture","artistName":"Example","duration":180,
                "plainLyrics":format!("Test line {i}"),"instrumental":false
            }]))
            .unwrap()
        };
        let first = adapter.decode(&query, &response(1)).unwrap();
        write(&mut db, id, adapter.policy(), &query, &first)
            .await
            .unwrap();
        for i in 1..=5 {
            let value = adapter.decode(&query, &response(i)).unwrap();
            retain(&mut db, id, adapter.policy(), &query, &value)
                .await
                .unwrap();
        }
        retain(
            &mut db,
            id,
            &meowwave_native_music::lyrics::lrc_red::policy(true),
            &query,
            &first,
        )
        .await
        .unwrap();
        let candidates = read(&mut db, id, adapter.policy(), &query).await;
        assert_eq!(candidates.len(), 3);
        assert_eq!(candidates[0].text.lines[0].text, "Test line 5");
        let current = super::super::read(&mut db, id, adapter.policy(), Some(&query))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(current.lines[0].text, "Test line 1");
        query.version_kind = Some("live".into());
        assert!(read(&mut db, id, adapter.policy(), &query).await.is_empty());
        assert_eq!(
            sqlx::query_scalar::<_, i64>("SELECT count(*) FROM text_cache")
                .fetch_one(&mut db)
                .await
                .unwrap(),
            4
        );
    }
}
