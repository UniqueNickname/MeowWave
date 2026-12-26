use std::{fs::File, io::BufReader, path::Path, process::Stdio, time::Duration};

use image::{ImageFormat, ImageReader, Limits};
use meowwave_native_music::matching::duration_matches;
use serde_json::{json, Value};

use super::super::Result;
use crate::dependencies::ffprobe_path;

pub(crate) fn artwork(path: &Path) -> Result<Value> {
    let mut reader = ImageReader::new(BufReader::new(File::open(path)?)).with_guessed_format()?;
    let mime = match reader.format() {
        Some(ImageFormat::Jpeg) => "image/jpeg",
        Some(ImageFormat::Png) => "image/png",
        Some(ImageFormat::WebP) => "image/webp",
        _ => return Err("unsupported artwork format".into()),
    };
    let mut limits = Limits::default();
    limits.max_image_width = Some(4096);
    limits.max_image_height = Some(4096);
    limits.max_alloc = Some(64 * 1024 * 1024);
    reader.limits(limits);
    let image = reader.decode()?;
    Ok(json!({
        "kind": "artwork",
        "mime_type": mime,
        "width": image.width(),
        "height": image.height(),
    }))
}

fn audio_container(codec: &str, names: &str) -> Option<&'static str> {
    let has = |name| names.split(',').any(|item| item == name);
    match codec {
        "aac" | "alac" if has("m4a") => Some("m4a"),
        "aac" if has("aac") => Some("aac"),
        "flac" if has("flac") => Some("flac"),
        "mp3" if has("mp3") => Some("mp3"),
        "opus" | "vorbis" if has("ogg") => Some("ogg"),
        "pcm_u8" | "pcm_s16le" | "pcm_s24le" | "pcm_s32le" | "pcm_f32le" | "pcm_f64le"
            if has("wav") =>
        {
            Some("wav")
        }
        _ => None,
    }
}

fn measured_bitrate(value: &Value) -> Option<i64> {
    value
        .as_i64()
        .or_else(|| value.as_str()?.parse().ok())
        .filter(|bitrate| (1..=20_000_000).contains(bitrate))
}

// Some containers (notably Ogg) omit stream.bit_rate in FFprobe. Use the
// native parser's audio-stream measurement, never the container rate, as
// quality evidence. An absent measurement is not a failed normal download.
async fn native_stream_bitrate(path: &Path, container: &str, codec: &str) -> Option<i64> {
    let path = path.to_owned();
    let measured = tokio::task::spawn_blocking(move || {
        meowwave_native_music::audio_quality::measure(File::open(path).ok()?)
    })
    .await
    .ok()??;
    (measured.container == container && measured.codec == codec)
        .then_some(measured.bitrate)
        .flatten()
        .filter(|bitrate| (1..=20_000_000).contains(bitrate))
}

pub(super) async fn audio(
    path: &Path,
    source_id: String,
    expected_duration: Option<i64>,
) -> Result<Value> {
    probe_audio(path, source_id, expected_duration, false, |_, _| {}).await
}

/// A missing expectation is allowed only for a user-confirmed exact manual
/// descriptor. The receiver still verifies the independently measured duration.
pub(super) async fn manual_audio(
    path: &Path,
    source_id: String,
    expected_duration: Option<i64>,
    ignore_duration: bool,
    measured: impl FnOnce(i64, bool),
) -> Result<Value> {
    probe_audio(
        path,
        source_id,
        expected_duration,
        ignore_duration,
        measured,
    )
    .await
}

