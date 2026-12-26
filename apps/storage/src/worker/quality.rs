//! The same conservative measured comparison is used by both acquisition
//! and the owning receiver. Container bitrate is never candidate evidence.
use meowwave_native_music::{audio_provenance::MeasuredAudio, audio_quality::QualityBaseline};
use serde_json::Value;

use super::failure::Failure;

pub(super) fn accept(
    baseline: Option<&QualityBaseline>,
    digest: &str,
    media: &Value,
) -> Result<(), Failure> {
    let Some(baseline) = baseline else {
        return Ok(());
    };
    let quality = MeasuredAudio {
        container: media["container"].as_str().unwrap_or_default().into(),
        codec: media["codec"].as_str().unwrap_or_default().into(),
        bitrate: media["stream_bitrate"].as_i64(),
        sample_rate: media["sample_rate"].as_i64(),
        bit_depth: media["bit_depth"]
            .as_u64()
            .and_then(|v| u8::try_from(v).ok()),
    };
    if quality
        .validated()
        .is_some_and(|q| baseline.accepts(digest, &q))
    {
        Ok(())
    } else {
        Err(Failure::NoBetterQuality)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn rejects_same_digest_equal_lower_and_container_only_candidates() {
        let baseline = QualityBaseline {
            asset_id: "fixture".into(),
            digest: "old".into(),
            quality: serde_json::from_value(json!({
                "container":"mp3","codec":"mp3","bitrate":128000,"sample_rate":44100
            }))
            .unwrap(),
        };
        let mut candidate = json!({
            "container":"mp3","codec":"mp3","bitrate":320000,"sample_rate":44100
        });
        assert_eq!(
            accept(Some(&baseline), "new", &candidate),
            Err(Failure::NoBetterQuality)
        );
        for bitrate in [64000, 128000] {
            candidate["stream_bitrate"] = json!(bitrate);
            assert_eq!(
                accept(Some(&baseline), "new", &candidate),
                Err(Failure::NoBetterQuality)
            );
        }
        candidate["stream_bitrate"] = json!(320000);
        assert_eq!(
            accept(Some(&baseline), "old", &candidate),
            Err(Failure::NoBetterQuality)
        );
        assert_eq!(accept(Some(&baseline), "new", &candidate), Ok(()));
        assert_eq!(accept(None, "old", &candidate), Ok(()));
    }
}
