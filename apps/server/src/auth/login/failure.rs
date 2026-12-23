use super::*;

#[derive(Debug)]
pub(crate) enum AuthFailure {
    Validation,
    Credentials,
    Expired,
    ReauthRequired,
    AccountBlocked,
    DeviceRevoked,
    SessionRevoked,
    Forbidden,
    AccountDeleted,
    DeletePlanNotFound,
    DeletePlanExpired,
    DeletePlanNotValidated,
    DeviceNotFound,
    PairingUnavailable,
    PairingPending,
    TrackNotFound,
    ArtistNotFound,
    ReleaseNotFound,
    PlaylistNotFound,
    ImportPreviewNotFound,
    ImportAlreadyApplied,
    ImportPreviewExpired,
    RecommendationNotFound,
    RecommendationStreamNotFound,
    JobNotFound,
    BackupNotFound,
    RestorePlanNotFound,
    BackupNotRestorable,
    RestorePlanExpired,
    SnapshotNotFound,
    SnapshotTooLarge,
    EmbeddingModelNotFound,
    EmbeddingModelNotAdmitted,
    EmbeddingTrustConflict,
    Conflict,
    SyncConflict,
    CursorExpired,
    InviteAlreadyIssued,
    UsernameTaken,
    UserNotFound,
    LastAdminProtected,
    CredentialsIssued,
    RateLimited(u64),
    DatabaseSnapshotBusy,
    Unavailable,
}

impl From<sqlx::Error> for AuthFailure {
    fn from(error: sqlx::Error) -> Self {
        // Do not log request payloads, query parameters or credentials.
        if let sqlx::Error::Database(database) = &error {
            if matches!(database.code().as_deref(), Some("5" | "517")) {
                return Self::DatabaseSnapshotBusy;
            }
            eprintln!("Database operation failed: code={:?}", database.code());
        } else {
            eprintln!("Database operation failed: {error}");
        }
        Self::Unavailable
    }
}

