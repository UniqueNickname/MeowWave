use std::{env, fs, io, path::PathBuf};

const SETTINGS: &[&str] = &[
    "MEOWWAVE_ARTWORK_UPSCALER",
    "MEOWWAVE_ARTWORK_UPSCALE_MODEL",
    "MEOWWAVE_AUDIO_SEARCH_DEBUG",
    "MEOWWAVE_FFMPEG_PATH",
    "MEOWWAVE_FFPROBE_PATH",
    "MEOWWAVE_FLACORA_HOME",
    "MEOWWAVE_FLACORA_EXTENSIONS",
    "MEOWWAVE_YTDLP_PATH",
];

fn setting<'a>(text: &'a str, key: &str) -> &'a str {
    text.trim_start_matches('\u{feff}')
        .lines()
        .filter_map(|line| line.split_once('='))
        .filter(|(name, _)| name.trim() == key)
        .map(|(_, value)| value.trim())
        .find(|value| !value.is_empty())
        .map(|value| {
            value
                .strip_prefix('"')
                .and_then(|v| v.strip_suffix('"'))
                .or_else(|| value.strip_prefix('\'').and_then(|v| v.strip_suffix('\'')))
                .unwrap_or(value)
        })
        .unwrap_or_default()
}

pub fn generate() -> io::Result<()> {
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return Ok(());
    }
    let mut text = String::new();
    if env::var("PROFILE").as_deref() == Ok("release") {
        println!("cargo:rerun-if-changed=../../../.env");
        match fs::read_to_string("../../../.env") {
            Ok(contents) => text = contents,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
    }
    let out = PathBuf::from(env::var_os("OUT_DIR").expect("Cargo OUT_DIR"));
    let mut defaults = String::from("&[");
    for name in SETTINGS {
        let value = setting(&text, name);
        if !value.is_empty() {
            defaults.push_str(&format!("({name:?}, {value:?}),"));
        }
    }
    defaults.push(']');
    fs::write(out.join("desktop-settings.rs"), defaults)?;
    fs::write(
        out.join("crawlora.key"),
        setting(&text, "MEOWWAVE_CRAWLORA_API_KEY"),
    )
}

#[test]
fn reads_exact_keys_and_preserves_equals_and_windows_paths() {
    let text = "\u{feff}OTHER_KEY=ignore\r\nKEY=\"abc==\"\r\nHOME_DIR=C:\\Music";
    assert_eq!(setting(text, "KEY"), "abc==");
    assert_eq!(setting(text, "HOME_DIR"), r"C:\Music");
    assert_eq!(setting(text, "MISSING"), "");
}
