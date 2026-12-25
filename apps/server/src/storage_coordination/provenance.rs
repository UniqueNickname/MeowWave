//! Metadata for exact asset bytes, independent of latest playable sources.
use meowwave_native_music::{
    audio_provenance::{
        declared_origin_from_header, validate_declared_origin, AudioOrigin, AudioProvenance,
        Delivery, MeasuredAudio, Method, DECLARED_IMPORT_ORIGIN_HEADER, LOCAL_FILE_HEADER,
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

pub(super) fn claim_import_label(
    headers: &axum::http::HeaderMap,
    local_file: bool,
) -> Option<String> {
    if !local_file {
        return None;
    }
    let mut values = headers.get_all(DECLARED_IMPORT_ORIGIN_HEADER).iter();
    let label = declared_origin_from_header(values.next()?.to_str().ok()?)?;
    values.next().is_none().then_some(label)
}

pub(super) struct PublishedProvenance {
    pub(super) metadata: String,
    label: Option<(String, String)>,
}

impl PublishedProvenance {
    pub(super) fn add_measurement(&mut self, measured: MeasuredAudio) -> Result<(), AuthFailure> {
        let existing: AudioProvenance =
            serde_json::from_str(&self.metadata).map_err(|_| AuthFailure::Unavailable)?;
        self.metadata = serde_json::to_string(&existing.with_measured_audio(Some(measured)))
            .map_err(|_| AuthFailure::Unavailable)?;
        Ok(())
    }

    pub(super) async fn save_label(
        self,
        tx: &mut Transaction<'_, Sqlite>,
        asset_id: &str,
    ) -> Result<(), AuthFailure> {
        if let Some((user_id, label)) = self.label {
            sqlx::query(
                "INSERT INTO storage_audio_import_labels(asset_id,user_id,label)
                 SELECT id,?,? FROM audio_assets WHERE id=? AND json_extract(provenance,'$.local_file')=1
                 AND originating_source_id IS NULL AND json_extract(provenance,'$.origin') IS NULL
                 ON CONFLICT(asset_id,user_id) DO NOTHING",
            ).bind(user_id).bind(label).bind(asset_id).execute(&mut **tx).await?;
        }
        Ok(())
    }
}

#[derive(sqlx::FromRow)]
struct UploadClaim {
    audio_origin: Option<String>,
    local_file: bool,
    import_label: Option<String>,
    import_label_user_id: Option<String>,
}

pub(super) async fn publication(
    tx: &mut Transaction<'_, Sqlite>,
    source_id: Option<&str>,
    lease: &super::complete::Lease,
    digest: &str,
    size: i64,
    manual_selection: bool,
) -> Result<PublishedProvenance, AuthFailure> {
    let (delivery, origin, local_file, label) = if let Some(id) = source_id {
        (
            Delivery::Direct,
            descriptor(
                tx,
                id,
                crate::auth::now_ms(),
                if manual_selection {
                    Method::ManualSelection
                } else {
                    Method::ProviderDownload
                },
            )
            .await?,
            false,
            None,
        )
    } else {
        let claim: Option<UploadClaim> = sqlx::query_as(
            "SELECT audio_origin,local_file,import_label,import_label_user_id FROM storage_client_upload_leases
             WHERE job_id=? AND fence=? AND digest=? AND size_bytes=?",
        )
        .bind(&lease.job_id)
        .bind(lease.fence)
        .bind(digest)
        .bind(size)
        .fetch_optional(&mut **tx)
        .await?;
        let (origin, local_file, label) = claim.map_or((None, false, None), |claim| {
            let origin = claim
                .audio_origin
                .as_deref()
                .and_then(AudioOrigin::from_header);
            let local_file = claim.local_file && origin.is_none();
            let label = if local_file {
                claim
                    .import_label_user_id
                    .zip(claim.import_label)
                    .and_then(|(user, label)| {
                        Some((user, validate_declared_origin(&label)?.to_owned()))
                    })
            } else {
                None
            };
            (origin, local_file, label)
        });
        (Delivery::ClientFallback, origin, local_file, label)
    };
    let value = AudioProvenance::new(delivery, origin).with_local_file(local_file, None);
    let metadata = serde_json::to_string(&value).map_err(|_| AuthFailure::Unavailable)?;
    Ok(PublishedProvenance { metadata, label })
}

async fn descriptor(
    tx: &mut Transaction<'_, Sqlite>,
    id: &str,
    observed_at_ms: Option<i64>,
    method: Method,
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
            method,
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
    import_label: Option<String>,
}

#[derive(Default)]
pub(super) struct ReadProvenance {
    pub(super) origin: Option<AudioOrigin>,
    pub(super) measured_audio: Option<MeasuredAudio>,
    pub(super) local_file: bool,
    pub(super) import_label: Option<String>,
}

pub(super) async fn read_asset(
    tx: &mut Transaction<'_, Sqlite>,
    id: &str,
    user_id: &str,
) -> Result<ReadProvenance, AuthFailure> {
    let Some(row) = sqlx::query_as::<_, AssetFields>(
        "SELECT a.provenance, a.originating_source_id, a.container, a.codec, a.bitrate, a.sample_rate,
                label.label AS import_label
         FROM audio_assets a LEFT JOIN storage_audio_import_labels label ON label.asset_id=a.id AND label.user_id=?2
         WHERE a.id=?1 AND a.verification_state='verified'",
    )
    .bind(id)
    .bind(user_id)
    .fetch_optional(&mut **tx)
    .await?
    else {
        return Ok(ReadProvenance::default());
    };
    let stored = row
        .provenance
        .as_deref()
        .and_then(|value| serde_json::from_str::<AudioProvenance>(value).ok());
    let origin = if row.provenance.is_some() {
        stored
            .as_ref()
            .and_then(|item| item.origin.clone())
            .and_then(AudioOrigin::validated)
    } else if let Some(id) = row.originating_source_id {
        // This FK belongs to the concrete asset; never guess by recording.
        descriptor(tx, &id, None, Method::ProviderDownload).await?
    } else {
        None
    };
    let local_file = origin.is_none()
        && stored
            .as_ref()
            .is_some_and(|value| value.local_file || value.downloaded_via == Delivery::LocalImport);
    let import_label = if local_file {
        row.import_label
            .as_deref()
            .and_then(validate_declared_origin)
            .map(str::to_owned)
    } else {
        None
    };
    let measured_audio = MeasuredAudio {
        container: row.container,
        codec: row.codec,
        bitrate: row.bitrate,
        sample_rate: row.sample_rate,
        bit_depth: stored
            .as_ref()
            .and_then(|value| value.measured_audio.as_ref())
            .and_then(|audio| audio.bit_depth),
    }
    .validated();
    Ok(ReadProvenance {
        origin,
        measured_audio,
        local_file,
        import_label,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use meowwave_native_music::audio_provenance::Confidence;

    #[test]
    fn manual_label_requires_a_single_value_on_a_local_file() {
        use meowwave_native_music::audio_provenance::declared_origin_header;
        let mut headers = axum::http::HeaderMap::new();
        let label = declared_origin_header("Monochrome · 日本語").unwrap();
        headers.append(DECLARED_IMPORT_ORIGIN_HEADER, label.parse().unwrap());
        assert!(claim_import_label(&headers, false).is_none());
        assert_eq!(
            claim_import_label(&headers, true).as_deref(),
            Some("Monochrome · 日本語")
        );
        headers.append(DECLARED_IMPORT_ORIGIN_HEADER, "broken".parse().unwrap());
        assert!(claim_import_label(&headers, true).is_none());
    }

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
