use std::collections::BTreeSet;

use serde::Serialize;
use sqlx::SqliteConnection;

use crate::{
    auth::AuthFailure,
    catalog::{resolve_track, search_key},
};

use super::ImportItem;

#[derive(Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum ItemState {
    Exact,
    Probable,
    #[default]
    Unmatched,
    Duplicate,
    Unavailable,
}

impl ItemState {
    pub(super) fn parse(value: &str) -> Option<Self> {
        match value {
            "exact" => Some(Self::Exact),
            "probable" => Some(Self::Probable),
            "unmatched" => Some(Self::Unmatched),
            "duplicate" => Some(Self::Duplicate),
            "unavailable" => Some(Self::Unavailable),
            _ => None,
        }
    }

    pub(super) fn as_str(self) -> &'static str {
        match self {
            Self::Exact => "exact",
            Self::Probable => "probable",
            Self::Unmatched => "unmatched",
            Self::Duplicate => "duplicate",
            Self::Unavailable => "unavailable",
        }
    }
}

#[derive(Default)]
pub(super) struct MatchOutcome {
    pub(super) state: ItemState,
    pub(super) recording_id: Option<String>,
    pub(super) candidates: Vec<String>,
    pub(super) duplicate_of: Option<i64>,
    pub(super) already_imported: bool,
}

/// Отпечаток строки для свёртки дубликатов внутри одного снимка.
pub(super) fn fingerprint(source: &str, item: &ImportItem) -> Option<String> {
    if let Some(reference) = item.provider_ref.as_deref() {
        return Some(format!("ref\u{1f}{source}\u{1f}{reference}"));
    }
    let title = item.title.as_deref().map(search_key)?;
    let mut artists: Vec<String> = item.artists.iter().map(|name| search_key(name)).collect();
    artists.sort();
    artists.dedup();
    let duration = item.duration_ms.unwrap_or_default();
    let base = format!(
        "key\u{1f}{title}\u{1f}{}\u{1f}{duration}",
        artists.join("\u{1e}")
    );
    match (&item.isrc, &item.version_kind) {
        (None, None) => Some(base),
        (isrc, version) => Some(format!(
            "{base}\u{1f}{}\u{1f}{}",
            isrc.as_deref().unwrap_or_default(),
            version.as_deref().unwrap_or_default()
        )),
    }
}

const CANDIDATE_LIMIT: i64 = 25;
const REPORTED_CANDIDATES: usize = 5;

