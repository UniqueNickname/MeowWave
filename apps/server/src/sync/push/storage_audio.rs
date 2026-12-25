use super::*;
use crate::storage_coordination::{download_requests, PRIORITY_MANUAL_DOWNLOAD};

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
enum Action {
    Policy {
        generation: i64,
        enabled: bool,
    },
    Explicit,
    ManualYoutube {
        youtube_id: String,
        ignore_duration: bool,
    },
    LocalImport {
        digest: String,
    },
    QualityUpgrade {
        digest: String,
    },
    ImproveQuality,
    Liked {
        generation: i64,
    },
}

pub(super) async fn apply(
    database: &mut SqliteConnection,
    account: &ActiveAccount,
    op: Operation,
) -> Result<Receipt, AuthFailure> {
    // Acquisition is a desktop feature. Look up the device bound to the
    // authenticated session; never take a platform label from the operation.
    // The existing desktop capability remains the separate admin boundary.
    let windows: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM devices WHERE id=? AND user_id=? AND platform='windows' AND revoked_at IS NULL)",
    )
    .bind(&account.device_id)
    .bind(&account.user_id)
    .fetch_one(&mut *database)
    .await?;
    if !windows {
        return Ok(Receipt::new(
            op.op_id,
            Status::Rejected,
            Some("AUTH_FORBIDDEN"),
            None,
        ));
    }
    let id = op.entity_id.to_string();
    let result = match (
        op.base_version.unwrap_or(0),
        serde_json::from_value(Value::Object(op.payload)),
    ) {
        (
            0,
            Ok(Action::Policy {
                generation,
                enabled,
            }),
        ) if id == account.device_id => {
            download_requests::set_policy(database, account, generation, enabled).await
        }
        (0, Ok(Action::LocalImport { digest })) => {
            download_requests::request_local_import(database, account, &id, &digest).await
        }
        (0, Ok(Action::QualityUpgrade { digest })) => {
            download_requests::request_quality_upgrade(database, account, &id, &digest).await
        }
        (0, Ok(Action::ImproveQuality)) => {
            download_requests::request_quality_improvement(database, account, op.op_id, &id).await
        }
        (
            0,
            Ok(Action::ManualYoutube {
                youtube_id,
                ignore_duration,
            }),
        ) => {
            download_requests::request_manual_youtube(
                database,
                account,
                op.op_id,
                &id,
                &youtube_id,
                ignore_duration,
            )
            .await
        }
        (0, Ok(Action::Explicit)) => {
            download_requests::request_with_status(
                database,
                account,
                op.op_id,
                &id,
                None,
                PRIORITY_MANUAL_DOWNLOAD,
            )
            .await
        }
        (0, Ok(Action::Liked { generation })) if generation > 0 => {
            download_requests::request_with_status(
                database,
                account,
                op.op_id,
                &id,
                Some(generation),
                PRIORITY_MANUAL_DOWNLOAD,
            )
            .await
        }
        _ => Err(AuthFailure::Validation),
    };
    let (status, code) = match result {
        Ok(true) => (Status::Applied, None),
        Ok(false) => (Status::Duplicate, None),
        Err(AuthFailure::Validation) => (Status::Rejected, Some("VALIDATION_FAILED")),
        Err(AuthFailure::TrackNotFound) => (Status::Rejected, Some("TRACK_NOT_FOUND")),
        Err(AuthFailure::SyncConflict) => (Status::Conflict, Some("SYNC_CONFLICT")),
        Err(error) => return Err(error),
    };
    Ok(Receipt::new(op.op_id, status, code, None))
}
