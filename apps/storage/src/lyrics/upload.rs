//! Accept a bounded, authenticated lyric sidecar directly from Client.
use super::*;
use axum::{
    body::{to_bytes, Body},
    http::{header, HeaderMap, StatusCode},
};
use sha2::{Digest, Sha256};
use std::time::Duration;

fn single<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    let mut values = headers.get_all(name).iter();
    let value = values.next()?.to_str().ok()?;
    values.next().is_none().then_some(value)
}

fn transfer_headers(headers: &HeaderMap) -> Option<(&str, &str, usize)> {
    let (scheme, ticket) = single(headers, header::AUTHORIZATION.as_str())?.split_once(' ')?;
    let digest = single(headers, "x-meowwave-sha256")?;
    let size: usize = single(headers, header::CONTENT_LENGTH.as_str())?
        .parse()
        .ok()?;
    (scheme.eq_ignore_ascii_case("Bearer")
        && (1..=4096).contains(&ticket.len())
        && valid_digest(digest)
        && (1..=LIMIT).contains(&size)
        && single(headers, header::CONTENT_TYPE.as_str()) == Some("application/json"))
    .then_some((ticket, digest, size))
}

fn sha256(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    let mut digest = String::with_capacity(64);
    for byte in Sha256::digest(bytes) {
        let _ = write!(&mut digest, "{byte:02x}");
    }
    digest
}

fn decode_upload(bytes: &[u8], digest: &str, target: &Target) -> Result<StoredLyrics> {
    if bytes.is_empty() || bytes.len() > LIMIT || sha256(bytes) != digest {
        return Err("invalid lyrics digest".into());
    }
    let mut manifest: StoredLyrics = serde_json::from_slice(bytes)?;
    let query: LyricsQuery = serde_json::from_str(&target.query)?;
    if manifest.asset_id != target.asset_id
        || manifest.recording_id != target.recording_id
        || manifest.provider != "lrclib"
        || manifest.query != query
        || manifest.original_text().is_none()
    {
        return Err("invalid lyrics identity or provider response".into());
    }
    let resolved = LrclibAdapter::decode_original(&query, &manifest.original)
        .map_err(|_| "invalid lyrics provider response")?;
    if resolved.text.format != manifest.format {
        return Err("invalid lyrics format".into());
    }
    // Metadata provided by a client is advisory; derive it from the
    // independently verified response for this storage asset.
    manifest.metadata = resolved.scoped_metadata(
        "lrclib",
        &target.recording_id,
        Some(&target.asset_id),
        query.duration_ms,
    );
    manifest.checked_at = now();
    Ok(manifest)
}

impl Storage {
    pub(crate) async fn upload_lyrics(
        &self,
        client: &Client,
        credentials: &Credentials,
        headers: HeaderMap,
        body: Body,
    ) -> StatusCode {
        let Some((ticket, digest, size)) = transfer_headers(&headers) else {
            return StatusCode::BAD_REQUEST;
        };
        let Ok(_lyrics) = self.lyrics_slot.try_acquire() else {
            return StatusCode::SERVICE_UNAVAILABLE;
        };
        let Ok(reply) = post::<Reply>(
            client,
            credentials,
            "upload-authorize",
            &json!({"generation":credentials.generation,"ticket":ticket}),
        )
        .await
        else {
            return StatusCode::FORBIDDEN;
        };
        let Some(target) = reply.target else {
            return StatusCode::CONFLICT;
        };
        let Ok(Ok(bytes)) =
            tokio::time::timeout(Duration::from_secs(10), to_bytes(body, size)).await
        else {
            return StatusCode::BAD_REQUEST;
        };
        if bytes.len() != size {
            return StatusCode::BAD_REQUEST;
        }
        let Ok(manifest) = decode_upload(&bytes, digest, &target) else {
            return StatusCode::UNPROCESSABLE_ENTITY;
        };
        // Serialize the short publication with deletion/inventory/audio writes.
        let Ok(_writer) = self.lyrics_writer().await else {
            return StatusCode::SERVICE_UNAVAILABLE;
        };
        let Ok(mut outcome) = self.publish_uploaded_lyrics(&target, &manifest).await else {
            return StatusCode::SERVICE_UNAVAILABLE;
        };
        outcome["generation"] = json!(credentials.generation);
        outcome["asset_id"] = json!(target.asset_id);
        outcome["audio_digest"] = json!(target.audio_digest);
        outcome["query"] = json!(target.query);
        match post::<Value>(client, credentials, "complete", &outcome).await {
            Ok(_) => StatusCode::NO_CONTENT,
            Err(_) => StatusCode::SERVICE_UNAVAILABLE,
        }
    }

