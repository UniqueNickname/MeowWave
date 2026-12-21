//! Explicit administrator decisions are separate from automated proof.
use super::*;

pub(crate) async fn snapshot(
    db: &mut SqliteConnection,
    root: &str,
    candidate: &str,
) -> Result<Vec<String>, AuthFailure> {
    let source = artist_source(candidate).ok_or(AuthFailure::Validation)?;
    if canonical(db, root).await?.is_some() {
        return Err(AuthFailure::SyncConflict);
    }
    if archived(db, root).await? {
        return Err(AuthFailure::SyncConflict);
    }
    let keys = keys_for(db, root).await?;
    if keys.is_empty() {
        return Err(AuthFailure::ArtistNotFound);
    }
    for key in &keys {
        if artist_source(key) == Some(source) || rejected_pair(db, candidate, key).await? {
            return Err(AuthFailure::SyncConflict);
        }
    }
    if let Some(other) = resolve_keys(db, &[candidate]).await?.remove(candidate) {
        if keys_for(db, &other).await?.len() != 1 || other == root || archived(db, &other).await? {
            return Err(AuthFailure::SyncConflict);
        }
        let mut associated: Vec<String> = sqlx::query_scalar(
            "SELECT member_id FROM artist_identity_members WHERE canonical_id=?",
        )
        .bind(root)
        .fetch_all(&mut *db)
        .await?;
        associated.push(root.into());
        for member in associated {
            if external_conflict(db, &other, &member).await? {
                return Err(AuthFailure::SyncConflict);
            }
        }
    }
    Ok(keys)
}

async fn archived(db: &mut SqliteConnection, artist: &str) -> Result<bool, AuthFailure> {
    Ok(sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM admin_catalog_entities
         WHERE kind='artist' AND entity_id=? AND archived_at IS NOT NULL)",
    )
    .bind(artist)
    .fetch_one(db)
    .await?)
}

pub(crate) async fn confirm(
    db: &mut SqliteConnection,
    root: &str,
    expected: &[String],
    artist: DiscoveryArtist,
    now: i64,
) -> Result<String, AuthFailure> {
    if snapshot(db, root, &artist.id).await? != expected {
        return Err(AuthFailure::SyncConflict);
    }
    let key = artist.id.clone();
    let exact = artist_identity::import(db, artist).await?;
    let detail = serde_json::json!({
        "method": "manual_exact_provider_link",
        "discovery_id": key,
        "previous_discovery_ids": expected,
    })
    .to_string();
    sqlx::query("INSERT INTO artist_identity_members VALUES(?,?,1,?,?)")
        .bind(&exact.id)
        .bind(root)
        .bind(&detail)
        .bind(now)
        .execute(&mut *db)
        .await?;
    sqlx::query(
        "UPDATE sync_state SET epoch=lower(hex(randomblob(16))) WHERE singleton=1
         AND EXISTS(SELECT 1 FROM followed_artists WHERE entity_id=?)",
    )
    .bind(&exact.id)
    .execute(&mut *db)
    .await?;
    sqlx::query(
        "INSERT INTO artist_identity_audit(member_id,canonical_id,decision_version,evidence,changed_at,action)
         VALUES(?,?,1,?,?,'confirm')",
    )
    .bind(&exact.id)
    .bind(root)
    .bind(detail)
    .bind(now)
    .execute(db)
    .await?;
    Ok(exact.id)
}
