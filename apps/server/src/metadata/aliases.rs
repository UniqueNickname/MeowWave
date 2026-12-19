//! Alternate titles are evidence from the same recording or release, not translations.
use meowwave_native_music::provider_registry::central::SourceId;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sqlx::SqlitePool;

use super::{
    deezer::{AliasEvidence, Deezer, DiscoveryTrack},
    MetadataError, MusicBrainz,
};

mod itunes;

const DAY: i64 = 86_400_000;
const LIMIT: usize = 6;

#[derive(Clone, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
pub struct SearchAlias {
    pub title: String,
    pub artist: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub album: Option<String>,
}

fn text(value: &Value, key: &str, max: usize) -> Option<String> {
    let value = value.get(key)?.as_str()?.trim();
    (!value.is_empty() && value.chars().count() <= max && !value.chars().any(char::is_control))
        .then(|| value.to_owned())
}

fn valid_isrc(value: &str) -> bool {
    value.len() == 12
        && value.bytes().enumerate().all(|(index, byte)| match index {
            0..=1 => byte.is_ascii_uppercase(),
            2..=4 => byte.is_ascii_uppercase() || byte.is_ascii_digit(),
            _ => byte.is_ascii_digit(),
        })
}

fn same_duration(expected: u64, actual: Option<u64>) -> bool {
    actual.is_some_and(|actual| actual > 0 && expected > 0 && actual.abs_diff(expected) <= 5_000)
}

fn add_alias(
    aliases: &mut Vec<SearchAlias>,
    track: &DiscoveryTrack,
    title: String,
    artist: String,
    album: Option<String>,
) {
    if title == track.title
        && artist == track.artist.name
        && album.as_deref() == track.album.as_ref().map(|album| album.title.as_str())
    {
        return;
    }
    let alias = SearchAlias {
        title,
        artist,
        album,
    };
    if aliases.len() < LIMIT && !aliases.contains(&alias) {
        aliases.push(alias);
    }
}

// Direct ISRC lookup must identify exactly one recording of compatible length.
// Different-language titles and primary artist credits are allowed only then.
fn musicbrainz_recording<'a>(data: &'a Value, isrc: &str, duration: u64) -> Option<&'a Value> {
    let mut matching = data.get("recordings")?.as_array()?.iter().filter(|row| {
        same_duration(duration, row.get("length").and_then(Value::as_u64))
            && row
                .get("isrcs")
                .and_then(Value::as_array)
                .is_some_and(|values| values.iter().any(|value| value.as_str() == Some(isrc)))
    });
    let row = matching.next()?;
    matching.next().is_none().then_some(row)
}

fn musicbrainz_aliases(row: &Value, track: &DiscoveryTrack) -> Vec<SearchAlias> {
    let mut result = Vec::new();
    let album = track.album.as_ref().map(|album| album.title.clone());
    let artist = row
        .get("artist-credit")
        .and_then(Value::as_array)
        .and_then(|credits| credits.first())
        .and_then(|credit| text(credit, "name", 128))
        .unwrap_or_else(|| track.artist.name.clone());
    if let Some(title) = text(row, "title", 300) {
        add_alias(&mut result, track, title, artist.clone(), album.clone());
    }
    if let Some(aliases) = row.get("aliases").and_then(Value::as_array) {
        for alias in aliases.iter().take(24) {
            // Search hints and misspellings are not official recording titles.
            if alias.get("type").and_then(Value::as_str) == Some("Search hint") {
                continue;
            }
            if let Some(title) = text(alias, "name", 300) {
                add_alias(&mut result, track, title, artist.clone(), album.clone());
            }
        }
    }
    result
}

