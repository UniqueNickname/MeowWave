//! Match an English storefront recording before looking up localized names.
use super::*;

fn key(value: &str) -> String {
    crate::catalog::search_key(value)
        .chars()
        .filter(|ch| ch.is_alphanumeric())
        .collect()
}

fn equivalent(left: &str, right: &str) -> bool {
    let left = key(left);
    !left.is_empty() && left == key(right)
}

pub(super) fn credits(value: &str) -> impl Iterator<Item = &str> {
    value
        .split([',', ';', '&', '、', '＆', '/'])
        .map(str::trim)
        .filter(|value| !value.is_empty())
}

fn same_credit(row: &Value, evidence: &AliasEvidence) -> bool {
    text(row, "artistName", 300).is_some_and(|artist| {
        credits(&artist).any(|credit| {
            equivalent(credit, &evidence.track.artist.name)
                || evidence.track.contributors.as_ref().is_some_and(|artists| {
                    artists
                        .iter()
                        .any(|artist| equivalent(credit, &artist.name))
                })
        })
    })
}

fn same_recording_length(row: &Value, evidence: &AliasEvidence) -> bool {
    row.get("wrapperType").and_then(Value::as_str) == Some("track")
        && row.get("kind").and_then(Value::as_str) == Some("song")
        && same_duration(
            evidence.track.duration_ms,
            row.get("trackTimeMillis").and_then(Value::as_u64),
        )
}

fn original_row<'a>(data: &'a Value, evidence: &AliasEvidence) -> Option<&'a Value> {
    let album = evidence.track.album.as_ref()?;
    let rows = data.get("results")?.as_array()?;
    let mut matching = rows.iter().filter(|row| {
        same_recording_length(row, evidence)
            && same_credit(row, evidence)
            && text(row, "trackName", 300)
                .is_some_and(|title| equivalent(&title, &evidence.track.title))
            && text(row, "collectionName", 300)
                .is_some_and(|title| equivalent(&title, &album.title))
    });
    let row = matching.next()?;
    matching.next().is_none().then_some(row)
}

fn localized_row<'a>(
    data: &'a Value,
    original: &Value,
    evidence: &AliasEvidence,
) -> Option<&'a Value> {
    let track_id = original.get("trackId")?.as_u64()?;
    let album_id = original.get("collectionId")?.as_u64()?;
    let rows = data.get("results")?.as_array()?;
    let mut matching = rows.iter().filter(|row| {
        row.get("trackId").and_then(Value::as_u64) == Some(track_id)
            && row.get("collectionId").and_then(Value::as_u64) == Some(album_id)
            && same_recording_length(row, evidence)
            && ["discNumber", "trackNumber"].into_iter().all(|field| {
                original
                    .get(field)
                    .and_then(Value::as_u64)
                    .is_some_and(|number| row.get(field).and_then(Value::as_u64) == Some(number))
            })
    });
    let row = matching.next()?;
    matching.next().is_none().then_some(row)
}

pub(super) fn row_aliases(
    row: &SearchAlias,
    evidence: &AliasEvidence,
    aliases: &mut Vec<SearchAlias>,
) {
    for artist in std::iter::once(evidence.track.artist.name.as_str()).chain(credits(&row.artist)) {
        if artist.chars().count() <= 128 {
            add_alias(
                aliases,
                &evidence.track,
                row.title.clone(),
                artist.to_owned(),
                row.album.clone(),
            );
        }
    }
}

fn collect(row: &Value, evidence: &AliasEvidence, aliases: &mut Vec<SearchAlias>) {
    let (Some(title), Some(artist)) = (text(row, "trackName", 300), text(row, "artistName", 300))
    else {
        return;
    };
    let alias = SearchAlias {
        title,
        artist,
        album: text(row, "collectionName", 300),
    };
    row_aliases(&alias, evidence, aliases);
}

