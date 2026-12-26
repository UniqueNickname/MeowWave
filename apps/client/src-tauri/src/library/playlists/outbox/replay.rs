use sqlx::SqliteConnection;

use super::{
    apply_receipts, cache, encode_batch, require_profile, AuthClient, AuthError, BatchReply,
    PendingEdit, Url, Uuid, BATCH_LIMIT, LISTENING_PAYLOAD_LIMIT, RESPONSE_LIMIT,
};

pub(in crate::library) async fn replay(
    state: &AuthClient,
    database: &mut SqliteConnection,
    origin: &Url,
    account: Uuid,
) -> Result<bool, AuthError> {
    let device = {
        let current = state.lock_session().await;
        let session = current.as_ref().ok_or(AuthError::AuthSessionExpired)?;
        require_profile(session, origin, account)?;
        session.device
    };
    #[cfg(windows)]
    {
        let profile = super::profile_path(&state.data_root, origin, account)?;
        super::availability_recovery::recover_legacy(database, device, |recording| {
            crate::library::local_audio::managed::verified_recovery_asset(
                state, &profile, device, recording,
            )
        })
        .await?;
    }
    let device_scope = format!("{device}/*");
    sqlx::query(
        "UPDATE outbox SET state = 'conflict'
         WHERE kind = 'listening_event' AND state = 'pending' AND entity_id GLOB ?
           AND length(CAST(payload AS BLOB)) > ?",
    )
    .bind(&device_scope)
    .bind(LISTENING_PAYLOAD_LIMIT)
    .execute(&mut *database)
    .await
    .map_err(cache::storage_error)?;
    let through: i64 = sqlx::query_scalar("SELECT coalesce(max(local_seq), 0) FROM outbox")
        .fetch_one(&mut *database)
        .await
        .map_err(cache::storage_error)?;
    let mut send_listening = true;
    loop {
        // Each entity needs its confirmed revision before its next edit can be sent.
        let batch = sqlx::query_as::<_, PendingEdit>(
            "SELECT p.local_seq, p.op_id, p.entity_id, p.kind, p.payload, p.base_version
             FROM outbox p WHERE p.state = 'pending' AND p.local_seq <= ?1
             AND (p.kind IN ('like', 'save_album', 'follow_artist', 'playlist_create', 'playlist_edit', 'playlist_delete')
                  OR (p.kind = 'availability' AND p.entity_id GLOB ?2)
                  OR (?3 AND p.kind = 'listening_event' AND p.entity_id GLOB ?2)
                  OR (p.kind = 'playlist_item' AND json_extract(p.payload, '$.action') IN ('insert', 'move', 'remove')))
             AND NOT EXISTS (SELECT 1 FROM outbox c WHERE c.entity_id = p.entity_id
                             AND (c.kind = p.kind OR (c.kind IN ('playlist_edit', 'playlist_item', 'playlist_delete')
                                                  AND p.kind IN ('playlist_edit', 'playlist_item', 'playlist_delete')))
                             AND (c.kind IN ('like', 'save_album', 'follow_artist', 'availability', 'playlist_create', 'playlist_edit', 'playlist_delete') OR json_extract(c.payload, '$.action') IN ('insert', 'move', 'remove'))
                             AND (c.state = 'conflict' OR (c.state = 'pending' AND c.local_seq < p.local_seq)))
             ORDER BY p.local_seq LIMIT ?4",
        ).bind(through).bind(&device_scope).bind(send_listening).bind(BATCH_LIMIT).fetch_all(&mut *database).await.map_err(cache::storage_error)?;
        if batch.is_empty() {
            break;
        }
        let (body, count) = encode_batch(&batch)?;
        let mut current = state.lock_session().await;
        let session = current.as_mut().ok_or(AuthError::AuthSessionExpired)?;
        require_profile(session, origin, account)?;
        if session.device != device {
            return Err(AuthError::AuthSessionExpired);
        }
        let reply: BatchReply = session
            .request_sync_json(state, "v1/sync/push", RESPONSE_LIMIT, |url| {
                state
                    .http
                    .post(url)
                    .header(reqwest::header::CONTENT_TYPE, "application/json")
                    .body(body.clone())
            })
            .await?;
        send_listening &= !apply_receipts(database, &batch[..count], reply.receipts).await?;
    }
    sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM outbox WHERE state = 'conflict'
                         AND (kind IN ('like', 'save_album', 'follow_artist', 'playlist_create', 'playlist_edit', 'playlist_delete')
                              OR (kind IN ('availability', 'listening_event') AND entity_id GLOB ?)
                              OR (kind = 'playlist_item' AND json_extract(payload, '$.action') IN ('insert', 'move', 'remove'))))")
        .bind(&device_scope)
        .fetch_one(database).await.map_err(cache::storage_error)
}
