//! Durable storage requests, separate from availability and source evidence.
use sqlx::{Connection, SqliteConnection};
use uuid::Uuid;

pub(crate) async fn explicit(
    db: &mut SqliteConnection,
    device: Uuid,
    recording: Uuid,
) -> Result<String, sqlx::Error> {
    let op_id = Uuid::new_v4().to_string();
    sqlx::query(
        "INSERT INTO outbox(op_id,kind,entity_id,base_version,payload)
         VALUES (?,'storage_audio',?,0,'{\"action\":\"explicit\"}')",
    )
    .bind(&op_id)
    .bind(format!("{device}/{recording}"))
    .execute(db)
    .await?;
    Ok(op_id)
}

#[cfg(windows)]
pub(crate) async fn manual_youtube(
    db: &mut SqliteConnection,
    device: Uuid,
    recording: Uuid,
    youtube_id: &str,
    ignore_duration: bool,
) -> Result<String, sqlx::Error> {
    let op_id = Uuid::new_v4().to_string();
    sqlx::query("INSERT INTO outbox(op_id,kind,entity_id,base_version,payload) VALUES (?,'storage_audio',?,0,?)")
        .bind(&op_id).bind(format!("{device}/{recording}"))
        .bind(serde_json::json!({"action":"manual_youtube","youtube_id":youtube_id,"ignore_duration":ignore_duration}).to_string())
        .execute(db).await?;
    Ok(op_id)
}

/// Durable autonomous improvement, distinct from an exact-file upload.
#[cfg(windows)]
pub(crate) async fn improve_quality(
    db: &mut SqliteConnection,
    device: Uuid,
    recording: Uuid,
) -> Result<String, sqlx::Error> {
    let op_id = Uuid::new_v4().to_string();
    sqlx::query(
        "INSERT INTO outbox(op_id,kind,entity_id,base_version,payload)
         VALUES (?,'storage_audio',?,0,'{\"action\":\"improve_quality\"}')",
    )
    .bind(&op_id)
    .bind(format!("{device}/{recording}"))
    .execute(db)
    .await?;
    Ok(op_id)
}

/// Bulk import sends the existing explicit intent only for a confirmed choice
/// and a committed copy. The outbox row and exact-byte marker share a transaction.
#[cfg(windows)]
pub(crate) async fn offer_bulk_import(
    db: &mut SqliteConnection,
    device: Uuid,
    recording: Uuid,
    digest: &[u8],
    flac: bool,
) -> Result<(), sqlx::Error> {
    let introduced = sqlx::query(
        "INSERT INTO bulk_import_storage_offers(device_id,recording_id,sha256)
         VALUES(?,?,?) ON CONFLICT(device_id,recording_id,sha256) DO NOTHING",
    )
    .bind(device.to_string())
    .bind(recording.to_string())
    .bind(digest)
    .execute(&mut *db)
    .await?;
    if introduced.rows_affected() != 0 {
        if flac {
            return offer_quality_upgrade(db, device, recording, digest)
                .await
                .map(|_| ());
        }
        let digest = digest
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>();
        sqlx::query(
            "INSERT INTO outbox(op_id,kind,entity_id,base_version,payload)
             VALUES (?,'storage_audio',?,0,?)",
        )
        .bind(Uuid::new_v4().to_string())
        .bind(format!("{device}/{recording}"))
        .bind(serde_json::json!({"action":"local_import","digest":digest}).to_string())
        .execute(db)
        .await?;
    }
    Ok(())
}

/// A successful explicit quality replacement offers its exact new bytes.
#[cfg(windows)]
pub(crate) async fn offer_quality_upgrade(
    db: &mut SqliteConnection,
    device: Uuid,
    recording: Uuid,
    digest: &[u8],
) -> Result<String, sqlx::Error> {
    let digest = digest
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    let op_id = Uuid::new_v4().to_string();
    sqlx::query("INSERT INTO outbox(op_id,kind,entity_id,base_version,payload) VALUES (?,'storage_audio',?,0,?)")
        .bind(&op_id).bind(format!("{device}/{recording}"))
        .bind(serde_json::json!({"action":"quality_upgrade","digest":digest}).to_string())
        .execute(db).await?;
    Ok(op_id)
}

