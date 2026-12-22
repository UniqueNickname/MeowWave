use std::collections::{BTreeMap, BTreeSet};

use meowwave_native_music::{
    discovery_id::ScopedProvider,
    provider_registry::central::{SourceId, SourceOperation},
};
use sqlx::SqliteConnection;

use super::*;
use crate::catalog::artist_identity_groups as groups;

pub(super) const MAX_DECISIONS: i64 = 1024;
pub(super) type Pair = (String, String);

pub(super) struct PairInput {
    pub releases: [String; 2],
    pub keys: [String; 2],
}

pub(super) fn album_source(id: &str) -> Option<SourceId> {
    match DiscoveryEntity::Album.scoped(id) {
        Some(ScopedProvider::Bandcamp) => Some(SourceId::Bandcamp),
        Some(ScopedProvider::Netease) => Some(SourceId::Netease),
        Some(ScopedProvider::Monochrome) => Some(SourceId::Monochrome),
        Some(ScopedProvider::Khinsider) => None,
        None => DiscoveryEntity::Album.valid(id).then_some(SourceId::Deezer),
    }
}

pub(super) fn pair(mut ids: [String; 2]) -> Result<[String; 2], AuthFailure> {
    ids.sort_unstable();
    match (album_source(&ids[0]), album_source(&ids[1])) {
        (Some(a), Some(b)) if a != b => Ok(ids),
        _ => Err(AuthFailure::Validation),
    }
}

#[derive(sqlx::FromRow)]
pub(super) struct Decision {
    pub first_release_id: String,
    pub second_release_id: String,
    pub first_artist_key: String,
    pub second_artist_key: String,
    pub active: bool,
    pub revision: i64,
    pub retained_title_release_id: Option<String>,
    pub retained_title: Option<String>,
}

impl Decision {
    pub(super) fn pair(&self) -> Pair {
        (
            self.first_release_id.clone(),
            self.second_release_id.clone(),
        )
    }

    pub(super) fn same_pair(&self, ids: &[String; 2]) -> bool {
        self.first_release_id == ids[0] && self.second_release_id == ids[1]
    }
}

pub(super) async fn decisions(
    db: &mut SqliteConnection,
    root: &str,
) -> Result<Vec<Decision>, AuthFailure> {
    // A revoked or reparented artist cannot carry release decisions to
    // another artist group. Keep the historical row but ignore it on reads.
    Ok(sqlx::query_as(
        "SELECT r.first_release_id,r.second_release_id,r.first_artist_key,r.second_artist_key,r.active,r.revision,
                r.retained_title_release_id,r.retained_title
         FROM artist_release_decisions r
         JOIN canonical_discovery_artist_identities a ON a.discovery_id=r.first_artist_key
         JOIN canonical_discovery_artist_identities b ON b.discovery_id=r.second_artist_key
         WHERE r.artist_id=?1 AND a.artist_id=?1 AND b.artist_id=?1
         ORDER BY r.revision,r.first_release_id,r.second_release_id LIMIT ?2",
    )
    .bind(root)
    .bind(MAX_DECISIONS)
    .fetch_all(db)
    .await?)
}

pub(super) async fn legacy(
    db: &mut SqliteConnection,
    root: &str,
) -> Result<Vec<Pair>, AuthFailure> {
    Ok(sqlx::query_as(
        "SELECT e.first_provider_id,e.second_provider_id FROM artist_identity_release_equivalences e
         JOIN artist_identity_members m ON m.member_id=e.member_id WHERE m.canonical_id=?",
    )
    .bind(root)
    .fetch_all(db)
    .await?)
}

pub(super) async fn revision(db: &mut SqliteConnection, root: &str) -> Result<i64, AuthFailure> {
    Ok(sqlx::query_scalar(
        "SELECT coalesce(max(revision),0) FROM artist_release_decisions WHERE artist_id=?",
    )
    .bind(root)
    .fetch_one(db)
    .await?)
}

pub(super) fn edges(legacy: &[(String, String)], rows: &[Decision]) -> Vec<Pair> {
    legacy
        .iter()
        .cloned()
        .chain(rows.iter().filter(|row| row.active).map(Decision::pair))
        .collect()
}

fn component(start: &str, edges: &[Pair]) -> BTreeSet<String> {
    let mut group = BTreeSet::from([start.to_owned()]);
    loop {
        let len = group.len();
        for (a, b) in edges {
            if group.contains(a) || group.contains(b) {
                group.insert(a.clone());
                group.insert(b.clone());
            }
        }
        if len == group.len() {
            return group;
        }
    }
}

