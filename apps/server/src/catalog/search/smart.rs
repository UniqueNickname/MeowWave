//! Only runs when the main local/authorized snapshot search has no results.
//! FTS retrieves a bounded candidate set; normalized edit scoring is not
//! executed over the complete database or over external providers.
use std::{
    collections::{HashMap, HashSet},
    sync::Mutex,
    time::Instant,
};

use meowwave_native_music::smart_search::{match_quality, words, Match, QueryPlan, REVISION};

use super::{fts_query, Catalog, Hit};
use crate::auth::AuthFailure;
use sqlx::SqliteConnection;

const MAX_RESULTS: usize = 48;
const CACHE_LIMIT: usize = 1024;
const EMPTY: &str = r#""meowwave-no-smart-probe-sentinel""#;

#[derive(sqlx::FromRow)]
struct Candidate {
    kind: String,
    entity_id: String,
    title: String,
    document: String,
}

#[derive(Clone)]
pub(super) struct Matches {
    pub(super) hits: Vec<Hit>,
    pub(super) suggestion: Option<String>,
}

#[derive(Clone, Eq, Hash, PartialEq)]
struct Key {
    user: String,
    query: String,
    kind: Option<String>,
}

#[derive(Default)]
pub(in crate::catalog) struct SearchCache(Mutex<(i64, HashMap<Key, Matches>)>);

impl SearchCache {
    fn read(&self, revision: i64, key: &Key) -> Option<Matches> {
        let state = self.0.lock().ok()?;
        if state.0 != revision {
            return None;
        }
        state.1.get(key).cloned()
    }

    fn write(&self, revision: i64, key: Key, value: Matches) {
        if let Ok(mut state) = self.0.lock() {
            // Older read transactions must not overwrite a newer index generation.
            if state.0 > revision {
                return;
            }
            if state.0 != revision || state.1.len() >= CACHE_LIMIT {
                state.0 = revision;
                state.1.clear();
            }
            state.1.insert(key, value);
        }
    }
}

fn cjk(ch: char) -> bool {
    matches!(ch as u32, 0x3040..=0x30ff | 0x3400..=0x9fff | 0xf900..=0xfaff | 0x20000..=0x2fa1f)
}

fn rank(plan: &QueryPlan, row: &Candidate) -> Option<(u8, bool)> {
    let original = match_quality(&plan.normalized, &row.title);
    let candidate = match original {
        Match::Exact => Some((0, false)),
        Match::Prefix => Some((1, false)),
        Match::Normalized => Some((2, false)),
        Match::Near(distance) => Some((5 + distance, true)),
        Match::NoMatch => {
            let n = words(&row.title);
            if plan.normalized.chars().filter(|ch| cjk(*ch)).count() >= 3
                && n.contains(&plan.normalized)
            {
                Some((3, false))
            } else {
                None
            }
        }
    };
    plan.variants
        .iter()
        .filter_map(|variant| {
            let title = match_quality(variant, &row.title);
            let doc = match_quality(variant, &row.document);
            match title.min(doc) {
                Match::Exact => Some((2, title == Match::Exact)),
                Match::Prefix | Match::Normalized => Some((4, false)),
                _ => None,
            }
        })
        .chain(candidate)
        .min()
}