async fn get(
    provider: &Deezer,
    path: &str,
    params: &[(&str, &str)],
) -> Result<Value, MetadataError> {
    provider
        .admit_network(crate::metadata::source::ITUNES)
        .await?;
    let response = provider
        .metadata_http()
        .get(format!("https://itunes.apple.com/{path}"))
        .query(params)
        .send()
        .await
        .map_err(|_| MetadataError::Unavailable)?;
    if !response.status().is_success() {
        return Err(MetadataError::Unavailable);
    }
    super::super::read_json(response).await
}

pub(super) async fn search_localized(
    provider: &Deezer,
    evidence: &AliasEvidence,
) -> Result<Vec<SearchAlias>, MetadataError> {
    let Some(album) = evidence.track.album.as_ref() else {
        return Ok(Vec::new());
    };
    // Exact English track title, album, artist and duration establish identity
    // even if the source catalogue omits a track or reports a different count.
    let term = format!("{} {}", evidence.track.title, album.title);
    let data = get(
        provider,
        "search",
        &[
            ("term", &term),
            ("country", "US"),
            ("entity", "song"),
            ("limit", "25"),
        ],
    )
    .await?;
    let Some(original) = original_row(&data, evidence) else {
        eprintln!(
            "iTunes alias: no unique English track for {}",
            evidence.track.id
        );
        return Ok(Vec::new());
    };
    let Some(id) = original.get("trackId").and_then(Value::as_u64) else {
        return Ok(Vec::new());
    };
    let id = id.to_string();
    let mut aliases = Vec::new();
    let result = get(
        provider,
        "lookup",
        &[("id", &id), ("country", "JP"), ("lang", "ja_jp")],
    )
    .await?;
    if let Some(localized) = localized_row(&result, original, evidence) {
        collect(localized, evidence, &mut aliases);
    }
    collect(original, evidence, &mut aliases);
    Ok(aliases)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::metadata::deezer::DiscoveryAlbum;

    #[test]
    fn fallback_matches_english_identity_then_the_same_localized_track_id() {
        let mut evidence = super::super::tests::evidence();
        evidence.track.album = Some(DiscoveryAlbum {
            import_track_count: None,
            id: "789".into(),
            title: "Shin Megami Tensei: Devil Survivor Overclocked Original SoundTrack".into(),
            artist: None,
            artwork: None,
            release_type: Some("album".into()),
            release_date: None,
        });
        evidence.upc = None;
        evidence.isrc = None;
        // Deezer may omit one recording. The same Apple ID must still match.
        evidence.track_count = Some(28);
        evidence.position = Some(4);
        let original = serde_json::json!({
            "wrapperType":"track","kind":"song","collectionId":1719755479,"trackId":42,
            "discNumber":1,"trackNumber":5,"trackCount":29,"trackTimeMillis":48000,
            "artistName":"ATLUS Sound Team, ATLUS GAME MUSIC","trackName":"Normal -Jingle-",
            "collectionName":"Shin Megami Tensei: Devil Survivor Overclocked (Original Soundtrack)"
        });
        let data = serde_json::json!({"results":[original]});
        let row = original_row(&data, &evidence).unwrap();
        let mut japanese = row.clone();
        japanese["trackName"] = serde_json::json!("通常 -jingle-");
        let data = serde_json::json!({"results":[japanese]});
        let localized = localized_row(&data, row, &evidence).unwrap();
        let mut aliases = Vec::new();
        collect(localized, &evidence, &mut aliases);
        assert!(aliases.iter().any(|alias| alias.title == "通常 -jingle-"));
        assert!(aliases
            .iter()
            .any(|alias| alias.artist == "ATLUS GAME MUSIC"));
        let mut wrong = localized.clone();
        wrong["trackId"] = serde_json::json!(43);
        assert!(localized_row(&serde_json::json!({"results":[wrong]}), row, &evidence).is_none());
        let mut wrong = localized.clone();
        wrong["trackNumber"] = serde_json::json!(6);
        assert!(localized_row(&serde_json::json!({"results":[wrong]}), row, &evidence).is_none());
    }
}
