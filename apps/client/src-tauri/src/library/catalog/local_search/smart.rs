//! Search the existing profile-local FTS projection without copying or
//! scanning the offline seed. Exact or redirected IDs are not repaired here.
use meowwave_native_music::smart_search::{match_quality, Match, QueryPlan};
use sqlx::SqliteConnection;

use super::{search_terms, AuthError, PAGE_SIZE};

pub(super) struct Fallback {
    pub(super) items: Vec<(String, String)>,
    pub(super) suggestion: Option<String>,
}

pub(super) async fn fallback(
    db: &mut SqliteConnection,
    query: &str,
    kind: Option<&str>,
) -> Result<Fallback, AuthError> {
    let empty = || Fallback {
        items: Vec::new(),
        suggestion: None,
    };
    let Some(plan) = QueryPlan::new(query) else {
        return Ok(empty());
    };
    let mut expressions = plan
        .variants
        .iter()
        .filter_map(|variant| search_terms(variant))
        .collect::<Vec<_>>();
    // Prefix anchors use the existing bounded FTS index. Full interior
    // trigram candidates are provided by the server when online.
    for token in plan.normalized.split_whitespace().take(4) {
        if token.chars().count() >= 4 {
            let head = token.chars().take(3).collect::<String>();
            if let Some(term) = search_terms(&head) {
                expressions.push(term);
            }
        }
    }
    if expressions.is_empty() {
        return Ok(empty());
    }
    let pattern = expressions
        .into_iter()
        .map(|query| format!("({query})"))
        .collect::<Vec<_>>()
        .join(" OR ");
    let rows: Vec<(String, String, String)> = sqlx::query_as(
        "WITH bounded AS MATERIALIZED (
           SELECT rowid, substr(title,1,200) AS label FROM cached_catalog_search
           WHERE cached_catalog_search MATCH ?1 AND (?2 IS NULL OR kind=?2) LIMIT 192
         )
         SELECT e.kind,e.payload,b.label FROM bounded b JOIN cached_entities e ON e.rowid=b.rowid
         WHERE e.kind<>'recording' OR NOT EXISTS (
             SELECT 1 FROM cached_entities d WHERE d.kind='recording_redirect' AND d.entity_id=e.entity_id
         ) ORDER BY e.kind,e.entity_id",
    ).bind(pattern).bind(kind).fetch_all(db).await.map_err(|_| AuthError::SyncStorageUnavailable)?;
    let mut ranked = rows
        .into_iter()
        .filter_map(|(kind, payload, title)| {
            let score = match_quality(&plan.normalized, &title);
            let original = match score {
                Match::Exact | Match::Prefix | Match::Normalized => Some((0, false)),
                Match::Near(n) => Some((4 + n, true)),
                Match::NoMatch => None,
            };
            let quality = plan
                .variants
                .iter()
                .filter_map(|candidate| match match_quality(candidate, &title) {
                    Match::Exact => Some((1, true)),
                    Match::Prefix | Match::Normalized => Some((2, false)),
                    _ => None,
                })
                .chain(original)
                .min()?;
            Some((quality, title, kind, payload))
        })
        .collect::<Vec<_>>();
    ranked.sort_by_key(|(rank, _, _, _)| *rank);
    let suggestion = match ranked.as_slice() {
        [((first, true), title, _, _), rest @ ..]
            if rest.iter().all(|(quality, _, _, _)| quality.0 != *first) =>
        {
            Some(title.clone())
        }
        _ => None,
    };
    Ok(Fallback {
        items: ranked
            .into_iter()
            .take(PAGE_SIZE as usize)
            .map(|(_, _, kind, payload)| (kind, payload))
            .collect(),
        suggestion,
    })
}
