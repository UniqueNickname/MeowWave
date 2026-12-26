use super::*;

pub(super) async fn issue_for(
    state: &StorageState,
    headers: &HeaderMap,
    id: Uuid,
    artwork: bool,
    playback: bool,
    prefetch: bool,
) -> Result<Response, AuthFailure> {
    let mut tx = state.database.begin().await?;
    let now = now_ms().ok_or(AuthFailure::Unavailable)?;
    let session = authenticate(&mut *tx, headers, now).await?;
    if session.user.status != "active" {
        return Err(AuthFailure::Forbidden);
    }
    let query = if artwork {
        "SELECT a.id AS asset_id, n.id AS node_id, n.generation, n.endpoint,
                o.object_key, o.size_bytes, a.mime_type, NULL AS duration_ms
         FROM artwork_assets a JOIN storage_artwork_objects x ON x.asset_id = a.id
         JOIN storage_objects o ON o.node_id = x.node_id AND o.object_key = x.object_key
         JOIN storage_nodes n ON n.id = o.node_id
         WHERE a.release_id = ?1 AND a.variant <> 'manual' AND o.size_bytes BETWEEN 1 AND ?2
           AND o.status = 'ready' AND o.object_key = a.sha256 AND o.size_bytes = a.size_bytes
           AND a.mime_type IN ('image/jpeg', 'image/png', 'image/webp')
           AND EXISTS (SELECT 1 FROM storage_asset_permissions p WHERE p.asset_id = a.id AND p.kind = 'artwork')
           AND n.enabled = 1 AND n.revoked_at IS NULL
           AND n.last_heartbeat > ?3 AND o.generation = n.generation
         ORDER BY a.revision DESC, a.id, n.id LIMIT 1"
    } else {
        concat!(
            "WITH RECURSIVE ancestors(id, merged_to) AS (
             SELECT id, merged_to FROM recordings WHERE id = ?1
             UNION SELECT r.id, r.merged_to FROM recordings r
             JOIN ancestors a ON r.id = a.merged_to
         ), linked(id) AS (
             SELECT id FROM ancestors WHERE merged_to IS NULL
             UNION SELECT r.id FROM recordings r JOIN linked l ON r.merged_to = l.id
         )
         SELECT a.id AS asset_id, n.id AS node_id, n.generation, n.endpoint,
                o.object_key, o.size_bytes,
                CASE a.container WHEN 'm4a' THEN 'audio/mp4'
                     WHEN 'flac' THEN 'audio/flac' WHEN 'mp3' THEN 'audio/mpeg'
                     WHEN 'wav' THEN 'audio/wav' WHEN 'aac' THEN 'audio/aac'
                     WHEN 'ogg' THEN 'audio/ogg' END AS mime_type, a.duration_ms
         FROM audio_assets a JOIN linked l ON l.id = a.recording_id
         JOIN storage_audio_objects x ON x.asset_id = a.id
         JOIN storage_objects o ON o.node_id = x.node_id AND o.object_key = x.object_key
         JOIN storage_nodes n ON n.id = o.node_id
         WHERE ",
            include_str!("../ready_audio.sql"),
            "
           AND o.size_bytes <= ?2
           AND n.last_heartbeat > ?3 ",
            include_str!("../read_audio_order.sql")
        )
    };
    let candidate: Option<Candidate> = sqlx::query_as(query)
        .bind(id.to_string())
        .bind(if artwork {
            MAX_ARTWORK_BYTES
        } else {
            MAX_AUDIO_BYTES
        })
        .bind(now - TTL_MS)
        .fetch_optional(&mut *tx)
        .await?;
    if playback && candidate.is_none() {
        let (grant, pending, error_code) =
            super::super::online_cache::request(state, &mut tx, &session, id, now, prefetch)
                .await?;
        tx.commit().await?;
        return Ok(respond(
            StatusCode::OK,
            Some(json!({"grant":grant,"pending":pending,"error_code":error_code})),
        ));
    }
    if playback {
        sqlx::query("DELETE FROM storage_online_requests WHERE device_id=? AND position=?")
            .bind(&session.device_id)
            .bind(i64::from(prefetch))
            .execute(&mut *tx)
            .await?;
    }
    let provenance = match candidate.as_ref().filter(|_| !artwork) {
        Some(candidate) => {
            super::super::provenance::read_asset(&mut tx, &candidate.asset_id, &session.user.id)
                .await?
        }
        None => super::super::provenance::ReadProvenance::default(),
    };
    tx.commit().await?;
    let Some(candidate) = candidate else {
        return Ok(respond(StatusCode::OK, Some(json!({"grant": null}))));
    };
    let claims = Claims {
        issuer: state.grant.storage_public_key(),
        scope: if artwork {
            "artwork:read"
        } else {
            "audio:read"
        }
        .to_owned(),
        asset_id: candidate.asset_id,
        node_id: candidate.node_id,
        generation: candidate.generation,
        object_key: candidate.object_key,
        size_bytes: candidate.size_bytes,
        mime_type: candidate.mime_type,
        user_id: session.user.id,
        device_id: session.device_id,
        session_id: session.session_id,
        expires_at_ms: now + TTL_MS,
        audio_object_key: None,
    };
    let payload = serde_json::to_vec(&claims).map_err(|_| AuthFailure::Unavailable)?;
    let ticket = state.grant.sign_storage(&payload);
    Ok(respond(
        StatusCode::OK,
        Some(json!({"grant": {
            "ticket": ticket,
            "endpoint": candidate.endpoint,
            "object_key": claims.object_key,
            "size_bytes": claims.size_bytes,
            "mime_type": claims.mime_type,
            "duration_ms": candidate.duration_ms,
            "origin": provenance.origin,
            "measured_audio": provenance.measured_audio,
            "local_file": provenance.local_file,
            "declared_import_origin": provenance.import_label,
            "expires_at_ms": claims.expires_at_ms
        }})),
    ))
}
