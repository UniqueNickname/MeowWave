use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read},
    mem::size_of,
    os::windows::{
        fs::{MetadataExt, OpenOptionsExt},
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
        process::CommandExt,
    },
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    ptr::null,
};

use serde::Deserialize;
use sha2::{Digest, Sha256};
use windows_sys::Win32::System::{
    JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation,
        SetInformationJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
        JOB_OBJECT_LIMIT_ACTIVE_PROCESS, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
        JOB_OBJECT_LIMIT_PROCESS_MEMORY,
    },
    Threading::{BELOW_NORMAL_PRIORITY_CLASS, CREATE_NO_WINDOW},
};

const OUTPUT_LIMIT: usize = 96 * 1024;
const PACKAGE_FILE_LIMIT: u64 = 2 * 1024 * 1024 * 1024;
const MEMORY_LIMIT: usize = 1024 * 1024 * 1024;

#[derive(Clone, Deserialize)]
pub(super) struct Manifest {
    runtime: String,
    windows: Windows,
}

#[derive(Clone, Deserialize)]
struct Windows {
    runner_sha256: String,
    onnxruntime_sha256: String,
    #[serde(default)]
    directml: bool,
}

pub(super) struct Package {
    directory: PathBuf,
    _verified: Vec<File>,
    directml: bool,
}

impl Package {
    pub(super) fn load(directory: &Path, digest: &str, manifest: &Manifest) -> io::Result<Self> {
        if manifest.runtime != "onnxruntime" {
            return Err(invalid());
        }
        let directory = directory.canonicalize()?;
        let mut verified = Vec::new();
        for (name, expected) in [
            (
                "meowwave-analyzer.exe",
                manifest.windows.runner_sha256.as_str(),
            ),
            ("audio.onnx", digest),
            (
                "onnxruntime.dll",
                manifest.windows.onnxruntime_sha256.as_str(),
            ),
        ] {
            if !digest_format(expected) {
                return Err(invalid());
            }
            let file = open_no_write(&directory.join(name), false)?;
            let mut reader = file.try_clone()?;
            if hex(&hash(&mut reader, PACKAGE_FILE_LIMIT)?) != expected {
                return Err(invalid());
            }
            verified.push(file);
        }
        Ok(Self {
            directory,
            _verified: verified,
            directml: manifest.windows.directml,
        })
    }

