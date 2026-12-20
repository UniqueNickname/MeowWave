use icu_casemap::CaseMapper;
use icu_normalizer::ComposingNormalizer;
use uuid::Uuid;

use super::{
    attach_local_info, open_offline_database, Artist, AuthClient, AuthError, CatalogEntry,
    CatalogFilter, CatalogPage, CatalogView, Recording, Release, Session, PAGE_SIZE,
};

mod smart;

pub(super) const CURSOR_PREFIX: &str = "local-search:";
const MAX_CACHE_MATCHES: i64 = 256;

pub(super) async fn page(
    state: &AuthClient,
    session: &Session,
    view: &CatalogView,
    cursor: Option<&str>,
) -> Result<CatalogPage<CatalogEntry>, AuthError> {
    let CatalogView::Search { query, filter, .. } = view else {
        return Err(AuthError::ValidationFailed);
    };
    let search = search_terms(query).ok_or(AuthError::ValidationFailed)?;
    let kind = filter.as_ref().map(|filter| match filter {
        CatalogFilter::Recording => "recording",
        CatalogFilter::Artist => "artist",
        CatalogFilter::Release => "release",
    });
    let id = Uuid::parse_str(query.trim()).ok().map(|id| id.to_string());
    let mut database = open_offline_database(state, session).await?;
    let map_error = |_| AuthError::SyncStorageUnavailable;
    let snapshot: Option<String> =
        sqlx::query_scalar("SELECT cursor FROM sync_state WHERE scope='library'")
            .fetch_optional(&mut database)
            .await
            .map_err(map_error)?;
    let seed = serde_json::json!([
        session.origin.as_str(),
        session.user.id,
        session.device,
        snapshot,
        search,
        kind,
        id
    ])
    .to_string();
    let tag = Uuid::new_v5(&Uuid::NAMESPACE_URL, seed.as_bytes());
    let offset = match cursor {
        Some(cursor) => {
            let (version, offset) = cursor
                .strip_prefix(CURSOR_PREFIX)
                .and_then(|cursor| cursor.split_once(':'))
                .ok_or(AuthError::ValidationFailed)?;
            if Uuid::parse_str(version).ok() != Some(tag) {
                return Err(AuthError::CursorExpired);
            }
            offset
                .parse::<i64>()
                .ok()
                .filter(|offset| (1..MAX_CACHE_MATCHES).contains(offset))
                .ok_or(AuthError::ValidationFailed)?
        }
        None => 0,
    };
    let mut sources: Vec<(String, String)> = sqlx::query_as(
        "WITH bounded AS MATERIALIZED (
            SELECT rowid FROM cached_catalog_search WHERE cached_catalog_search MATCH ?1
              AND (?2 IS NULL OR kind=?2) ORDER BY rowid LIMIT 256
         ), hits AS (
            SELECT c.rowid,1 AS priority FROM cached_entities c JOIN bounded b ON c.rowid=b.rowid
            UNION ALL SELECT rowid,0 FROM cached_entities WHERE ?3 IS NOT NULL AND entity_id=?3
              AND kind IN ('recording','artist','release') AND (?2 IS NULL OR kind=?2)
         )
         SELECT c.kind,c.payload FROM hits h JOIN cached_entities c ON c.rowid=h.rowid
         WHERE c.kind<>'recording' OR NOT EXISTS(SELECT 1 FROM cached_entities d
                WHERE d.kind='recording_redirect' AND d.entity_id=c.entity_id)
         GROUP BY h.rowid ORDER BY min(h.priority), c.kind,c.entity_id LIMIT ?4 OFFSET ?5",
    )
    .bind(search)
    .bind(kind)
    .bind(&id)
    .bind(PAGE_SIZE + 1)
    .bind(offset)
    .fetch_all(&mut database)
    .await
    .map_err(map_error)?;
    let mut suggested_query = None;
    if sources.is_empty() && cursor.is_none() && id.is_none() {
        let fallback = smart::fallback(&mut database, query, kind).await?;
        sources = fallback.items;
        suggested_query = fallback.suggestion;
    }
    let next_cursor = (sources.len() > PAGE_SIZE as usize
        && offset + PAGE_SIZE < MAX_CACHE_MATCHES)
        .then(|| format!("{CURSOR_PREFIX}{tag}:{}", PAGE_SIZE + offset));
    sources.truncate(PAGE_SIZE as usize);
    let mut items = sources
        .into_iter()
        .filter_map(|(kind, payload)| match kind.as_str() {
            "recording" => serde_json::from_str::<Recording>(&payload)
                .ok()
                .map(CatalogEntry::from),
            "release" => serde_json::from_str::<Release>(&payload)
                .ok()
                .map(|release| CatalogEntry::Release { release }),
            "artist" => serde_json::from_str::<Artist>(&payload)
                .ok()
                .map(|artist| CatalogEntry::Artist { artist }),
            _ => None,
        })
        .collect::<Vec<_>>();
    attach_local_info(&mut database, session.device, &mut items)
        .await
        .map_err(map_error)?;
    Ok(CatalogPage {
        items,
        next_cursor,
        release: None,
        cached: true,
        likes_pending: false,
        snapshot_status: None,
        suggested_query,
        catalog_entity: None,
        device_snapshot: false,
    })
}

pub(super) fn search_terms(query: &str) -> Option<String> {
    if query.chars().count() > 200 || query.chars().any(char::is_control) {
        return None;
    }
    let normalized = ComposingNormalizer::new_nfkc().normalize(query);
    let folded = CaseMapper::new().fold_string(&normalized);
    let terms: Vec<_> = folded
        .split(|ch: char| !ch.is_alphanumeric())
        .filter(|term| !term.is_empty())
        .map(|term| format!("\"{term}\"*"))
        .take(25)
        .collect();
    (1..=24).contains(&terms.len()).then(|| terms.join(" AND "))
}
