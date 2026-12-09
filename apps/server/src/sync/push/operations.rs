use super::*;

pub(super) async fn apply_preferences_operation(
    database: &mut SqliteConnection,
    account: &ActiveAccount,
    op: Operation,
) -> Result<Receipt, AuthFailure> {
    let patch = preferences::Patch::for_sync(op.base_version, op.payload);
    let (Ok(patch), true) = (patch, op.entity_id.to_string() == account.user_id) else {
        return Ok(Receipt::new(
            op.op_id,
            Status::Rejected,
            Some("VALIDATION_FAILED"),
            None,
        ));
    };
    let (preferences, outcome) = preferences::apply(database, &account.user_id, patch).await?;
    let (status, code) = match outcome {
        preferences::Outcome::Applied => (Status::Applied, None),
        preferences::Outcome::Duplicate => (Status::Duplicate, None),
        preferences::Outcome::Conflict => (Status::Conflict, Some("SYNC_CONFLICT")),
    };
    Ok(Receipt::new(
        op.op_id,
        status,
        code,
        Some(Current::Preferences(preferences)),
    ))
}

pub(super) async fn apply_listening_operation(
    database: &mut SqliteConnection,
    account: &ActiveAccount,
    op: Operation,
) -> Result<Receipt, AuthFailure> {
    let result = match serde_json::from_value::<listening::Event>(Value::Object(op.payload)) {
        Ok(event) if event.event_id == op.entity_id && op.base_version.unwrap_or(0) == 0 => {
            listening::apply(database, account, event).await
        }
        _ => Err(AuthFailure::Validation),
    };
    let (status, code) = match result {
        Ok(false) => (Status::Applied, None),
        Ok(true) => (Status::Duplicate, None),
        Err(AuthFailure::SyncConflict) => (Status::Conflict, Some("SYNC_CONFLICT")),
        Err(AuthFailure::Conflict) => (Status::Rejected, Some("IDEMPOTENCY_MISMATCH")),
        Err(AuthFailure::TrackNotFound) => (Status::Rejected, Some("TRACK_NOT_FOUND")),
        Err(AuthFailure::Validation) => (Status::Rejected, Some("VALIDATION_FAILED")),
        Err(error) => return Err(error),
    };
    Ok(Receipt::new(op.op_id, status, code, None))
}

pub(super) async fn apply_delete_operation(
    database: &mut SqliteConnection,
    account: &ActiveAccount,
    op: Operation,
) -> Result<Receipt, AuthFailure> {
    let id = op.entity_id.to_string();
    let result = match op.base_version {
        Some(version) if version >= 0 && op.payload.is_empty() => {
            apply_delete(database, account, &id, version).await
        }
        _ => Err(AuthFailure::Validation),
    };
    match result {
        Ok((version, duplicate)) => Ok(Receipt {
            op_id: op.op_id,
            status: if duplicate {
                Status::Duplicate
            } else {
                Status::Applied
            },
            version: Some(version),
            code: None,
            current: None,
        }),
        Err(error) => playlist_receipt(database, account, op.op_id, &id, Err(error)).await,
    }
}

pub(super) async fn playlist_receipt(
    database: &mut SqliteConnection,
    account: &ActiveAccount,
    op_id: Uuid,
    id: &str,
    result: Result<(Playlist, bool), AuthFailure>,
) -> Result<Receipt, AuthFailure> {
    let (status, code, current) = match result {
        Ok((playlist, duplicate)) => (
            if duplicate {
                Status::Duplicate
            } else {
                Status::Applied
            },
            None,
            Some(playlist),
        ),
        Err(AuthFailure::SyncConflict) => (
            Status::Conflict,
            Some("SYNC_CONFLICT"),
            get_playlist(database, &account.user_id, id).await?,
        ),
        Err(AuthFailure::PlaylistNotFound) => (Status::Rejected, Some("PLAYLIST_NOT_FOUND"), None),
        Err(AuthFailure::TrackNotFound) => (Status::Rejected, Some("TRACK_NOT_FOUND"), None),
        Err(AuthFailure::Validation) => (Status::Rejected, Some("VALIDATION_FAILED"), None),
        Err(AuthFailure::Conflict) => (Status::Rejected, Some("IDEMPOTENCY_MISMATCH"), None),
        Err(error) => return Err(error),
    };
    Ok(Receipt::new(
        op_id,
        status,
        code,
        current.map(Current::Playlist),
    ))
}

pub(super) async fn apply_create_operation(
    database: &mut SqliteConnection,
    account: &ActiveAccount,
    op: Operation,
    request_id: &str,
) -> Result<Receipt, AuthFailure> {
    let result = match serde_json::from_value::<PlaylistCreatePayload>(Value::Object(op.payload)) {
        Ok(payload) if op.base_version.unwrap_or(0) == 0 => {
            let input = PlaylistInput {
                id: op.entity_id,
                title: payload.title,
                description: payload.description,
            };
            match input.validate() {
                Ok(()) => apply_create(database, account, request_id, input).await,
                Err(error) => Err(error),
            }
        }
        _ => Err(AuthFailure::Validation),
    };
    playlist_receipt(
        database,
        account,
        op.op_id,
        &op.entity_id.to_string(),
        result,
    )
    .await
}

