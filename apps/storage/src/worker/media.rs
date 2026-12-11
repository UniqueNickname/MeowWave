use std::{fs::File, io::BufReader, path::Path, process::Stdio, time::Duration};

use image::{ImageFormat, ImageReader, Limits};
use meowwave_native_music::matching::duration_matches;
use serde_json::{json, Value};

use super::super::Result;

pub(super) fn artwork(path: &Path) -> Result<Value> {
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

pub(super) async fn audio(
    path: &Path,
    source_id: String,
    expected_duration: Option<i64>,
) -> Result<Value> {
    let mut command = tokio::process::Command::new("ffprobe");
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
            "mov,mp3,flac,wav",
            "-select_streams",
            "a:0",
            "-show_entries",
            "stream=codec_name,sample_rate,bit_rate,duration:format=format_name,duration,bit_rate",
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
    let has = |name| names.split(',').any(|item| item == name);
    let container = match codec {
        "aac" if has("m4a") => "m4a",
        "flac" if has("flac") => "flac",
        "mp3" if has("mp3") => "mp3",
        "pcm_s16le" if has("wav") => "wav",
        _ => return Err("unsupported audio format".into()),
    };
    let duration: f64 = stream["duration"]
        .as_str()
        .or_else(|| format["duration"].as_str())
        .ok_or("duration missing")?
        .parse()?;
    if !duration.is_finite() || !(0.001..=1205.0).contains(&duration) {
        return Err("invalid audio duration".into());
    }
    let duration_ms = (duration * 1000.0).round() as i64;
    if !expected_duration
        .and_then(|expected| u64::try_from(expected).ok())
        .is_some_and(|expected| duration_matches(expected, duration_ms as u64))
    {
        return Err("duration mismatch".into());
    }
    let sample_rate: i64 = stream["sample_rate"]
        .as_str()
        .ok_or("sample rate missing")?
        .parse()?;
    let bitrate: i64 = stream["bit_rate"]
        .as_str()
        .or_else(|| format["bit_rate"].as_str())
        .ok_or("bitrate missing")?
        .parse()?;
    if !(8000..=384000).contains(&sample_rate) || !(1..=20_000_000).contains(&bitrate) {
        return Err("invalid audio properties".into());
    }
    Ok(json!({
        "kind": "audio", "source_id": source_id, "container": container,
        "codec": codec, "sample_rate": sample_rate, "bitrate": bitrate,
        "duration_ms": duration_ms,
    }))
}