async fn from_musicbrainz(
    provider: &MusicBrainz,
    evidence: &AliasEvidence,
    isrc: &str,
) -> Result<Vec<SearchAlias>, MetadataError> {
    let lookup = provider
        .get::<Value>(
            &format!("isrc/{isrc}"),
            &[("inc", "artist-credits+isrcs+releases+aliases".into())],
        )
        .await?;
    let Some(data) = lookup.data else {
        return Ok(Vec::new());
    };
    let Some(row) = musicbrainz_recording(&data, isrc, evidence.track.duration_ms) else {
        return Ok(Vec::new());
    };
    let mut aliases = musicbrainz_aliases(row, &evidence.track);
    let Some(recording) = text(row, "id", 36).and_then(|id| uuid::Uuid::parse_str(&id).ok()) else {
        return Ok(aliases);
    };
    let releases = row.get("releases").and_then(Value::as_array);
    if let Some(releases) = releases {
        // Prefer Japanese releases; only a matching recording MBID may supply a title.
        let mut releases: Vec<_> = releases.iter().collect();
        releases
            .sort_by_key(|release| release.get("country").and_then(Value::as_str) != Some("JP"));
        for release in releases.into_iter().take(2) {
            let Some(id) = text(release, "id", 36).and_then(|id| uuid::Uuid::parse_str(&id).ok())
            else {
                continue;
            };
            let Ok(response) = provider.release(id).await else {
                continue;
            };
            let Some(release) = response.data else {
                continue;
            };
            for medium in release.media {
                for item in medium.tracks {
                    if item.recording.id != recording
                        || !same_duration(
                            evidence.track.duration_ms,
                            item.length.or(item.recording.length),
                        )
                    {
                        continue;
                    }
                    let artist = item
                        .artist_credit
                        .first()
                        .or_else(|| item.recording.artist_credit.first())
                        .map_or_else(
                            || evidence.track.artist.name.clone(),
                            |credit| credit.name.clone(),
                        );
                    if item.title.chars().count() <= 300
                        && artist.chars().count() <= 128
                        && release.title.chars().count() <= 300
                        && !item.title.trim().is_empty()
                        && !artist.trim().is_empty()
                        && !item.title.chars().any(char::is_control)
                        && !artist.chars().any(char::is_control)
                        && !release.title.chars().any(char::is_control)
                    {
                        add_alias(
                            &mut aliases,
                            &evidence.track,
                            item.title,
                            artist,
                            Some(release.title.clone()),
                        );
                    }
                }
            }
        }
    }
    Ok(aliases)
}

// UPC identifies the edition. Require one collection, one disc/track position,
// compatible duration and the same album track count. Never infer from title alone.
fn itunes_alias(data: &Value, evidence: &AliasEvidence) -> Option<SearchAlias> {
    let rows = data.get("results")?.as_array()?;
    let mut collections = rows.iter().filter(|row| {
        row.get("wrapperType").and_then(Value::as_str) == Some("collection")
            && row.get("collectionType").and_then(Value::as_str) == Some("Album")
            && row.get("trackCount").and_then(Value::as_u64) == evidence.track_count
    });
    let collection = collections.next()?;
    if collections.next().is_some() {
        return None;
    }
    let collection_id = collection.get("collectionId")?.as_u64()?;
    let mut tracks = rows.iter().filter(|row| {
        row.get("wrapperType").and_then(Value::as_str) == Some("track")
            && row.get("kind").and_then(Value::as_str) == Some("song")
            && row.get("collectionId").and_then(Value::as_u64) == Some(collection_id)
            && row.get("discNumber").and_then(Value::as_u64) == evidence.disc
            && row.get("trackNumber").and_then(Value::as_u64) == evidence.position
            && same_duration(
                evidence.track.duration_ms,
                row.get("trackTimeMillis").and_then(Value::as_u64),
            )
    });
    let row = tracks.next()?;
    if tracks.next().is_some() {
        return None;
    }
    Some(SearchAlias {
        title: text(row, "trackName", 300)?,
        artist: text(row, "artistName", 300)?,
        album: text(row, "collectionName", 300),
    })
}

