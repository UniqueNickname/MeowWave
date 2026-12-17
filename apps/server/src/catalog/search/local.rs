//! Merge bounded candidate windows from the canonical store and the optional seed.
use std::collections::{HashMap, HashSet};

use sha2::{Digest, Sha256};

use super::*;
use crate::catalog::local_identity::snapshot::Snapshot;

const PER_KIND: i64 = 80;
const SEED_CAP: i64 = 64;

#[derive(Clone, Serialize, sqlx::FromRow)]
pub(in crate::catalog) struct SeedHit {
    pub(super) entity: String,
    pub(super) external_id: String,
    pub(super) title: String,
    pub(super) artist: Option<String>,
    pub(super) album: Option<String>,
    pub(super) duration_ms: Option<i64>,
    #[sqlx(default)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) artist_ref: Option<String>,
    #[sqlx(default)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) album_ref: Option<String>,
    #[sqlx(default)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) year: Option<i32>,
}

#[derive(Clone)]
enum Candidate {
    Canonical(Hit),
    Snapshot(SeedHit),
}

enum Exact<'a> {
    External(&'a str),
    Isrc(String),
    Uuid(String),
}

impl<'a> Exact<'a> {
    fn parse(value: &'a str) -> Option<Self> {
        let trimmed = value.trim();
        if let Ok(id) = Uuid::parse_str(trimmed) {
            return Some(Self::Uuid(id.to_string()));
        }
        let isrc = trimmed.to_ascii_uppercase();
        if super::super::proposals::valid_isrc(&isrc) {
            return Some(Self::Isrc(isrc));
        }
        (trimmed.len() == 22 && trimmed.bytes().all(|b| b.is_ascii_alphanumeric()))
            .then_some(Self::External(trimmed))
    }
}

pub(super) fn is_exact(query: &str) -> bool {
    Exact::parse(query).is_some()
}

