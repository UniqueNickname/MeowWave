use super::*;

#[test]
fn only_monochrome_authentication_has_specific_code() {
    for error in [
        MusicError::AuthRequired,
        MusicError::ProviderAuthenticationRequired,
    ] {
        assert_eq!(
            provider_failure(MusicProvider::Youtube, error),
            Failure::AuthRequired
        );
        assert_eq!(
            provider_failure(MusicProvider::Soundcloud, error),
            Failure::AuthRequired
        );
        assert_eq!(
            provider_failure(MusicProvider::Monochrome, error),
            Failure::MonochromeAuthRequired
        );
    }
    assert_eq!(
        provider_failure(MusicProvider::Monochrome, MusicError::ProviderUnavailable),
        Failure::SourceUnavailable
    );
    let mut attempts = Attempts::default();
    attempts.retry(Failure::AuthRequired).unwrap();
    assert_eq!(attempts.failure(), Failure::AuthRequired);
    attempts.retry(Failure::MonochromeAuthRequired).unwrap();
    attempts.retry(Failure::Network).unwrap();
    assert_eq!(attempts.failure(), Failure::MonochromeAuthRequired);
    assert_eq!(attempts.failure().code(), "MONOCHROME_AUTH_REQUIRED");
}
