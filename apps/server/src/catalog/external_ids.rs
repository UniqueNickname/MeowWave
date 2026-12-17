use std::{collections::BTreeSet, net::SocketAddr, sync::Arc};

use axum::{
    extract::{rejection::PathRejection, ConnectInfo, Path, State},
    http::{header, HeaderMap},
    response::{IntoResponse, Response},
    Json,
};

use reqwest::Url;
use sqlx::SqliteConnection;
use uuid::Uuid;

use super::{resolve_track, Catalog};
use crate::auth::{local_peer, require_active, AuthFailure};

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub(crate) struct SpotifyTrackId<'a>(&'a str);

fn valid_id(id: &str) -> bool {
    id.len() == 22 && id.bytes().all(|byte| byte.is_ascii_alphanumeric())
}

pub(crate) fn spotify_uri(reference: &str) -> Option<SpotifyTrackId<'_>> {
    let (scheme, id) = reference.trim().split_at_checked("spotify:track:".len())?;
    (scheme.eq_ignore_ascii_case("spotify:track:") && valid_id(id)).then_some(SpotifyTrackId(id))
}

impl SpotifyTrackId<'_> {
    pub(crate) fn canonical(self) -> String {
        format!("spotify:track:{}", self.0)
    }
}

// Parse as data only; never resolve or follow a Spotify URL.
pub(crate) fn spotify_url(reference: &str) -> Option<String> {
    let url = Url::parse(reference.trim()).ok()?;
    if url.scheme() != "https"
        || url.host_str() != Some("open.spotify.com")
        || !url.username().is_empty()
        || url.password().is_some()
        || url.port().is_some()
    {
        return None;
    }
    let mut segments = url.path_segments()?;
    let first = segments.next()?;
    let kind = if first.strip_prefix("intl-").is_some_and(|locale| {
        locale.len() == 2 && locale.bytes().all(|byte| byte.is_ascii_lowercase())
    }) {
        segments.next()?
    } else {
        first
    };
    let id = segments.next()?;
    (kind == "track" && valid_id(id) && segments.all(str::is_empty)).then(|| id.to_owned())
}

pub(crate) fn canonical_spotify(reference: &str) -> Option<String> {
    spotify_uri(reference)
        .map(SpotifyTrackId::canonical)
        .or_else(|| spotify_url(reference).map(|id| SpotifyTrackId(&id).canonical()))
}

pub(crate) enum Lookup {
    Known(Uuid),
    Unknown,
    Conflict(Option<Uuid>),
}

pub(crate) async fn lookup_spotify(
    db: &mut SqliteConnection,
    id: SpotifyTrackId<'_>,
) -> Result<Lookup, AuthFailure> {
    let stored: Option<(String, bool)> = sqlx::query_as(
        "SELECT recording_id, verified FROM catalog_external_ids
         WHERE provider='spotify' AND entity_kind='recording' AND external_id=?",
    )
    .bind(id.0)
    .fetch_optional(&mut *db)
    .await?;
    Ok(match stored {
        Some((recording, verified)) => {
            let canonical = resolve_track(db, &recording).await?.map(|track| track.id);
            if verified {
                canonical.map_or(Lookup::Unknown, Lookup::Known)
            } else {
                Lookup::Conflict(canonical)
            }
        }
        None => Lookup::Unknown,
    })
}

pub(super) async fn get_recording(
    ConnectInfo(source): ConnectInfo<SocketAddr>,
    State(catalog): State<Arc<Catalog>>,
    headers: HeaderMap,
    path: Result<Path<Uuid>, PathRejection>,
) -> Result<Response, AuthFailure> {
    local_peer(source)?;
    let Path(recording_id) = path.map_err(|_| AuthFailure::Validation)?;
    let mut transaction = catalog.database.begin().await?;
    require_active(&mut *transaction, &headers).await?;
    let mut track = resolve_track(&mut transaction, &recording_id.to_string())
        .await?
        .ok_or(AuthFailure::TrackNotFound)?;
    track.spotify_url = verified_spotify_track(&mut transaction, track.id).await?;
    transaction.commit().await?;
    Ok(([(header::CACHE_CONTROL, "no-store")], Json(track)).into_response())
}

