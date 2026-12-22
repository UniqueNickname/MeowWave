//! Metadata for exact asset bytes, independent of latest playable sources.
use meowwave_native_music::{
    audio_provenance::{
        AudioOrigin, AudioProvenance, Delivery, MeasuredAudio, Method, LOCAL_FILE_HEADER,
        ORIGIN_HEADER,
    },
    MusicProvider,
};
use sqlx::{Sqlite, Transaction};

use crate::auth::AuthFailure;

pub(super) fn claim_origin(
    headers: &axum::http::HeaderMap,
    artwork: bool,
    received_at_ms: i64,
) -> Option<String> {
    if artwork {
        return None;
    }
    let mut values = headers.get_all(ORIGIN_HEADER).iter();
    let origin = AudioOrigin::from_header(values.next()?.to_str().ok()?)?;
    values.next().is_none().then_some(())?;
    origin.as_client_report(received_at_ms).header_value()
}

pub(super) fn claim_local_file(headers: &axum::http::HeaderMap, artwork: bool) -> bool {
    let values = headers.get_all(LOCAL_FILE_HEADER);
    let mut values = values.iter();
    !artwork
        && values.next().is_some_and(|value| value.as_bytes() == b"1")
        && values.next().is_none()
}

pub(super) async fn publication(
    tx: &mut Transaction<'_, Sqlite>,
    source_id: Option<&str>,
    lease: &super::complete::Lease,
    digest: &str,
    size: i64,
) -> Result<String, AuthFailure> {
    let (delivery, origin, local_file) = if let Some(id) = source_id {
        (
            Delivery::Direct,
            descriptor(tx, id, crate::auth::now_ms()).await?,
            false,
        )
    } else {
        let claim: Option<(Option<String>, bool)> = sqlx::query_as(
            "SELECT audio_origin,local_file FROM storage_client_upload_leases
             WHERE job_id=? AND fence=? AND digest=? AND size_bytes=?",
        )
        .bind(&lease.job_id)
        .bind(lease.fence)
        .bind(digest)
        .bind(size)
        .fetch_optional(&mut **tx)
        .await?;
        let (header, local_file) = claim.unwrap_or_default();
        (
            Delivery::ClientFallback,
            header.as_deref().and_then(AudioOrigin::from_header),
            local_file,
        )
    };
    let mut value = AudioProvenance::new(delivery, origin);
    value.local_file = local_file && value.origin.is_none();
    serde_json::to_string(&value).map_err(|_| AuthFailure::Unavailable)
}

async fn descriptor(
    tx: &mut Transaction<'_, Sqlite>,
    id: &str,
    observed_at_ms: Option<i64>,
) -> Result<Option<AudioOrigin>, AuthFailure> {
    let fields: Option<(String, String)> =
        sqlx::query_as("SELECT provider, external_key FROM recording_sources WHERE id=?")
            .bind(id)
            .fetch_optional(&mut **tx)
            .await?;
    Ok(fields.and_then(|(provider, key)| {
        AudioOrigin::descriptor(
            MusicProvider::from_name(&provider)?,
            &key,
            Method::ProviderDownload,
            observed_at_ms,
        )
    }))
}

#[derive(sqlx::FromRow)]
struct AssetFields {
    provenance: Option<String>,
    originating_source_id: Option<String>,
    container: String,
    codec: String,
    bitrate: Option<i64>,
    sample_rate: Option<i64>,
}

pub(super) async fn read_asset(
    tx: &mut Transaction<'_, Sqlite>,
    id: &str,
) -> Result<(Option<AudioOrigin>, Option<MeasuredAudio>), AuthFailure> {
    let Some(row) = sqlx::query_as::<_, AssetFields>(
        "SELECT provenance, originating_source_id, container, codec, bitrate, sample_rate
         FROM audio_assets WHERE id=? AND verification_state='verified'",
    )
    .bind(id)
    .fetch_optional(&mut **tx)
    .await?
    else {
        return Ok((None, None));
    };
    let origin = if let Some(value) = row.provenance {
        serde_json::from_str::<AudioProvenance>(&value)
            .ok()
            .and_then(|item| item.origin)
            .and_then(AudioOrigin::validated)
    } else if let Some(id) = row.originating_source_id {
        // This FK belongs to the concrete asset; no recording-level guess
        // and no fabricated acquisition timestamp for legacy rows.
        descriptor(tx, &id, None).await?
    } else {
        None
    };
    let measured = MeasuredAudio {
        container: row.container,
        codec: row.codec,
        bitrate: row.bitrate,
        sample_rate: row.sample_rate,
        bit_depth: None,
    }
    .validated();
    Ok((origin, measured))
}

#[cfg(test)]
mod tests {
    use super::*;
    use meowwave_native_music::audio_provenance::Confidence;

    #[test]
    fn local_file_header_is_audio_only_and_rejects_duplicate_values() {
        let mut headers = axum::http::HeaderMap::new();
        assert!(!claim_local_file(&headers, false));
        headers.append(LOCAL_FILE_HEADER, "1".parse().unwrap());
        assert!(claim_local_file(&headers, false));
        assert!(!claim_local_file(&headers, true));
        headers.append(LOCAL_FILE_HEADER, "1".parse().unwrap());
        assert!(!claim_local_file(&headers, false));
    }

    #[test]
    fn client_assertion_never_becomes_verified_and_ignores_artwork() {
        let mut headers = axum::http::HeaderMap::new();
        let origin = AudioOrigin::descriptor(
            MusicProvider::Youtube,
            "ABCDEFGHIJK",
            Method::ProviderDownload,
            Some(42),
        )
        .unwrap();
        headers.append(
            ORIGIN_HEADER,
            origin.header_value().unwrap().parse().unwrap(),
        );
        let normalized = claim_origin(&headers, false, 100).unwrap();
        let decoded = AudioOrigin::from_header(&normalized).unwrap();
        assert_eq!(decoded.confidence, Confidence::ClientReported);
        assert_eq!(decoded.observed_at_ms, Some(42));
        assert!(claim_origin(&headers, true, 100).is_none());
        headers.append(ORIGIN_HEADER, "not-json".parse().unwrap());
        assert!(claim_origin(&headers, false, 100).is_none());
    }
}
