//! Reconcile verified device files with the durable queue and availability
//! outbox. Presence is never inferred merely from a managed_audio row.
use super::*;
use crate::library::availability::{enqueue, FileState};
use crate::library::local_profile::{profile_scope, ProfileScope};
use sqlx::{Connection, SqliteConnection};

const ERROR: AudioError = AudioError::AudioLinkStorageUnavailable;
const BATCH: i64 = 24;

pub(crate) async fn retire_satisfied(
    db: &mut SqliteConnection,
    device: Uuid,
    recording: &str,
) -> Result<(), sqlx::Error> {
    let device = device.to_string();
    sqlx::query("UPDATE provider_observations SET download_requested=0,download_error=NULL,download_after=0
                 WHERE device_id=? AND recording_id=? AND (download_requested=1 OR download_error IS NOT NULL)")
        .bind(&device).bind(recording).execute(&mut *db).await?;
    sqlx::query("DELETE FROM storage_discovery_downloads WHERE device_id=? AND recording_id=?")
        .bind(&device)
        .bind(recording)
        .execute(&mut *db)
        .await?;
    // Keep auto intent/suppression policy. Ready files are rechecked when due.
    sqlx::query(
        "UPDATE auto_download_intents SET download_error=NULL,next_attempt_at=unixepoch()+86400
                 WHERE device_id=? AND recording_id=?",
    )
    .bind(&device)
    .bind(recording)
    .execute(&mut *db)
    .await?;
    // Explicit file/review and quality-upgrade work can be independent of
    // ordinary acquisition; never delete those user-selected operations here.
    Ok(())
}

pub(crate) enum Demand {
    Manual,
    Automatic,
}

impl LocalAudioProfile<'_> {
    pub(crate) async fn next_non_flac(
        &mut self,
        after: &str,
    ) -> Result<Option<(String, String)>, AudioError> {
        sqlx::query_as(
            "SELECT recording_id,asset_id FROM managed_audio
            WHERE recording_id>? AND extension <> 'flac' COLLATE NOCASE
            ORDER BY recording_id LIMIT 1",
        )
        .bind(after)
        .fetch_optional(&mut self.database)
        .await
        .map_err(|_| ERROR)
    }

    pub(crate) async fn storage_recovery_demand(
        &mut self,
        recording: Uuid,
        operation: Option<&str>,
    ) -> Result<Option<Demand>, AudioError> {
        let (manual, automatic): (bool, bool) = sqlx::query_as(
            "SELECT
             EXISTS(SELECT 1 FROM storage_discovery_downloads WHERE device_id=?1 AND recording_id=?2 AND sync_op_id=?3),
             EXISTS(SELECT 1 FROM auto_download_intents i JOIN auto_download_policy p ON p.device_id=i.device_id
               WHERE i.device_id=?1 AND i.recording_id=?2 AND i.suppressed=0
               AND NOT EXISTS(SELECT 1 FROM storage_discovery_downloads d WHERE d.device_id=?1 AND d.recording_id=?2)
               AND NOT EXISTS(SELECT 1 FROM provider_observations d WHERE d.device_id=?1 AND d.recording_id=?2 AND d.download_requested=1)
               AND (?3 IS NULL OR ?3 IS (SELECT s.op_id FROM storage_audio_sync_sent s
                 LEFT JOIN storage_audio_sync_policy p ON p.device_id=s.device_id
                 WHERE s.device_id=?1 AND s.recording_id=?2 AND s.op_id IS NOT NULL
                 AND (s.generation=0 OR (s.generation=p.generation AND p.enabled=1))
                 ORDER BY s.generation=0 DESC LIMIT 1))
               AND ((p.enabled=1 AND EXISTS(SELECT 1 FROM auto_download_likes WHERE recording_id=?2))
                OR EXISTS(SELECT 1 FROM playlist_download_tracks WHERE device_id=?1 AND recording_id=?2)))",
        )
        .bind(self.device.to_string()).bind(recording.to_string()).bind(operation)
        .fetch_one(&mut self.database).await.map_err(|_| ERROR)?;
        Ok(if manual {
            Some(Demand::Manual)
        } else if automatic {
            Some(Demand::Automatic)
        } else {
            None
        })
    }

    pub(crate) async fn acknowledge_ready_download(
        &mut self,
        recording: Uuid,
        asset: &ManagedAudio,
    ) -> Result<(), AudioError> {
        let asset_recording = Uuid::parse_str(&asset.recording_id).map_err(|_| ERROR)?;
        let mut tx = self
            .database
            .begin_with("BEGIN IMMEDIATE")
            .await
            .map_err(|_| ERROR)?;
        retire_satisfied(&mut tx, self.device, &recording.to_string())
            .await
            .map_err(|_| ERROR)?;
        if asset_recording != recording {
            retire_satisfied(&mut tx, self.device, &asset.recording_id)
                .await
                .map_err(|_| ERROR)?;
        }
        enqueue(&mut tx, self.device, asset_recording, FileState::Available)
            .await
            .map_err(|_| ERROR)?;
        tx.commit().await.map_err(|_| ERROR)?;
        self.wake.notice(crate::profile_work::wake::Lane::Reports);
        self.wake
            .notice(crate::profile_work::wake::Lane::AudioOffer);
        Ok(())
    }
}

