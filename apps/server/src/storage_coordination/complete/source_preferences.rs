//! Enforce the leased job restriction independently of Worker declarations.
use super::{Complete, Target};
use crate::auth::{now_ms, AuthFailure};
use meowwave_native_music::{
    provider_registry::central::{SourceOperation, SourceSurface},
    MusicProvider,
};
use sqlx::{Sqlite, Transaction};

pub(super) fn read(target: &Target) -> Result<Option<Vec<MusicProvider>>, AuthFailure> {
    target
        .source_preferences
        .as_deref()
        .map(serde_json::from_str)
        .transpose()
        .map_err(|_| AuthFailure::Unavailable)
}

/// Descriptor query receives only currently admitted providers, in device order.
pub(super) async fn descriptor_filter(
    tx: &mut Transaction<'_, Sqlite>,
    target: &Target,
) -> Result<Option<String>, AuthFailure> {
    let Some(mut sources) = read(target)? else {
        return Ok(None);
    };
    let central = crate::source_policy::for_surface(tx, SourceSurface::Storage).await?;
    sources.retain(|provider| central.allows(SourceOperation::Download, (*provider).into()));
    Ok(Some(
        serde_json::to_string(&sources).map_err(|_| AuthFailure::Unavailable)?,
    ))
}

pub(super) fn allows(target: &Target, provider: MusicProvider) -> Result<bool, AuthFailure> {
    Ok(read(target)?.is_none_or(|sources| sources.contains(&provider)))
}

pub(super) async fn validate_publication(
    tx: &mut Transaction<'_, Sqlite>,
    target: &Target,
    input: &Complete,
    source_id: Option<&str>,
) -> Result<(), AuthFailure> {
    // Existing verified local copies use the separate fenced fallback path.
    let (Some(sources), Some(source)) = (read(target)?, source_id) else {
        return Ok(());
    };
    let provider: Option<String> =
        sqlx::query_scalar("SELECT provider FROM recording_sources WHERE id=?")
            .bind(source)
            .fetch_optional(&mut **tx)
            .await?;
    let provider = provider
        .as_deref()
        .and_then(MusicProvider::from_name)
        .ok_or(AuthFailure::Validation)?;
    let central = crate::source_policy::for_surface(tx, SourceSurface::Storage).await?;
    if sources.contains(&provider) && central.allows(SourceOperation::Download, provider.into()) {
        return Ok(());
    }
    // Promotion of exact, previously registered bytes is not a new provider acquisition.
    let cached: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM storage_cache_entries c JOIN storage_jobs j ON j.node_id=c.node_id AND j.recording_id=c.recording_id JOIN storage_nodes n ON n.id=c.node_id AND n.generation=c.generation WHERE j.id=? AND c.source_id=? AND c.digest=? AND c.size_bytes=? AND c.expires_at>?)")
        .bind(input.lease.job_id.as_str()).bind(source).bind(&input.digest).bind(input.size_bytes).bind(now_ms().ok_or(AuthFailure::Unavailable)?).fetch_one(&mut **tx).await?;
    if !cached {
        return Err(AuthFailure::Forbidden);
    }
    Ok(())
}