    pub(super) fn launch(&self, input: &Path, gpu: bool) -> io::Result<AnalysisProcess> {
        let job = job_object()?;
        let provider = if gpu && self.directml {
            "directml"
        } else {
            "cpu"
        };
        // Media Foundation uses the Windows system directory to locate codecs.
        let system_root = std::env::var_os("SystemRoot").ok_or_else(invalid)?;
        let mut child = Command::new(self.directory.join("meowwave-analyzer.exe"))
            .current_dir(&self.directory)
            .creation_flags(BELOW_NORMAL_PRIORITY_CLASS | CREATE_NO_WINDOW)
            .env_clear()
            .env("SystemRoot", &system_root)
            .env("WINDIR", system_root)
            .arg("--model")
            .arg(self.directory.join("audio.onnx"))
            .arg("--audio")
            .arg(input)
            .args(["--provider", provider, "--threads", "1", "--format", "json"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        if unsafe { AssignProcessToJobObject(job.as_raw_handle(), child.as_raw_handle()) } == 0 {
            let error = io::Error::last_os_error();
            let _ = child.kill();
            let _ = child.wait();
            return Err(error);
        }
        let stdout = child.stdout.take().ok_or_else(invalid)?;
        let output = tauri::async_runtime::spawn_blocking(move || {
            let mut bytes = Vec::new();
            stdout
                .take((OUTPUT_LIMIT + 1) as u64)
                .read_to_end(&mut bytes)?;
            if bytes.len() > OUTPUT_LIMIT {
                return Err(invalid());
            }
            Ok(bytes)
        });
        Ok(AnalysisProcess {
            child,
            _job: job,
            output: Some(output),
        })
    }
}

fn job_object() -> io::Result<OwnedHandle> {
    let handle = unsafe { CreateJobObjectW(null(), null()) };
    if handle.is_null() {
        return Err(io::Error::last_os_error());
    }
    let owned = unsafe { OwnedHandle::from_raw_handle(handle) };
    let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
    limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE
        | JOB_OBJECT_LIMIT_PROCESS_MEMORY
        | JOB_OBJECT_LIMIT_ACTIVE_PROCESS;
    limits.BasicLimitInformation.ActiveProcessLimit = 1;
    limits.ProcessMemoryLimit = MEMORY_LIMIT;
    let set = unsafe {
        SetInformationJobObject(
            owned.as_raw_handle(),
            JobObjectExtendedLimitInformation,
            (&mut limits as *mut JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
            size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
        )
    };
    if set == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(owned)
}

pub(super) struct AnalysisProcess {
    child: Child,
    _job: OwnedHandle,
    output: Option<tauri::async_runtime::JoinHandle<io::Result<Vec<u8>>>>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Output {
    vector: Vec<f32>,
}

impl AnalysisProcess {
    pub(super) async fn result(&mut self, dim: usize) -> io::Result<Option<Vec<f32>>> {
        let Some(status) = self.child.try_wait()? else {
            return Ok(None);
        };
        if !status.success() {
            return Err(io::Error::other(format!("analyzer exited with {status}")));
        }
        let bytes = self
            .output
            .take()
            .ok_or_else(invalid)?
            .await
            .map_err(|_| invalid())??;
        let output: Output = serde_json::from_slice(&bytes).map_err(|_| invalid())?;
        if output.vector.len() != dim
            || !output.vector.iter().all(|v| v.is_finite())
            || !output.vector.iter().any(|v| *v != 0.0)
        {
            return Err(invalid());
        }
        Ok(Some(output.vector))
    }
}

impl Drop for AnalysisProcess {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn open_no_write(path: &Path, allow_delete: bool) -> io::Result<File> {
    if fs::symlink_metadata(path)?.file_attributes() & 0x400 != 0 {
        return Err(invalid());
    }
    let share = if allow_delete { 1 | 4 } else { 1 };
    OpenOptions::new().read(true).share_mode(share).open(path)
}

pub(super) fn open_read_lease(path: &Path) -> io::Result<File> {
    open_no_write(path, true)
}

pub(super) fn digest_format(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

pub(super) fn hash(reader: &mut File, limit: u64) -> io::Result<[u8; 32]> {
    let size = reader.metadata()?.len();
    if size == 0 || size > limit {
        return Err(invalid());
    }
    let mut digest = Sha256::new();
    let mut buffer = [0; 65536];
    let mut remaining = size;
    while remaining > 0 {
        let end = buffer.len().min(remaining as usize);
        let count = reader.read(&mut buffer[..end])?;
        if count == 0 {
            return Err(invalid());
        }
        digest.update(&buffer[..count]);
        remaining -= count as u64;
    }
    Ok(digest.finalize().into())
}

pub(super) fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    let mut result = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        let _ = write!(result, "{byte:02x}");
    }
    result
}

fn invalid() -> io::Error {
    io::ErrorKind::InvalidData.into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_a_changed_runtime_artifact() {
        let package = tempfile::tempdir().unwrap();
        let runner = b"fixture runner bytes";
        let model = b"fixture model bytes";
        let dll = b"fixture runtime bytes";
        fs::write(package.path().join("meowwave-analyzer.exe"), runner).unwrap();
        fs::write(package.path().join("audio.onnx"), model).unwrap();
        fs::write(package.path().join("onnxruntime.dll"), dll).unwrap();
        let manifest = Manifest {
            runtime: "onnxruntime".into(),
            windows: Windows {
                runner_sha256: hex(&Sha256::digest(runner)),
                onnxruntime_sha256: hex(&Sha256::digest(dll)),
                directml: false,
            },
        };
        let digest = hex(&Sha256::digest(model));
        assert!(Package::load(package.path(), &digest, &manifest).is_ok());
        fs::write(package.path().join("onnxruntime.dll"), b"modified").unwrap();
        assert!(Package::load(package.path(), &digest, &manifest).is_err());
    }

    #[tokio::test]
    #[ignore = "requires the built Windows CLAP package and three local audio fixtures"]
    async fn real_clap_package_runs_inside_the_worker_job_object() {
        #[derive(Deserialize)]
        struct Definition {
            artifact_digest: String,
            dim: usize,
            manifest: Manifest,
        }

        let bundle = PathBuf::from(std::env::var_os("MEOWWAVE_CLAP_TEST_BUNDLE").unwrap());
        let definition: Definition =
            serde_json::from_slice(&fs::read(bundle.join("model.json")).unwrap()).unwrap();
        let fixture_directory =
            PathBuf::from(std::env::var_os("MEOWWAVE_CLAP_TEST_AUDIO").unwrap());
        let package = Package::load(
            &bundle.join("analysis").join(&definition.artifact_digest),
            &definition.artifact_digest,
            &definition.manifest,
        )
        .unwrap();
        assert_eq!(definition.dim, 512);

        let timer = tokio::time::Instant::now();
        let mut vectors = Vec::new();
        for name in ["tone.mp3", "tone.m4a", "noise.flac"] {
            let path = fixture_directory.join(name).canonicalize().unwrap();
            let _lease = open_read_lease(&path).unwrap();
            // A GPU preference must not prevent a CPU-only package from running.
            let mut process = package.launch(&path, true).unwrap();
            let vector = tokio::time::timeout(std::time::Duration::from_secs(30), async {
                loop {
                    if let Some(vector) = process.result(definition.dim).await.unwrap() {
                        break vector;
                    }
                    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
                }
            })
            .await
            .unwrap();
            let norm: f32 = vector.iter().map(|value| value * value).sum();
            assert!((norm - 1.0).abs() < 0.00001);
            vectors.push(vector);
        }
        let cosine = |a: usize, b: usize| -> f32 {
            vectors[a].iter().zip(&vectors[b]).map(|(x, y)| x * y).sum()
        };
        println!(
            "CLAP package: three tracks in {:.2}s, cross-encoding similarity {:.4}, tone-to-noise {:.4}",
            timer.elapsed().as_secs_f64(), cosine(0, 1), cosine(0, 2)
        );
        assert!(cosine(0, 1) > cosine(0, 2) + 0.10);
    }
}
