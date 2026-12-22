//! Audio stream measurement fallback; never uses the filename or provider claims.
#[cfg(windows)]
use std::os::windows::process::CommandExt;
use std::{
    fs::File,
    io::{Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

use meowwave_native_music::audio_provenance::MeasuredAudio;
use serde_json::Value;

const OUTPUT_LIMIT: u64 = 8192;
const TIMEOUT: Duration = Duration::from_secs(5);

fn number(value: &Value) -> Option<i64> {
    value
        .as_i64()
        .or_else(|| value.as_str()?.parse().ok())
        .filter(|number| *number > 0)
}

fn parse(bytes: &[u8]) -> Option<MeasuredAudio> {
    if bytes.len() as u64 > OUTPUT_LIMIT {
        return None;
    }
    let value: Value = serde_json::from_slice(bytes).ok()?;
    let stream = value["streams"].as_array()?.first()?;
    let codec = stream["codec_name"].as_str()?;
    let names = value["format"]["format_name"].as_str()?;
    let has = |name| names.split(',').any(|item| item == name);
    let container = match codec {
        "aac" | "alac" | "flac" | "mp3" if has("m4a") => "m4a",
        "aac" if has("aac") => "aac",
        "flac" if has("flac") => "flac",
        "mp3" if has("mp3") => "mp3",
        "opus" | "vorbis" if has("ogg") => "ogg",
        "pcm_u8" | "pcm_s16le" | "pcm_s24le" | "pcm_s32le" | "pcm_f32le" | "pcm_f64le"
            if has("wav") =>
        {
            "wav"
        }
        _ => return None,
    };
    // The aggregate container bitrate includes overhead and possibly other
    // streams. Never present that as the measured bitrate of this audio.
    let bitrate = number(&stream["bit_rate"]).filter(|rate| *rate <= 20_000_000);
    let sample_rate = number(&stream["sample_rate"]).filter(|rate| *rate <= 768_000);
    let bit_depth = number(&stream["bits_per_raw_sample"])
        .or_else(|| number(&stream["bits_per_sample"]))
        .and_then(|depth| u8::try_from(depth).ok())
        .filter(|depth| (1..=64).contains(depth));
    MeasuredAudio {
        container: container.into(),
        codec: codec.into(),
        bitrate,
        sample_rate,
        bit_depth,
    }
    .validated()
}

pub(super) fn incomplete(audio: &MeasuredAudio) -> bool {
    matches!(audio.codec.as_str(), "aac" | "mp3" | "opus" | "vorbis") && audio.bitrate.is_none()
}

fn ffprobe(path: &Path) -> Option<MeasuredAudio> {
    let mut output = tempfile::tempfile().ok()?;
    let executable = std::env::var_os("MEOWWAVE_FFPROBE_PATH")
        .or_else(|| {
            let ffmpeg = PathBuf::from(std::env::var_os("MEOWWAVE_FFMPEG_PATH")?);
            let sibling = ffmpeg.parent()?.join("ffprobe.exe");
            sibling.is_file().then(|| sibling.into_os_string())
        })
        .unwrap_or_else(|| "ffprobe".into());
    let mut command = Command::new(executable);
    #[cfg(windows)]
    command.creation_flags(0x0800_0000);
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::from(output.try_clone().ok()?))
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
            "stream=codec_name,sample_rate,bit_rate,bits_per_sample,bits_per_raw_sample:format=format_name",
            "-of",
            "json",
            "-i",
        ])
        .arg(path)
        .spawn()
        .ok()?;
    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => break,
            Ok(None) if start.elapsed() < TIMEOUT => thread::sleep(Duration::from_millis(25)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
    output.seek(SeekFrom::Start(0)).ok()?;
    let mut bytes = Vec::new();
    output.take(OUTPUT_LIMIT + 1).read_to_end(&mut bytes).ok()?;
    parse(&bytes)
}

pub(crate) fn measure(path: &Path) -> Option<MeasuredAudio> {
    let original = File::open(path)
        .ok()
        .and_then(meowwave_native_music::audio_quality::measure);
    if original.as_ref().is_some_and(|audio| !incomplete(audio)) {
        return original;
    }
    ffprobe(path).or(original)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_fragmented_aac_stream_not_container_overhead() {
        let value = br#"{"streams":[{"codec_name":"aac","sample_rate":"44100","bit_rate":"256003"}],"format":{"format_name":"mov,mp4,m4a,3gp,3g2,mj2","bit_rate":"258125"}}"#;
        let result = parse(value).unwrap();
        assert_eq!((&*result.container, &*result.codec), ("m4a", "aac"));
        assert_eq!(result.bitrate, Some(256003));
        assert_eq!(result.sample_rate, Some(44100));
        assert!(!incomplete(&result));
    }

    #[test]
    fn rejects_unrecognized_formats_and_never_assigns_container_bitrate() {
        assert!(
            parse(br#"{"streams":[{"codec_name":"aac"}],"format":{"format_name":"hls"}}"#)
                .is_none()
        );
        let value = br#"{"streams":[{"codec_name":"aac","sample_rate":"44100","bit_rate":"N/A"}],"format":{"format_name":"mov,mp4,m4a","bit_rate":"258125"}}"#;
        let result = parse(value).unwrap();
        assert!(incomplete(&result));
        assert!(result.bitrate.is_none());
        assert!(parse(&vec![b' '; 8193]).is_none());
    }
}
