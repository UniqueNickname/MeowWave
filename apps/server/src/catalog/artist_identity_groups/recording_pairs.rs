//! Presentation and download reuse for the exact track pairs used as rename proof.
use super::*;

#[derive(sqlx::FromRow)]
struct Pair {
    monochrome_track: String,
    deezer_track: String,
    monochrome_artist: String,
    deezer_artist: String,
}

pub(crate) async fn observe(
    db: &mut SqliteConnection,
    mono_artist: &str,
    deezer_artist: &str,
    pairs: &[(String, String)],
) -> Result<(), AuthFailure> {
    if artist_source(mono_artist) != Some(SourceId::Monochrome)
        || artist_source(deezer_artist) != Some(SourceId::Deezer)
        || pairs.len() > 2
    {
        return Ok(());
    }
    for (mono, deezer) in pairs {
        if Entity::Track.monochrome_number(mono).is_none()
            || !Entity::Track.valid(deezer)
            || Entity::Track.scoped(deezer).is_some()
        {
            continue;
        }
        sqlx::query("INSERT INTO rename_recording_pairs VALUES (?,?,?,?) ON CONFLICT DO NOTHING")
            .bind(mono)
            .bind(deezer)
            .bind(mono_artist)
            .bind(deezer_artist)
            .execute(&mut *db)
            .await?;
    }
    Ok(())
}

pub(crate) async fn unobserved_rename(
    db: &mut SqliteConnection,
    root: &str,
) -> Result<Option<(DiscoveryArtist, String)>, AuthFailure> {
    let row: Option<(String, String, String)> = sqlx::query_as(
        "SELECT m.discovery_id, a.name, d.discovery_id FROM artist_identity_audit audit
         JOIN canonical_discovery_artist_identities m
           ON m.discovery_id=json_extract(audit.evidence,'$.monochrome') AND m.artist_id=?1
         JOIN canonical_discovery_artist_identities d
           ON d.discovery_id=json_extract(audit.evidence,'$.deezer') AND d.artist_id=?1
         JOIN artists a ON a.id=m.member_id
         WHERE audit.action='confirm'
           AND json_extract(audit.evidence,'$.method')='verified_provider_rename_recordings'
           AND NOT EXISTS (SELECT 1 FROM rename_recording_pairs p
                            WHERE p.monochrome_artist=m.discovery_id AND p.deezer_artist=d.discovery_id)
         ORDER BY audit.id DESC LIMIT 1",
    )
    .bind(root)
    .fetch_optional(&mut *db)
    .await?;
    let Some((id, name, deezer)) = row else {
        return Ok(None);
    };
    if rejected_pair(db, &id, &deezer).await? {
        return Ok(None);
    }
    Ok(Some((
        DiscoveryArtist {
            id,
            name,
            artwork: None,
            release_count: None,
        },
        deezer,
    )))
}

pub(crate) async fn read(
    db: &mut SqliteConnection,
    track_ids: &[&str],
) -> Result<BTreeMap<String, String>, AuthFailure> {
    if track_ids.is_empty() {
        return Ok(BTreeMap::new());
    }
    let rows: Vec<Pair> = sqlx::query_as(
        "SELECT DISTINCT p.* FROM rename_recording_pairs p
         WHERE p.monochrome_track IN (SELECT value FROM json_each(?1))
            OR p.deezer_track IN (SELECT value FROM json_each(?1))",
    )
    .bind(serde_json::json!(track_ids).to_string())
    .fetch_all(&mut *db)
    .await?;
    let mut aliases = BTreeMap::new();
    for p in rows {
        let roots = resolve_keys(db, &[&p.monochrome_artist, &p.deezer_artist]).await?;
        if roots
            .get(&p.monochrome_artist)
            .zip(roots.get(&p.deezer_artist))
            .is_none_or(|(a, b)| a != b)
            || rejected_pair(db, &p.monochrome_artist, &p.deezer_artist).await?
        {
            continue;
        }
        aliases.insert(p.monochrome_track, p.deezer_track);
    }
    Ok(aliases)
}