async fn verified_spotify_track(
    db: &mut SqliteConnection,
    canonical: Uuid,
) -> Result<Option<String>, AuthFailure> {
    let candidates: Vec<(String, bool)> = sqlx::query_as(
        "WITH RECURSIVE linked(id) AS (
          SELECT ? UNION SELECT r.id FROM recordings r JOIN linked l ON r.merged_to=l.id
         )
         SELECT external_id,verified FROM catalog_external_ids x
         JOIN linked l ON l.id=x.recording_id
         WHERE provider='spotify' AND entity_kind='recording' LIMIT 2",
    )
    .bind(canonical.to_string())
    .fetch_all(db)
    .await?;
    Ok(match candidates.as_slice() {
        [(key, true)] if valid_id(key) => Some(format!("https://open.spotify.com/track/{key}")),
        _ => None,
    })
}

pub(super) async fn observe_spotify_urls<'a>(
    db: &mut SqliteConnection,
    recording: &str,
    urls: impl IntoIterator<Item = &'a str>,
) -> Result<(), AuthFailure> {
    for id in urls
        .into_iter()
        .filter_map(spotify_url)
        .take(32)
        .collect::<BTreeSet<_>>()
    {
        match lookup_spotify(db, SpotifyTrackId(&id)).await? {
            Lookup::Known(track) if track.to_string() != recording => {
                // An independent conflicting catalog claim invalidates automatic lookup.
                sqlx::query(
                    "UPDATE catalog_external_ids SET verified=0
                    WHERE provider='spotify' AND entity_kind='recording' AND external_id=?",
                )
                .bind(&id)
                .execute(&mut *db)
                .await?;
            }
            Lookup::Unknown => {
                sqlx::query("INSERT OR IGNORE INTO catalog_external_ids
                    (provider,entity_kind,external_id,recording_id) VALUES ('spotify','recording',?,?)")
                    .bind(&id).bind(recording).execute(&mut *db).await?;
            }
            _ => {}
        }
    }
    Ok(())
}

pub(crate) fn normalized_isrc(value: &str) -> Option<String> {
    let value = value.trim().replace('-', "").to_ascii_uppercase();
    let b = value.as_bytes();
    (b.len() == 12
        && b[..2].iter().all(u8::is_ascii_uppercase)
        && b[2..5].iter().all(u8::is_ascii_alphanumeric)
        && b[5..].iter().all(u8::is_ascii_digit))
    .then_some(value)
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "AbC123AbC123AbC123AbCZ";

    #[test]
    fn normalizes_only_exact_public_track_references_without_following_urls() {
        let canonical = format!("spotify:track:{ID}");
        for reference in [
            format!("SPOTIFY:TRACK:{ID}"),
            format!("https://open.spotify.com/intl-de/track/{ID}?si=private#fragment"),
        ] {
            assert_eq!(canonical_spotify(&reference), Some(canonical.clone()));
        }
        for reference in [
            format!("https://open.spotify.com.example.test/track/{ID}"),
            format!("https://user@open.spotify.com/track/{ID}"),
            format!("https://open.spotify.com/album/{ID}"),
            format!("https://open.spotify.com/track/{ID}/extra"),
            format!("http://open.spotify.com/track/{ID}"),
        ] {
            assert_eq!(canonical_spotify(&reference), None);
        }
        assert_ne!(
            canonical_spotify(&canonical.to_lowercase()),
            Some(canonical)
        );
    }

    #[tokio::test]
    async fn conflicting_catalog_claims_cannot_be_used_as_exact_identity() {
        let directory = tempfile::tempdir().unwrap();
        let pool = crate::open_database(&directory.path().join("catalog.db"))
            .await
            .unwrap();
        let mut db = pool.acquire().await.unwrap();
        let first = Uuid::new_v4();
        let second = Uuid::new_v4();
        for id in [first, second] {
            sqlx::query("INSERT INTO recordings (id,title,sort_key,version_kind,added_at,revision) VALUES (?,'Track','track','original',1,1)")
                .bind(id.to_string()).execute(&mut *db).await.unwrap();
        }
        let url = format!("https://open.spotify.com/track/{ID}");
        observe_spotify_urls(&mut db, &first.to_string(), [url.as_str(), url.as_str()])
            .await
            .unwrap();
        assert!(
            matches!(lookup_spotify(&mut db, SpotifyTrackId(ID)).await.unwrap(), Lookup::Known(id) if id == first)
        );
        assert_eq!(
            verified_spotify_track(&mut db, first)
                .await
                .unwrap()
                .as_deref(),
            Some(url.as_str())
        );
        observe_spotify_urls(&mut db, &second.to_string(), [url.as_str()])
            .await
            .unwrap();
        assert!(
            matches!(lookup_spotify(&mut db, SpotifyTrackId(ID)).await.unwrap(), Lookup::Conflict(Some(id)) if id == first)
        );
        assert_eq!(verified_spotify_track(&mut db, first).await.unwrap(), None);
    }
}
