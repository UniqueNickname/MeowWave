use sqlx::SqliteConnection;

use crate::auth::AuthFailure;

pub(super) async fn sample(
    database: &mut SqliteConnection,
    limit: i64,
    scan_limit: i64,
) -> Result<Vec<String>, AuthFailure> {
    Ok(sqlx::query_scalar(
        "WITH recent AS (
            SELECT id, added_at FROM recordings
            WHERE merged_to IS NULL ORDER BY added_at DESC, id DESC LIMIT ?
         ), credited AS (
            SELECT r.id, r.added_at,
                (SELECT artist_id FROM recording_credits c
                 WHERE c.recording_id = r.id AND c.role = 'credited'
                 ORDER BY c.position LIMIT 1) AS artist
            FROM recent r
         )
         SELECT id FROM credited ORDER BY
            row_number() OVER (PARTITION BY artist ORDER BY added_at DESC, id),
            added_at DESC, id LIMIT ?",
    )
    .bind(scan_limit)
    .bind(limit)
    .fetch_all(database)
    .await?)
}
