//! Exact canonical ID lookup without an external dataset.
use super::*;
use crate::metadata::identity::{Entity, ExternalKey};
use sha2::{Digest, Sha256};
use std::collections::HashSet;
const PER_KIND: i64 = 80;

enum Exact<'a> {
    External(&'a str),
    Isrc(String),
    Uuid(String),
    RecordingMbid(String),
}

impl<'a> Exact<'a> {
    fn parse(value: &'a str) -> Option<Self> {
        let trimmed = value.trim();
        if let Some(raw) = trimmed.strip_prefix("mbid:") {
            return Uuid::parse_str(raw)
                .ok()
                .map(|id| Self::RecordingMbid(id.to_string()));
        }
        if let Ok(id) = Uuid::parse_str(trimmed) {
            return Some(Self::Uuid(id.to_string()));
        }
        let isrc = trimmed.to_ascii_uppercase();
        if super::super::proposals::valid_isrc(&isrc) {
            return Some(Self::Isrc(isrc));
        }
        ExternalKey::spotify(Entity::Recording, trimmed).map(|_| Self::External(trimmed))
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
    let mbid_only = matches!(exact, Some(Exact::RecordingMbid(_)));
    let text = if mbid_only {
        Vec::new()
    } else {
        canonical_hits(db, search, kind).await?
    };
    let exact_local = canonical_exact(db, exact.as_ref(), kind).await?;
    let mut candidates = Vec::with_capacity(text.len() + exact_local.len());
    let mut seen = HashSet::new();
    append_canonical(&mut candidates, &mut seen, exact_local);
    append_canonical(&mut candidates, &mut seen, text);

    let context =
        serde_json::json!(["catalog-exact/v1", user, query.q.trim(), kind, limit]).to_string();
    let mut hasher = Sha256::new();
    for candidate in &candidates {
        hasher.update(candidate.kind.as_bytes());
        hasher.update(candidate.entity_id.as_bytes());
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
    let items = load_items(db, part).await?;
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
    })
}

fn append_canonical(
    candidates: &mut Vec<Hit>,
    seen: &mut HashSet<(String, String)>,
    hits: impl IntoIterator<Item = Hit>,
) {
    for hit in hits {
        if seen.insert((hit.kind.clone(), hit.entity_id.clone())) {
            candidates.push(hit);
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
         SELECT min(m.priority) AS priority,d.kind,coalesce(i.canonical_id,d.entity_id) AS entity_id
         FROM matches m JOIN catalog_search_documents d ON d.row_id=m.rowid
         LEFT JOIN artist_identity_members i ON d.kind='artist' AND i.member_id=d.entity_id
         WHERE (?3 IS NULL OR d.kind=?3)
           AND NOT EXISTS (SELECT 1 FROM admin_catalog_entities e
                WHERE e.kind=d.kind AND e.entity_id IN (d.entity_id,i.canonical_id) AND e.archived_at IS NOT NULL)
         GROUP BY d.kind,coalesce(i.canonical_id,d.entity_id) ORDER BY priority,d.kind,entity_id LIMIT ?4",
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
        Exact::RecordingMbid(id) => ("recording_mbid", id.as_str()),
        // Previously verified Spotify references remain searchable in the canonical database.
        Exact::External(id) => ("external", *id),
    };
    Ok(sqlx::query_as::<_, Hit>(
        "WITH RECURSIVE refs(kind, entity_id) AS (
             SELECT 'recording',id FROM recordings WHERE ?1='uuid' AND id=?2
             UNION SELECT 'artist',coalesce(m.canonical_id,a.id) FROM artists a
                  LEFT JOIN artist_identity_members m ON m.member_id=a.id
                  WHERE ?1='uuid' AND a.id=?2
             UNION SELECT 'release',id FROM releases WHERE ?1='uuid' AND id=?2
             UNION SELECT 'recording',e.entity_id FROM catalog_isrc_evidence i
                  JOIN metadata_evidence e ON e.id=i.evidence_id WHERE ?1='isrc' AND i.isrc=?2
             UNION SELECT 'recording',recording_id FROM catalog_external_ids
                  WHERE ?1='recording_mbid' AND provider='musicbrainz'
                    AND entity_kind='recording' AND external_id=?2 AND verified=1
             UNION SELECT 'recording',recording_id FROM catalog_external_ids
                  WHERE ?1='external' AND provider='spotify' AND entity_kind='recording' AND external_id=?2 AND verified=1
             UNION SELECT 'artist',coalesce(m.canonical_id,x.artist_id) FROM local_catalog_artist_ids x
                  LEFT JOIN artist_identity_members m ON m.member_id=x.artist_id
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
         )) AND (?1<>'recording_mbid' OR NOT EXISTS (
             SELECT 1 FROM admin_catalog_entities e
             WHERE e.kind='recording' AND e.entity_id=t.entity_id AND e.archived_at IS NOT NULL
         )) ORDER BY t.kind,t.entity_id LIMIT 64",
    ).bind(mode).bind(value).bind(kind).fetch_all(db).await?)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn namespaced_mbid_only_resolves_verified_recording_ids_and_redirects() {
        let root = tempfile::tempdir().unwrap();
        let db = crate::open_database(&root.path().join("mbid.sqlite"))
            .await
            .unwrap();
        let mut tx = db.begin().await.unwrap();
        let source = "11111111-1111-4111-8111-111111111111";
        let target = "22222222-2222-4222-8222-222222222222";
        let mbid = "33333333-3333-4333-8333-333333333333";
        for id in [source, target, mbid] {
            sqlx::query(
                "INSERT INTO recordings(id,title,sort_key,version_kind,added_at,revision)
                    VALUES (?,'Tokyo song','tokyo song','original',1,1)",
            )
            .bind(id)
            .execute(&mut *tx)
            .await
            .unwrap();
        }
        sqlx::query(
            "INSERT INTO catalog_external_ids(provider,entity_kind,external_id,recording_id)
                VALUES ('musicbrainz','recording',?,?)",
        )
        .bind(mbid)
        .bind(source)
        .execute(&mut *tx)
        .await
        .unwrap();
        sqlx::query("UPDATE recordings SET merged_to=? WHERE id=?")
            .bind(target)
            .bind(source)
            .execute(&mut *tx)
            .await
            .unwrap();
        let query = format!("mbid:{mbid}");
        let exact = Exact::parse(&query);
        assert!(matches!(exact, Some(Exact::RecordingMbid(_))));
        let hits = canonical_exact(&mut tx, exact.as_ref(), Some("recording"))
            .await
            .unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].entity_id, target);
        let unrelated = canonical_exact(&mut tx, Exact::parse(mbid).as_ref(), Some("recording"))
            .await
            .unwrap();
        assert_eq!(unrelated[0].entity_id, mbid);
    }
}