pub(super) async fn search(
    catalog: &Catalog,
    db: &mut SqliteConnection,
    user: &str,
    query: SearchQuery,
    search: &str,
    limit: u16,
) -> Result<SearchPage, AuthFailure> {
    let exact = Exact::parse(&query.q);
    let kind = query.kind.as_ref().map(SearchKind::as_str);
    let (mut seed, status, generation) = if catalog.local_identity.has_snapshot_configuration() {
        match catalog.local_identity.search_permit() {
            Ok(_permit) => match catalog.local_identity.open_snapshot_for_search().await {
                Some(mut db) => {
                    match seed_hits(&mut db, query.kind, search, exact.as_ref()).await {
                        Ok(rows) => (rows, "ready", Some(db.id)),
                        Err(_) => (Vec::new(), "unavailable", None),
                    }
                }
                None => (Vec::new(), "unavailable", None),
            },
            Err(_) => (Vec::new(), "unavailable", None),
        }
    } else {
        (Vec::new(), "disabled", None)
    };
    let text = canonical_hits(db, search, kind).await?;
    let mut exact_local = canonical_exact(db, exact.as_ref(), kind).await?;
    let seeds_linked = linked_hits(db, &seed).await?;
    // Exact IDs outrank text matches. Canonical rows retain their stable IDs,
    // including when the seed hit led to a different live id through a redirect.
    let only_exact_seed = matches!(exact, Some(Exact::External(_) | Exact::Isrc(_)));
    let mut candidates = Vec::with_capacity(text.len() + exact_local.len() + seed.len());
    let mut seen = HashSet::new();
    for hit in exact_local.drain(..) {
        if seen.insert((hit.kind.clone(), hit.entity_id.clone())) {
            candidates.push(Candidate::Canonical(hit));
        }
    }
    if !only_exact_seed {
        append_canonical(&mut candidates, &mut seen, text.iter().cloned());
    }
    for hit in seed.drain(..) {
        let seed_key = (hit.entity.clone(), hit.external_id.clone());
        if let Some(target) = seeds_linked.get(&seed_key) {
            append_canonical(&mut candidates, &mut seen, std::iter::once(target.clone()));
        } else {
            candidates.push(Candidate::Snapshot(hit));
        }
    }
    if only_exact_seed {
        append_canonical(&mut candidates, &mut seen, text);
    }

    let context = serde_json::json!([
        "catalog-local/v1",
        user,
        query.q.trim(),
        kind,
        limit,
        status,
        generation
    ])
    .to_string();
    let mut hasher = Sha256::new();
    for candidate in &candidates {
        match candidate {
            Candidate::Canonical(hit) => {
                hasher.update(b"canonical:");
                hasher.update(hit.kind.as_bytes());
                hasher.update(hit.entity_id.as_bytes());
            }
            Candidate::Snapshot(hit) => {
                hasher.update(b"seed:");
                hasher.update(hit.entity.as_bytes());
                hasher.update(hit.external_id.as_bytes());
            }
        }
    }
    let fingerprint = URL_SAFE_NO_PAD.encode(hasher.finalize());
    let start = match query.cursor {
        Some(cursor) if cursor.len() <= 4096 => {
            let bytes = URL_SAFE_NO_PAD
                .decode(cursor)
                .map_err(|_| AuthFailure::Validation)?;
            let payload = open_sealed(&catalog.cursor_cipher, &bytes, context.as_bytes())
                .map_err(|_| AuthFailure::CursorExpired)?;
            let (version, offset): (String, usize) =
                serde_json::from_value(payload).map_err(|_| AuthFailure::Validation)?;
            if version != fingerprint || offset >= candidates.len() {
                return Err(AuthFailure::CursorExpired);
            }
            offset
        }
        Some(_) => return Err(AuthFailure::Validation),
        None => 0,
    };
    let end = (start + usize::from(limit)).min(candidates.len());
    let part = &candidates[start..end];
    let canonical: Vec<_> = part
        .iter()
        .filter_map(|candidate| match candidate {
            Candidate::Canonical(hit) => Some(hit.clone()),
            Candidate::Snapshot(_) => None,
        })
        .collect();
    let mut canonical = load_items(db, &canonical).await?.into_iter();
    let items = part
        .iter()
        .map(|candidate| match candidate {
            Candidate::Canonical(_) => canonical.next().ok_or(AuthFailure::Unavailable),
            Candidate::Snapshot(entry) => Ok(SearchItem::CatalogOnly {
                entry: entry.clone(),
            }),
        })
        .collect::<Result<_, _>>()?;
    let has_more = end < candidates.len();
    let next_cursor = has_more
        .then(|| {
            seal(
                &catalog.cursor_cipher,
                &serde_json::json!([fingerprint, end]),
                context.as_bytes(),
            )
            .map(|bytes| URL_SAFE_NO_PAD.encode(bytes))
        })
        .transpose()?;
    Ok(SearchPage {
        items,
        has_more,
        next_cursor,
        snapshot_status: Some(status),
        catalog_entity: None,
    })
}

fn append_canonical(
    candidates: &mut Vec<Candidate>,
    seen: &mut HashSet<(String, String)>,
    hits: impl IntoIterator<Item = Hit>,
) {
    for hit in hits {
        if seen.insert((hit.kind.clone(), hit.entity_id.clone())) {
            candidates.push(Candidate::Canonical(hit));
        }
    }
}

