//! A non-destructive canonical overlay on provider artist rows.
use super::{artist_evidence::Evidence, artist_identity};
use crate::auth::{now_ms, AuthFailure};
use crate::metadata::deezer::DiscoveryArtist;
use meowwave_native_music::{
    discovery_id::{Entity, ScopedProvider},
    provider_registry::central::SourceId,
};
use sqlx::{QueryBuilder, Sqlite, SqliteConnection};
use std::collections::BTreeMap;

pub(crate) mod manual;
pub(crate) mod recording_pairs;
mod renamed;
pub(crate) use renamed::{confirm_deezer_rename, retain_renamed_legacy_profile};

pub(super) async fn resolve_keys(
    database: &mut SqliteConnection,
    keys: &[&str],
) -> Result<BTreeMap<String, String>, AuthFailure> {
    if keys.is_empty() {
        return Ok(BTreeMap::new());
    }
    let mut sql = QueryBuilder::<Sqlite>::new(
        "SELECT discovery_id,artist_id FROM canonical_discovery_artist_identities WHERE discovery_id IN (",
    );
    let mut values = sql.separated(",");
    for key in keys {
        values.push_bind(*key);
    }
    values.push_unseparated(")");
    Ok(sql
        .build_query_as::<(String, String)>()
        .fetch_all(database)
        .await?
        .into_iter()
        .collect())
}

pub(crate) async fn canonical(
    database: &mut SqliteConnection,
    member: &str,
) -> Result<Option<String>, AuthFailure> {
    Ok(
        sqlx::query_scalar("SELECT canonical_id FROM artist_identity_members WHERE member_id=?")
            .bind(member)
            .fetch_optional(database)
            .await?,
    )
}

pub(super) async fn keys_for(
    database: &mut SqliteConnection,
    id: &str,
) -> Result<Vec<String>, AuthFailure> {
    Ok(sqlx::query_scalar(
        "SELECT discovery_id FROM canonical_discovery_artist_identities
         WHERE artist_id=? ORDER BY (member_id=artist_id) DESC, discovery_id LIMIT 12",
    )
    .bind(id)
    .fetch_all(database)
    .await?)
}

pub(super) async fn rejected_pair(
    database: &mut SqliteConnection,
    a: &str,
    b: &str,
) -> Result<bool, AuthFailure> {
    Ok(sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM artist_identity_refusals
           WHERE first_discovery_id=min(?1,?2) AND second_discovery_id=max(?1,?2))",
    )
    .bind(a)
    .bind(b)
    .fetch_one(database)
    .await?)
}

async fn external_conflict(
    database: &mut SqliteConnection,
    one: &str,
    other: &str,
) -> Result<bool, AuthFailure> {
    Ok(sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM catalog_external_ids a
         JOIN catalog_external_ids b ON a.provider=b.provider
         WHERE a.artist_id=? AND b.artist_id=? AND a.verified=1 AND b.verified=1
            AND a.external_id<>b.external_id)",
    )
    .bind(one)
    .bind(other)
    .fetch_one(database)
    .await?)
}

pub(super) async fn eligible_pair(
    database: &mut SqliteConnection,
    a: &str,
    b: &str,
) -> Result<bool, AuthFailure> {
    if rejected_pair(database, a, b).await? {
        return Ok(false);
    }
    let roots = resolve_keys(database, &[a, b]).await?;
    for root in roots.values() {
        if keys_for(database, root).await?.len() > 1 {
            // A third provider needs proof against every existing member.
            return Ok(false);
        }
    }
    Ok(true)
}

