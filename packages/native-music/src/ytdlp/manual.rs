//! Exact metadata probe for a user-selected YouTube video.
use super::{audio_target, command, run, Duration, MusicError, MusicProvider, MAX_DURATION};

pub(crate) fn probe_youtube_duration(id: &str) -> Result<u64, MusicError> {
    let (target, format) = audio_target(MusicProvider::Youtube, id)?;
    let mut command = command();
    command.args([
        "--no-playlist",
        "--simulate",
        "--check-formats",
        "--format",
        format,
        "--match-filters",
        "duration <= 1200 & !is_live",
        "--print",
        "%(id)s %(duration)s",
        "--",
        &target,
    ]);
    let bytes = run(&mut command, Duration::from_secs(18), || true)?;
    parse_probe_duration(id, &bytes)
}

fn parse_probe_duration(id: &str, bytes: &[u8]) -> Result<u64, MusicError> {
    let output = std::str::from_utf8(bytes).map_err(|_| MusicError::ProviderFailed)?;
    let mut fields = output.split_whitespace();
    if fields.next() != Some(id) {
        return Err(MusicError::ProviderFailed);
    }
    let duration = fields
        .next()
        .and_then(|value| value.parse::<f64>().ok())
        .filter(|value| (1.0..=MAX_DURATION).contains(value))
        .ok_or(MusicError::ProviderFailed)?;
    if fields.next().is_some() {
        return Err(MusicError::ProviderFailed);
    }
    Ok((duration * 1000.0).round() as u64)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manual_video_probe_requires_exact_id_and_bounded_duration() {
        let id = "abcdefghijk";
        assert_eq!(
            parse_probe_duration(id, b"abcdefghijk 180.5\n"),
            Ok(180_500)
        );
        assert!(parse_probe_duration(id, b"12345678901 180").is_err());
        assert!(parse_probe_duration(id, b"abcdefghijk NA").is_err());
        assert!(parse_probe_duration(id, b"abcdefghijk 1201").is_err());
        assert!(parse_probe_duration(id, b"abcdefghijk 180\nabcdefghijk 180").is_err());
    }
}