pub(super) fn check_edge(
    ids: &[String; 2],
    edges: &[Pair],
    rows: &[Decision],
    manual: bool,
) -> Result<(), AuthFailure> {
    let left = component(&ids[0], edges);
    let right = component(&ids[1], edges);
    if !left.is_disjoint(&right) {
        return Err(AuthFailure::SyncConflict);
    }
    let group: BTreeSet<_> = left.into_iter().chain(right).collect();
    let mut sources = BTreeSet::new();
    if !group
        .iter()
        .all(|id| album_source(id).is_some_and(|source| sources.insert(source)))
        || rows.iter().any(|r| {
            group.contains(&r.first_release_id)
                && group.contains(&r.second_release_id)
                && ((!r.active && !(manual && r.same_pair(ids))) || (!manual && r.revision > 0))
        })
    {
        return Err(AuthFailure::SyncConflict);
    }
    Ok(())
}

pub(super) async fn authorized_pair(
    db: &mut SqliteConnection,
    root: &str,
    input: &PairInput,
) -> Result<(), AuthFailure> {
    let resolved = groups::resolve_keys(db, &[&input.keys[0], &input.keys[1]]).await?;
    let policy = crate::source_policy::in_transaction(db).await?;
    for (id, key) in input.releases.iter().zip(&input.keys) {
        let Some(source) = album_source(id) else {
            return Err(AuthFailure::Validation);
        };
        if groups::artist_source(key) != Some(source)
            || resolved.get(key).is_none_or(|artist| artist != root)
        {
            return Err(AuthFailure::ReleaseNotFound);
        }
        if !policy.allows(SourceOperation::Metadata, source) {
            return Err(AuthFailure::Forbidden);
        }
    }
    Ok(())
}

pub(super) async fn room(
    db: &mut SqliteConnection,
    root: &str,
    needed: usize,
) -> Result<(), AuthFailure> {
    let count: i64 =
        sqlx::query_scalar("SELECT count(*) FROM artist_release_decisions WHERE artist_id=?")
            .bind(root)
            .fetch_one(db)
            .await?;
    if count + needed as i64 > MAX_DECISIONS {
        return Err(AuthFailure::Conflict);
    }
    Ok(())
}

/// Revoke only an automatic edge whose complete source tracklists have
/// disproved it. Explicit admin decisions (including another edge in the
/// component) are protected. The negative proof prevents an unavailable
/// provider from causing the same automatic edge to reappear.
pub(super) async fn reject_auto_track_count(
    catalog: &Catalog,
    root: &str,
    verified: Vec<Pair>,
) -> Result<bool, AuthFailure> {
    if verified.is_empty() {
        return Ok(false);
    }
    let now = crate::auth::now_ms().ok_or(AuthFailure::Unavailable)?;
    let mut tx = catalog.database.begin_with("BEGIN IMMEDIATE").await?;
    if !crate::ai::Settings::read(&mut *tx).await?.usable() {
        return Ok(false);
    }
    let policy = crate::source_policy::in_transaction(&mut tx).await?;
    let rows = decisions(&mut tx, root).await?;
    let current = projection(legacy(&mut tx, root).await?, &rows);
    let mut changed = false;
    for (a, b) in verified {
        let ids = pair([a, b])?;
        if !ids.iter().all(|id| {
            album_source(id).is_some_and(|source| policy.allows(SourceOperation::Metadata, source))
        }) {
            continue;
        }
        let members = component(&ids[0], &current);
        if rows.iter().any(|r| {
            r.revision > 0
                && (members.contains(&r.first_release_id) || members.contains(&r.second_release_id))
        }) {
            continue;
        }
        let removed = sqlx::query("DELETE FROM artist_release_decisions WHERE artist_id=? AND first_release_id=? AND second_release_id=? AND provenance='verified' AND active=1 AND revision=0")
            .bind(root).bind(&ids[0]).bind(&ids[1]).execute(&mut *tx).await?;
        if removed.rows_affected() == 1 {
            sqlx::query("INSERT OR IGNORE INTO artist_release_auto_rejections VALUES(?,?,?,'track_count',?)")
                .bind(root).bind(&ids[0]).bind(&ids[1]).bind(now).execute(&mut *tx).await?;
            if crate::metadata::debug_enabled() {
                eprintln!(
                    "Artist release auto-rejection: pair {:?} reason=track_count",
                    ids
                );
            }
            changed = true;
        }
    }
    tx.commit().await?;
    Ok(changed)
}

