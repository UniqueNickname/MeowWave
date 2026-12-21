//! Explicit exact-code matching for a renamed artist with a new provider ID.
use super::*;
use crate::metadata::deezer::DiscoveryTrack;
use recording_evidence::{exact_pair, Recording};

#[derive(Default)]
struct Votes {
    records: BTreeMap<String, (String, String, String)>,
    credited_primary: bool,
}

fn relocated_credit(
    owner: &DiscoveryArtist,
    observed: DiscoveryTrack,
    peer: DiscoveryTrack,
    code: &str,
) -> Option<(DiscoveryArtist, String, bool)> {
    if observed
        .explicit
        .zip(peer.explicit)
        .is_some_and(|(a, b)| a != b)
    {
        return None;
    }
    let mono = Recording {
        track: observed,
        isrc: Some(code.into()),
    };
    let deezer = Recording {
        track: peer,
        isrc: Some(code.into()),
    };
    let candidates: BTreeMap<_, _> = std::iter::once(&deezer.track.artist)
        .chain(deezer.track.contributors.iter().flatten())
        .filter(|candidate| {
            groups::artist_source(&candidate.id) == Some(SourceId::Deezer)
                && candidate_key(&candidate.name) != candidate_key(&owner.name)
                && exact_pair(candidate, owner, &deezer, &mono)
        })
        .map(|credit| (&credit.id, credit))
        .collect();
    if candidates.len() != 1 {
        return None;
    }
    let candidate = *candidates.values().next()?;
    let primary = deezer.track.artist.id == candidate.id && mono.track.artist.id == owner.id;
    Some((
        candidate.clone(),
        artist_evidence::version_label(&mono.track.title),
        primary,
    ))
}

struct RenameRecordings {
    alias: DiscoveryArtist,
    codes: Vec<String>,
    pairs: Vec<(String, String)>,
}

async fn evidence_for(catalog: &Catalog, anchor: &DiscoveryArtist) -> Option<RenameRecordings> {
    let (mono, deezer) = catalog
        .monochrome
        .as_ref()
        .zip(catalog.discovery.as_ref())?;
    // Avoid repeating the additional public lookups on nearby searches.
    if !mono.reserve_rename_probe(&anchor.id).await {
        return None;
    }
    let Ok(Ok(records)) = tokio::time::timeout(
        Duration::from_secs(3),
        mono.credited_codes(anchor, None, false),
    )
    .await
    else {
        return None;
    };
    let scan = async {
        let mut evidence = BTreeMap::<String, (DiscoveryArtist, Votes)>::new();
        let mut seen_codes = HashSet::new();
        for (record, code) in records {
            if seen_codes.len() >= 4 {
                break;
            }
            if !seen_codes.insert(code.clone()) {
                continue;
            }
            let Ok(peer) = deezer.recording_by_isrc(&code).await else {
                continue;
            };
            let pair = (code.clone(), record.id.clone(), peer.id.clone());
            let Some((artist, title, primary)) = relocated_credit(anchor, record, peer, &code)
            else {
                continue;
            };
            let (_, votes) = evidence
                .entry(artist.id.clone())
                .or_insert((artist, Votes::default()));
            votes.records.entry(title).or_insert(pair);
            votes.credited_primary |= primary;
        }
        evidence
    };
    let Ok(mut evidence) = tokio::time::timeout(Duration::from_secs(4), scan).await else {
        return None;
    };
    if evidence.len() != 1 {
        return None;
    }
    let (_, (alias, votes)) = evidence.pop_first()?;
    if !votes.credited_primary || votes.records.len() < 2 {
        return None;
    }
    let evidence: Vec<_> = votes.records.into_values().take(2).collect();
    let codes: Vec<_> = evidence.iter().map(|(code, _, _)| code.clone()).collect();
    let pairs: Vec<_> = evidence
        .into_iter()
        .map(|(_, mono, deezer)| (mono, deezer))
        .collect();
    Some(RenameRecordings {
        alias,
        codes,
        pairs,
    })
}

// Older software stored the artist confirmation but not its exact recording
// IDs. Repair that observation on a normal grouped artist read without
// changing either artist group or overwriting independent recordings.
pub(super) async fn backfill(catalog: &Catalog, root: &str) -> Result<(), AuthFailure> {
    let candidate = {
        let mut db = catalog.database.acquire().await?;
        groups::recording_pairs::unobserved_rename(&mut db, root).await?
    };
    let Some((anchor, expected)) = candidate else {
        return Ok(());
    };
    let Some(policy) = crate::source_policy::server_rules(&catalog.database).await else {
        return Ok(());
    };
    if !policy.allows(SourceOperation::Metadata, SourceId::Monochrome)
        || !policy.allows(SourceOperation::Metadata, SourceId::Deezer)
    {
        return Ok(());
    }
    let Some(proof) = evidence_for(catalog, &anchor)
        .await
        .filter(|proof| proof.alias.id == expected)
    else {
        return Ok(());
    };
    let mut tx = catalog.database.begin_with("BEGIN IMMEDIATE").await?;
    let policy = crate::source_policy::in_transaction(&mut tx).await?;
    if policy.allows(SourceOperation::Metadata, SourceId::Monochrome)
        && policy.allows(SourceOperation::Metadata, SourceId::Deezer)
        && groups::recording_pairs::unobserved_rename(&mut tx, root)
            .await?
            .is_some_and(|(current, deezer)| current.id == anchor.id && deezer == expected)
    {
        groups::recording_pairs::observe(&mut tx, &anchor.id, &expected, &proof.pairs).await?;
    }
    tx.commit().await?;
    Ok(())
}

