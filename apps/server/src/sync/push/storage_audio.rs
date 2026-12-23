use super::*;
use crate::storage_coordination::download_requests;

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
enum Action {
    Policy { generation: i64, enabled: bool },
    Explicit,
    LocalImport { digest: String },
    QualityUpgrade { digest: String },
    Liked { generation: i64 },
}

pub(super) async fn apply(
    database: &mut SqliteConnection,
    account: &ActiveAccount,
    op: Operation,
) -> Result<Receipt, AuthFailure> {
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
        (0, Ok(Action::Explicit)) => download_requests::request(database, account, &id, None).await,
        (0, Ok(Action::Liked { generation })) if generation > 0 => {
            download_requests::request(database, account, &id, Some(generation)).await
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
