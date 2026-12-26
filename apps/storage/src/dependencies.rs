//! Downloader dependency probes shared by doctor and worker capability reporting.
use std::{
    env,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

pub struct DependencyCheck {
    pub program: PathBuf,
    pub available: bool,
}

pub struct DependencyReport {
    pub ffmpeg: DependencyCheck,
    pub ffprobe: DependencyCheck,
    pub ytdlp: DependencyCheck,
    pub flacora: bool,
}

#[derive(Clone, Copy)]
enum Tool {
    Ffmpeg,
    Ffprobe,
    Ytdlp,
}

impl Tool {
    fn version_command(self, program: &Path) -> Command {
        let version_argument = match self {
            Self::Ffmpeg | Self::Ffprobe => "-version",
            Self::Ytdlp => "--version",
        };
        let mut command = Command::new(program);
        command
            .arg(version_argument)
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        command
    }

    fn probe(self, program: PathBuf) -> DependencyCheck {
        let available = self
            .version_command(&program)
            .status()
            .is_ok_and(|status| status.success());
        DependencyCheck { program, available }
    }
}

fn ffmpeg_path() -> PathBuf {
    PathBuf::from(env::var_os("MEOWWAVE_FFMPEG_PATH").unwrap_or_else(|| "ffmpeg".into()))
}

fn ffprobe_program(configured: Option<PathBuf>, ffmpeg: &Path) -> PathBuf {
    if let Some(program) = configured {
        return program;
    }
    let name = if ffmpeg
        .extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("exe"))
    {
        "ffprobe.exe"
    } else {
        "ffprobe"
    };
    let sibling = ffmpeg.with_file_name(name);
    if sibling.is_file() {
        sibling
    } else {
        PathBuf::from("ffprobe")
    }
}

/// Resolve FFprobe without spawning a process so diagnostics and media
/// validation agree. An explicit path takes precedence over FFmpeg's sibling.
pub fn ffprobe_path() -> PathBuf {
    ffprobe_program(
        env::var_os("MEOWWAVE_FFPROBE_PATH").map(PathBuf::from),
        &ffmpeg_path(),
    )
}

/// Probe the configured executables and Flacora extensions.
/// Missing executables and failed version commands are reported, not fatal.
pub fn probe_dependencies() -> DependencyReport {
    let ffmpeg = ffmpeg_path();
    let ffprobe = ffprobe_path();
    let ytdlp =
        PathBuf::from(env::var_os("MEOWWAVE_YTDLP_PATH").unwrap_or_else(|| "yt-dlp".into()));
    DependencyReport {
        ffmpeg: Tool::Ffmpeg.probe(ffmpeg),
        ffprobe: Tool::Ffprobe.probe(ffprobe),
        ytdlp: Tool::Ytdlp.probe(ytdlp),
        flacora: meowwave_native_music::flacora_configured(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsStr;

    #[test]
    fn version_commands_use_each_tools_supported_argument() {
        for (tool, program, argument) in [
            (Tool::Ffmpeg, "ffmpeg", "-version"),
            (Tool::Ffprobe, "ffprobe", "-version"),
            (Tool::Ytdlp, "yt-dlp", "--version"),
        ] {
            let command = tool.version_command(Path::new(program));
            assert_eq!(command.get_program(), OsStr::new(program));
            assert_eq!(
                command.get_args().collect::<Vec<_>>(),
                [OsStr::new(argument)]
            );
        }
    }

    #[test]
    fn ffprobe_uses_the_configured_ffmpeg_directory_on_windows_too() {
        let directory = tempfile::tempdir().unwrap();
        let ffmpeg = directory.path().join("ffmpeg.exe");
        let ffprobe = directory.path().join("ffprobe.exe");
        assert_eq!(ffprobe_program(None, &ffmpeg), PathBuf::from("ffprobe"));
        std::fs::write(&ffprobe, b"fixture").unwrap();
        assert_eq!(ffprobe_program(None, &ffmpeg), ffprobe);
        let explicit = directory.path().join("custom-ffprobe");
        assert_eq!(ffprobe_program(Some(explicit.clone()), &ffmpeg), explicit);
    }

    #[test]
    fn missing_version_command_is_reported_as_unavailable() {
        let directory = tempfile::tempdir().unwrap();
        let program = directory.path().join("missing-executable");
        let check = Tool::Ffmpeg.probe(program.clone());
        assert_eq!(check.program, program);
        assert!(!check.available);
    }
}
