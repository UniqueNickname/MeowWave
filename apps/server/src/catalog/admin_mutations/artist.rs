//! Look up exact canonical names or existing identifiers without binding identity.
use serde::Serialize;
use serde_json::{json, Value};
use sqlx::SqliteConnection;
use uuid::Uuid;

use crate::auth::AuthFailure;

use super::super::{proposals::valid_label, search_key};

#[derive(Serialize, sqlx::FromRow)]
pub(super) struct ExternalId {
    provider: String,
    external_id: String,
}

pub(super) async fn external_ids(
    db: &mut SqliteConnection,
    id: &str,
) -> Result<Vec<ExternalId>, AuthFailure> {
    Ok(sqlx::query_as(
        "SELECT provider,external_id FROM catalog_external_ids WHERE artist_id=?1 AND verified=1
         UNION SELECT CASE WHEN discovery_id LIKE 'mc-b-%' THEN 'monochrome'
             WHEN discovery_id LIKE 'bc-b-%' THEN 'bandcamp'
             WHEN discovery_id LIKE 'ne-b-%' THEN 'netease' ELSE 'deezer' END,
             discovery_id FROM canonical_discovery_artist_identities WHERE artist_id=?1
         ORDER BY 1,2 LIMIT 20",
    )
    .bind(id)
    .fetch_all(db)
    .await?)
}

pub(crate) async fn preview_artist(
    db: &mut SqliteConnection,
    name: &str,
    except: Option<Uuid>,
) -> Result<Value, AuthFailure> {
    if !valid_label(name, 300) {
        return Err(AuthFailure::Validation);
    }
    let candidates: Vec<(String, String, Option<String>, Option<String>)> = sqlx::query_as(
        "WITH matches AS (
            SELECT id FROM artists WHERE sort_key=?1
            UNION SELECT entity_id FROM names WHERE kind='artist' AND search_key=?1
         )
         SELECT a.id,a.name,a.country,p.display_name FROM matches JOIN artists a USING(id)
         LEFT JOIN admin_artist_profiles p ON p.artist_id=a.id
         WHERE a.id<>?2 AND NOT EXISTS (SELECT 1 FROM admin_catalog_entities e
           WHERE e.kind='artist' AND e.entity_id=a.id AND e.archived_at IS NOT NULL)
         ORDER BY a.sort_key,a.id LIMIT 11",
    )
    .bind(search_key(name))
    .bind(except.map(|id| id.to_string()).unwrap_or_default())
    .fetch_all(&mut *db)
    .await?;
    let truncated = candidates.len() > 10;
    let mut items = Vec::new();
    for (id, name, country, display_name) in candidates.into_iter().take(10) {
        let ids = external_ids(&mut *db, &id).await?;
        items.push(json!({"id":id,"name":name,"display_name":display_name,"country":country,"external_ids":ids}));
    }
    Ok(json!({"items":items,"truncated":truncated}))
}