pub(crate) async fn policy(
    db: &mut SqliteConnection,
    device: Uuid,
    enabled: bool,
) -> Result<(), sqlx::Error> {
    let device = device.to_string();
    let generation = sqlx::query_scalar::<_, i64>(
        "INSERT INTO storage_audio_sync_policy VALUES (?1,1,?2)
         ON CONFLICT(device_id) DO UPDATE SET generation=generation+1,enabled=excluded.enabled
         WHERE storage_audio_sync_policy.enabled<>excluded.enabled
         RETURNING generation",
    )
    .bind(&device)
    .bind(enabled)
    .fetch_optional(&mut *db)
    .await?;
    let Some(generation) = generation else {
        return Ok(());
    };
    // Do not replay a superseded opt-in or its automatic requests after reconnect.
    sqlx::query(
        "DELETE FROM outbox WHERE kind='storage_audio' AND entity_id GLOB ?1
         AND json_extract(payload,'$.action') IN ('policy','liked')",
    )
    .bind(format!("{device}/*"))
    .execute(&mut *db)
    .await?;
    sqlx::query("DELETE FROM storage_audio_sync_sent WHERE device_id=? AND generation>0")
        .bind(&device)
        .execute(&mut *db)
        .await?;
    sqlx::query(
        "INSERT INTO outbox(op_id,kind,entity_id,base_version,payload)
         VALUES (?1,'storage_audio',?2 || '/' || ?2,0,?3)",
    )
    .bind(Uuid::new_v4().to_string())
    .bind(&device)
    .bind(
        serde_json::json!({"action":"policy","enabled":enabled,"generation":generation})
            .to_string(),
    )
    .execute(db)
    .await?;
    Ok(())
}