pub(super) async fn reconcile(
    catalog: &Catalog,
    result: &DiscoveryResult,
    enabled: &[SourceId],
    query: Option<&str>,
) -> Result<(), AuthFailure> {
    if ![SourceId::Deezer, SourceId::Monochrome]
        .into_iter()
        .all(|source| enabled.contains(&source))
    {
        return Ok(());
    }
    let Some(query) = query else { return Ok(()) };
    let key = candidate_key(query);
    let mut matches = result.artists.iter().filter(|artist| {
        candidate_key(&artist.name) == key
            && groups::artist_source(&artist.id) == Some(SourceId::Monochrome)
    });
    let Some(anchor) = matches.next() else {
        return Ok(());
    };
    if matches.next().is_some() {
        return Ok(());
    }
    let Some(RenameRecordings {
        alias,
        codes,
        pairs,
    }) = evidence_for(catalog, anchor).await
    else {
        return Ok(());
    };
    let alias_id = alias.id.clone();
    let mut tx = catalog.database.begin_with("BEGIN IMMEDIATE").await?;
    let policy = crate::source_policy::in_transaction(&mut tx).await?;
    if !policy.allows(SourceOperation::Metadata, SourceId::Deezer)
        || !policy.allows(SourceOperation::Metadata, SourceId::Monochrome)
        || !groups::confirm_deezer_rename(&mut tx, anchor.clone(), alias, &codes).await?
    {
        return Ok(());
    }
    groups::recording_pairs::observe(&mut tx, &anchor.id, &alias_id, &pairs).await?;
    tx.commit().await?;
    let already = {
        let mut db = catalog.database.acquire().await?;
        groups::resolve_keys(&mut db, &[&anchor.id]).await?
    };
    let Some(root) = already.get(&anchor.id) else {
        return Ok(());
    };
    let profiles: Vec<_> = result
        .artists
        .iter()
        .filter(|artist| candidate_key(&artist.name) == key)
        .collect();
    let cohort = Cohort { key, profiles };
    let cache =
        proof::RequestCache::for_cohort(&cohort, &result.artist_lookup_aliases, &result.tracks);
    let mut connections = Vec::new();
    for source in [SourceId::Deezer, SourceId::Netease] {
        if !enabled.contains(&source) {
            continue;
        }
        let mut candidates = cohort.profiles.iter().copied().filter(|artist| {
            groups::artist_source(&artist.id) == Some(source) && artist.id != alias_id
        });
        let Some(legacy) = candidates.next() else {
            continue;
        };
        if candidates.next().is_none() {
            connections.push((source, legacy));
        }
    }
    let comparisons = async {
        let mut verified_deezer = None;
        for (source, legacy) in connections {
            let known = {
                let mut db = catalog.database.acquire().await?;
                groups::resolve_keys(&mut db, &[&anchor.id, &legacy.id]).await?
            };
            if known.get(&legacy.id) == known.get(&anchor.id) || known.get(&legacy.id) == Some(root)
            {
                if source == SourceId::Deezer {
                    verified_deezer = Some(legacy);
                }
                continue;
            }
            let mut witness = verified_deezer.unwrap_or(anchor);
            let proof = match Box::pin(cache.compare(catalog, witness, legacy)).await {
                Ok(Some(proof)) => proof,
                _ if witness.id != anchor.id => {
                    witness = anchor;
                    let Ok(Some(proof)) = Box::pin(cache.compare(catalog, anchor, legacy)).await
                    else {
                        continue;
                    };
                    proof
                }
                _ => continue,
            };
            let mut tx = catalog.database.begin_with("BEGIN IMMEDIATE").await?;
            let policy = crate::source_policy::in_transaction(&mut tx).await?;
            let witness_enabled = groups::artist_source(&witness.id)
                .is_some_and(|source| policy.allows(SourceOperation::Metadata, source));
            if policy.allows(SourceOperation::Metadata, source)
                && witness_enabled
                && groups::retain_renamed_legacy_profile(
                    &mut tx,
                    witness.clone(),
                    legacy.clone(),
                    proof.method,
                )
                .await?
            {
                tx.commit().await?;
                if source == SourceId::Deezer {
                    verified_deezer = Some(legacy);
                }
            }
        }
        Ok::<(), AuthFailure>(())
    };
    // The confirmed rename itself is already committed. A temporary outage
    // during optional legacy reconciliation must not undo that decision.
    if let Ok(result) = tokio::time::timeout(Duration::from_secs(8), Box::pin(comparisons)).await {
        result?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn artist(id: &str, name: &str) -> DiscoveryArtist {
        DiscoveryArtist {
            id: id.into(),
            name: name.into(),
            artwork: None,
            release_count: None,
        }
    }

    fn track(primary: DiscoveryArtist, other: DiscoveryArtist) -> DiscoveryTrack {
        DiscoveryTrack {
            id: "77".into(),
            title: "Test Track".into(),
            artist: primary,
            contributors: Some(vec![other]),
            album: None,
            duration_ms: 172_000,
            explicit: None,
            search_aliases: None,
        }
    }

    #[test]
    fn exact_code_can_find_a_different_name_only_with_the_same_role_and_coauthors() {
        let old = artist("mc-b-11", "Old Name");
        let new = artist("22", "New Name");
        let mono_guest = artist("mc-b-31", "Guest");
        let deezer_guest = artist("32", "Guest");
        let mono = track(old.clone(), mono_guest);
        let deezer = track(new.clone(), deezer_guest.clone());
        let matched = relocated_credit(&old, mono.clone(), deezer, "GBUM72000001").unwrap();
        assert_eq!(matched.0.id, new.id);
        assert!(matched.2);
        assert!(relocated_credit(
            &old,
            mono.clone(),
            track(deezer_guest, new.clone()),
            "GBUM72000001"
        )
        .is_none());
        assert!(relocated_credit(
            &old,
            mono,
            track(new, artist("33", "Wrong Guest")),
            "GBUM72000001"
        )
        .is_none());
    }

    #[tokio::test]
    async fn grouped_read_backfills_recording_pairs_for_an_existing_rename() {
        use axum::{extract::Path, routing::get, Json, Router};
        use chacha20poly1305::{KeyInit, XChaCha20Poly1305};
        use serde_json::json;

        let fixture = Router::new()
            .route(
                "/artists/11",
                get(|| async {
                    let tracks = [
                        ("1001", "First Song", "GBUM72000001"),
                        ("1002", "Second Song", "GBUM72000002"),
                    ]
                    .map(|(id, title, code)| {
                        json!({"trackId":id,"title":title,"duration":172_001,
                        "isrc":code,"artists":[{"artistId":"11","name":"Old Name"}]})
                    });
                    Json(json!({"artistId":"11","name":"Old Name","topTracks":tracks}))
                }),
            )
            .route(
                "/track/{id}",
                get(|Path(id): Path<String>| async move {
                    let (track, title, code) = if id == "isrc:GBUM72000001" {
                        (501, "First Song", "GBUM72000001")
                    } else {
                        (502, "Second Song", "GBUM72000002")
                    };
                    let primary = json!({"id":22,"name":"New Name"});
                    Json(json!({"id":track,"title":title,"duration":172,
                    "isrc":code,"artist":primary,"contributors":[primary]}))
                }),
            );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let task = tokio::spawn(async move { axum::serve(listener, fixture).await.unwrap() });
        let tmp = tempfile::tempdir().unwrap();
        let database = crate::open_database(&tmp.path().join("existing-rename.sqlite"))
            .await
            .unwrap();
        let (router, mut catalog) =
            crate::catalog::router(database.clone(), XChaCha20Poly1305::new(&[8; 32].into()));
        drop(router);
        let mutable = std::sync::Arc::get_mut(&mut catalog).unwrap();
        mutable.monochrome = Some(crate::metadata::monochrome::Monochrome::for_local_test(
            database.clone(),
            address,
        ));
        mutable.discovery = Some(crate::metadata::deezer::Deezer::for_local_test(address));

        let old = artist("mc-b-11", "Old Name");
        let new = artist("22", "New Name");
        let mut db = database.begin_with("BEGIN IMMEDIATE").await.unwrap();
        assert!(groups::confirm_deezer_rename(
            &mut db,
            old.clone(),
            new.clone(),
            &["GBUM72000001".into(), "GBUM72000002".into()]
        )
        .await
        .unwrap());
        let roots = groups::resolve_keys(&mut db, &[&old.id, &new.id])
            .await
            .unwrap();
        assert!(groups::recording_pairs::read(&mut db, &["501"])
            .await
            .unwrap()
            .is_empty());
        db.commit().await.unwrap();

        let mut track = track(new, artist("32", "Guest"));
        track.id = "501".into();
        let mut result = DiscoveryResult {
            artists: vec![artist(&roots[&old.id], "Canonical Artist")],
            tracks: vec![track],
            ..Default::default()
        };
        super::super::attach_credit_routes(&catalog, &mut result)
            .await
            .unwrap();
        assert_eq!(
            result
                .verified_recording_aliases
                .get("mc-t-1001")
                .map(String::as_str),
            Some("501")
        );
        assert_eq!(result.verified_recording_aliases.len(), 1);
        // A further read need not fetch the providers again.
        task.abort();
        super::super::attach_credit_routes(&catalog, &mut result)
            .await
            .unwrap();
        assert_eq!(result.verified_recording_aliases.len(), 1);
    }
}