async fn from_itunes(
    provider: &Deezer,
    evidence: &AliasEvidence,
    country: &str,
) -> Result<Option<SearchAlias>, MetadataError> {
    let (Some(upc), Some(_), Some(_), Some(_)) = (
        evidence.upc.as_deref(),
        evidence.disc,
        evidence.position,
        evidence.track_count,
    ) else {
        return Ok(None);
    };
    let mut request = provider
        .metadata_http()
        .get("https://itunes.apple.com/lookup")
        .query(&[("upc", upc), ("entity", "song"), ("country", country)]);
    if country == "JP" {
        request = request.query(&[("lang", "ja_jp")]);
    }
    provider.admit_network(super::source::ITUNES).await?;
    let response = request
        .send()
        .await
        .map_err(|_| MetadataError::Unavailable)?;
    if !response.status().is_success() {
        return Err(MetadataError::Unavailable);
    }
    let data: Value = super::read_json(response).await?;
    Ok(itunes_alias(&data, evidence))
}

async fn source_order(
    database: &SqlitePool,
    has_musicbrainz: bool,
    has_yandex: bool,
) -> Vec<SourceId> {
    let mut sources = Vec::with_capacity(3);
    if has_musicbrainz {
        sources.push(SourceId::Musicbrainz);
    }
    if has_yandex {
        sources.push(SourceId::YandexMusic);
    }
    sources.push(SourceId::Itunes);
    super::source::metadata_order(database, sources).await
}

async fn add_itunes(
    deezer: &Deezer,
    evidence: &AliasEvidence,
    isrc: Option<&str>,
    mut aliases: Vec<SearchAlias>,
) -> (Vec<SearchAlias>, bool) {
    let mut complete = true;
    // A public catalogue lookup is used only for metadata, never previews.
    // The ISRC prefix is just a region hint; Japan is also tried independently.
    let mut regions = vec!["JP"];
    if let Some(region) = isrc.and_then(|value| value.get(..2)) {
        if region != "JP" {
            regions.push(region);
        }
    }
    for country in regions {
        if aliases.len() >= LIMIT {
            break;
        }
        match from_itunes(deezer, evidence, country).await {
            Ok(Some(alias)) => itunes::row_aliases(&alias, evidence, &mut aliases),
            Ok(None) => {}
            Err(error) => {
                eprintln!("iTunes alias lookup: {error}");
                complete = false;
            }
        }
    }
    if !aliases
        .iter()
        .any(|alias| alias.title != evidence.track.title)
    {
        match itunes::search_localized(deezer, evidence).await {
            Ok(values) => {
                // Prefer a verified localized title to artist-only aliases.
                let mut preferred = values;
                for alias in aliases {
                    add_alias(
                        &mut preferred,
                        &evidence.track,
                        alias.title,
                        alias.artist,
                        alias.album,
                    );
                }
                aliases = preferred;
            }
            Err(error) => {
                eprintln!("iTunes title lookup: {error}");
                complete = false;
            }
        }
    }
    (aliases, complete)
}

async fn cached_aliases(
    database: &SqlitePool,
    id: &str,
    now: i64,
) -> Result<Option<DiscoveryTrack>, MetadataError> {
    let cached: Option<String> = sqlx::query_scalar(
        "SELECT payload FROM discovery_search_aliases WHERE discovery_id=? AND expires_at>=? AND observed_at<=?",
    )
    .bind(id)
    .bind(now)
    .bind(now)
    .fetch_optional(database)
    .await?;
    cached
        .map(|payload| serde_json::from_str(&payload).map_err(|_| MetadataError::InvalidResponse))
        .transpose()
}