pub(super) async fn confirm(
    database: &mut SqliteConnection,
    left: DiscoveryArtist,
    right: DiscoveryArtist,
    evidence: Evidence,
    editions: &[(String, String)],
) -> Result<(), AuthFailure> {
    let Some((a, b)) = artist_source(&left.id)
        .zip(artist_source(&right.id))
        .filter(|(a, b)| a != b)
    else {
        return Err(AuthFailure::Validation);
    };
    let exact_roots = resolve_keys(database, &[&left.id, &right.id]).await?;
    if exact_roots.len() == 2 && exact_roots.values().next() == exact_roots.values().next_back() {
        return Ok(());
    }
    if !eligible_pair(database, &left.id, &right.id).await? {
        return Ok(());
    }
    let first = artist_identity::import(database, left).await?;
    let second = artist_identity::import(database, right).await?;
    if external_conflict(database, &first.id, &second.id).await? {
        return Ok(());
    }
    let canonical: String = if exact_roots.len() == 1 {
        exact_roots
            .into_values()
            .next()
            .ok_or(AuthFailure::Unavailable)?
    } else {
        sqlx::query_scalar(
            "SELECT id FROM artists WHERE id IN (?,?) ORDER BY created_at,id LIMIT 1",
        )
        .bind(&first.id)
        .bind(&second.id)
        .fetch_one(&mut *database)
        .await?
    };
    let member = if canonical == first.id {
        second.id
    } else {
        first.id
    };
    let detail = serde_json::json!({
        "method": match evidence {
            Evidence::MultipleReleases => "independent_ordered_releases",
            Evidence::StandardIdentifiers => "standard_release_and_recording_ids",
            Evidence::ParallelEditions => "independent_parallel_editions",
            Evidence::RecordingCredits { isrc: true, .. } => "recording_ids_and_performer_credits",
            Evidence::RecordingCredits { .. } => "independent_performer_credits",
            Evidence::AiJudged => "ai_judged_identity",
        },
        "recordings": recording_count(evidence),
        "providers": [a, b],
        "editions": editions,
    })
    .to_string();
    let now = now_ms().ok_or(AuthFailure::Unavailable)?;
    sqlx::query("INSERT INTO artist_identity_members VALUES(?,?,1,?,?)")
        .bind(&member)
        .bind(&canonical)
        .bind(&detail)
        .bind(now)
        .execute(&mut *database)
        .await?;
    sqlx::query(
        "UPDATE sync_state SET epoch=lower(hex(randomblob(16))) WHERE singleton=1
         AND EXISTS(SELECT 1 FROM followed_artists WHERE entity_id=?)",
    )
    .bind(&member)
    .execute(&mut *database)
    .await?;
    save_editions(database, &member, editions).await?;
    sqlx::query(
        "INSERT INTO artist_identity_audit(member_id,canonical_id,decision_version,evidence,changed_at,action)
         VALUES(?,?,1,?,?,'confirm')",
    ).bind(member).bind(canonical).bind(detail).bind(now).execute(database).await?;
    Ok(())
}

pub(super) fn artist_source(id: &str) -> Option<SourceId> {
    match Entity::Artist.scoped(id) {
        Some(ScopedProvider::Bandcamp) => Some(SourceId::Bandcamp),
        Some(ScopedProvider::Netease) => Some(SourceId::Netease),
        Some(ScopedProvider::Monochrome) => Some(SourceId::Monochrome),
        Some(ScopedProvider::Khinsider) => None,
        None => Entity::Artist.valid(id).then_some(SourceId::Deezer),
    }
}

pub(crate) async fn revoke(
    database: &mut SqliteConnection,
    member: &str,
    now: i64,
) -> Result<bool, AuthFailure> {
    let Some(root) = canonical(database, member).await? else {
        return Ok(false);
    };
    sqlx::query(
        "INSERT OR IGNORE INTO artist_identity_refusals
         SELECT min(a.discovery_id,b.discovery_id),max(a.discovery_id,b.discovery_id),?3
         FROM discovery_artist_identities a CROSS JOIN canonical_discovery_artist_identities b
         WHERE a.artist_id=?1 AND b.artist_id=?2 AND b.member_id<>?1",
    )
    .bind(member)
    .bind(root)
    .bind(now)
    .execute(&mut *database)
    .await?;
    sqlx::query(
        "INSERT INTO artist_identity_audit(member_id,canonical_id,decision_version,evidence,changed_at,action)
         SELECT member_id,canonical_id,decision_version,evidence,?2,'revoke'
         FROM artist_identity_members WHERE member_id=?1",
    ).bind(member).bind(now).execute(&mut *database).await?;
    sqlx::query("DELETE FROM artist_identity_members WHERE member_id=?")
        .bind(member)
        .execute(&mut *database)
        .await?;
    sqlx::query(
        "UPDATE sync_state SET epoch=lower(hex(randomblob(16))) WHERE singleton=1
         AND EXISTS(SELECT 1 FROM followed_artists WHERE entity_id=?)",
    )
    .bind(member)
    .execute(database)
    .await?;
    Ok(true)
}

