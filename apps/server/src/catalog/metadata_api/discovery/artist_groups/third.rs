use super::*;

pub(super) async fn extend(
    catalog: &Catalog,
    new: &DiscoveryArtist,
    similar: &DiscoveryArtist,
) -> Result<(), AuthFailure> {
    let (root, members) = {
        let mut db = catalog.database.acquire().await?;
        let Some(root) = groups::resolve_keys(&mut db, &[&similar.id])
            .await?
            .remove(&similar.id)
        else {
            return Ok(());
        };
        let members = groups::keys_for(&mut db, &root).await?;
        if members.len() != 2 {
            return Ok(());
        }
        if let Some(existing) = groups::resolve_keys(&mut db, &[&new.id])
            .await?
            .remove(&new.id)
        {
            if existing == root || groups::keys_for(&mut db, &existing).await?.len() != 1 {
                return Ok(());
            }
        }
        (root, members)
    };
    let _flight = catalog
        .artist_evidence_flight
        .enter(&format!("third/{root}/{}", new.id))
        .await
        .map_err(|_| AuthFailure::Unavailable)?;
    let mut evidence = Vec::new();
    for key in &members {
        let member = {
            let mut db = catalog.database.acquire().await?;
            let profile = crate::catalog::artist_identity::by_discovery(&mut db, key)
                .await?
                .ok_or(AuthFailure::ArtistNotFound)?;
            DiscoveryArtist {
                id: key.clone(),
                name: profile.name,
                artwork: None,
                release_count: None,
            }
        };
        let Some(proof) = proof::compare(catalog, &member, new).await else {
            return Ok(());
        };
        evidence.push(proof);
    }
    let mut tx = catalog.database.begin_with("BEGIN IMMEDIATE").await?;
    let policy = crate::source_policy::in_transaction(&mut tx).await?;
    if [SourceId::Deezer, SourceId::Monochrome, SourceId::Netease]
        .into_iter()
        .all(|provider| policy.allows(SourceOperation::Metadata, provider))
    {
        let Some((first, second)) = evidence.first().zip(evidence.get(1)) else {
            return Ok(());
        };
        groups::extend_group(
            &mut tx,
            &root,
            &members,
            new.clone(),
            [
                (&members[0], first.method, &first.editions),
                (&members[1], second.method, &second.editions),
            ],
        )
        .await?;
    }
    tx.commit().await?;
    Ok(())
}
