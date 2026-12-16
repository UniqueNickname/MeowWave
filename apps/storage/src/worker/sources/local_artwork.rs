//! Publish a previously staged sidecar through the ordinary artwork lease.
use super::*;
use serde_json::json;

pub(super) async fn from_bytes(root: &Path, bytes: &[u8], limit: u64) -> Result<Acquired, Failure> {
    if bytes.is_empty() || bytes.len() as u64 > limit {
        return Err(Failure::InvalidMedia);
    }
    let directory = tempfile::tempdir_in(root.join("temporary")).map_err(Failure::io)?;
    let path = directory.path().join("cover");
    std::fs::write(&path, bytes).map_err(Failure::io)?;
    let media = media::artwork(&path).map_err(|error| Failure::media(error.as_ref()))?;
    let (digest, size) = verified_bytes(&path, limit).await?;
    Ok(Acquired {
        path,
        digest,
        size,
        provenance: "configured authorized library; catalog artwork URL".into(),
        media,
        _directory: directory,
    })
}

pub(in crate::worker) async fn existing(
    storage: &Storage,
    placement: &crate::layout::Placement,
) -> Result<Option<Acquired>, Failure> {
    // Unknown folders can contain unrelated recordings; never infer a release
    // identity from an arbitrary file or a collision-suffixed cover.
    if placement.artist.as_deref().is_none_or(str::is_empty)
        || placement.album.as_deref().is_none_or(str::is_empty)
    {
        return Ok(None);
    }
    for mime in ["image/webp", "image/jpeg", "image/png"] {
        let media = json!({"kind":"artwork","mime_type":mime});
        let relative = placement
            .relative_path(None, &media, &"0".repeat(64))
            .map_err(|error| Failure::media(error.as_ref()))?;
        let row: Option<(String, i64)> = sqlx::query_as(
            "SELECT p.digest,s.size_bytes FROM object_paths p JOIN staged_objects s
             ON s.kind=p.kind AND s.digest=p.digest WHERE p.kind='artwork'
             AND p.relative_path=? AND s.state='verified_bytes'",
        )
        .bind(&relative)
        .fetch_optional(&storage.database)
        .await
        .map_err(|error| Failure::classify(&error))?;
        let Some((digest, size)) = row else { continue };
        let path = storage
            .object_path("artwork", &digest)
            .await
            .map_err(|error| Failure::classify(error.as_ref()))?;
        if !path.try_exists().map_err(Failure::io)? {
            continue;
        }
        let actual = match verified_bytes(&path, 8 * 1024 * 1024).await {
            Ok(actual) => actual,
            Err(Failure::InvalidMedia | Failure::DiskFull) => continue,
            Err(error) => return Err(error),
        };
        if actual
            != (
                digest.clone(),
                u64::try_from(size).map_err(|_| Failure::DatabaseError)?,
            )
        {
            continue;
        }
        let metadata = match media::artwork(&path) {
            Ok(metadata) => metadata,
            Err(error) => match Failure::media(error.as_ref()) {
                Failure::InvalidMedia => continue,
                error => return Err(error),
            },
        };
        if metadata["mime_type"] != mime {
            continue;
        }
        return Ok(Some(Acquired {
            path,
            digest,
            size: actual.1,
            provenance: "configured authorized library; verified existing sidecar".into(),
            media: metadata,
            _directory: tempfile::tempdir_in(storage.root.join("temporary"))
                .map_err(Failure::io)?,
        }));
    }
    Ok(None)
}