pub(crate) async fn resolve(
    database: &SqlitePool,
    deezer: &Deezer,
    musicbrainz: Option<&MusicBrainz>,
    id: &str,
) -> Result<DiscoveryTrack, MetadataError> {
    let now = crate::auth::now_ms().ok_or(MetadataError::Unavailable)?;
    if let Some(cached) = cached_aliases(database, id, now).await? {
        return Ok(cached);
    }
    let _refresh = deezer.alias_flight.enter(id).await?;
    let now = crate::auth::now_ms().ok_or(MetadataError::Unavailable)?;
    if let Some(cached) = cached_aliases(database, id, now).await? {
        return Ok(cached);
    }
    let mut evidence = deezer.alias_evidence(id).await?;
    let isrc = evidence.isrc.as_deref().filter(|value| valid_isrc(value));
    let mut aliases = Vec::new();
    let mut complete = true;
    for source in source_order(
        database,
        musicbrainz.is_some() && isrc.is_some(),
        isrc.is_some() && Deezer::yandex_enabled(),
    )
    .await
    {
        match source {
            SourceId::Musicbrainz => {
                let (Some(provider), Some(isrc)) = (musicbrainz, isrc) else {
                    continue;
                };
                match from_musicbrainz(provider, &evidence, isrc).await {
                    Ok(values) => {
                        for value in values {
                            add_alias(
                                &mut aliases,
                                &evidence.track,
                                value.title,
                                value.artist,
                                value.album,
                            );
                        }
                    }
                    Err(error) => {
                        // Transport failures and backoff are reported by MusicBrainz itself.
                        if !matches!(
                            error,
                            MetadataError::Unavailable
                                | MetadataError::RateLimited
                                | MetadataError::Busy
                        ) {
                            eprintln!("MusicBrainz alias lookup: {error}");
                        }
                        complete = false;
                    }
                }
            }
            SourceId::YandexMusic => {
                let Some(isrc) = isrc else { continue };
                match deezer
                    .yandex_alias(
                        isrc,
                        evidence.track.duration_ms,
                        &evidence.track.artist.name,
                        &evidence.track.title,
                    )
                    .await
                {
                    Ok(Some(alias)) => add_alias(
                        &mut aliases,
                        &evidence.track,
                        alias.title,
                        alias.artist,
                        alias.album,
                    ),
                    Ok(None) => {}
                    Err(_) => complete = false,
                }
            }
            SourceId::Itunes => {
                let (values, finished) = add_itunes(deezer, &evidence, isrc, aliases).await;
                aliases = values;
                complete &= finished;
            }
            _ => {}
        }
    }
    if let Some(artists) = &evidence.track.contributors {
        for artist in artists {
            add_alias(
                &mut aliases,
                &evidence.track,
                evidence.track.title.clone(),
                artist.name.clone(),
                evidence
                    .track
                    .album
                    .as_ref()
                    .map(|album| album.title.clone()),
            );
        }
    }
    eprintln!(
        "Discovery alias lookup: track={id}, isrc={}, upc={}, position={:?}, aliases={}",
        isrc.is_some(),
        evidence.upc.is_some(),
        evidence.position,
        aliases.len()
    );
    let empty = aliases.is_empty();
    evidence.track.search_aliases = Some(aliases);
    if complete || !empty {
        let ttl = if empty || !complete { 600_000 } else { 7 * DAY };
        let payload =
            serde_json::to_string(&evidence.track).map_err(|_| MetadataError::InvalidResponse)?;
        if payload.len() <= 65_536 {
            let mut tx = database.begin().await?;
            sqlx::query(
                "INSERT INTO discovery_search_aliases VALUES (?,?,?,?)
                         ON CONFLICT(discovery_id) DO UPDATE SET payload=excluded.payload,
                         observed_at=excluded.observed_at,expires_at=excluded.expires_at",
            )
            .bind(id)
            .bind(payload)
            .bind(now)
            .bind(now.saturating_add(ttl))
            .execute(&mut *tx)
            .await?;
            sqlx::query("DELETE FROM discovery_search_aliases WHERE expires_at<? OR observed_at>?")
                .bind(now)
                .bind(now)
                .execute(&mut *tx)
                .await?;
            sqlx::query("DELETE FROM discovery_search_aliases WHERE discovery_id IN
                         (SELECT discovery_id FROM discovery_search_aliases ORDER BY observed_at DESC,discovery_id DESC LIMIT -1 OFFSET 2048)")
                .execute(&mut *tx)
                .await?;
            tx.commit().await?;
        }
    }
    Ok(evidence.track)
}

#[cfg(test)]
mod tests;
