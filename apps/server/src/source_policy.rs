use std::net::SocketAddr;

use axum::{
    extract::{ConnectInfo, State},
    http::HeaderMap,
    response::{IntoResponse, Response},
    routing::get,
    Json, Router,
};
use meowwave_native_music::provider_registry::central::{
    definitions, resolve, validate_rules, SourceDefinition, SourceId, SourceOperation, SourceRule,
    SourceSnapshot, SourceSurface,
};
use sqlx::{SqliteConnection, SqlitePool};

use crate::auth::{local_peer, require_active, AuthFailure};

pub(crate) async fn mirrors(db: &mut SqliteConnection) -> Result<Option<Vec<String>>, AuthFailure> {
    let json: Option<String> =
        sqlx::query_scalar("SELECT hitmos_mirrors FROM central_source_policy WHERE id=1")
            .fetch_one(db)
            .await?;
    json.map(|value| serde_json::from_str(&value).map_err(|_| AuthFailure::Unavailable))
        .transpose()
}

pub(crate) async fn load(
    database: &mut SqliteConnection,
) -> Result<(i64, Vec<SourceRule>), AuthFailure> {
    let (version, json): (i64, String) =
        sqlx::query_as("SELECT version, overrides FROM central_source_policy WHERE id = 1")
            .fetch_one(database)
            .await?;
    let rules = persisted_rules(&json)?;
    Ok((version, rules))
}

fn persisted_rules(json: &str) -> Result<Vec<SourceRule>, AuthFailure> {
    let mut rules =
        serde_json::from_str::<Vec<SourceRule>>(json).map_err(|_| AuthFailure::Unavailable)?;
    // Existing overrides from the experimental build cannot grant retired operations.
    rules.retain(|rule| {
        rule.source != SourceId::Khinsider
            || !matches!(
                rule.operation,
                SourceOperation::Playback | SourceOperation::Download
            )
    });
    validate_rules(&rules, &definitions()).map_err(|_| AuthFailure::Unavailable)?;
    Ok(rules)
}

pub(crate) fn deezer_runtime_enabled() -> bool {
    !cfg!(feature = "offline-fixtures")
}

pub(crate) fn provisioned(
    operation: SourceOperation,
    source: SourceId,
    surface: SourceSurface,
) -> bool {
    match (source, operation, surface) {
        (SourceId::Musicbrainz, SourceOperation::Metadata, SourceSurface::Server)
        | (SourceId::CoverArtArchive, SourceOperation::Artwork, SourceSurface::Server) => {
            std::env::var("MEOWWAVE_MUSICBRAINZ_CONTACT").is_ok_and(|v| !v.trim().is_empty())
        }
        (
            SourceId::Deezer | SourceId::Itunes | SourceId::Youtube,
            SourceOperation::Metadata,
            SourceSurface::Server,
        ) => deezer_runtime_enabled(),
        (SourceId::YandexMusic, SourceOperation::Metadata, SourceSurface::Server) => {
            crate::metadata::deezer::Deezer::yandex_enabled()
        }
        (_, _, SourceSurface::Android) => false,
        _ => true,
    }
}

pub(crate) fn snapshot(
    version: i64,
    rules: &[SourceRule],
    registry: &[SourceDefinition],
    surface: Option<SourceSurface>,
) -> SourceSnapshot {
    let mut scoped = registry.to_vec();
    if let Some(surface) = surface {
        for provider in &mut scoped {
            provider.admissions.retain(|a| a.surface == surface);
        }
    }
    resolve(version, rules, &scoped, |operation, source| {
        scoped.iter().find(|d| d.id == source).is_some_and(|d| {
            d.admissions
                .iter()
                .any(|a| a.operation == operation && provisioned(operation, source, a.surface))
        })
    })
}

pub(crate) async fn for_surface(
    database: &mut SqliteConnection,
    surface: SourceSurface,
) -> Result<SourceSnapshot, AuthFailure> {
    let (version, rules) = load(database).await?;
    let mut policy = snapshot(version, &rules, &definitions(), Some(surface));
    if matches!(surface, SourceSurface::Storage | SourceSurface::Windows) {
        policy.hitmos_mirrors = mirrors(database).await?;
    }
    Ok(policy)
}

/// Persisted server rules only. Adapter initialization and runtime flags
/// remain mandatory and cannot be replaced by a policy grant.
pub(crate) async fn server_rules(database: &SqlitePool) -> Option<SourceSnapshot> {
    let mut connection = database.acquire().await.ok()?;
    in_transaction(&mut connection).await.ok()
}

pub(crate) async fn in_transaction(
    connection: &mut SqliteConnection,
) -> Result<SourceSnapshot, AuthFailure> {
    let (version, rules) = load(connection).await?;
    let mut registry = definitions();
    for provider in &mut registry {
        provider
            .admissions
            .retain(|a| a.surface == SourceSurface::Server);
    }
    Ok(resolve(version, &rules, &registry, |_, _| true))
}

pub(crate) async fn allows_new(
    database: &SqlitePool,
    operation: SourceOperation,
    source: SourceId,
) -> bool {
    server_rules(database)
        .await
        .is_some_and(|policy| policy.allows(operation, source))
}

async fn for_client(
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    State(database): State<SqlitePool>,
    headers: HeaderMap,
) -> Result<Response, AuthFailure> {
    local_peer(peer)?;
    let mut tx = database.begin().await?;
    let account = require_active(&mut *tx, &headers).await?;
    let platform: String =
        sqlx::query_scalar("SELECT platform FROM devices WHERE id=? AND user_id=?")
            .bind(&account.device_id)
            .bind(&account.user_id)
            .fetch_one(&mut *tx)
            .await?;
    let surface = if platform == "windows" {
        SourceSurface::Windows
    } else {
        SourceSurface::Android
    };
    let mut policy = for_surface(&mut tx, surface).await?;
    // Older clients reject unknown fields in the snapshot.
    if !headers.contains_key("x-hitmos-mirrors") {
        policy.hitmos_mirrors = None;
    }
    tx.commit().await?;
    Ok((
        [(axum::http::header::CACHE_CONTROL, "no-store")],
        Json(policy),
    )
        .into_response())
}

pub(crate) fn router(database: SqlitePool) -> Router {
    Router::new()
        .route("/v1/source-policy", get(for_client))
        .with_state(database)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retains_catalog_and_other_rules_when_retiring_khinsider_audio() {
        let rules = persisted_rules(
            r#"[
            {"source":"khinsider","operation":"playback","enabled":true,"priority":1},
            {"source":"khinsider","operation":"download","enabled":true,"priority":2},
            {"source":"khinsider","operation":"artwork","enabled":false,"priority":3},
            {"source":"youtube","operation":"download","enabled":false,"priority":4}
        ]"#,
        )
        .ok()
        .unwrap();
        assert_eq!(rules.len(), 2);
        assert!(!rules[0].enabled);
        assert_eq!(rules[0].operation, SourceOperation::Artwork);
        assert_eq!(rules[1].source, SourceId::Youtube);
        let catalog = snapshot(1, &rules, &definitions(), Some(SourceSurface::Server));
        assert!(catalog.allows(SourceOperation::Metadata, SourceId::Khinsider));
        assert!(!catalog.allows(SourceOperation::Artwork, SourceId::Khinsider));
        let storage = snapshot(1, &rules, &definitions(), Some(SourceSurface::Storage));
        assert!(!storage.allows(SourceOperation::Download, SourceId::Khinsider));
    }
}