impl IntoResponse for AuthFailure {
    fn into_response(self) -> Response {
        let (status, code, retry_after) = match self {
            Self::Validation => (StatusCode::BAD_REQUEST, "VALIDATION_FAILED", None),
            Self::Credentials => (StatusCode::UNAUTHORIZED, "AUTH_INVALID_CREDENTIALS", None),
            Self::Expired => (StatusCode::UNAUTHORIZED, "AUTH_SESSION_EXPIRED", None),
            Self::ReauthRequired => (StatusCode::UNAUTHORIZED, "AUTH_REAUTH_REQUIRED", None),
            Self::AccountBlocked => (StatusCode::UNAUTHORIZED, "ACCOUNT_BLOCKED", None),
            Self::DeviceRevoked => (StatusCode::UNAUTHORIZED, "DEVICE_REVOKED", None),
            Self::SessionRevoked => (StatusCode::UNAUTHORIZED, "AUTH_SESSION_REVOKED", None),
            Self::Forbidden => (StatusCode::FORBIDDEN, "AUTH_FORBIDDEN", None),
            Self::AccountDeleted => (StatusCode::UNAUTHORIZED, "ACCOUNT_DELETED", None),
            Self::DeletePlanNotFound => {
                (StatusCode::NOT_FOUND, "ACCOUNT_DELETE_PLAN_NOT_FOUND", None)
            }
            Self::DeletePlanExpired => (StatusCode::CONFLICT, "ACCOUNT_DELETE_PLAN_EXPIRED", None),
            Self::DeletePlanNotValidated => (
                StatusCode::CONFLICT,
                "ACCOUNT_DELETE_PLAN_NOT_VALIDATED",
                None,
            ),
            Self::PairingUnavailable => (StatusCode::CONFLICT, "PAIRING_UNAVAILABLE", None),
            Self::PairingPending => (StatusCode::CONFLICT, "PAIRING_PENDING", None),
            Self::DeviceNotFound => (StatusCode::NOT_FOUND, "DEVICE_NOT_FOUND", None),
            Self::TrackNotFound => (StatusCode::NOT_FOUND, "TRACK_NOT_FOUND", None),
            Self::ArtistNotFound => (StatusCode::NOT_FOUND, "ARTIST_NOT_FOUND", None),
            Self::ReleaseNotFound => (StatusCode::NOT_FOUND, "RELEASE_NOT_FOUND", None),
            Self::PlaylistNotFound => (StatusCode::NOT_FOUND, "PLAYLIST_NOT_FOUND", None),
            Self::ImportPreviewNotFound => {
                (StatusCode::NOT_FOUND, "IMPORT_PREVIEW_NOT_FOUND", None)
            }
            Self::ImportAlreadyApplied => (StatusCode::CONFLICT, "IMPORT_ALREADY_APPLIED", None),
            Self::ImportPreviewExpired => (StatusCode::CONFLICT, "IMPORT_PREVIEW_EXPIRED", None),
            Self::RecommendationNotFound => {
                (StatusCode::NOT_FOUND, "RECOMMENDATION_NOT_FOUND", None)
            }
            Self::RecommendationStreamNotFound => (
                StatusCode::NOT_FOUND,
                "RECOMMENDATION_STREAM_NOT_FOUND",
                None,
            ),
            Self::JobNotFound => (StatusCode::NOT_FOUND, "JOB_NOT_FOUND", None),
            Self::BackupNotFound => (StatusCode::NOT_FOUND, "BACKUP_NOT_FOUND", None),
            Self::RestorePlanNotFound => (StatusCode::NOT_FOUND, "RESTORE_PLAN_NOT_FOUND", None),
            Self::BackupNotRestorable => (StatusCode::CONFLICT, "BACKUP_NOT_RESTORABLE", None),
            Self::RestorePlanExpired => (StatusCode::CONFLICT, "RESTORE_PLAN_EXPIRED", None),
            Self::SnapshotNotFound => (StatusCode::NOT_FOUND, "SNAPSHOT_NOT_FOUND", None),
            Self::SnapshotTooLarge => (StatusCode::CONFLICT, "SNAPSHOT_TOO_LARGE", None),
            Self::EmbeddingModelNotFound => {
                (StatusCode::NOT_FOUND, "EMBEDDING_MODEL_NOT_FOUND", None)
            }
            Self::EmbeddingModelNotAdmitted => {
                (StatusCode::FORBIDDEN, "EMBEDDING_MODEL_NOT_ADMITTED", None)
            }
            Self::EmbeddingTrustConflict => {
                (StatusCode::CONFLICT, "EMBEDDING_TRUST_CONFLICT", None)
            }
            Self::Conflict => (StatusCode::CONFLICT, "IDEMPOTENCY_MISMATCH", None),
            Self::SyncConflict => (StatusCode::CONFLICT, "SYNC_CONFLICT", None),
            Self::CursorExpired => (StatusCode::GONE, "CURSOR_EXPIRED", None),
            Self::InviteAlreadyIssued => (StatusCode::CONFLICT, "AUTH_INVITE_ALREADY_ISSUED", None),
            Self::UsernameTaken => (StatusCode::CONFLICT, "AUTH_USERNAME_TAKEN", None),
            Self::UserNotFound => (StatusCode::NOT_FOUND, "USER_NOT_FOUND", None),
            Self::LastAdminProtected => (StatusCode::CONFLICT, "AUTH_LAST_ADMIN_PROTECTED", None),
            Self::CredentialsIssued => (
                StatusCode::CONFLICT,
                "AUTH_CREDENTIALS_ALREADY_ISSUED",
                None,
            ),
            Self::RateLimited(delay) => (
                StatusCode::TOO_MANY_REQUESTS,
                "RATE_LIMIT_EXCEEDED",
                Some(delay),
            ),
            Self::Unavailable | Self::DatabaseSnapshotBusy => (
                StatusCode::SERVICE_UNAVAILABLE,
                "SERVICE_UNAVAILABLE",
                Some(1),
            ),
        };
        let request_id = Uuid::new_v4().to_string();
        if status.is_server_error() {
            eprintln!(
                "{}",
                json!({ "operation": "auth", "code": code, "request_id": request_id })
            );
        }
        let mut response = (
            status,
            [(header::CACHE_CONTROL, "no-store")],
            Json(json!({
                "code": code,
                "request_id": request_id,
                "retryable": retry_after.is_some(),
            })),
        )
            .into_response();
        if let Some(seconds) = retry_after {
            response
                .headers_mut()
                .insert(header::RETRY_AFTER, HeaderValue::from(seconds));
        }
        if matches!(self, Self::Expired) {
            response
                .headers_mut()
                .insert(header::WWW_AUTHENTICATE, HeaderValue::from_static("Bearer"));
        }
        response
    }
}