async fn canonical_hits(
    db: &mut SqliteConnection,
    search: &str,
    kind: Option<&str>,
) -> Result<Vec<Hit>, AuthFailure> {
    Ok(sqlx::query_as::<_, Hit>(
        "WITH direct AS (
             SELECT rowid FROM catalog_search_index WHERE catalog_search_index MATCH ?1 ORDER BY rowid LIMIT ?4
         ), other AS (
             SELECT rowid FROM catalog_search_index WHERE catalog_search_index MATCH ?2 ORDER BY rowid LIMIT ?4
         ), matches AS (
             SELECT rowid,0 AS priority FROM direct UNION ALL SELECT rowid,1 FROM other
         )
         SELECT min(m.priority) AS priority,d.kind,d.entity_id
         FROM matches m JOIN catalog_search_documents d ON d.row_id=m.rowid
         WHERE (?3 IS NULL OR d.kind=?3)
         GROUP BY d.row_id ORDER BY priority,d.kind,d.entity_id LIMIT ?4",
    ).bind(format!("canonical : ({search})")).bind(search).bind(kind)
        .bind(PER_KIND * 3).fetch_all(db).await?)
}

async fn canonical_exact(
    db: &mut SqliteConnection,
    query: Option<&Exact<'_>>,
    kind: Option<&str>,
) -> Result<Vec<Hit>, AuthFailure> {
    let Some(query) = query else {
        return Ok(Vec::new());
    };
    let (mode, value) = match query {
        Exact::Uuid(id) => ("uuid", id.as_str()),
        Exact::Isrc(id) => ("isrc", id.as_str()),
        // Verified links are also searched when the dataset is not attached.
        Exact::External(id) => ("external", *id),
    };
    Ok(sqlx::query_as::<_, Hit>(
        "WITH RECURSIVE refs(kind, entity_id) AS (
             SELECT 'recording',id FROM recordings WHERE ?1='uuid' AND id=?2
             UNION SELECT 'artist',id FROM artists WHERE ?1='uuid' AND id=?2
             UNION SELECT 'release',id FROM releases WHERE ?1='uuid' AND id=?2
             UNION SELECT 'recording',e.entity_id FROM catalog_isrc_evidence i
                  JOIN metadata_evidence e ON e.id=i.evidence_id WHERE ?1='isrc' AND i.isrc=?2
             UNION SELECT 'recording',recording_id FROM catalog_external_ids
                  WHERE ?1='external' AND provider='spotify' AND entity_kind='recording' AND external_id=?2 AND verified=1
             UNION SELECT 'artist',artist_id FROM local_catalog_artist_ids
                  WHERE ?1='external' AND namespace='spotify' AND external_id=?2
             LIMIT 65
         ), targets(kind,entity_id) AS (
             SELECT kind,entity_id FROM refs UNION SELECT 'recording',r.merged_to FROM recordings r
                  JOIN targets t ON t.kind='recording' AND t.entity_id=r.id WHERE r.merged_to IS NOT NULL
             LIMIT 128
         )
         SELECT 0 AS priority, t.kind, t.entity_id FROM targets t
         WHERE (?3 IS NULL OR t.kind=?3) AND (t.kind<>'recording' OR EXISTS(
             SELECT 1 FROM recordings r WHERE r.id=t.entity_id AND r.merged_to IS NULL
         )) ORDER BY t.kind,t.entity_id LIMIT 64",
    ).bind(mode).bind(value).bind(kind).fetch_all(db).await?)
}