pub(super) async fn fallback(
    catalog: &Catalog,
    db: &mut SqliteConnection,
    user: &str,
    raw: &str,
    kind: Option<&str>,
) -> Result<Matches, AuthFailure> {
    let Some(plan) = QueryPlan::new(raw) else {
        return Ok(Matches {
            hits: Vec::new(),
            suggestion: None,
        });
    };
    if plan.probes.is_empty() && plan.variants.is_empty() {
        return Ok(Matches {
            hits: Vec::new(),
            suggestion: None,
        });
    }
    let started = Instant::now();
    let revision: i64 =
        sqlx::query_scalar("SELECT revision FROM catalog_smart_revision WHERE singleton=1")
            .fetch_one(&mut *db)
            .await?;
    let key = Key {
        user: user.to_owned(),
        query: raw.to_owned(),
        kind: kind.map(str::to_owned),
    };
    if let Some(cached) = catalog.smart_search_cache.read(revision, &key) {
        if crate::metadata::debug_enabled() {
            eprintln!(
                "Catalog smart search: revision={REVISION} cache=hit elapsed_us={}",
                started.elapsed().as_micros()
            );
        }
        return Ok(cached);
    }

    let probes = plan
        .probes
        .iter()
        .map(|probe| format!("\"{probe}\""))
        .collect::<Vec<_>>()
        .join(" OR ");
    let variants = plan
        .variants
        .iter()
        .filter_map(|variant| fts_query(variant))
        .map(|variant| format!("({variant})"))
        .collect::<Vec<_>>()
        .join(" OR ");
    let rows = sqlx::query_as::<_, Candidate>(
        "WITH relaxed AS MATERIALIZED (
             SELECT rowid FROM catalog_search_index WHERE catalog_search_index MATCH ?1 LIMIT 144
         ), grams AS MATERIALIZED (
             SELECT rowid FROM catalog_smart_index WHERE catalog_smart_index MATCH ?2 LIMIT 144
         ), ids AS (SELECT rowid FROM relaxed UNION SELECT rowid FROM grams)
         SELECT d.kind, coalesce(i.canonical_id,d.entity_id) AS entity_id,
                substr(coalesce(a.name,r.title,l.title),1,200) AS title,
                substr(f.canonical,1,512) AS document
         FROM ids JOIN catalog_search_documents d ON ids.rowid=d.row_id
         JOIN catalog_search_index f ON f.rowid=d.row_id
         LEFT JOIN artist_identity_members i ON d.kind='artist' AND i.member_id=d.entity_id
         LEFT JOIN artists a ON d.kind='artist' AND a.id=d.entity_id
         LEFT JOIN recordings r ON d.kind='recording' AND r.id=d.entity_id
         LEFT JOIN releases l ON d.kind='release' AND l.id=d.entity_id
         WHERE (?3 IS NULL OR d.kind=?3)
           AND coalesce(a.name,r.title,l.title) IS NOT NULL
           AND NOT EXISTS (SELECT 1 FROM admin_catalog_entities e
               WHERE e.kind=d.kind AND e.entity_id IN (d.entity_id,i.canonical_id)
                 AND e.archived_at IS NOT NULL)",
    )
    .bind(if variants.is_empty() {
        EMPTY
    } else {
        &variants
    })
    .bind(if probes.is_empty() { EMPTY } else { &probes })
    .bind(kind)
    .fetch_all(db)
    .await?;

    let candidate_count = rows.len();
    let mut ranked: Vec<_> = rows
        .into_iter()
        .filter_map(|row| rank(&plan, &row).map(|(score, suggest)| (score, suggest, row)))
        .collect();
    ranked.sort_by(|(a, _, left), (b, _, right)| {
        a.cmp(b)
            .then_with(|| left.kind.cmp(&right.kind))
            .then_with(|| left.entity_id.cmp(&right.entity_id))
    });
    let mut seen = HashSet::new();
    ranked.retain(|(_, _, row)| seen.insert((row.kind.clone(), row.entity_id.clone())));
    let suggestion = match ranked.as_slice() {
        [(score, true, first), rest @ ..] if rest.iter().all(|(other, _, _)| other != score) => {
            Some(first.title.clone())
        }
        _ => None,
    };
    let hits = ranked
        .into_iter()
        .take(MAX_RESULTS)
        .map(|(priority, _, row)| Hit {
            priority: i64::from(priority),
            kind: row.kind,
            entity_id: row.entity_id,
        })
        .collect();
    if crate::metadata::debug_enabled() {
        eprintln!("Catalog smart search: revision={REVISION} cache=miss variants={} probes={} candidates={candidate_count} elapsed_us={}",
            plan.variants.len(), plan.probes.len(), started.elapsed().as_micros());
    }
    let result = Matches { hits, suggestion };
    catalog
        .smart_search_cache
        .write(revision, key, result.clone());
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cache_is_scoped_and_invalidated_by_index_revision_and_bounded() {
        let cache = SearchCache::default();
        let key = Key {
            user: "one".into(),
            query: "Nirvna".into(),
            kind: None,
        };
        let result = || Matches {
            hits: Vec::new(),
            suggestion: Some("Nirvana".into()),
        };
        cache.write(2, key.clone(), result());
        assert_eq!(
            cache.read(2, &key).unwrap().suggestion.as_deref(),
            Some("Nirvana")
        );
        assert!(cache.read(1, &key).is_none());
        assert!(cache
            .read(
                2,
                &Key {
                    user: "other".into(),
                    ..key.clone()
                }
            )
            .is_none());
        for index in 0..=CACHE_LIMIT {
            cache.write(
                3,
                Key {
                    query: format!("fixture{index}"),
                    ..key.clone()
                },
                result(),
            );
        }
        cache.write(2, key.clone(), result());
        assert!(cache.read(2, &key).is_none());
        assert!(cache.0.lock().unwrap().1.len() <= CACHE_LIMIT);
    }
}
