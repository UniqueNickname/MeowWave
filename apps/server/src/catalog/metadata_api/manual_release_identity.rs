//! Explicit, reversible local-admin decisions about an existing artist discography.
use axum::extract::rejection::JsonRejection;
use meowwave_native_music::provider_registry::central::{SourceId, SourceOperation};
use serde::Serialize;
use serde_json::json;
use sha2::{Digest, Sha256};

use super::{release_decisions as store, *};
use crate::{
    auth::{idempotency_key, now_ms, require_admin},
    catalog::artist_evidence::{self, manual::diagnostics::MergeBlocker},
    metadata::deezer::DiscoveryAlbum,
    operations::{audit, respond},
};

const CONFIRM: &str = "confirm_artist_release_equivalence";
const REVOKE: &str = "revoke_artist_release_equivalence";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Candidate {
    release_ids: [String; 2],
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Confirm {
    release_ids: [String; 2],
    retained_title_release_id: String,
    expected_revision: i64,
    preview_fingerprint: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Revoke {
    release_ids: [String; 2],
    expected_revision: i64,
}

#[derive(Serialize)]
struct TitleOption<'a> {
    release_id: &'a str,
    title: &'a str,
    release_type: Option<&'a str>,
    release_date: Option<&'a str>,
    artwork: Option<&'a str>,
    provider: &'static str,
}

fn option(album: &DiscoveryAlbum) -> TitleOption<'_> {
    TitleOption {
        release_id: &album.id,
        title: &album.title,
        release_type: album.release_type.as_deref(),
        release_date: album.release_date.as_deref(),
        artwork: album.artwork.as_deref(),
        provider: match store::album_source(&album.id) {
            Some(SourceId::Deezer) => "deezer",
            Some(SourceId::Monochrome) => "monochrome",
            Some(SourceId::Netease) => "netease",
            Some(SourceId::Bandcamp) => "bandcamp",
            _ => "",
        },
    }
}

struct ExactPair {
    input: store::PairInput,
    albums: [DiscoveryAlbum; 2],
    fingerprint: String,
    blocker: Option<MergeBlocker>,
}

async fn observed(catalog: &Catalog, id: &str) -> Result<DiscoveryAlbum, AuthFailure> {
    let source = store::album_source(id).ok_or(AuthFailure::Validation)?;
    if !crate::source_policy::allows_new(&catalog.database, SourceOperation::Metadata, source).await
    {
        return Err(AuthFailure::Forbidden);
    }
    let mut album = if source == SourceId::Deezer {
        catalog
            .discovery
            .as_ref()
            .ok_or(AuthFailure::Unavailable)?
            .album_identity(id)
            .await
            .map_err(failure)?
    } else {
        discovery::scoped_page(catalog, Scope::Release, id)
            .await
            .map_err(failure)?
            .albums
            .into_iter()
            .find(|album| album.id == id)
            .ok_or(AuthFailure::ReleaseNotFound)?
    };
    if album.id != id
        || album.title.trim().is_empty()
        || album.title.len() > 1024
        || album.title.chars().any(char::is_control)
    {
        return Err(AuthFailure::ReleaseNotFound);
    }
    let art = match source {
        SourceId::Deezer => crate::metadata::source::DEEZER_ARTWORK,
        SourceId::Monochrome => crate::metadata::source::MONOCHROME_ARTWORK,
        SourceId::Netease => crate::metadata::source::NETEASE_ARTWORK,
        SourceId::Bandcamp => crate::metadata::source::BANDCAMP_ARTWORK,
        _ => return Err(AuthFailure::Forbidden),
    };
    if !art.permitted(&catalog.database).await {
        album.artwork = None;
    }
    Ok(album)
}