pub(crate) async fn reconcile(db: &mut SqliteConnection, device: Uuid) -> Result<(), sqlx::Error> {
    let mut tx = db.begin_with("BEGIN IMMEDIATE").await?;
    let enabled = sqlx::query_scalar::<_, bool>(
        "SELECT coalesce((SELECT enabled FROM auto_download_policy WHERE device_id=?),1)",
    )
    .bind(device.to_string())
    .fetch_one(&mut *tx)
    .await?;
    policy(&mut tx, device, enabled).await?;
    let generation = sqlx::query_scalar::<_, i64>(
        "SELECT generation FROM storage_audio_sync_policy WHERE device_id=?",
    )
    .bind(device.to_string())
    .fetch_one(&mut *tx)
    .await?;
    let candidates: Vec<(String, i64)> = sqlx::query_as(
        "WITH permitted(id, generation) AS (
           SELECT recording_id, ?2 FROM auto_download_likes WHERE ?3
           UNION SELECT recording_id, 0 FROM playlist_download_tracks WHERE device_id=?1
         )
         SELECT id,generation FROM permitted p
         WHERE NOT EXISTS (SELECT 1 FROM storage_audio_sync_sent s
             WHERE s.device_id=?1 AND s.recording_id=p.id AND s.generation=p.generation AND s.op_id IS NOT NULL)
         AND NOT EXISTS (SELECT 1 FROM auto_download_intents i
             WHERE i.device_id=?1 AND i.recording_id=p.id AND i.suppressed=1)
         ORDER BY id,generation LIMIT 500",
    )
    .bind(device.to_string())
    .bind(generation)
    .bind(enabled)
    .fetch_all(&mut *tx)
    .await?;
    for (id, generation) in candidates {
        let payload = if generation == 0 {
            serde_json::json!({"action":"explicit"})
        } else {
            serde_json::json!({"action":"liked","generation":generation})
        };
        let op_id = Uuid::new_v4().to_string();
        sqlx::query("INSERT INTO storage_audio_sync_sent(device_id,recording_id,generation,op_id) VALUES (?,?,?,?)
                     ON CONFLICT(device_id,recording_id,generation) DO UPDATE SET op_id=excluded.op_id")
            .bind(device.to_string())
            .bind(&id)
            .bind(generation)
            .bind(&op_id)
            .execute(&mut *tx)
            .await?;
        sqlx::query(
            "INSERT INTO outbox(op_id,kind,entity_id,base_version,payload)
             VALUES (?,'storage_audio',?,0,?)",
        )
        .bind(op_id)
        .bind(format!("{device}/{id}"))
        .bind(payload.to_string())
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await
}

#[derive(sqlx::FromRow)]
struct Pending {
    local_seq: i64,
    op_id: String,
    entity_id: String,
    payload: String,
}

#[derive(serde::Deserialize)]
struct Response {
    receipts: Vec<Receipt>,
}

#[derive(serde::Deserialize)]
struct Receipt {
    op_id: Uuid,
    status: String,
    code: Option<String>,
}

pub(crate) async fn flush(auth: &crate::auth::AuthClient) -> Result<bool, crate::auth::AuthError> {
    use crate::auth::AuthError;
    use crate::library::{
        local_profile::{hold_profile_scope, profile_scope},
        profile_db::open_database,
    };
    let scope = profile_scope(auth).await?;
    let mut db = open_database(&scope.path).await?;
    let reconcile_scope = hold_profile_scope(auth, &scope).await?;
    reconcile(&mut db, scope.device)
        .await
        .map_err(|_| AuthError::SyncStorageUnavailable)?;
    drop(reconcile_scope);
    let batch: Vec<Pending> = sqlx::query_as(
        "SELECT local_seq,op_id,entity_id,payload FROM outbox
         WHERE kind='storage_audio' AND state='pending' AND entity_id GLOB ?
         ORDER BY local_seq LIMIT 100",
    )
    .bind(format!("{}/*", scope.device))
    .fetch_all(&mut db)
    .await
    .map_err(|_| AuthError::SyncStorageUnavailable)?;
    if batch.is_empty() {
        return Ok(false);
    }
    let mut operations = Vec::with_capacity(batch.len());
    for row in &batch {
        let entity = row
            .entity_id
            .split_once('/')
            .and_then(|(a, b)| {
                (a == scope.device.to_string())
                    .then(|| Uuid::parse_str(b).ok())
                    .flatten()
            })
            .ok_or(AuthError::SyncStorageUnavailable)?;
        let payload: serde_json::Value =
            serde_json::from_str(&row.payload).map_err(|_| AuthError::SyncStorageUnavailable)?;
        operations.push(
            serde_json::json!({"local_seq":row.local_seq,"op_id":row.op_id,
            "kind":"storage_audio","entity_id":entity,"base_version":0,"payload":payload}),
        );
    }
    let mut current = auth.lock_session().await;
    let session = current
        .as_mut()
        .filter(|session| {
            session.device == scope.device
                && crate::library::profile_db::profile_path(
                    &auth.data_root,
                    &session.origin,
                    session.user.id,
                )
                .ok()
                .as_ref()
                    == Some(&scope.path)
                && session.can_read_offline()
        })
        .ok_or(AuthError::AuthSessionExpired)?;
    let body = serde_json::json!({"operations":operations});
    let response: Response = session
        .request_sync_json(auth, "v1/sync/push", 512 * 1024, |url| {
            auth.http.post(url).json(&body)
        })
        .await?;
    if response.receipts.len() != batch.len() {
        return Err(AuthError::UnexpectedResponse);
    }
    let mut progress = false;
    let mut tx = db
        .begin_with("BEGIN IMMEDIATE")
        .await
        .map_err(|_| AuthError::SyncStorageUnavailable)?;
    for (row, receipt) in batch.iter().zip(response.receipts) {
        if row.op_id.parse::<Uuid>().ok() != Some(receipt.op_id) {
            return Err(AuthError::UnexpectedResponse);
        }
        match (receipt.status.as_str(), receipt.code.as_deref()) {
            ("rejected", Some("SYNC_OPERATION_UNSUPPORTED")) | ("blocked", _) => continue,
            ("applied" | "duplicate", _) => {
                sqlx::query("DELETE FROM outbox WHERE kind='storage_audio' AND op_id=?")
                    .bind(&row.op_id)
                    .execute(&mut *tx)
                    .await
                    .map_err(|_| AuthError::SyncStorageUnavailable)?;
            }
            ("rejected" | "conflict", _) => {
                sqlx::query(
                    "UPDATE outbox SET state='conflict' WHERE kind='storage_audio' AND op_id=?",
                )
                .bind(&row.op_id)
                .execute(&mut *tx)
                .await
                .map_err(|_| AuthError::SyncStorageUnavailable)?;
            }
            _ => return Err(AuthError::UnexpectedResponse),
        }
        progress = true;
    }
    tx.commit()
        .await
        .map_err(|_| AuthError::SyncStorageUnavailable)?;
    if progress {
        auth.wake
            .notice(crate::profile_work::wake::Lane::AudioOffer);
    }
    Ok(progress)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library::profile_db::open_database;

    #[tokio::test]
    async fn offline_disable_replaces_liked_reports_but_keeps_explicit_and_other_device() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("sync.sqlite");
        let mut db = open_database(&path).await.unwrap();
        let [device, other, song] = std::array::from_fn(|_| Uuid::new_v4());
        let mut tx = db.begin_with("BEGIN IMMEDIATE").await.unwrap();
        policy(&mut tx, device, true).await.unwrap();
        policy(&mut tx, other, true).await.unwrap();
        explicit(&mut tx, device, song).await.unwrap();
        sqlx::query(
            "INSERT INTO outbox(op_id,kind,entity_id,base_version,payload)
                     VALUES(?,'storage_audio',?,0,'{\"action\":\"liked\",\"generation\":1}')",
        )
        .bind(Uuid::new_v4().to_string())
        .bind(format!("{device}/{song}"))
        .execute(&mut *tx)
        .await
        .unwrap();
        tx.commit().await.unwrap();
        db.close().await.unwrap();

        let mut db = open_database(&path).await.unwrap();
        let mut tx = db.begin_with("BEGIN IMMEDIATE").await.unwrap();
        policy(&mut tx, device, false).await.unwrap();
        policy(&mut tx, device, false).await.unwrap();
        tx.commit().await.unwrap();
        let pending: Vec<(String, String)> = sqlx::query_as(
            "SELECT entity_id, payload FROM outbox WHERE kind='storage_audio' ORDER BY local_seq",
        )
        .fetch_all(&mut db)
        .await
        .unwrap();
        assert_eq!(pending.len(), 3);
        assert_eq!(pending[0].0, format!("{other}/{other}"));
        assert_eq!(
            pending[1],
            (
                format!("{device}/{song}"),
                "{\"action\":\"explicit\"}".to_owned()
            )
        );
        assert_eq!(pending[2].0, format!("{device}/{device}"));
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&pending[2].1).unwrap(),
            serde_json::json!({"action":"policy","enabled":false,"generation":2})
        );
    }
    #[cfg(windows)]
    #[tokio::test]
    async fn autonomous_improvement_is_a_distinct_durable_intent() {
        let temp = tempfile::tempdir().unwrap();
        let mut db = open_database(&temp.path().join("profile.sqlite"))
            .await
            .unwrap();
        let device = Uuid::new_v4();
        let recording = Uuid::new_v4();
        let op_id = improve_quality(&mut db, device, recording).await.unwrap();
        let (entity, payload, state): (String, String, String) = sqlx::query_as(
            "SELECT entity_id,payload,state FROM outbox WHERE kind='storage_audio' AND op_id=?",
        )
        .bind(op_id)
        .fetch_one(&mut db)
        .await
        .unwrap();
        assert_eq!(entity, format!("{device}/{recording}"));
        assert_eq!(state, "pending");
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&payload).unwrap(),
            serde_json::json!({"action":"improve_quality"})
        );
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn baseline_offer_is_exact_and_waitable() {
        let temp = tempfile::tempdir().unwrap();
        let mut db = open_database(&temp.path().join("profile.sqlite"))
            .await
            .unwrap();
        let (device, recording) = (Uuid::new_v4(), Uuid::new_v4());
        let op_id = offer_quality_upgrade(&mut db, device, recording, &[0x2a; 32])
            .await
            .unwrap();
        let (entity, payload): (String, String) = sqlx::query_as(
            "SELECT entity_id,payload FROM outbox WHERE kind='storage_audio' AND state='pending' AND op_id=?",
        )
        .bind(op_id)
        .fetch_one(&mut db)
        .await
        .unwrap();
        assert_eq!(entity, format!("{device}/{recording}"));
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&payload).unwrap(),
            serde_json::json!({"action":"quality_upgrade","digest":"2a".repeat(32)})
        );
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn bulk_offer_is_once_per_device_recording_and_exact_bytes() {
        use crate::library::profile_db::open_database;

        let temp = tempfile::tempdir().unwrap();
        let mut db = open_database(&temp.path().join("profile.sqlite"))
            .await
            .unwrap();
        let device = Uuid::new_v4();
        let recording = Uuid::new_v4();
        let mut tx = db.begin_with("BEGIN IMMEDIATE").await.unwrap();
        for digest in [&[1; 32], &[1; 32], &[2; 32]] {
            offer_bulk_import(&mut tx, device, recording, digest, false)
                .await
                .unwrap();
        }
        for _ in 0..2 {
            offer_bulk_import(&mut tx, device, recording, &[3; 32], true)
                .await
                .unwrap();
        }
        tx.commit().await.unwrap();
        let upgraded: Vec<String> = sqlx::query_scalar(
            "SELECT json_extract(payload,'$.digest') FROM outbox WHERE kind='storage_audio'
             AND json_extract(payload,'$.action')='quality_upgrade'",
        )
        .fetch_all(&mut db)
        .await
        .unwrap();
        assert_eq!(upgraded, ["03".repeat(32)]);
        let digests: Vec<String> = sqlx::query_scalar(
            "SELECT json_extract(payload,'$.digest') FROM outbox WHERE kind='storage_audio'
             AND entity_id=? AND json_extract(payload,'$.action')='local_import' ORDER BY local_seq",
        )
        .bind(format!("{device}/{recording}"))
        .fetch_all(&mut db)
        .await
        .unwrap();
        assert_eq!(digests, ["01".repeat(32), "02".repeat(32)]);
    }
}
