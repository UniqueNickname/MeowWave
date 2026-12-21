use super::*;

#[derive(sqlx::FromRow)]
struct Link {
    member_id: String,
    decision_version: i64,
    evidence: String,
    confirmed_at: i64,
}

/// An explicit recording bridge is stronger than a common name. Merge its
/// two already-confirmed groups without removing artist rows, credits or
/// user data. This path alone can attach redundant keys from one provider.
pub(crate) async fn confirm_deezer_rename(
    db: &mut SqliteConnection,
    anchor: DiscoveryArtist,
    renamed: DiscoveryArtist,
    codes: &[String],
) -> Result<bool, AuthFailure> {
    if artist_source(&anchor.id) != Some(SourceId::Monochrome)
        || artist_source(&renamed.id) != Some(SourceId::Deezer)
        || codes.len() != 2
        || codes[0] == codes[1]
        || !codes
            .iter()
            .all(|code| crate::catalog::artist_evidence::valid_isrc(code))
        || rejected_pair(db, &anchor.id, &renamed.id).await?
    {
        return Ok(false);
    }
    let detail = serde_json::json!({
        "method": "verified_provider_rename_recordings",
        "monochrome": anchor.id,
        "deezer": renamed.id,
        "recordings": codes.len(),
    })
    .to_string();
    merge_verified_groups(db, anchor, renamed, &detail, false).await
}

/// A legacy key can be attached only after its own independent normal proof
/// to a member of the group already confirmed by the stricter rename bridge.
pub(crate) async fn retain_renamed_legacy_profile(
    db: &mut SqliteConnection,
    anchor: DiscoveryArtist,
    legacy: DiscoveryArtist,
    evidence: Evidence,
) -> Result<bool, AuthFailure> {
    if artist_source(&anchor.id).is_none()
        || artist_source(&anchor.id) == artist_source(&legacy.id)
        || matches!(evidence, Evidence::RecordingCredits { isrc: false, .. })
    {
        return Ok(false);
    }
    let roots = resolve_keys(db, &[&anchor.id]).await?;
    let Some(root) = roots.get(&anchor.id) else {
        return Ok(false);
    };
    let verified: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM artist_identity_audit
          WHERE canonical_id=? AND action='confirm'
            AND json_extract(evidence,'$.method')='verified_provider_rename_recordings')",
    )
    .bind(root)
    .fetch_one(&mut *db)
    .await?;
    if !verified {
        return Ok(false);
    }
    let detail = serde_json::json!({
        "method":"independent_legacy_profile_after_rename",
        "anchor":anchor.id,
        "legacy":legacy.id,
    })
    .to_string();
    merge_verified_groups(db, anchor, legacy, &detail, true).await
}

async fn merge_verified_groups(
    db: &mut SqliteConnection,
    anchor: DiscoveryArtist,
    target: DiscoveryArtist,
    detail: &str,
    preserve_anchor_root: bool,
) -> Result<bool, AuthFailure> {
    let a = artist_identity::import(db, anchor.clone()).await?;
    let b = artist_identity::import(db, target).await?;
    if a.id == b.id {
        return Ok(true);
    }
    let a_keys = keys_for(db, &a.id).await?;
    let b_keys = keys_for(db, &b.id).await?;
    // Keep the alias operation bounded to an ordinary pair of provider
    // families; don't use it as an unbounded transitive clustering pass.
    if a_keys.len() + b_keys.len() > 6 {
        return Ok(false);
    }
    for x in &a_keys {
        for y in &b_keys {
            if rejected_pair(db, x, y).await? {
                return Ok(false);
            }
        }
    }
    let members_a = member_ids(db, &a.id).await?;
    let members_b = member_ids(db, &b.id).await?;
    for x in &members_a {
        for y in &members_b {
            if external_conflict(db, x, y).await? {
                return Ok(false);
            }
        }
    }
    let root: String = if preserve_anchor_root {
        a.id.clone()
    } else {
        sqlx::query_scalar(
            "SELECT id FROM artists WHERE id IN (?,?) ORDER BY created_at,id LIMIT 1",
        )
        .bind(&a.id)
        .bind(&b.id)
        .fetch_one(&mut *db)
        .await?
    };
    let move_root = if root == a.id { &b.id } else { &a.id };
    let now = now_ms().ok_or(AuthFailure::Unavailable)?;

    let links: Vec<Link> = sqlx::query_as(
        "SELECT member_id,decision_version,evidence,confirmed_at
         FROM artist_identity_members WHERE canonical_id=? ORDER BY member_id",
    )
    .bind(move_root)
    .fetch_all(&mut *db)
    .await?;
    for link in links {
        let editions: Vec<(String, String)> = sqlx::query_as(
            "SELECT first_provider_id,second_provider_id FROM artist_identity_release_equivalences
             WHERE member_id=?",
        )
        .bind(&link.member_id)
        .fetch_all(&mut *db)
        .await?;
        sqlx::query("DELETE FROM artist_identity_members WHERE member_id=?")
            .bind(&link.member_id)
            .execute(&mut *db)
            .await?;
        let version = link.decision_version.saturating_add(1);
        write_member(
            db,
            &link.member_id,
            &root,
            version,
            &link.evidence,
            link.confirmed_at,
        )
        .await?;
        save_editions(db, &link.member_id, &editions).await?;
        audit_link(db, &link.member_id, &root, version, detail, now).await?;
    }
    write_member(db, move_root, &root, 1, detail, now).await?;
    audit_link(db, move_root, &root, 1, detail, now).await?;
    sqlx::query(
        "UPDATE sync_state SET epoch=lower(hex(randomblob(16))) WHERE singleton=1 AND EXISTS(
          SELECT 1 FROM followed_artists f LEFT JOIN artist_identity_members m ON m.member_id=f.entity_id
          WHERE coalesce(m.canonical_id, f.entity_id)=?
        )",
    ).bind(&root).execute(db).await?;
    Ok(true)
}