async fn observe_pair(
    catalog: &Catalog,
    root: &str,
    ids: [String; 2],
) -> Result<ExactPair, AuthFailure> {
    let (a, b) = tokio::try_join!(observed(catalog, &ids[0]), observed(catalog, &ids[1]))?;
    let keys = [
        a.artist
            .as_ref()
            .ok_or(AuthFailure::ReleaseNotFound)?
            .id
            .clone(),
        b.artist
            .as_ref()
            .ok_or(AuthFailure::ReleaseNotFound)?
            .id
            .clone(),
    ];
    let input = store::PairInput {
        releases: ids,
        keys,
    };
    let mut tx = catalog.database.begin().await?;
    store::authorized_pair(&mut tx, root, &input).await?;
    tx.commit().await?;
    let (x, y) = tokio::join!(
        discovery::exact_edition(catalog, &a),
        discovery::exact_edition(catalog, &b)
    );
    let (Some(mut x), Some(mut y)) = (x, y) else {
        manual_debug("complete-tracklist-unavailable");
        return Err(AuthFailure::Unavailable);
    };
    if x.tracks.is_empty() || y.tracks.is_empty() {
        manual_debug("complete-tracklist-unavailable");
        return Err(AuthFailure::Unavailable);
    }
    let mut blocker = None;
    if !artist_evidence::manual::manually_compatible_editions(&x, &y) {
        let corroborated = if store::album_source(&a.id) == Some(SourceId::Deezer) {
            corroborate_deezer(catalog, &a, &mut x, &y).await
        } else if store::album_source(&b.id) == Some(SourceId::Deezer) {
            corroborate_deezer(catalog, &b, &mut y, &x).await
        } else {
            false
        };
        if !corroborated {
            manual_debug("incompatible-or-uncorroborated-edition");
            blocker = Some(MergeBlocker::compared_editions(&x, &y));
        }
    }
    let facts = serde_json::to_vec(&(root, &input.releases, &input.keys, &a.title, &b.title, x, y))
        .map_err(|_| AuthFailure::Unavailable)?;
    let mut digest = Sha256::new();
    if blocker.is_some() {
        // A diagnostic-only preview can never provide a confirmation token
        // even if a later provider response succeeds with the same facts.
        digest.update(b"release-merge-blocked\0");
    }
    digest.update(facts);
    let fingerprint = digest
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    Ok(ExactPair {
        input,
        albums: [a, b],
        fingerprint,
        blocker,
    })
}

fn manual_debug(result: &str) {
    if crate::metadata::debug_enabled() {
        eprintln!("Artist release decision: {result}");
    }
}

async fn corroborate_deezer(
    catalog: &Catalog,
    card: &DiscoveryAlbum,
    edition: &mut artist_evidence::Release,
    peer: &artist_evidence::Release,
) -> bool {
    use artist_evidence::manual::{corroborated_deezer_durations, deezer_duration_outliers};
    if let (Some(api), Some(artist), Some(indices)) = (
        catalog.discovery.as_ref(),
        card.artist.as_ref(),
        deezer_duration_outliers(edition, peer),
    ) {
        if api
            .corroborate_release_duration(&card.id, artist, edition, peer, &indices)
            .await
            .is_ok()
            && corroborated_deezer_durations(edition, peer)
        {
            manual_debug("exact-recording-code-corroborated-duration");
            return true;
        }
    }
    false
}

async fn preflight(
    db: &mut sqlx::SqliteConnection,
    root: &str,
    ids: &[String; 2],
) -> Result<(), AuthFailure> {
    let rows = store::decisions(db, root).await?;
    store::check_edge(
        ids,
        &store::edges(&store::legacy(db, root).await?, &rows),
        &rows,
        true,
    )?;
    let needs_slot = usize::from(!rows.iter().any(|row| row.same_pair(ids)));
    store::room(db, root, needs_slot).await
}

pub(super) async fn preview(
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    State(catalog): State<Arc<Catalog>>,
    headers: HeaderMap,
    path: Result<Path<Uuid>, PathRejection>,
    input: Result<Json<Candidate>, JsonRejection>,
) -> Result<Response, AuthFailure> {
    local_peer(peer)?;
    let Path(id) = path.map_err(|_| AuthFailure::Validation)?;
    let Json(input) = input.map_err(|_| AuthFailure::Validation)?;
    let ids = store::pair(input.release_ids)?;
    let root = id.to_string();
    let mut tx = catalog.database.begin().await?;
    require_admin(&mut *tx, &headers).await?;
    preflight(&mut tx, &root, &ids).await?;
    let revision = store::revision(&mut tx, &root).await?;
    tx.commit().await?;
    let pair = observe_pair(&catalog, &root, ids).await?;
    let mut payload = json!({
        "release_ids": pair.input.releases,
        "revision": revision,
        "preview_fingerprint": pair.fingerprint,
        "options": [option(&pair.albums[0]), option(&pair.albums[1])]
    });
    if let Some(blocker) = pair.blocker {
        payload["merge_blocker"] =
            serde_json::to_value(blocker).map_err(|_| AuthFailure::Unavailable)?;
    }
    Ok(respond(axum::http::StatusCode::OK, Some(payload)))
}

