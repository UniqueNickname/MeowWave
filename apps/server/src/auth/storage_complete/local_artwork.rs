use super::*;

#[derive(Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "lowercase", deny_unknown_fields)]
pub(super) enum Media {
    Audio {
        source_id: Option<String>,
        container: String,
        codec: String,
        bitrate: i64,
        sample_rate: i64,
        duration_ms: i64,
    },
    Artwork {
        mime_type: String,
        width: i64,
        height: i64,
    },
}

pub(super) async fn validate(
    tx: &mut Transaction<'_, Sqlite>,
    input: &Complete,
    target: &Target,
) -> Result<(), AuthFailure> {
    if target.kind == "artwork"
        && target.client_fallback
        && (input.provenance != super::super::storage_fallback::PROVENANCE
            || super::super::storage_client_priority::expected(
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
