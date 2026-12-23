use serde_json::json;

use super::{
    daily::{day_label, DAY_MS},
    MAX_MS,
};
use crate::{auth::now_ms, sync::*};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::sync) struct StatsQuery {
    cursor: Option<String>,
    limit: Option<u16>,
    days: Option<u16>,
    #[serde(default)]
    dimension: Dimension,
}

#[derive(Clone, Copy, Default, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Dimension {
    #[default]
    Recording,
    Artist,
    Context,
}

impl Dimension {
    fn as_str(self) -> &'static str {
        match self {
            Self::Recording => "recording",
            Self::Artist => "artist",
            Self::Context => "context",
        }
    }
}

#[derive(Deserialize, Serialize)]
struct Cursor {
    end_ms: i64,
    listened_ms: i64,
    key: String,
}

#[derive(Serialize, sqlx::FromRow)]
struct StatRow {
    dimension: String,
    key: String,
    listened_ms: i64,
    qualified: i64,
    full: i64,
    quick_skips: i64,
    repeats: i64,
}

pub(in crate::sync) async fn list_stats(
    ConnectInfo(source): ConnectInfo<SocketAddr>,
    State(sync): State<Arc<SyncState>>,
    headers: HeaderMap,
    query: Result<Query<StatsQuery>, QueryRejection>,
) -> Result<Response, AuthFailure> {
    local_peer(source)?;
    let Query(query) = query.map_err(|_| AuthFailure::Validation)?;
    let limit = usize::from(page_limit(query.limit, query.cursor.as_deref())?);
    if !matches!(query.days, None | Some(7 | 30 | 90)) {
        return Err(AuthFailure::Validation);
    }

    let mut transaction = sync.database.begin().await?;
    let account = require_active(&mut *transaction, &headers).await?;
    let dimension = query.dimension.as_str();
    let (epoch, revision, credit_revision): (String, i64, Option<i64>) = sqlx::query_as(
        "SELECT epoch, coalesce((SELECT revision FROM listening_stats_revisions WHERE user_id = ?1), 0),
                CASE WHEN ?2 = 'artist' THEN (SELECT revision FROM listening_credit_revision WHERE singleton = 1) END
         FROM sync_state WHERE singleton = 1",
    )
    .bind(&account.user_id)
    .bind(dimension)
    .fetch_one(&mut *transaction)
    .await?;
    let days = query.days.unwrap_or_default();
    let mut scope = format!(
        "listening/stats/{dimension}/{}/{epoch}/{revision}/{days}",
        account.user_id
    );
    if let Some(credit_revision) = credit_revision {
        scope.push_str(&format!("/{credit_revision}"));
    }
    let cursor: Option<Cursor> = query
        .cursor
        .as_deref()
        .map(|cursor| sync.decode(cursor, scope.as_bytes()))
        .transpose()?;
    let end_ms = match &cursor {
        Some(cursor) => cursor.end_ms,
        None => now_ms().ok_or(AuthFailure::Unavailable)?,
    };
    let mut items = read_rows(
        &mut transaction,
        &account.user_id,
        query.dimension,
        query.days,
        end_ms,
        cursor.as_ref(),
        limit + 1,
    )
    .await?;
    transaction.commit().await?;

    let has_more = items.len() > limit;
    items.truncate(limit);
    let mut page = json!({"items":items, "has_more":has_more});
    if has_more {
        let last = items.last().ok_or(AuthFailure::Unavailable)?;
        page["next_cursor"] = json!(sync.encode(
            Cursor {
                end_ms,
                listened_ms: last.listened_ms,
                key: last.key.clone()
            },
            scope.as_bytes(),
        )?);
    }
    Ok(([(header::CACHE_CONTROL, "no-store")], Json(page)).into_response())
}