async fn member_ids(db: &mut SqliteConnection, root: &str) -> Result<Vec<String>, AuthFailure> {
    Ok(sqlx::query_scalar(
        "SELECT ?1 UNION SELECT member_id FROM artist_identity_members WHERE canonical_id=?1",
    )
    .bind(root)
    .fetch_all(db)
    .await?)
}

async fn write_member(
    db: &mut SqliteConnection,
    member: &str,
    root: &str,
    version: i64,
    evidence: &str,
    time: i64,
) -> Result<(), AuthFailure> {
    sqlx::query("INSERT INTO artist_identity_members VALUES(?,?,?,?,?)")
        .bind(member)
        .bind(root)
        .bind(version)
        .bind(evidence)
        .bind(time)
        .execute(db)
        .await?;
    Ok(())
}

async fn audit_link(
    db: &mut SqliteConnection,
    member: &str,
    root: &str,
    version: i64,
    evidence: &str,
    time: i64,
) -> Result<(), AuthFailure> {
    sqlx::query(
        "INSERT INTO artist_identity_audit(member_id,canonical_id,decision_version,evidence,changed_at,action)
         VALUES(?,?,?,?,?,'confirm')",
    ).bind(member).bind(root).bind(version).bind(evidence).bind(time).execute(db).await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(id: &str, name: &str) -> DiscoveryArtist {
        DiscoveryArtist {
            id: id.into(),
            name: name.into(),
            artwork: None,
            release_count: None,
        }
    }

    #[tokio::test]
    async fn verified_rename_merges_two_groups_preserving_old_routes_and_edition_evidence() {
        let temp = tempfile::tempdir().unwrap();
        let database = crate::open_database(&temp.path().join("rename.sqlite"))
            .await
            .unwrap();
        let mut db = database.begin_with("BEGIN IMMEDIATE").await.unwrap();
        let mono = fixture("mc-b-10", "Old Name");
        let old = fixture("11", "Old Name");
        let new = fixture("12", "New Name");
        let netease = fixture("ne-b-20", "New Name");
        let saved = artist_identity::import(&mut db, old.clone()).await.unwrap();
        confirm(
            &mut db,
            old.clone(),
            mono.clone(),
            Evidence::MultipleReleases,
            &[],
        )
        .await
        .unwrap();
        let editions = [("401".into(), "ne-a-21".into())];
        confirm(
            &mut db,
            new.clone(),
            netease.clone(),
            Evidence::MultipleReleases,
            &editions,
        )
        .await
        .unwrap();
        let pairs = [
            ("mc-t-1001".into(), "501".into()),
            ("mc-t-1002".into(), "502".into()),
        ];
        // Presence of a candidate pair cannot stand in for a confirmed group.
        super::recording_pairs::observe(&mut db, &mono.id, &new.id, &pairs)
            .await
            .unwrap();
        assert!(super::recording_pairs::read(&mut db, &["501"])
            .await
            .unwrap()
            .is_empty());
        let repeated = vec!["GBUM72000001".into(), "GBUM72000001".into()];
        assert!(
            !confirm_deezer_rename(&mut db, mono.clone(), new.clone(), &repeated)
                .await
                .unwrap()
        );
        let verified = vec!["GBUM72000001".into(), "GBUM72000002".into()];
        assert!(
            confirm_deezer_rename(&mut db, mono.clone(), new.clone(), &verified)
                .await
                .unwrap()
        );
        let aliases = super::recording_pairs::read(&mut db, &["501", "mc-t-1002", "599"])
            .await
            .unwrap();
        assert_eq!(aliases.get("mc-t-1001").map(String::as_str), Some("501"));
        assert_eq!(aliases.get("mc-t-1002").map(String::as_str), Some("502"));
        assert_eq!(aliases.len(), 2);
        let roots = resolve_keys(&mut db, &[&old.id, &mono.id, &new.id, &netease.id])
            .await
            .unwrap();
        let canonical = roots.get(&old.id).unwrap();
        assert_eq!(roots.len(), 4);
        assert!(roots.values().all(|root| root == canonical));
        assert_eq!(
            super::canonical(&mut db, &saved.id)
                .await
                .unwrap()
                .as_ref()
                .unwrap_or(&saved.id),
            canonical
        );
        let n: i64 = sqlx::query_scalar("SELECT count(*) FROM artist_identity_release_equivalences WHERE first_provider_id='401'")
            .fetch_one(&mut *db).await.unwrap();
        assert_eq!(n, 1);
    }
}
