use std::collections::HashSet;

use serde::Deserialize;

use super::*;

#[derive(Deserialize)]
struct Projection {
    release: ReleaseIdentity,
    tracks: Vec<Placement>,
}

#[derive(Deserialize)]
struct ReleaseIdentity {
    id: Uuid,
    group_id: Uuid,
    title: String,
    artists: Vec<Artist>,
}

#[derive(Deserialize)]
struct Artist {
    id: Uuid,
    name: String,
}

#[derive(Deserialize)]
struct Placement {
    disc: u32,
    position: u32,
    recording_id: Uuid,
}

pub(super) fn validate(payload: &Map<String, Value>, id: Uuid) -> Result<(), AuthError> {
    let projection: Projection = serde_json::from_value(Value::Object(payload.clone()))
        .map_err(|_| AuthError::UnexpectedResponse)?;
    let release = projection.release;
    if release.id != id
        || release.group_id.is_nil()
        || release.title.trim().is_empty()
        || release
            .artists
            .iter()
            .any(|artist| artist.id.is_nil() || artist.name.trim().is_empty())
        || projection.tracks.len() > 500
    {
        return Err(AuthError::UnexpectedResponse);
    }
    let mut positions = HashSet::new();
    if projection.tracks.iter().any(|track| {
        track.disc == 0
            || track.position == 0
            || track.recording_id.is_nil()
            || !positions.insert((track.disc, track.position))
    }) {
        return Err(AuthError::UnexpectedResponse);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn validates_release_identity_and_distinct_positions_not_recording_ids() {
        let id = Uuid::new_v4();
        let recording = Uuid::new_v4();
        let mut body = json!({
            "release": {"id":id,"group_id":Uuid::new_v4(),"title":"Album","artists":[]},
            "tracks": [
                {"disc":1,"position":1,"recording_id":recording},
                {"disc":2,"position":1,"recording_id":recording}
            ]
        });
        assert!(validate(body.as_object().unwrap(), id).is_ok());
        body["tracks"][1]["disc"] = json!(1);
        assert_eq!(
            validate(body.as_object().unwrap(), id),
            Err(AuthError::UnexpectedResponse)
        );
    }
}
