use std::{io, sync::Arc};

use axum::{
    extract::DefaultBodyLimit,
    routing::{delete, get, patch, post},
    Router,
};
use chacha20poly1305::XChaCha20Poly1305;
use sqlx::SqlitePool;

use crate::auth::{OfflineGrant, PasswordChecks};

mod accounts;
mod ai_settings;
mod artist_identity;
mod artwork;
mod catalog_mutations;
mod deletion;
mod deletion_data;
mod jobs;
mod recommendation_diagnostics;
mod recommendation_settings;
mod recording_metadata;
mod source_policy;
pub(crate) use jobs::job_json_by_id;

struct AdminState {
    database: SqlitePool,
    password_checks: Arc<PasswordChecks>,
    catalog_cipher: XChaCha20Poly1305,
    admin_users_cursor: XChaCha20Poly1305,
    admin_devices_cursor: XChaCha20Poly1305,
    admin_jobs_cursor: XChaCha20Poly1305,
    receipt_cipher: XChaCha20Poly1305,
    recommendation_history_cursor: XChaCha20Poly1305,
}
pub(crate) fn router(
    database: SqlitePool,
    grant: &OfflineGrant,
    password_checks: Arc<PasswordChecks>,
    receipt_cipher: XChaCha20Poly1305,
) -> io::Result<Router> {
    let state = AdminState {
        database,
        password_checks,
        catalog_cipher: grant.receipt_cipher(b"meowwave/catalog-cursor/v1")?,
        admin_users_cursor: grant.receipt_cipher(b"meowwave/admin-users-cursor/v1")?,
        admin_devices_cursor: grant.receipt_cipher(b"meowwave/admin-devices-cursor/v1")?,
        admin_jobs_cursor: grant.receipt_cipher(b"meowwave/admin-jobs-cursor/v1")?,
        recommendation_history_cursor: grant.receipt_cipher(b"meowwave/admin-rec-history/v1")?,
        receipt_cipher,
    };
    Ok(Router::new()
        .route(
            "/v1/admin/artwork/{kind}/{id}",
            get(artwork::get).put(artwork::put),
        )
        .route(
            "/v1/admin/catalog-mutations",
            post(catalog_mutations::commit).layer(DefaultBodyLimit::max(256 * 1024)),
        )
        .route(
            "/v1/admin/catalog-mutations/{kind}/{id}",
            get(catalog_mutations::read),
        )
        .route(
            "/v1/admin/catalog-mutations/archive-preview",
            post(catalog_mutations::preview),
        )
        .route(
            "/v1/admin/catalog-mutations/archive-plans/{plan_id}/validate",
            post(catalog_mutations::validate),
        )
        .route(
            "/v1/admin/catalog-mutations/artist-preview",
            post(catalog_mutations::preview_artist),
        )
        .route(
            "/v1/admin/catalog-mutations/recording-preview",
            post(catalog_mutations::preview_recording).layer(DefaultBodyLimit::max(256 * 1024)),
        )
        .route(
            "/v1/admin/artist-identities/{member_id}",
            delete(artist_identity::revoke),
        )
        .route("/v1/admin/status", get(accounts::status))
        .route(
            "/v1/admin/source-policy",
            get(source_policy::get).put(source_policy::put),
        )
        .route(
            "/v1/admin/recordings/{recording_id}/metadata",
            get(recording_metadata::get).put(recording_metadata::put),
        )
        .route(
            "/v1/admin/users",
            get(accounts::list_users).post(accounts::create_user),
        )
        .route(
            "/v1/admin/users/{user_id}",
            patch(accounts::update_user).delete(deletion::commit),
        )
        .route(
            "/v1/admin/users/{user_id}/delete-preview",
            post(deletion::preview),
        )
        .route(
            "/v1/admin/users/{user_id}/delete-validate",
            post(deletion::validate),
        )
        .route(
            "/v1/admin/users/{user_id}/password-reset",
            post(accounts::reset_password),
        )
        .route(
            "/v1/admin/users/{user_id}/devices",
            get(accounts::list_devices),
        )
        .route(
            "/v1/admin/users/{user_id}/devices/{device_id}",
            delete(accounts::revoke_device),
        )
        .route(
            "/v1/admin/jobs",
            get(jobs::list_jobs).post(jobs::create_job),
        )
        .route("/v1/admin/jobs/{job_id}/retry", post(jobs::retry_job))
        .route(
            "/v1/admin/recommendation-jobs",
            get(jobs::list_recommendation_jobs).post(jobs::create_recommendation_jobs),
        )
        .route(
            "/v1/admin/recommendation-jobs/{job_id}/cancel",
            post(jobs::cancel_recommendation_job),
        )
        .route(
            "/v1/admin/recommendation-jobs/{job_id}/retry",
            post(jobs::retry_recommendation_job),
        )
        .route(
            "/v1/admin/schedule",
            get(jobs::get_schedule).put(jobs::update_schedule),
        )
        .route(
            "/v1/admin/recommendation-settings",
            get(recommendation_settings::get).put(recommendation_settings::put),
        )
        .route(
            "/v1/admin/ai-settings",
            get(ai_settings::get).put(ai_settings::put),
        )
        .route(
            "/v1/admin/ai-settings/connection-check",
            post(ai_settings::check),
        )
        .route(
            "/v1/admin/recommendation-diagnostics/history",
            get(recommendation_diagnostics::history),
        )
        .route(
            "/v1/admin/recommendation-diagnostics/tuning",
            get(recommendation_diagnostics::read_tuning)
                .put(recommendation_diagnostics::save_tuning),
        )
        .route(
            "/v1/admin/recommendation-diagnostics/tuning/preview",
            post(recommendation_diagnostics::preview_tuning),
        )
        .with_state(Arc::new(state)))
}