pub(super) async fn apply_availability_operation(
    database: &mut SqliteConnection,
    account: &ActiveAccount,
    op: Operation,
) -> Result<Receipt, AuthFailure> {
    let result = match serde_json::from_value(Value::Object(op.payload)) {
        Ok(report) => {
            availability::apply(
                database,
                account,
                &op.entity_id.to_string(),
                op.base_version.unwrap_or(0),
                report,
            )
            .await
        }
        Err(_) => Err(AuthFailure::Validation),
    };
    let (status, version, code, current) = match result {
        Ok(Outcome::Applied(version, current)) => {
            (Status::Applied, Some(version), None, Some(current))
        }
        Ok(Outcome::Duplicate(version, current)) => {
            (Status::Duplicate, Some(version), None, Some(current))
        }
        Ok(Outcome::Conflict(version, current)) => (
            Status::Conflict,
            Some(version),
            Some("SYNC_CONFLICT"),
            current,
        ),
        Err(AuthFailure::TrackNotFound) => (Status::Rejected, None, Some("TRACK_NOT_FOUND"), None),
        Err(AuthFailure::Validation) => (Status::Rejected, None, Some("VALIDATION_FAILED"), None),
        Err(error) => return Err(error),
    };
    Ok(Receipt {
        op_id: op.op_id,
        status,
        version,
        code: code.map(str::to_owned),
        current: current.map(Current::Availability),
    })
}

pub(super) async fn apply_like_operation(
    database: &mut SqliteConnection,
    account: &ActiveAccount,
    op: Operation,
    request_id: &str,
) -> Result<Receipt, AuthFailure> {
    let (Some(base_version), Ok(DesiredState { active })) = (
        op.base_version,
        serde_json::from_value(Value::Object(op.payload)),
    ) else {
        return Ok(Receipt::new(
            op.op_id,
            Status::Rejected,
            Some("VALIDATION_FAILED"),
            None,
        ));
    };
    let result = apply_like(
        database,
        account,
        &op.entity_id.to_string(),
        request_id,
        SetSaved {
            active,
            base_version,
        },
    )
    .await;
    let (status, code, current) = match result {
        Ok(LikeOutcome::Applied(like)) => (Status::Applied, None, Some(like)),
        Ok(LikeOutcome::Duplicate(like)) => (Status::Duplicate, None, Some(like)),
        Ok(LikeOutcome::Conflict(like)) => (Status::Conflict, Some("SYNC_CONFLICT"), Some(like)),
        Err(AuthFailure::TrackNotFound) => (Status::Rejected, Some("TRACK_NOT_FOUND"), None),
        Err(AuthFailure::Validation) => (Status::Rejected, Some("VALIDATION_FAILED"), None),
        Err(AuthFailure::Conflict) => (Status::Rejected, Some("IDEMPOTENCY_MISMATCH"), None),
        Err(error) => return Err(error),
    };
    Ok(Receipt::new(
        op.op_id,
        status,
        code,
        current.map(Current::Like),
    ))
}

pub(super) async fn apply_saved_operation(
    database: &mut SqliteConnection,
    account: &ActiveAccount,
    op: Operation,
    request_id: &str,
) -> Result<Receipt, AuthFailure> {
    let (Some(base_version), Ok(DesiredState { active }), Some(collection)) = (
        op.base_version,
        serde_json::from_value(Value::Object(op.payload.clone())),
        match op.kind.as_str() {
            "save_album" => Some(Collection::Album),
            "follow_artist" => Some(Collection::Artist),
            _ => None,
        },
    ) else {
        return Ok(Receipt::new(
            op.op_id,
            Status::Rejected,
            Some("VALIDATION_FAILED"),
            None,
        ));
    };
    let result = collection::apply(
        database,
        account,
        collection,
        &op.entity_id.to_string(),
        request_id,
        SetSaved {
            active,
            base_version,
        },
    )
    .await;
    let (status, code, current) = match result {
        Ok(SavedOutcome::Applied(saved)) => (Status::Applied, None, Some(saved)),
        Ok(SavedOutcome::Duplicate(saved)) => (Status::Duplicate, None, Some(saved)),
        Ok(SavedOutcome::Conflict(saved)) => (Status::Conflict, Some("SYNC_CONFLICT"), Some(saved)),
        Err(AuthFailure::ReleaseNotFound) => (Status::Rejected, Some("RELEASE_NOT_FOUND"), None),
        Err(AuthFailure::ArtistNotFound) => (Status::Rejected, Some("ARTIST_NOT_FOUND"), None),
        Err(AuthFailure::Validation) => (Status::Rejected, Some("VALIDATION_FAILED"), None),
        Err(AuthFailure::Conflict) => (Status::Rejected, Some("IDEMPOTENCY_MISMATCH"), None),
        Err(error) => return Err(error),
    };
    Ok(Receipt::new(
        op.op_id,
        status,
        code,
        current.map(Current::Saved),
    ))
}