async fn read_rows(
    database: &mut SqliteConnection,
    user: &str,
    dimension: Dimension,
    days: Option<u16>,
    end_ms: i64,
    cursor: Option<&Cursor>,
    limit: usize,
) -> Result<Vec<StatRow>, sqlx::Error> {
    let start_ms = days.map(|days| end_ms - i64::from(days) * DAY_MS);
    let first_full_day =
        start_ms.map(|start| start.div_euclid(DAY_MS) + i64::from(start.rem_euclid(DAY_MS) != 0));
    let last_day = end_ms.div_euclid(DAY_MS);
    let first_day = first_full_day
        .map(day_label)
        .transpose()?
        .unwrap_or_default();
    let last_day_label = day_label(last_day)?;

    sqlx::query_as(
        "WITH exact_ranges (lo, hi) AS (
             SELECT coalesce(?4, -9223372036854775808), ?7 WHERE ?12 = 'context'
             UNION ALL SELECT ?4, ?5 WHERE ?12 <> 'context' AND ?4 < ?5
             UNION ALL SELECT ?6, ?7 WHERE ?12 <> 'context' AND ?6 < ?7
         ), parts (key, listened_ms, qualified, full, quick_skips, repeats) AS (
             SELECT bucket, sum(listened_ms), sum(qualified), sum(full), sum(skips), sum(repeats)
             FROM listening_daily WHERE user_id = ?1 AND dimension = 'recording' AND day >= ?2 AND day < ?3
               AND ?12 <> 'context'
             GROUP BY bucket
             UNION ALL
             SELECT CASE WHEN ?12 = 'context' THEN
                       json_extract(a.context, '$.kind') || coalesce('/' || json_extract(a.context, '$.id'), '')
                     ELSE i.recording_id END AS key,
                    sum(min(i.ended_at, e.hi) - max(i.started_at, e.lo)), 0, 0, 0, 0
             FROM exact_ranges e JOIN listening_intervals i ON i.user_id = ?1
               AND i.ended_at > e.lo AND i.ended_at <= e.hi + ?8
               AND i.started_at < e.hi AND i.ended_at > i.started_at
             LEFT JOIN playback_attempts a ON ?12 = 'context'
               AND a.device_id = i.device_id AND a.attempt_id = i.attempt_id AND a.user_id = i.user_id
             GROUP BY key
             UNION ALL
             SELECT CASE WHEN ?12 = 'context' THEN
                       json_extract(a.context, '$.kind') || coalesce('/' || json_extract(a.context, '$.id'), '')
                     ELSE a.recording_id END AS key,
                    0, sum(a.qualified), sum(a.full), sum(a.quick_skip),
                    sum(a.replay_of IS NOT NULL)
             FROM exact_ranges e JOIN playback_attempts a ON a.user_id = ?1
               AND a.started_at >= e.lo AND a.started_at < e.hi
             GROUP BY key
         ), bucket_totals AS (
             SELECT key, sum(listened_ms) AS listened_ms,
                    sum(qualified) AS qualified, sum(full) AS full,
                    sum(quick_skips) AS quick_skips, sum(repeats) AS repeats
             FROM parts GROUP BY key
         ), credited AS (
             SELECT DISTINCT r.key AS recording_id, c.artist_id, r.listened_ms,
                             r.qualified, r.full, r.quick_skips, r.repeats
             FROM bucket_totals r JOIN recording_credits c ON c.recording_id = r.key
             WHERE ?12 = 'artist'
         ), totals (key, listened_ms, qualified, full, quick_skips, repeats) AS (
             SELECT key, listened_ms, qualified, full, quick_skips, repeats
             FROM bucket_totals WHERE ?12 <> 'artist'
             UNION ALL
             SELECT artist_id, sum(listened_ms), sum(qualified), sum(full), sum(quick_skips), sum(repeats)
             FROM credited GROUP BY artist_id
         )
         SELECT ?12 AS dimension, key, listened_ms, qualified, full, quick_skips, repeats FROM totals
         WHERE (listened_ms > 0 OR qualified > 0 OR full > 0 OR quick_skips > 0 OR repeats > 0)
           AND (?9 IS NULL OR listened_ms < ?9 OR (listened_ms = ?9 AND key > ?10))
         ORDER BY listened_ms DESC, key ASC LIMIT ?11",
    )
    .bind(user).bind(first_day).bind(last_day_label)
    .bind(start_ms).bind(first_full_day.map(|day| day * DAY_MS))
    .bind(last_day * DAY_MS).bind(end_ms).bind(MAX_MS)
    .bind(cursor.map(|cursor| cursor.listened_ms)).bind(cursor.map(|cursor| &cursor.key))
    .bind(limit as i64)
    .bind(dimension.as_str())
    .fetch_all(database).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        auth::{iso_time, ActiveAccount},
        open_database,
        sync::listening,
    };
    use uuid::Uuid;

    #[tokio::test]
    async fn counts_only_the_parts_of_intervals_inside_the_rolling_window() {
        let directory = tempfile::tempdir().unwrap();
        let database = open_database(&directory.path().join("stats.sqlite"))
            .await
            .unwrap();
        sqlx::raw_sql(
            "INSERT INTO users VALUES ('owner', 'Owner', 'owner', 'fixture', 'user', 'active', 1, 0, 0);
             INSERT INTO devices (id,user_id,name,platform,last_seen) VALUES ('device','owner','Test','windows',0);",
        ).execute(&database).await.unwrap();
        let recording = Uuid::new_v4();
        let artist = Uuid::new_v4();
        sqlx::query(
            "INSERT INTO recordings (id,title,sort_key,version_kind,added_at,revision)
                     VALUES (?, 'Track', 'track', 'original', 0, 1)",
        )
        .bind(recording.to_string())
        .execute(&database)
        .await
        .unwrap();

        sqlx::query(
            "INSERT INTO artists (id,name,sort_key,created_at) VALUES (?, 'Artist', 'artist', 0)",
        )
        .bind(artist.to_string())
        .execute(&database)
        .await
        .unwrap();
        sqlx::query("INSERT INTO recording_credits VALUES (?, 1, ?, 'credited')")
            .bind(recording.to_string())
            .bind(artist.to_string())
            .execute(&database)
            .await
            .unwrap();

        let account = ActiveAccount {
            user_id: "owner".to_owned(),
            device_id: "device".to_owned(),
            role: "user".to_owned(),
            desktop_authorized: false,
        };
        let first = 1_767_268_800_000_i64;
        let last = first + 7 * DAY_MS;
        let replay_of = Uuid::new_v4();
        let mut transaction = database.begin_with("BEGIN IMMEDIATE").await.unwrap();
        for (wall_at, kind, played_ms, duration_ms, replay) in [
            (first - 1_000, "finish", 3_000, 3_000, None),
            (first, "skip", 2_000, 20_000, None),
            (first + 5_000, "finish", 10_000, 10_000, None),
            (first + 3 * DAY_MS, "finish", 20_000, 20_000, None),
            (last - 5_000, "skip", 1_000, 20_000, Some(replay_of)),
            (last, "finish", 1_000, 1_000, None),
            (last + 4_000, "finish", 10_000, 10_000, None),
            (last + 20_000, "finish", 5_000, 5_000, None),
        ] {
            let event = serde_json::from_value(json!({
                "event_id":Uuid::new_v4(),"attempt_id":Uuid::new_v4(),"recording_id":recording,"seq":1,
                "kind":kind,"occurred_at":iso_time(wall_at).expect("valid fixture timestamp"),"played_ms":played_ms,
                "position_ms":played_ms,"ranges":[{"start_ms":0,"end_ms":played_ms}],
                "duration_ms":duration_ms,"speed":1,"context":{"kind":"track"},"replay_of":replay
            })).unwrap();
            assert!(matches!(
                listening::apply(&mut transaction, &account, event).await,
                Ok(false)
            ));
        }
        let rows = read_rows(
            &mut transaction,
            "owner",
            Dimension::Recording,
            Some(7),
            last,
            None,
            50,
        )
        .await
        .unwrap();
        assert_eq!(rows.len(), 1);
        let row = &rows[0];
        assert_eq!(row.key, recording.to_string());
        assert_eq!(row.listened_ms, 33_000);
        assert_eq!(
            (row.qualified, row.full, row.quick_skips, row.repeats),
            (2, 2, 2, 1)
        );
        let artists = read_rows(
            &mut transaction,
            "owner",
            Dimension::Artist,
            Some(7),
            last,
            None,
            50,
        )
        .await
        .unwrap();
        assert_eq!(artists.len(), 1);
        assert_eq!(artists[0].key, artist.to_string());
        assert_eq!(artists[0].listened_ms, 33_000);
        let contexts = read_rows(
            &mut transaction,
            "owner",
            Dimension::Context,
            Some(7),
            last,
            None,
            50,
        )
        .await
        .unwrap();
        assert_eq!(contexts.len(), 1);
        let context = &contexts[0];
        assert_eq!(context.key, "track");
        assert_eq!(context.listened_ms, 33_000);
        assert_eq!(
            (
                context.qualified,
                context.full,
                context.quick_skips,
                context.repeats
            ),
            (2, 2, 2, 1)
        );
    }
}
