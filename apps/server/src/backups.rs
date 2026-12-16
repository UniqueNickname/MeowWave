use std::{io, sync::Arc};

use axum::{
    routing::{get, post},
    Router,
};
use chacha20poly1305::XChaCha20Poly1305;
use sqlx::SqlitePool;

use crate::auth::OfflineGrant;

mod http;

struct BackupState {
    database: SqlitePool,
    admin_backups_cursor: XChaCha20Poly1305,
    receipt_cipher: XChaCha20Poly1305,
}
pub(crate) fn router(
    database: SqlitePool,
    grant: &OfflineGrant,
    receipt_cipher: XChaCha20Poly1305,
) -> io::Result<Router> {
    let state = BackupState {
        database,
        admin_backups_cursor: grant.receipt_cipher(b"meowwave/admin-backups-cursor/v1")?,
        receipt_cipher,
    };
    Ok(Router::new()
        .route(
            "/v1/admin/backups",
            get(http::list_backups).post(http::create_backup),
        )
        .route(
            "/v1/admin/backups/{backup_id}/restore-plan",
            post(http::create_restore_plan),
        )
        .route(
            "/v1/admin/restore-plans/{plan_id}/commit",
            post(http::commit_restore),
        )
        .with_state(Arc::new(state)))
}
