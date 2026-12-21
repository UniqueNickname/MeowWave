//! Ordered, owner-scoped data removal. The caller owns a write transaction
//! and inserts the deletion journal row before invoking this function.
use sqlx::{Sqlite, Transaction};

use crate::auth::{deleted_credential_fingerprint, AuthFailure};

#[derive(sqlx::FromRow)]
struct Credential {
    hash: Vec<u8>,
    device_id: Option<String>,
}

async fn remember_deleted_credentials(
    transaction: &mut Transaction<'_, Sqlite>,
    user_id: &str,
) -> Result<(), AuthFailure> {
    // All hashes still known by the server, including expired and revoked
    // sessions and retained refresh-rotation receipts. The markers cannot
    // authenticate and do not retain the original hashes or device IDs.
    let credentials: Vec<Credential> = sqlx::query_as(
        "SELECT access_hash AS hash, NULL AS device_id FROM sessions WHERE user_id = ?1
         UNION ALL SELECT refresh_hash, device_id FROM sessions WHERE user_id = ?1
         UNION ALL SELECT previous_refresh_hash, device_id FROM sessions
                   WHERE user_id = ?1 AND previous_refresh_hash IS NOT NULL
         UNION ALL SELECT r.token_hash, s.device_id
                   FROM refresh_receipts r JOIN sessions s ON s.id = r.session_id
                   WHERE s.user_id = ?1",
    )
    .bind(user_id)
    .fetch_all(&mut **transaction)
    .await?;
    for credential in credentials {
        sqlx::query(
            "INSERT INTO deleted_account_credentials (fingerprint, user_id)
             VALUES (?, ?) ON CONFLICT(fingerprint) DO NOTHING",
        )
        .bind(deleted_credential_fingerprint(
            &credential.hash,
            credential.device_id.as_deref(),
        ))
        .bind(user_id)
        .execute(&mut **transaction)
        .await?;
    }
    Ok(())
}

// Every statement binds only the target account ID. The ordering is deliberate:
// child rows precede parents without ON DELETE CASCADE, and revision triggers
// run before revision rows are removed. Shared catalog entries are never deleted.
const PURGE_STATEMENTS: &[&str] = &[
    "DELETE FROM account_deletion_plans WHERE actor_id = ?1 OR target_id = ?1",
    "DELETE FROM invite_receipts WHERE user_id = ?1 OR invite_id IN
        (SELECT id FROM invites WHERE created_by = ?1 OR used_by = ?1)",
    "DELETE FROM invites WHERE created_by = ?1 OR used_by = ?1",
    "UPDATE admin_action_receipts SET sealed_response = NULL WHERE target_id = ?1
        OR target_id IN (SELECT id FROM devices WHERE user_id = ?1)
        OR target_id IN (SELECT id FROM jobs WHERE scope = ?1
            AND kind IN ('taste_refresh', 'daily_mix', 'weekly_releases', 'thematic', 'acoustic', 'discovery', 'forgotten', 'radio_seeds'))",
    "DELETE FROM admin_action_receipts WHERE actor_id = ?1",
    "DELETE FROM import_receipts WHERE user_id = ?1",
    "DELETE FROM import_links WHERE user_id = ?1",
    "DELETE FROM import_previews WHERE user_id = ?1",
    "DELETE FROM playlist_item_receipts WHERE user_id = ?1",
    "DELETE FROM playlist_receipts WHERE user_id = ?1",
    "DELETE FROM playlist_items WHERE user_id = ?1",
    "DELETE FROM playlists WHERE user_id = ?1",
    "DELETE FROM preference_receipts WHERE user_id = ?1",
    "DELETE FROM preferences WHERE user_id = ?1",
    "DELETE FROM like_receipts WHERE user_id = ?1",
    "DELETE FROM likes WHERE user_id = ?1",
    "DELETE FROM saved_album_receipts WHERE user_id = ?1",
    "DELETE FROM saved_albums WHERE user_id = ?1",
    "DELETE FROM followed_artist_receipts WHERE user_id = ?1",
    "DELETE FROM followed_artists WHERE user_id = ?1",
    "DELETE FROM listening_intervals WHERE user_id = ?1",
    "DELETE FROM listening_events WHERE user_id = ?1",
    "DELETE FROM playback_attempts WHERE user_id = ?1",
    "DELETE FROM listening_daily WHERE user_id = ?1",
    "DELETE FROM listening_dirty_days WHERE user_id = ?1",
    "DELETE FROM listening_history_revisions WHERE user_id = ?1",
    "DELETE FROM listening_stats_revisions WHERE user_id = ?1",
    "DELETE FROM taste_profiles WHERE user_id = ?1",
    "DELETE FROM taste_recording_feedback WHERE user_id = ?1",
    "DELETE FROM taste_like_revisions WHERE user_id = ?1",
    "DELETE FROM recommendation_streams WHERE user_id = ?1",
    "DELETE FROM radio_stations WHERE user_id = ?1",
    "DELETE FROM recommendation_runs WHERE user_id = ?1",
    "DELETE FROM recommendation_acoustic_series WHERE user_id = ?1",
    "DELETE FROM recommendation_issuances WHERE user_id = ?1",
    "DELETE FROM device_availability WHERE user_id = ?1",
    "UPDATE jobs SET status = 'queued', lease_until = NULL
     WHERE status = 'running' AND id IN (SELECT job_id FROM embedding_analysis_leases WHERE user_id = ?1)",
    "DELETE FROM embedding_analysis_leases WHERE user_id = ?1",
    "DELETE FROM embedding_analysis_trusted_devices WHERE user_id = ?1",
    "DELETE FROM sync_snapshots WHERE user_id = ?1",
    "DELETE FROM operation_receipts WHERE user_id = ?1",
    "DELETE FROM recording_receipts WHERE user_id = ?1",
    "DELETE FROM embedding_receipts WHERE user_id = ?1",
    "DELETE FROM change_log WHERE audience_id = ?1",
    "DELETE FROM jobs WHERE scope = ?1
        AND kind IN ('taste_refresh', 'daily_mix', 'weekly_releases', 'thematic', 'acoustic', 'discovery', 'forgotten', 'radio_seeds')",
    "UPDATE metadata_evidence SET locked_by = NULL WHERE locked_by = ?1",
    "UPDATE embeddings SET updated_by = NULL WHERE updated_by = ?1",
    "UPDATE audit_log SET actor_id = NULL WHERE actor_id = ?1",
    "DELETE FROM refresh_receipts WHERE session_id IN
        (SELECT id FROM sessions WHERE user_id = ?1)",
    "DELETE FROM sessions WHERE user_id = ?1",
    "DELETE FROM devices WHERE user_id = ?1",
    "DELETE FROM users WHERE id = ?1",
];

pub(super) async fn purge(
    transaction: &mut Transaction<'_, Sqlite>,
    user_id: &str,
) -> Result<(), AuthFailure> {
    remember_deleted_credentials(transaction, user_id).await?;
    for statement in PURGE_STATEMENTS {
        sqlx::query(*statement)
            .bind(user_id)
            .execute(&mut **transaction)
            .await?;
    }
    Ok(())
}
