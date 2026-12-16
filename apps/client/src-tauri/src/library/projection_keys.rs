use serde_json::{Map, Value};
use uuid::Uuid;

use crate::auth::AuthError;

mod release_projection;

pub(in crate::library) fn validate_like(
    payload: &Map<String, Value>,
    entity_id: Uuid,
    version: i64,
) -> Result<(), AuthError> {
    let payload_id = payload
        .get("entity_id")
        .and_then(Value::as_str)
        .and_then(|id| Uuid::parse_str(id).ok());
    if payload_id != Some(entity_id)
        || payload.get("version").and_then(Value::as_i64) != Some(version)
        || payload.get("active").and_then(Value::as_bool).is_none()
        || !payload
            .get("changed_at")
            .and_then(Value::as_str)
            .is_some_and(|date| !date.is_empty())
    {
        return Err(AuthError::UnexpectedResponse);
    }
    Ok(())
}

pub(in crate::library) fn upsert_key(
    kind: &str,
    entity_id: Uuid,
    version: i64,
    payload: &Map<String, Value>,
) -> Result<String, AuthError> {
    match kind {
        "like" | "save_album" | "follow_artist" => validate_like(payload, entity_id, version)?,
        "release" => release_projection::validate(payload, entity_id)?,
        "availability" => {
            let id = |field: &str| {
                payload
                    .get(field)
                    .and_then(Value::as_str)
                    .and_then(|id| Uuid::parse_str(id).ok())
            };
            let device = id("device_id").ok_or(AuthError::UnexpectedResponse)?;
            if payload.len() != 4
                || id("recording_id") != Some(entity_id)
                || !matches!(
                    payload.get("state").and_then(Value::as_str),
                    Some("available" | "missing" | "removed")
                )
                || !payload
                    .get("updated_at")
                    .and_then(Value::as_str)
                    .is_some_and(|date| !date.is_empty())
            {
                return Err(AuthError::UnexpectedResponse);
            }
            return Ok(format!("{device}/{entity_id}"));
        }
        _ => {}
    }
    Ok(entity_id.to_string())
}
