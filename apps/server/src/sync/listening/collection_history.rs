use serde_json::json;

use crate::{
    auth::{iso_time, now_ms},
    sync::*,
};

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum CollectionView {
    Collections,
    Frequent,
}

#[derive(sqlx::FromRow)]
struct RankedCollection {
    kind: String,
    entity_id: String,
    identity_key: String,
    last_played_at: i64,
    rank: i64,
    listened_ms: i64,
    playlist_title: Option<String>,
    artist_name: Option<String>,
    artist_artwork: Option<String>,
    artist_aliases: Option<String>,
    seed_kind: Option<String>,
    seed_id: Option<String>,
    source: Option<String>,
    updated_at: Option<i64>,
    station_title: Option<String>,
    artwork_url: Option<String>,
}

pub(super) async fn collection_page(
    db: &mut SqliteConnection,
    sync: &SyncState,
    owner: &str,
    scope: &str,
    view: CollectionView,
    cursor: Option<&str>,
    limit: usize,
) -> Result<Response, AuthFailure> {
    let frequent = matches!(view, CollectionView::Frequent);
    let scope = format!(
        "{scope}/{}",
        if frequent { "frequent" } else { "collections" }
    );
    // The rolling window is fixed by the first page, not by the time of each
    // request. The account, view and listening revision also bind the cursor.
    let (anchor, rank, last, kind, id): (i64, i64, i64, String, String) = cursor
        .map(|cursor| sync.decode(cursor, scope.as_bytes()))
        .transpose()?
        .unwrap_or((
            now_ms().ok_or(AuthFailure::Unavailable)?,
            i64::MAX,
            i64::MAX,
            String::new(),
            String::new(),
        ));
    let mut rows: Vec<RankedCollection> = sqlx::query_as(
        "WITH attempts AS (
            SELECT json_extract(p.context, '$.kind') AS kind,
                   json_extract(p.context, '$.id') AS entity_id,
                   CASE json_extract(p.context, '$.kind')
                     WHEN 'mix' THEN 'daily_mix'
                     WHEN 'weekly' THEN 'weekly_releases'
                     WHEN 'thematic' THEN coalesce(run.template_id, run.id)
                     WHEN 'acoustic' THEN run.series_id
                     WHEN 'discovery' THEN 'discovery' WHEN 'forgotten' THEN 'forgotten'
                     ELSE json_extract(p.context, '$.id') END AS identity_key,
                   p.started_at, p.listened_ms
            FROM playback_attempts p
            LEFT JOIN recommendation_runs run
              ON run.id = json_extract(p.context, '$.id') AND run.user_id = p.user_id
             AND run.kind = CASE json_extract(p.context, '$.kind')
                  WHEN 'mix' THEN 'daily_mix' WHEN 'weekly' THEN 'weekly_releases'
                  WHEN 'thematic' THEN 'thematic' WHEN 'acoustic' THEN 'acoustic'
                  WHEN 'discovery' THEN 'discovery' WHEN 'forgotten' THEN 'forgotten' END
            WHERE p.user_id = ?1 AND p.qualified AND p.started_at <= ?3
              AND (NOT ?2 OR p.started_at >= ?3 - 2592000000)
              AND (json_extract(p.context, '$.kind') IN ('album', 'artist', 'liked', 'playlist', 'radio')
                   OR run.id IS NOT NULL)
         ), ordered AS (
            SELECT *, row_number() OVER (
                PARTITION BY kind, identity_key ORDER BY started_at DESC, entity_id DESC
            ) AS latest
            FROM attempts WHERE identity_key IS NOT NULL AND entity_id IS NOT NULL
         ), grouped AS (
            SELECT kind, identity_key, max(CASE WHEN latest = 1 THEN entity_id END) AS entity_id,
                   max(started_at) AS last_played_at,
                   sum(listened_ms) AS listened_ms,
                   CASE WHEN ?2 THEN
                     sum((listened_ms + 15000) *
                         (31 - min(30, max(0, (?3 - started_at) / 86400000))))
                     + 900000 * count(DISTINCT started_at / 86400000)
                   ELSE max(started_at) END AS rank
            FROM ordered GROUP BY kind, identity_key
         )
         SELECT g.kind, g.entity_id, g.identity_key, g.last_played_at, g.rank, g.listened_ms,
                p.title AS playlist_title, ca.name AS artist_name,
                (SELECT artwork FROM discovery_artist_identities WHERE artist_id = ca.id) AS artist_artwork,
                (SELECT json_group_array(n.value ORDER BY n.search_key, n.id) FROM names n
                  WHERE n.kind = 'artist' AND n.entity_id = ca.id) AS artist_aliases,
                s.seed_kind, s.seed_id, s.source, s.updated_at,
                coalesce(a.name, t.title) AS station_title,
                CASE s.seed_kind
                  WHEN 'artist' THEN (SELECT artwork FROM discovery_artist_identities
                                      WHERE artist_id = s.seed_id)
                  ELSE (SELECT json_extract(value, '$.artwork_url') FROM metadata_evidence
                        WHERE entity_id = s.seed_id AND kind = 'recording'
                          AND field = 'metadata' AND origin = 'deezer'
                        ORDER BY observed_at DESC LIMIT 1)
                END AS artwork_url
         FROM grouped g
         LEFT JOIN playlists p ON g.kind = 'playlist' AND p.id = g.entity_id
             AND p.user_id = ?1 AND p.deleted_at IS NULL
         LEFT JOIN releases r ON g.kind = 'album' AND r.id = g.entity_id
         LEFT JOIN canonical_artist_display_names ca ON g.kind = 'artist' AND ca.id = g.entity_id
         LEFT JOIN radio_stations s ON g.kind = 'radio' AND s.id = g.entity_id AND s.user_id = ?1
         LEFT JOIN canonical_artist_display_names a ON s.seed_kind = 'artist' AND a.id = s.seed_id
         LEFT JOIN recordings t ON s.seed_kind = 'recording' AND t.id = s.seed_id
             AND t.merged_to IS NULL
         WHERE (p.id IS NOT NULL OR r.id IS NOT NULL OR a.id IS NOT NULL OR t.id IS NOT NULL
                OR ca.id IS NOT NULL OR (g.kind = 'liked' AND g.entity_id = ?1)
                OR g.kind IN ('mix', 'weekly', 'thematic', 'acoustic', 'discovery', 'forgotten'))
           AND (g.rank, g.last_played_at, g.kind, g.entity_id) < (?4, ?5, ?6, ?7)
         ORDER BY g.rank DESC, g.last_played_at DESC, g.kind DESC, g.entity_id DESC
         LIMIT ?8",
    )
    .bind(owner)
    .bind(frequent)
    .bind(anchor)
    .bind(rank)
    .bind(last)
    .bind(kind)
    .bind(id)
    .bind(limit as i64 + 1)
    .fetch_all(&mut *db)
    .await?;
    let has_more = rows.len() > limit;
    rows.truncate(limit);
    let next = if has_more {
        let last = rows.last().ok_or(AuthFailure::Unavailable)?;
        Some(sync.encode(
            (
                anchor,
                last.rank,
                last.last_played_at,
                &last.kind,
                &last.entity_id,
            ),
            scope.as_bytes(),
        )?)
    } else {
        None
    };
    let release_ids: Vec<&str> = rows
        .iter()
        .filter(|row| row.kind == "album")
        .map(|row| row.entity_id.as_str())
        .collect();
    let releases = crate::catalog::recommendation_release_cards(db, &release_ids).await?;
    let mut items = Vec::with_capacity(rows.len());
    for row in rows {
        let mut item = json!({
            "id": row.entity_id,
            "identity_key": row.identity_key,
            "kind": row.kind,
            "last_played_at": iso_time(row.last_played_at)?,
            "listened_ms": row.listened_ms,
        });
        match row.kind.as_str() {
            "album" => {
                let Some(release) = releases.get(&row.entity_id) else {
                    continue;
                };
                item["release"] = release.clone();
            }
            "artist" => {
                let aliases: Vec<String> =
                    serde_json::from_str(row.artist_aliases.as_deref().unwrap_or("[]"))
                        .map_err(|_| AuthFailure::Unavailable)?;
                let mut artist = json!({
                    "id": row.entity_id,
                    "name": row.artist_name.ok_or(AuthFailure::Unavailable)?,
                    "alias_names": aliases,
                });
                if let Some(artwork) = row.artist_artwork {
                    artist["artwork"] = json!(artwork);
                }
                item["artist"] = artist;
            }
            "liked" => {}
            "playlist" => {
                item["playlist_title"] =
                    json!(row.playlist_title.ok_or(AuthFailure::Unavailable)?);
            }
            "mix" | "weekly" | "thematic" | "acoustic" | "discovery" | "forgotten" => {
                let collection =
                    crate::recommendations::read_collection_metadata(db, owner, &row.entity_id)
                        .await?;
                let Some(collection) = collection else {
                    continue;
                };
                item["collection"] = collection;
            }
            "radio" => {
                let mut station = json!({
                    "id": row.entity_id,
                    "seed_kind": row.seed_kind.ok_or(AuthFailure::Unavailable)?,
                    "seed_id": row.seed_id.ok_or(AuthFailure::Unavailable)?,
                    "source": row.source.ok_or(AuthFailure::Unavailable)?,
                    "updated_at": iso_time(row.updated_at.ok_or(AuthFailure::Unavailable)?)?,
                    "title": row.station_title.ok_or(AuthFailure::Unavailable)?,
                });
                if let Some(artwork) = row.artwork_url {
                    station["artwork_url"] = json!(artwork);
                }
                item["station"] = station;
            }
            _ => continue,
        }
        items.push(item);
    }
    let mut page = json!({"items":items, "has_more":has_more});
    if let Some(cursor) = next {
        page["next_cursor"] = json!(cursor);
    }
    Ok(([(header::CACHE_CONTROL, "no-store")], Json(page)).into_response())
}