async fn save_editions(
    database: &mut SqliteConnection,
    member: &str,
    editions: &[(String, String)],
) -> Result<(), AuthFailure> {
    for (first, second) in editions {
        sqlx::query("INSERT INTO artist_identity_release_equivalences VALUES(?,?,?)")
            .bind(member)
            .bind(first)
            .bind(second)
            .execute(&mut *database)
            .await?;
    }
    Ok(())
}

fn recording_count(evidence: Evidence) -> Option<u8> {
    match evidence {
        Evidence::RecordingCredits { recordings, .. } => Some(recordings),
        _ => None,
    }
}

pub(crate) type ProviderProof<'a> = (&'a str, Evidence, &'a [(String, String)]);

pub(crate) async fn extend_group(
    database: &mut SqliteConnection,
    root: &str,
    members: &[String],
    new: DiscoveryArtist,
    proofs: &[ProviderProof<'_>],
) -> Result<(), AuthFailure> {
    let Some(source) = artist_source(&new.id) else {
        return Ok(());
    };
    if !(2..=3).contains(&members.len())
        || proofs.len() != members.len()
        || proofs
            .iter()
            .zip(members)
            .any(|(proof, member)| proof.0 != member)
        || members
            .iter()
            .any(|member| artist_source(member) == Some(source))
        || keys_for(database, root).await? != members
    {
        return Ok(());
    }
    for member in members {
        if rejected_pair(database, &new.id, member).await? {
            return Ok(());
        }
    }
    let existing = resolve_keys(database, &[&new.id]).await?.remove(&new.id);
    if let Some(id) = &existing {
        if id == root || keys_for(database, id).await?.len() != 1 {
            return Ok(());
        }
        let others: Vec<String> = sqlx::query_scalar(
            "SELECT member_id FROM canonical_discovery_artist_identities WHERE artist_id=?",
        )
        .bind(root)
        .fetch_all(&mut *database)
        .await?;
        for member in others {
            if external_conflict(database, id, &member).await? {
                return Ok(());
            }
        }
    }
    let added = artist_identity::import(database, new).await?;
    let detail = serde_json::json!({
        "method": "direct_evidence_for_every_member",
        "votes": proofs.iter().map(|(key, mode, editions)| serde_json::json!({
            "discovery_id": key, "editions": editions, "recordings": recording_count(*mode), "method": match mode {
                Evidence::MultipleReleases => "independent_ordered_releases",
                Evidence::StandardIdentifiers => "standard_release_and_recording_ids",
            Evidence::ParallelEditions => "independent_parallel_editions",
            Evidence::RecordingCredits { isrc: true, .. } => "recording_ids_and_performer_credits",
            Evidence::RecordingCredits { .. } => "independent_performer_credits",
            Evidence::AiJudged => "ai_judged_identity",
            }
        })).collect::<Vec<_>>(),
    })
    .to_string();
    let time = now_ms().ok_or(AuthFailure::Unavailable)?;
    sqlx::query("INSERT INTO artist_identity_members VALUES(?,?,1,?,?)")
        .bind(&added.id)
        .bind(root)
        .bind(&detail)
        .bind(time)
        .execute(&mut *database)
        .await?;
    sqlx::query(
        "UPDATE sync_state SET epoch=lower(hex(randomblob(16))) WHERE singleton=1
         AND EXISTS(SELECT 1 FROM followed_artists WHERE entity_id=?)",
    )
    .bind(&added.id)
    .execute(&mut *database)
    .await?;
    for (_, _, editions) in proofs {
        save_editions(database, &added.id, editions).await?;
    }
    sqlx::query(
        "INSERT INTO artist_identity_audit(member_id,canonical_id,decision_version,evidence,changed_at,action)
         VALUES(?,?,1,?,?,'confirm')",
    ).bind(added.id).bind(root).bind(detail).bind(time).execute(database).await?;
    Ok(())
}

#[cfg(test)]
mod tests;