fn decision(ids: &[String; 2], chosen: &str, revision: i64) -> Response {
    respond(
        axum::http::StatusCode::OK,
        Some(json!({
            "release_ids":ids,"retained_title_release_id":chosen,"revision":revision
        })),
    )
}

fn audit_target(root: &str, ids: &[String; 2], chosen: &str) -> String {
    format!("{root}/{}/{}/{chosen}", ids[0], ids[1])
}

async fn replay(
    db: &mut sqlx::SqliteConnection,
    actor: &str,
    request: &str,
    action: &str,
    target: &str,
) -> Result<bool, AuthFailure> {
    let previous: Option<String> = sqlx::query_scalar(
        "SELECT target_id FROM audit_log WHERE actor_id=? AND request_id=? AND action=?",
    )
    .bind(actor)
    .bind(request)
    .bind(action)
    .fetch_optional(db)
    .await?;
    match previous {
        Some(previous) if previous == target => Ok(true),
        Some(_) => Err(AuthFailure::SyncConflict),
        None => Ok(false),
    }
}

pub(super) async fn confirm(
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    State(catalog): State<Arc<Catalog>>,
    headers: HeaderMap,
    path: Result<Path<Uuid>, PathRejection>,
    input: Result<Json<Confirm>, JsonRejection>,
) -> Result<Response, AuthFailure> {
    local_peer(peer)?;
    let Path(id) = path.map_err(|_| AuthFailure::Validation)?;
    let Json(input) = input.map_err(|_| AuthFailure::Validation)?;
    let ids = store::pair(input.release_ids)?;
    let chosen = &input.retained_title_release_id;
    if !ids.contains(chosen)
        || !(0..i64::MAX).contains(&input.expected_revision)
        || input.preview_fingerprint.len() != 64
        || !input
            .preview_fingerprint
            .bytes()
            .all(|b| b.is_ascii_hexdigit())
    {
        return Err(AuthFailure::Validation);
    }
    let request = idempotency_key(&headers)
        .ok_or(AuthFailure::Validation)?
        .to_string();
    let root = id.to_string();
    let target = audit_target(&root, &ids, chosen);
    let mut tx = catalog.database.begin().await?;
    let (actor, _) = require_admin(&mut *tx, &headers).await?;
    if replay(&mut tx, &actor, &request, CONFIRM, &target).await? {
        let row = store::decisions(&mut tx, &root)
            .await?
            .into_iter()
            .find(|r| r.same_pair(&ids) && r.active && r.revision == input.expected_revision + 1)
            .ok_or(AuthFailure::SyncConflict)?;
        return Ok(decision(&ids, chosen, row.revision));
    }
    if store::revision(&mut tx, &root).await? != input.expected_revision {
        return Err(AuthFailure::SyncConflict);
    }
    preflight(&mut tx, &root, &ids).await?;
    tx.commit().await?;
    let pair = observe_pair(&catalog, &root, ids).await?;
    if pair.blocker.is_some() {
        return Err(AuthFailure::Conflict);
    }
    if pair.fingerprint != input.preview_fingerprint {
        return Err(AuthFailure::SyncConflict);
    }
    let ids = &pair.input.releases;
    let title = &pair.albums[usize::from(&ids[1] == chosen)].title;
    let mut tx = catalog.database.begin_with("BEGIN IMMEDIATE").await?;
    let (actor, _) = require_admin(&mut *tx, &headers).await?;
    store::authorized_pair(&mut tx, &root, &pair.input).await?;
    let revision = store::revision(&mut tx, &root).await?;
    if replay(&mut tx, &actor, &request, CONFIRM, &target).await?
        && revision == input.expected_revision + 1
    {
        return Ok(decision(ids, chosen, revision));
    }
    if revision != input.expected_revision {
        return Err(AuthFailure::SyncConflict);
    }
    preflight(&mut tx, &root, ids).await?;
    let next = revision.checked_add(1).ok_or(AuthFailure::Unavailable)?;
    let now = now_ms().ok_or(AuthFailure::Unavailable)?;
    sqlx::query(
        "INSERT INTO artist_release_decisions VALUES(?,?,?,?,?,'admin',1,?,?,?,?)
         ON CONFLICT(artist_id,first_release_id,second_release_id) DO UPDATE SET
           first_artist_key=excluded.first_artist_key,second_artist_key=excluded.second_artist_key,
           provenance='admin',active=1,revision=excluded.revision,
           retained_title_release_id=excluded.retained_title_release_id,
           retained_title=excluded.retained_title,decided_at=excluded.decided_at",
    )
    .bind(&root)
    .bind(&ids[0])
    .bind(&ids[1])
    .bind(&pair.input.keys[0])
    .bind(&pair.input.keys[1])
    .bind(next)
    .bind(chosen)
    .bind(title)
    .bind(now)
    .execute(&mut *tx)
    .await?;
    audit(
        &mut tx,
        &actor,
        CONFIRM,
        "artist_release",
        &target,
        &request,
        now,
    )
    .await?;
    tx.commit().await?;
    Ok(decision(ids, chosen, next))
}