pub(super) async fn match_item(
    database: &mut SqliteConnection,
    item: &ImportItem,
) -> Result<MatchOutcome, AuthFailure> {
    if let Some(recording_id) = item.recording_id {
        if let Some(track) = resolve_track(database, &recording_id.to_string()).await? {
            return Ok(MatchOutcome {
                state: ItemState::Exact,
                recording_id: Some(track.id.to_string()),
                ..MatchOutcome::default()
            });
        }
    }
    let Some(title) = item.title.as_deref() else {
        return Ok(MatchOutcome {
            state: if item.recording_id.is_some() {
                ItemState::Unavailable
            } else {
                ItemState::Unmatched
            },
            ..MatchOutcome::default()
        });
    };
    let title_key = search_key(title);
    let artist_keys: BTreeSet<String> = item.artists.iter().map(|name| search_key(name)).collect();

    let required_artists =
        serde_json::to_string(&artist_keys).map_err(|_| AuthFailure::Unavailable)?;
    let ids: Vec<String> = sqlx::query_scalar(
        "SELECT r.id FROM recordings r
         WHERE r.merged_to IS NULL AND (r.sort_key = ?1 OR EXISTS (
             SELECT 1 FROM names n
             WHERE n.kind = 'recording' AND n.entity_id = r.id AND n.search_key = ?1))
         AND NOT EXISTS (SELECT 1 FROM json_each(?2) AS wanted
             WHERE NOT EXISTS (SELECT 1 FROM recording_credits c
                 JOIN artists a ON a.id = c.artist_id
                 WHERE c.recording_id = r.id AND (a.sort_key = wanted.value OR EXISTS (
                     SELECT 1 FROM names n WHERE n.kind = 'artist'
                       AND n.entity_id = a.id AND n.search_key = wanted.value))))
         ORDER BY r.added_at DESC, r.id DESC LIMIT ?3",
    )
    .bind(&title_key)
    .bind(required_artists)
    .bind(CANDIDATE_LIMIT)
    .fetch_all(&mut *database)
    .await?;

    let truncated = ids.len() == CANDIDATE_LIMIT as usize;
    let mut strong: Vec<(i64, String)> = Vec::new();
    let mut weak: Vec<(i64, String)> = Vec::new();
    let mut verified: Vec<String> = Vec::new();
    let spotify = item
        .provider_ref
        .as_deref()
        .and_then(crate::catalog::external_ids::spotify_uri)
        .is_some();
    for id in ids {
        let Some(record): Option<(String, i64, Option<i64>, String)> = sqlx::query_as(
            "SELECT sort_key, added_at, duration_ms, version_kind FROM recordings WHERE id = ?",
        )
        .bind(&id)
        .fetch_optional(&mut *database)
        .await?
        else {
            continue;
        };
        let (sort_key, added_at, duration_ms, version_kind) = record;
        let credit_keys: BTreeSet<String> = sqlx::query_scalar(
            "SELECT a.sort_key FROM recording_credits c
             JOIN artists a ON a.id = c.artist_id WHERE c.recording_id = ?1
             UNION
             SELECT n.search_key FROM recording_credits c
             JOIN names n ON n.kind = 'artist' AND n.entity_id = c.artist_id
             WHERE c.recording_id = ?1",
        )
        .bind(&id)
        .fetch_all(&mut *database)
        .await?
        .into_iter()
        .collect();

        let title_exact = sort_key == title_key;
        let artists_matched =
            artist_keys.is_empty() || artist_keys.iter().all(|k| credit_keys.contains(k));
        // A shared title is not evidence that two different artists recorded the same song.
        if !artists_matched {
            continue;
        }
        let duration_ok = match (item.duration_ms, duration_ms) {
            (Some(wanted), Some(actual)) => {
                let tolerance = 5_000.max(actual / 10);
                (wanted - actual).abs() <= tolerance
            }
            _ => true,
        };
        if let Some(isrc) = item.isrc.as_deref() {
            if title_exact
                && !artist_keys.is_empty()
                && item
                    .version_kind
                    .as_deref()
                    .is_some_and(|kind| kind == version_kind && kind != "unknown")
                && item
                    .duration_ms
                    .zip(duration_ms)
                    .is_some_and(|(wanted, actual)| (wanted - actual).abs() <= 5_000)
                && super::external_ids::has_isrc(database, &id, isrc).await?
            {
                verified.push(id.clone());
            }
        }
        let score = added_at;
        if title_exact && !artist_keys.is_empty() && duration_ok {
            strong.push((score, id));
        } else {
            weak.push((score, id));
        }
    }

    // An ISRC can be reused on different versions. A bounded or ambiguous
    // candidate scan never elevates it, nor does an unknown Spotify ID.
    if verified.len() == 1 && !truncated {
        return Ok(MatchOutcome {
            state: ItemState::Exact,
            recording_id: verified.pop(),
            ..MatchOutcome::default()
        });
    }
    if strong.len() == 1 && item.isrc.is_none() && !spotify {
        let (_, id) = strong.remove(0);
        return Ok(MatchOutcome {
            state: ItemState::Exact,
            recording_id: Some(id),
            ..MatchOutcome::default()
        });
    }
    if strong.is_empty() && weak.is_empty() {
        return Ok(MatchOutcome {
            state: if item.recording_id.is_some() {
                ItemState::Unavailable
            } else {
                ItemState::Unmatched
            },
            ..MatchOutcome::default()
        });
    }
    // Неоднозначное или частичное совпадение требует явного выбора пользователя.
    strong.extend(weak);
    let candidates = strong
        .into_iter()
        .take(REPORTED_CANDIDATES)
        .map(|(_, id)| id)
        .collect();
    Ok(MatchOutcome {
        state: ItemState::Probable,
        candidates,
        ..MatchOutcome::default()
    })
}