pub(super) async fn linked_hits(
    db: &mut SqliteConnection,
    hits: &[SeedHit],
) -> Result<HashMap<(String, String), Hit>, AuthFailure> {
    if hits.is_empty() {
        return Ok(HashMap::new());
    }
    let refs = serde_json::to_string(hits).map_err(|_| AuthFailure::Unavailable)?;
    let rows: Vec<(String, String, String)> = sqlx::query_as(
        "WITH RECURSIVE keys(kind,external_id) AS (
            SELECT json_extract(value,'$.entity'), json_extract(value,'$.external_id') FROM json_each(?)
         ), chain(kind,external_id,target) AS (
            SELECT k.kind,k.external_id,x.recording_id FROM keys k JOIN catalog_external_ids x ON
                k.kind='recording' AND x.provider='spotify' AND x.entity_kind=k.kind AND x.external_id=k.external_id AND x.verified=1
            UNION SELECT k.kind,k.external_id,a.artist_id FROM keys k JOIN local_catalog_artist_ids a ON
                k.kind='artist' AND a.namespace='spotify' AND a.external_id=k.external_id
            UNION SELECT t.kind,t.external_id,r.merged_to FROM chain t JOIN recordings r ON
                t.kind='recording' AND t.target=r.id WHERE r.merged_to IS NOT NULL
            LIMIT 768
         ) SELECT t.kind,t.external_id,t.target FROM chain t WHERE t.kind='artist' OR EXISTS(
             SELECT 1 FROM recordings r WHERE r.id=t.target AND r.merged_to IS NULL
         )",
    ).bind(refs).fetch_all(db).await?;
    Ok(rows
        .into_iter()
        .map(|(kind, id, target)| {
            (
                (kind.clone(), id),
                Hit {
                    priority: 0,
                    kind,
                    entity_id: target,
                },
            )
        })
        .collect())
}

async fn seed_hits(
    db: &mut Snapshot,
    kind: Option<SearchKind>,
    search: &str,
    exact: Option<&Exact<'_>>,
) -> Result<Vec<SeedHit>, sqlx::Error> {
    let mut hits = Vec::new();
    for current in [
        SearchKind::Recording,
        SearchKind::Artist,
        SearchKind::Release,
    ] {
        if kind.is_some_and(|kind| kind.as_str() != current.as_str()) {
            continue;
        }
        let (table, columns) = match current {
            SearchKind::Recording => (
                "track",
                "t.title, t.artist_display AS artist, t.album_display AS album, t.duration_ms, t.release_year AS year",
            ),
            SearchKind::Artist => (
                "artist",
                "t.title, NULL AS artist, NULL AS album, NULL AS duration_ms",
            ),
            SearchKind::Release => (
                "album",
                "t.title, NULL AS artist, NULL AS album, NULL AS duration_ms, t.release_year AS year",
            ),
        };
        // All interpolated identifiers and clauses below are enum-selected constants.
        // MATCH, identifier values and bounds are always parameters.
        let header = format!(
            "SELECT '{}' AS entity, t.external_id, {columns} FROM {table} t",
            current.as_str()
        );
        let mut seen = HashSet::new();
        let exact_clause = match exact {
            Some(Exact::External(id)) => Some(("t.external_id=?", *id)),
            Some(Exact::Isrc(isrc)) if table == "track" => Some(("t.isrc=?", isrc.as_str())),
            _ => None,
        };
        if let Some((condition, value)) = exact_clause {
            let rows = sqlx::query_as::<_, SeedHit>(sqlx::AssertSqlSafe(format!(
                "{header} WHERE {condition} AND t.title IS NOT NULL ORDER BY t.id LIMIT ?"
            )))
            .bind(value)
            .bind(SEED_CAP)
            .fetch_all(&mut db.db)
            .await?;
            for row in rows {
                if seen.insert(row.external_id.clone()) {
                    hits.push(row)
                }
            }
        }
        let sql = format!(
            "WITH bounded AS MATERIALIZED (
               SELECT rowid FROM {table}_fts WHERE {table}_fts MATCH ?1 ORDER BY rowid LIMIT ?2
             )
             {header} JOIN bounded b ON t.id=b.rowid
             WHERE t.title IS NOT NULL ORDER BY (t.search_title<>?3),length(t.search_title),t.id",
        );
        let plain = search
            .replace("\"*", "")
            .replace('"', "")
            .replace(" AND ", " ");
        for row in sqlx::query_as::<_, SeedHit>(sqlx::AssertSqlSafe(sql))
            .bind(search)
            .bind(SEED_CAP)
            .bind(plain)
            .fetch_all(&mut db.db)
            .await?
        {
            if seen.insert(row.external_id.clone()) {
                hits.push(row)
            }
        }
    }
    Ok(hits)
}

#[cfg(test)]
mod tests;
