use super::*;
use base64::{engine::general_purpose::STANDARD, Engine};
use std::io::Cursor;

// Generated silence. These tests exercise the same byte parser as actual commits.
#[test]
fn reads_distinct_bitrates_from_mp3_bytes() {
    for (bytes, bitrate) in [
        (
            include_str!("../../tests/fixtures/audio-quality/128.mp3.b64"),
            128_000,
        ),
        (
            include_str!("../../tests/fixtures/audio-quality/320.mp3.b64"),
            320_000,
        ),
    ] {
        let audio = measure(Cursor::new(STANDARD.decode(bytes.trim()).unwrap())).unwrap();
        assert_eq!(
            (audio.container.as_str(), audio.codec.as_str()),
            ("mp3", "mp3")
        );
        assert_eq!(audio.bitrate, Some(bitrate));
        assert_eq!(audio.sample_rate, Some(44_100));
    }
}

#[test]
fn detects_flac_and_does_not_guess_quality_from_non_audio() {
    let bytes = include_str!("../../tests/fixtures/audio-quality/silence.flac.b64");
    let audio = measure(Cursor::new(STANDARD.decode(bytes.trim()).unwrap())).unwrap();
    assert_eq!(
        (audio.container.as_str(), audio.codec.as_str()),
        ("flac", "flac")
    );
    assert_eq!(audio.bit_depth, Some(16));
    assert_eq!(audio.sample_rate, Some(44_100));
    assert!(measure(Cursor::new(b"not an audio file")).is_none());
}

#[test]
fn reads_high_resolution_flac_without_guessing_from_bitrate() {
    let bytes = include_str!("../../tests/fixtures/audio-quality/silence-24bit-96khz.flac.b64");
    let audio = measure(Cursor::new(STANDARD.decode(bytes.trim()).unwrap())).unwrap();
    assert_eq!(audio.bit_depth, Some(24));
    assert_eq!(audio.sample_rate, Some(96_000));
}
