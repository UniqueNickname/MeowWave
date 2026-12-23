use super::*;
pub(in crate::downloads::windows) fn retry_source(error: AudioError) -> bool {
    matches!(
        error,
        AudioError::ExternalSourceMissing
            | AudioError::ExternalAudioUnavailable
            | AudioError::ExternalProviderUnavailable
            | AudioError::ExternalYtDlpMissing
            | AudioError::ExternalProviderAuthenticationRequired
            | AudioError::DownloadIdentityMismatch
            | AudioError::DownloadSourceReviewRequired
            | AudioError::AudioFormatUnsupported
            | AudioError::DownloadNoBetterQuality
    )
}

pub(super) fn source_trace(resolved: &ResolvedSource) -> Option<SearchTrace> {
    SearchTrace::new(
        &resolved.scope.path,
        &resolved.title,
        resolved.artist.as_deref().unwrap_or_default(),
        resolved.duration_ms,
    )
}
