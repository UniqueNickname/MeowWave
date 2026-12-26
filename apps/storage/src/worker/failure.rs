//! Stable job diagnostics, without sending local paths or raw error messages.
use std::{error::Error, fmt, io};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Failure {
    SourceUnavailable,
    WaitingForSource,
    InvalidMedia,
    NoBetterQuality,
    DiskFull,
    PermissionDenied,
    IoError,
    DatabaseError,
    Network,
    Cancelled,
    AuthRequired,
    MonochromeAuthRequired,
    Internal,
}

impl Failure {
    pub(super) fn code(self) -> &'static str {
        match self {
            Self::SourceUnavailable => "SOURCE_UNAVAILABLE",
            Self::WaitingForSource => "WAITING_FOR_SOURCE",
            Self::InvalidMedia => "INVALID_MEDIA",
            Self::NoBetterQuality => "NO_BETTER_QUALITY",
            Self::DiskFull => "DISK_FULL",
            Self::PermissionDenied => "PERMISSION_DENIED",
            Self::IoError => "IO_ERROR",
            Self::DatabaseError => "DATABASE_ERROR",
            Self::Network => "NETWORK",
            Self::Cancelled => "CANCELLED",
            Self::AuthRequired => "AUTH_REQUIRED",
            Self::MonochromeAuthRequired => "MONOCHROME_AUTH_REQUIRED",
            Self::Internal => "INTERNAL",
        }
    }

    pub(super) fn retryable(self) -> bool {
        !matches!(
            self,
            Self::InvalidMedia | Self::NoBetterQuality | Self::PermissionDenied | Self::Cancelled
        )
    }

    pub(super) fn io(error: io::Error) -> Self {
        Self::io_kind(error.kind())
    }

    fn io_kind(kind: io::ErrorKind) -> Self {
        match kind {
            io::ErrorKind::StorageFull | io::ErrorKind::QuotaExceeded => Self::DiskFull,
            io::ErrorKind::PermissionDenied | io::ErrorKind::ReadOnlyFilesystem => {
                Self::PermissionDenied
            }
            _ => Self::IoError,
        }
    }

    pub(super) fn classify(error: &(dyn Error + 'static)) -> Self {
        Self::known(error).unwrap_or(Self::Internal)
    }

    pub(super) fn media(error: &(dyn Error + 'static)) -> Self {
        Self::known(error).unwrap_or(Self::InvalidMedia)
    }

    fn known(error: &(dyn Error + 'static)) -> Option<Self> {
        if let Some(failure) = error.downcast_ref::<Self>() {
            return Some(*failure);
        }
        if let Some(error) = error.downcast_ref::<io::Error>() {
            return Some(Self::io_kind(error.kind()));
        }
        if let Some(error) = error.downcast_ref::<tempfile::PersistError>() {
            return Some(Self::io_kind(error.error.kind()));
        }
        if let Some(error) = error.downcast_ref::<sqlx::Error>() {
            // SQLite primary result code SQLITE_FULL (13).
            if error
                .as_database_error()
                .and_then(|error| error.code())
                .is_some_and(|code| code == "13")
            {
                return Some(Self::DiskFull);
            }
            return Some(Self::DatabaseError);
        }
        if error.is::<reqwest::Error>() {
            return Some(Self::Network);
        }
        if error.is::<tokio::time::error::Elapsed>() {
            return Some(Self::Internal);
        }
        error.source().and_then(Self::known)
    }
}

impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.code())
    }
}

impl Error for Failure {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_typed_errors_without_guessing_from_messages() {
        for (kind, expected, retry) in [
            (io::ErrorKind::StorageFull, Failure::DiskFull, true),
            (io::ErrorKind::QuotaExceeded, Failure::DiskFull, true),
            (
                io::ErrorKind::PermissionDenied,
                Failure::PermissionDenied,
                false,
            ),
            (
                io::ErrorKind::ReadOnlyFilesystem,
                Failure::PermissionDenied,
                false,
            ),
            (io::ErrorKind::Other, Failure::IoError, true),
        ] {
            let error = io::Error::from(kind);
            assert_eq!(Failure::classify(&error), expected);
            assert_eq!(expected.retryable(), retry);
        }
        assert_eq!(
            Failure::classify(&sqlx::Error::PoolClosed),
            Failure::DatabaseError
        );
        assert!(Failure::DatabaseError.retryable());
        assert!(!Failure::InvalidMedia.retryable());
        assert!(!Failure::Cancelled.retryable());
    }

    #[tokio::test]
    async fn staging_reports_budget_bytes_and_database_errors() {
        use crate::{Kind, Storage};

        let root = tempfile::tempdir().unwrap();
        let source = root.path().join("fixture");
        std::fs::write(&source, b"abc").unwrap();
        let digest = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        let storage = Storage::open(root.path(), 100, 0).await.unwrap();
        for (hash, budget, expected) in [
            (digest, 2, Failure::DiskFull),
            (
                "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
                100,
                Failure::InvalidMedia,
            ),
        ] {
            let error = storage
                .stage_with_budget(Kind::Audio, &source, hash, budget)
                .await
                .unwrap_err();
            assert_eq!(Failure::classify(error.as_ref()), expected);
        }
        storage.database.close().await;
        let error = storage
            .stage_with_budget(Kind::Audio, &source, digest, 100)
            .await
            .unwrap_err();
        assert_eq!(Failure::classify(error.as_ref()), Failure::DatabaseError);
    }
}