    async fn publish_uploaded_lyrics(
        &self,
        target: &Target,
        manifest: &StoredLyrics,
    ) -> Result<Value> {
        let path = self
            .lyrics_object_path(&target.asset_id, &target.audio_digest)
            .await?;
        let previous = owned_manifest(&path, &target.asset_id);
        if let Some((_, stored)) = previous.as_ref() {
            if stored.recording_id == target.recording_id
                && stored.query == manifest.query
                && LrclibAdapter::decode_original(&stored.query, &stored.original)
                    .is_ok_and(|resolved| resolved.text.format == stored.format)
            {
                restore_text_sidecar(&path, stored, Some(stored));
                return ready(&path, stored);
            }
        }
        if fs2::available_space(&self.root)? < self.reserve.saturating_add(2 * LIMIT as u64) {
            return Err("insufficient space for lyrics".into());
        }
        persist_manifest(&path, manifest, previous.as_ref())?;
        ready(&path, manifest)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::HeaderValue;

    #[test]
    fn upload_revalidates_identity_and_original_provider_text() {
        let query = LyricsQuery {
            title: "Song".into(),
            artist: "Artist".into(),
            album: Some("Album".into()),
            duration_ms: Some(180_000),
            external_id: None,
            version_kind: Some("original".into()),
        };
        let target = Target {
            asset_id: "asset".into(),
            recording_id: "recording".into(),
            audio_digest: "a".repeat(64),
            query: serde_json::to_string(&query).unwrap(),
        };
        let mut manifest = StoredLyrics {
            asset_id: target.asset_id.clone(),
            recording_id: target.recording_id.clone(),
            provider: "lrclib".into(),
            query,
            format: LyricsFormat::Lrc,
            original: json!({
                "id":1,"trackName":"Song","artistName":"Artist","albumName":"Album",
                "duration":180.0,"instrumental":false,"plainLyrics":"Fixture",
                "syncedLyrics":"[00:01.00]Fixture"
            })
            .to_string(),
            checked_at: 0,
            metadata: None,
        };
        let bytes = serde_json::to_vec(&manifest).unwrap();
        let digest = sha256(&bytes);
        let stored = decode_upload(&bytes, &digest, &target).unwrap();
        let metadata = stored.metadata.unwrap();
        assert_eq!(metadata.external_id.as_deref(), Some("1"));
        assert_eq!(metadata.recording_id.as_deref(), Some("recording"));
        assert_eq!(metadata.asset_id.as_deref(), Some("asset"));
        assert!(decode_upload(&bytes, &"b".repeat(64), &target).is_err());
        manifest.asset_id = "another".into();
        let bytes = serde_json::to_vec(&manifest).unwrap();
        assert!(decode_upload(&bytes, &sha256(&bytes), &target).is_err());
    }

    #[test]
    fn upload_requires_bounded_json_and_digest() {
        let mut headers = HeaderMap::new();
        headers.insert(
            header::AUTHORIZATION,
            HeaderValue::from_static("Bearer ticket"),
        );
        headers.insert(
            header::CONTENT_TYPE,
            HeaderValue::from_static("application/json"),
        );
        headers.insert(header::CONTENT_LENGTH, HeaderValue::from_static("3"));
        headers.insert(
            "x-meowwave-sha256",
            HeaderValue::from_str(&"a".repeat(64)).unwrap(),
        );
        assert_eq!(transfer_headers(&headers).unwrap().2, 3);
        headers.insert(header::CONTENT_LENGTH, HeaderValue::from_static("2097153"));
        assert!(transfer_headers(&headers).is_none());
    }
}