pub(super) async fn save_verified(
    catalog: &Catalog,
    root: &str,
    verified: Vec<Pair>,
    keys: &BTreeMap<&str, &str>,
) -> Result<(), AuthFailure> {
    if verified.is_empty() {
        return Ok(());
    }
    let now = crate::auth::now_ms().ok_or(AuthFailure::Unavailable)?;
    let mut tx = catalog.database.begin_with("BEGIN IMMEDIATE").await?;
    room(&mut tx, root, verified.len()).await?;
    let rows = decisions(&mut tx, root).await?;
    let mut all = edges(&legacy(&mut tx, root).await?, &rows);
    let auto_rejected: Vec<Pair> = sqlx::query_as("SELECT first_release_id,second_release_id FROM artist_release_auto_rejections WHERE artist_id=?")
        .bind(root).fetch_all(&mut *tx).await?;
    for (a, b) in verified {
        let ids = pair([a, b])?;
        let Some((first, second)) = keys.get(ids[0].as_str()).zip(keys.get(ids[1].as_str())) else {
            continue;
        };
        let input = PairInput {
            releases: ids,
            keys: [(*first).into(), (*second).into()],
        };
        let left = component(&input.releases[0], &all);
        let right = component(&input.releases[1], &all);
        let rejected = auto_rejected.iter().any(|(a, b)| {
            (left.contains(a) && right.contains(b)) || (left.contains(b) && right.contains(a))
        });
        if rejected {
            if crate::metadata::debug_enabled() {
                eprintln!(
                    "Artist release identity: pair {:?} skipped=disproved_track_count",
                    input.releases
                );
            }
            continue;
        }
        if check_edge(&input.releases, &all, &rows, false).is_err() {
            if crate::metadata::debug_enabled() {
                eprintln!(
                    "Artist release identity: pair {:?} skipped=provider_conflict_or_manual_veto",
                    input.releases
                );
            }
            continue;
        }
        if authorized_pair(&mut tx, root, &input).await.is_err() {
            if crate::metadata::debug_enabled() {
                eprintln!(
                    "Artist release identity: pair {:?} skipped=scope_or_policy",
                    input.releases
                );
            }
            continue;
        }
        let saved = sqlx::query(
            "INSERT OR IGNORE INTO artist_release_decisions
             VALUES(?,?,?,?,?,'verified',1,0,NULL,NULL,?)",
        )
        .bind(root)
        .bind(&input.releases[0])
        .bind(&input.releases[1])
        .bind(&input.keys[0])
        .bind(&input.keys[1])
        .bind(now)
        .execute(&mut *tx)
        .await?;
        if saved.rows_affected() == 1 {
            all.push((input.releases[0].clone(), input.releases[1].clone()));
            if crate::metadata::debug_enabled() {
                eprintln!("Artist release identity: pair {:?} saved", input.releases);
            }
        }
    }
    tx.commit().await?;
    Ok(())
}

/// Honor explicit negative decisions before joining confirmed components. A
/// later artist identity proof cannot recreate an undone release indirectly.
pub(super) fn projection(legacy: Vec<Pair>, rows: &[Decision]) -> Vec<Pair> {
    let mut pairs = Vec::new();
    for (left, right) in rows
        .iter()
        .filter(|r| r.active && r.revision > 0)
        .map(Decision::pair)
        .chain(legacy)
        .chain(
            rows.iter()
                .filter(|r| r.active && r.revision == 0)
                .map(Decision::pair),
        )
    {
        let Ok(ids) = pair([left, right]) else {
            continue;
        };
        if check_edge(&ids, &pairs, rows, true).is_ok()
            && !rows.iter().any(|r| !r.active && r.same_pair(&ids))
        {
            pairs.push((ids[0].clone(), ids[1].clone()));
        }
    }
    pairs
}

#[cfg(test)]
mod tests {
    use super::*;

    fn edge(first: &str, second: &str, active: bool, revision: i64) -> Decision {
        Decision {
            first_release_id: first.into(),
            second_release_id: second.into(),
            first_artist_key: String::new(),
            second_artist_key: String::new(),
            active,
            revision,
            retained_title_release_id: None,
            retained_title: None,
        }
    }

    #[test]
    fn overlapping_same_source_profiles_and_undo_tombstones_are_not_bypassed() {
        let existing = edge("20", "mc-a-20", true, 1);
        let revoked = edge("10", "ne-a-10", false, 2);
        let rows = [existing, revoked];
        let current = rows[0].pair();
        assert!(check_edge(
            &pair(["10".into(), "mc-a-20".into()]).unwrap(),
            &[current],
            &rows,
            true
        )
        .is_err());
        let legacy = vec![
            ("10".into(), "mc-a-10".into()),
            ("mc-a-10".into(), "ne-a-10".into()),
        ];
        let accepted = projection(legacy, &rows);
        assert_eq!(accepted.len(), 2);
        assert!(!component("10", &accepted).contains("ne-a-10"));
        // An explicit new confirmed decision can undo the earlier revocation.
        assert!(check_edge(
            &pair(["10".into(), "ne-a-10".into()]).unwrap(),
            &accepted,
            &rows,
            true
        )
        .is_ok());
        assert!(check_edge(
            &pair(["10".into(), "ne-a-10".into()]).unwrap(),
            &accepted,
            &rows,
            false
        )
        .is_err());
    }
}
