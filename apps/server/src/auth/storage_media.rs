//! Supported original audio containers and codecs.
pub(super) fn supported(container: &str, codec: &str) -> bool {
    matches!(
        (container, codec),
        ("m4a", "aac" | "alac")
            | ("flac", "flac")
            | ("mp3", "mp3")
            | ("aac", "aac")
            | ("ogg", "vorbis" | "opus")
            | (
                "wav",
                "pcm_u8" | "pcm_s16le" | "pcm_s24le" | "pcm_s32le" | "pcm_f32le" | "pcm_f64le"
            )
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_real_audio_pairs_not_mislabeled_files() {
        assert!(supported("ogg", "opus"));
        assert!(supported("ogg", "vorbis"));
        assert!(supported("aac", "aac"));
        assert!(supported("m4a", "alac"));
        assert!(supported("wav", "pcm_s24le"));
        assert!(!supported("mp3", "opus"));
        assert!(!supported("m4a", "h264"));
    }
}