async fn probe_audio(
    path: &Path,
    source_id: String,
    expected_duration: Option<i64>,
    ignore_duration: bool,
    measured: impl FnOnce(i64, bool),
) -> Result<Value> {
    let mut command = tokio::process::Command::new(ffprobe_path());
    command
        .kill_on_drop(true)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .args([
            "-v",
            "error",
            "-protocol_whitelist",
            "file",
            "-format_whitelist",
            "mov,mp3,flac,wav,aac,ogg",
            "-select_streams",
            "a:0",
            "-show_entries",
            "stream=codec_name,sample_rate,bit_rate,duration,bits_per_raw_sample,bits_per_sample:format=format_name,duration,bit_rate",
            "-of",
            "json",
            "-i",
        ])
        .arg(path);
    let output = tokio::time::timeout(Duration::from_secs(10), command.output()).await??;
    if !output.status.success() || output.stdout.len() > 8192 {
        return Err("invalid audio probe".into());
    }
    let value: Value = serde_json::from_slice(&output.stdout)?;
    let stream = value["streams"].get(0).ok_or("audio stream missing")?;
    let format = &value["format"];
    let codec = stream["codec_name"].as_str().ok_or("codec missing")?;
    let names = format["format_name"].as_str().ok_or("container missing")?;
    let container = audio_container(codec, names).ok_or("unsupported audio format")?;
    let duration: f64 = stream["duration"]
        .as_str()
        .or_else(|| format["duration"].as_str())
        .ok_or("duration missing")?
        .parse()?;
    if !duration.is_finite() || !(0.001..=1205.0).contains(&duration) {
        return Err("invalid audio duration".into());
    }
    let duration_ms = (duration * 1000.0).round() as i64;
    let duration_ok = ignore_duration
        || expected_duration
            .and_then(|expected| u64::try_from(expected).ok())
            .is_some_and(|expected| duration_matches(expected, duration_ms as u64));
    measured(duration_ms, duration_ok);
    if !duration_ok {
        return Err("duration mismatch".into());
    }
    let sample_rate: i64 = stream["sample_rate"]
        .as_str()
        .ok_or("sample rate missing")?
        .parse()?;
    let stream_bitrate = match measured_bitrate(&stream["bit_rate"]) {
        Some(bitrate) => Some(bitrate),
        None => native_stream_bitrate(path, container, codec).await,
    };
    let bitrate = stream_bitrate
        .or_else(|| measured_bitrate(&format["bit_rate"]))
        .ok_or("bitrate missing")?;
    if !(8000..=384000).contains(&sample_rate) || !(1..=20_000_000).contains(&bitrate) {
        return Err("invalid audio properties".into());
    }
    let bit_depth = ["bits_per_raw_sample", "bits_per_sample"]
        .iter()
        .find_map(|key| {
            let value = &stream[*key];
            value
                .as_u64()
                .or_else(|| value.as_str()?.parse().ok())
                .filter(|n| (1..=64).contains(n))
        });
    let mut media = json!({
        "kind": "audio", "source_id": source_id, "container": container,
        "codec": codec, "sample_rate": sample_rate, "bitrate": bitrate,
        "duration_ms": duration_ms,
    });
    if let Some(bitrate) = stream_bitrate {
        media["stream_bitrate"] = json!(bitrate);
    }
    if let Some(depth) = bit_depth {
        media["bit_depth"] = json!(depth);
    }
    Ok(media)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn absent_or_invalid_stream_bitrate_is_not_quality_evidence() {
        for value in [
            Value::Null,
            json!("N/A"),
            json!("0"),
            json!(-1),
            json!(20000001),
        ] {
            assert_eq!(measured_bitrate(&value), None);
        }
        assert_eq!(measured_bitrate(&json!("128000")), Some(128000));
        assert_eq!(measured_bitrate(&json!(128000)), Some(128000));
    }

    #[test]
    fn legacy_formats_keep_actual_container_without_transcoding() {
        assert_eq!(audio_container("aac", "aac"), Some("aac"));
        assert_eq!(audio_container("aac", "mov,mp4,m4a"), Some("m4a"));
        assert_eq!(audio_container("alac", "mov,mp4,m4a"), Some("m4a"));
        assert_eq!(audio_container("opus", "ogg"), Some("ogg"));
        assert_eq!(audio_container("vorbis", "ogg"), Some("ogg"));
        assert_eq!(audio_container("pcm_s24le", "wav"), Some("wav"));
        assert_eq!(audio_container("opus", "wav"), None);
        assert_eq!(audio_container("h264", "mov,mp4,m4a"), None);
    }
}