pub(super) async fn revoke(
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    State(catalog): State<Arc<Catalog>>,
    headers: HeaderMap,
    path: Result<Path<Uuid>, PathRejection>,
    input: Result<Json<Revoke>, JsonRejection>,
) -> Result<Response, AuthFailure> {
    local_peer(peer)?;
    let Path(id) = path.map_err(|_| AuthFailure::Validation)?;
    let Json(input) = input.map_err(|_| AuthFailure::Validation)?;
    let ids = store::pair(input.release_ids)?;
    let root = id.to_string();
    let request = idempotency_key(&headers)
        .ok_or(AuthFailure::Validation)?
        .to_string();
    let target = audit_target(&root, &ids, &format!("revoke-{}", input.expected_revision));
    let mut tx = catalog.database.begin_with("BEGIN IMMEDIATE").await?;
    let (actor, _) = require_admin(&mut *tx, &headers).await?;
    let row = store::decisions(&mut tx, &root)
        .await?
        .into_iter()
        .find(|row| row.same_pair(&ids))
        .filter(|row| row.revision > 0)
        .ok_or(AuthFailure::ReleaseNotFound)?;
    let chosen = row
        .retained_title_release_id
        .ok_or(AuthFailure::Unavailable)?;
    if replay(&mut tx, &actor, &request, REVOKE, &target).await? {
        if !row.active && row.revision > input.expected_revision {
            return Ok(decision(&ids, &chosen, row.revision));
        }
        return Err(AuthFailure::SyncConflict);
    }
    // The projection carries the decision's own revision; a later unrelated
    // edit should not make undoing this edge impossible.
    if !row.active || row.revision != input.expected_revision {
        return Err(AuthFailure::SyncConflict);
    }
    let now = now_ms().ok_or(AuthFailure::Unavailable)?;
    let next = store::revision(&mut tx, &root)
        .await?
        .checked_add(1)
        .ok_or(AuthFailure::Unavailable)?;
    sqlx::query(
        "UPDATE artist_release_decisions SET active=0,revision=?,decided_at=?
         WHERE artist_id=? AND first_release_id=? AND second_release_id=?",
    )
    .bind(next)
    .bind(now)
    .bind(&root)
    .bind(&ids[0])
    .bind(&ids[1])
    .execute(&mut *tx)
    .await?;
    audit(
        &mut tx,
        &actor,
        REVOKE,
        "artist_release",
        &target,
        &request,
        now,
    )
    .await?;
    tx.commit().await?;
    Ok(decision(&ids, &chosen, next))
}