#[derive(Default)]
pub(crate) struct Cursor {
    scope: Option<ProfileScope>,
    after: String,
    next: Option<std::time::Instant>,
}

impl Cursor {
    pub(crate) fn has_more(&self) -> bool {
        !self.after.is_empty()
    }
}

pub(crate) async fn step(
    auth: &crate::auth::AuthClient,
    cursor: &mut Cursor,
) -> Result<bool, AudioError> {
    let scope = profile_scope(auth)
        .await
        .map_err(|_| AudioError::AudioProfileUnavailable)?;
    if cursor.scope.as_ref() != Some(&scope) {
        *cursor = Cursor {
            scope: Some(scope.clone()),
            ..Cursor::default()
        };
    }
    if cursor
        .next
        .is_some_and(|next| std::time::Instant::now() < next)
    {
        return Ok(false);
    }
    let ids = {
        let mut profile = LocalAudioProfile::open(auth, Some(&scope.path)).await?;
        if profile.device != scope.device {
            return Err(AudioError::AudioProfileUnavailable);
        }
        candidates(&mut profile.database, scope.device, &cursor.after)
            .await
            .map_err(|_| ERROR)?
    };
    for id in &ids {
        let Ok(recording) = Uuid::parse_str(id) else {
            cursor.after.clone_from(id);
            continue;
        };
        // Hash outside the session lease. Recheck exact registry identity under
        // the transaction after the I/O; no stale report after delete/replace.
        let asset =
            super::verified_recovery_asset(auth, &scope.path, scope.device, recording).await;
        if let Some(asset_id) = asset {
            let mut profile = LocalAudioProfile::open(auth, Some(&scope.path)).await?;
            if profile.device != scope.device {
                return Err(AudioError::AudioProfileUnavailable);
            }
            if let Some(asset) = profile
                .managed(recording)
                .await?
                .filter(|a| a.asset_id == asset_id)
            {
                profile
                    .acknowledge_ready_download(recording, &asset)
                    .await?;
            }
        }
        cursor.after.clone_from(id);
    }
    if (ids.len() as i64) < BATCH {
        cursor.after.clear();
        // Re-run after future pulls, reconnects or local changes, without
        // hashing the entire library or flooding the outbox every poll.
        cursor.next = Some(std::time::Instant::now() + std::time::Duration::from_secs(60));
    }
    Ok(!ids.is_empty())
}

async fn candidates(
    db: &mut SqliteConnection,
    device: Uuid,
    after: &str,
) -> Result<Vec<String>, sqlx::Error> {
    sqlx::query_scalar(
        "SELECT a.recording_id FROM managed_audio a
         WHERE a.recording_id>?2 AND (
           EXISTS(SELECT 1 FROM storage_discovery_downloads d WHERE d.device_id=?1 AND d.recording_id=a.recording_id)
           OR EXISTS(SELECT 1 FROM provider_observations o WHERE o.device_id=?1 AND o.recording_id=a.recording_id AND (o.download_requested=1 OR o.download_error IS NOT NULL))
           OR EXISTS(SELECT 1 FROM auto_download_intents i WHERE i.device_id=?1 AND i.recording_id=a.recording_id AND i.download_error IS NOT NULL)
           OR coalesce((
               SELECT CASE WHEN o.state='conflict' THEN 'conflict' ELSE json_extract(o.payload,'$.state') END
               FROM outbox o WHERE o.kind='availability' AND o.entity_id=?1||'/'||a.recording_id
                 AND (o.state<>'acknowledged' OR coalesce(o.confirmed_revision,0)>=coalesce((
                     SELECT version FROM cached_entities WHERE kind='availability' AND entity_id=o.entity_id),0))
               ORDER BY o.local_seq DESC LIMIT 1
             ),(SELECT json_extract(payload,'$.state') FROM cached_entities
                   WHERE kind='availability' AND entity_id=?1||'/'||a.recording_id),'missing')<>'available'
         ) ORDER BY a.recording_id LIMIT ?3",
    )
    .bind(device.to_string()).bind(after).bind(BATCH)
    .fetch_all(db).await
}

#[cfg(test)]
mod tests;
