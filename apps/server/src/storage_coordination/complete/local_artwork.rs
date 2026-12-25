use super::*;

#[derive(Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "lowercase", deny_unknown_fields)]
pub(super) enum Media {
    Audio {
        source_id: Option<String>,
        container: String,
        codec: String,
        bitrate: i64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        stream_bitrate: Option<i64>,
        sample_rate: i64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        bit_depth: Option<u8>,
        duration_ms: i64,
    },
    Artwork {
        mime_type: String,
        width: i64,
        height: i64,
    },
}

impl Media {
    pub(super) fn quality(&self) -> Option<meowwave_native_music::audio_provenance::MeasuredAudio> {
        let Self::Audio {
            source_id: Some(_),
            container,
            codec,
            stream_bitrate,
            sample_rate,
            bit_depth,
            ..
        } = self
        else {
            return None;
        };
        meowwave_native_music::audio_provenance::MeasuredAudio {
            container: container.clone(),
            codec: codec.clone(),
            bitrate: *stream_bitrate,
            sample_rate: Some(*sample_rate),
            bit_depth: *bit_depth,
        }
        .validated()
    }
}

pub(super) async fn validate(
    tx: &mut Transaction<'_, Sqlite>,
    input: &Complete,
    target: &Target,
) -> Result<(), AuthFailure> {
    if target.kind == "artwork"
        && target.client_fallback
        && (input.provenance != super::super::fallback::PROVENANCE
            || super::super::client_priority::expected(
                tx,
                &input.lease.job_id,
                input.lease.fence,
                &input.digest,
                input.size_bytes,
            )
            .await?
                != Some(1))
    {
        return Err(AuthFailure::Validation);
    }
    Ok(())
}

// Only the existing library placement, not a local filesystem path, is
// included in the signed artwork grant. Bound the opaque token size.
pub(in crate::storage_coordination) async fn location(
    tx: &mut Transaction<'_, Sqlite>,
    release: &str,
) -> Result<serde_json::Value, AuthFailure> {
    let placement = super::placement(tx, None, Some(release)).await?;
    let bounded =
        |value: Option<String>| value.map(|name| name.trim().chars().take(128).collect::<String>());
    Ok(json!({
        "artist":bounded(placement.artist),
        "album":bounded(placement.album),
        "release_date":bounded(placement.release_date),
    }))
}
