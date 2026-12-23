//! Conservative comparison of measured audio properties, not source promises
//! or container size. Lossless wins over lossy; equal or uncertain stays put.
use crate::audio_provenance::MeasuredAudio;

fn lossless(codec: &str) -> bool {
    matches!(
        codec,
        "flac"
            | "alac"
            | "pcm"
            | "pcm_u8"
            | "pcm_s16le"
            | "pcm_s24le"
            | "pcm_s32le"
            | "pcm_f32le"
            | "pcm_f64le"
    )
}

fn tier(codec: &str, bitrate: i64) -> Option<u8> {
    let thresholds: &[(i64, u8)] = match codec {
        "mp3" => &[
            (256000, 6),
            (192000, 5),
            (160000, 3),
            (128000, 2),
            (96000, 1),
            (64000, 0),
        ],
        "aac" => &[(192000, 6), (160000, 5), (128000, 4), (96000, 3)],
        "opus" => &[(128000, 6), (96000, 4)],
        "vorbis" => &[(320000, 6), (160000, 5)],
        _ => return None,
    };
    Some(
        thresholds
            .iter()
            .find(|(min, _)| bitrate >= *min)
            .map_or(0, |(_, tier)| tier + 1),
    )
}

pub fn strictly_better(current: &MeasuredAudio, candidate: &MeasuredAudio) -> bool {
    match (lossless(&current.codec), lossless(&candidate.codec)) {
        (false, true) => tier(&current.codec, current.bitrate.unwrap_or(0)).is_some(),
        (true, false) => false,
        (true, true) => match (
            current.bit_depth,
            current.sample_rate,
            candidate.bit_depth,
            candidate.sample_rate,
        ) {
            (Some(old_bits), Some(old_rate), Some(bits), Some(rate)) => {
                bits >= old_bits && rate >= old_rate && (bits > old_bits || rate > old_rate)
            }
            _ => false,
        },
        (false, false) => {
            let (Some(old_rate), Some(rate), Some(old_bits), Some(bits)) = (
                current.sample_rate,
                candidate.sample_rate,
                current.bitrate,
                candidate.bitrate,
            ) else {
                return false;
            };
            if rate < old_rate {
                return false;
            }
            let (Some(old_tier), Some(new_tier)) =
                (tier(&current.codec, old_bits), tier(&candidate.codec, bits))
            else {
                return false;
            };
            new_tier > old_tier || (current.codec == candidate.codec && bits > old_bits)
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn media(codec: &str, bitrate: i64, rate: i64, depth: Option<u8>) -> MeasuredAudio {
        MeasuredAudio {
            container: codec.into(),
            codec: codec.into(),
            bitrate: Some(bitrate),
            sample_rate: Some(rate),
            bit_depth: depth,
        }
    }
    #[test]
    fn compares_real_quality_not_file_size() {
        let mp3 = media("mp3", 320000, 44100, None);
        let cd = media("flac", 280000, 44100, Some(16)); // highly compressible lossless
        let hires = media("flac", 900000, 96000, Some(24));
        assert!(strictly_better(&mp3, &cd));
        assert!(!strictly_better(&cd, &mp3));
        assert!(strictly_better(&cd, &hires));
        assert!(!strictly_better(&hires, &cd));
        assert!(!strictly_better(&cd, &cd));
        assert!(!strictly_better(
            &hires,
            &media("flac", 1800000, 192000, Some(16))
        ));
        assert!(strictly_better(&media("mp3", 128000, 44100, None), &mp3));
        assert!(strictly_better(
            &media("mp3", 128000, 44100, None),
            &media("aac", 192000, 44100, None)
        ));
        assert!(!strictly_better(&mp3, &media("aac", 192000, 44100, None)));
        assert!(!strictly_better(
            &media("unknown", 128000, 44100, None),
            &cd
        ));
    }
}
