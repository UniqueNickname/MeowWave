//! Windows-only optional Real-ESRGAN NCNN/Vulkan process, a single job at a
//! time. Never runs a CPU fallback or retains a GPU model between jobs.
use super::*;
use crate::{auth::Role, library::local_profile::profile_scope};
use serde::Deserialize;
use serde_json::json;
use std::{
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};
use tokio::process::Command;

#[derive(Deserialize)]
struct Claim {
    job: Option<Job>,
}
#[derive(Deserialize)]
struct Job {
    source_digest: String,
    lease_until: i64,
    grant: Grant,
}
#[derive(Deserialize)]
struct Ticket {
    upload: Option<Upload>,
}

fn executable() -> Option<PathBuf> {
    let configured = std::env::var_os("MEOWWAVE_ARTWORK_UPSCALER").map(PathBuf::from);
    let installed = std::env::var_os("LOCALAPPDATA")
        .map(|root| {
            PathBuf::from(root)
                .join("MeowWave")
                .join("tools")
                .join("realesrgan-20220424")
                .join("realesrgan-ncnn-vulkan.exe")
        })
        .filter(|path| path.is_file());
    let path = configured.or(installed).or_else(|| {
        std::env::var_os("PATH").and_then(|p| {
            std::env::split_paths(&p)
                .map(|dir| dir.join("realesrgan-ncnn-vulkan.exe"))
                .find(|p| p.is_file())
        })
    })?;
    let models = path.parent()?.join("models");
    let model = match std::env::var("MEOWWAVE_ARTWORK_UPSCALE_MODEL").as_deref() {
        Ok("anime") => "realesrgan-x4plus-anime",
        _ => "realesrgan-x4plus",
    };
    (path.is_absolute()
        && path.is_file()
        && models.join(format!("{model}.bin")).is_file()
        && models.join(format!("{model}.param")).is_file())
    .then_some(path)
}

async fn memory_available() -> bool {
    let result = tokio::time::timeout(
        Duration::from_secs(2),
        Command::new("nvidia-smi")
            .creation_flags(0x08000000)
            .kill_on_drop(true)
            .args(["--query-gpu=memory.free", "--format=csv,noheader,nounits"])
            .output(),
    )
    .await;
    // If NVIDIA reports actual free memory, leave at least 1.5 GiB for tiled
    // inference. Other Vulkan devices can still run the same bounded model.
    match result {
        Ok(Ok(output)) if output.status.success() => String::from_utf8_lossy(&output.stdout)
            .lines()
            .next()
            .and_then(|value| value.trim().parse::<u64>().ok())
            .is_some_and(|free| free >= 1536),
        _ => true,
    }
}

async fn upscale(exe: &Path, original: Vec<u8>) -> Option<Vec<u8>> {
    let temp = tempfile::tempdir().ok()?;
    let input = temp.path().join("source.png");
    let output = temp.path().join("result.png");
    let source = input.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let image = bitmap(&original)?;
        let image = if image.width().max(image.height()) > 1024 {
            image.thumbnail(1024, 1024)
        } else {
            image
        };
        image.save_with_format(source, ImageFormat::Png).ok()
    })
    .await
    .ok()
    .flatten()?;
    let models = exe.parent()?.join("models");
    let model = match std::env::var("MEOWWAVE_ARTWORK_UPSCALE_MODEL").as_deref() {
        Ok("anime") => "realesrgan-x4plus-anime",
        _ => "realesrgan-x4plus",
    };
    let status = tokio::time::timeout(
        Duration::from_secs(65),
        Command::new(exe)
            .creation_flags(0x08004000)
            .kill_on_drop(true)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .arg("-i")
            .arg(input)
            .arg("-o")
            .arg(&output)
            .arg("-m")
            .arg(models)
            .args(["-n", model, "-s", "4", "-t", "128", "-j", "1:1:1"])
            .status(),
    )
    .await
    .ok()?
    .ok()?;
    if !status.success() {
        return None;
    }
    tauri::async_runtime::spawn_blocking(move || {
        if std::fs::metadata(&output).ok()?.len() > 64 * 1024 * 1024 {
            return None;
        }
        let mut reader = ImageReader::open(output).ok()?;
        let mut limits = Limits::default();
        limits.max_image_width = Some(8192);
        limits.max_image_height = Some(8192);
        limits.max_alloc = Some(256 * 1024 * 1024);
        reader.limits(limits);
        let image = reader.decode().ok()?;
        for size in [2048, 1536, 1024] {
            let scaled = if image.width().max(image.height()) > size {
                image.thumbnail(size, size)
            } else {
                image.clone()
            };
            let mut result = Cursor::new(Vec::new());
            scaled.write_to(&mut result, ImageFormat::WebP).ok()?;
            let bytes = result.into_inner();
            if bytes.len() <= LIMIT {
                return Some(bytes);
            }
        }
        None
    })
    .await
    .ok()
    .flatten()
}

pub(super) async fn pass(state: &AuthClient) -> Result<(), AuthError> {
    let Some(exe) = executable() else {
        return Ok(());
    };
    let scope = profile_scope(state).await?;
    let claim: Claim = {
        let mut current = state.lock_session().await;
        let session = matching_session(&mut current, state, &scope)?;
        if !matches!(session.user.role, Role::Admin) {
            return Ok(());
        }
        session
            .request_json(state, "v1/storage/background-artwork/claim", 16384, |url| {
                state.http.post(url)
            })
            .await?
    };
    let Some(job) = claim.job else {
        return Ok(());
    };
    if !memory_available().await {
        return Ok(());
    }
    let Some(original) = transfer(job.grant).await.and_then(|data| decode(&data)) else {
        return Ok(());
    };
    if digest(&original) != job.source_digest {
        return Err(AuthError::UnexpectedResponse);
    }
    hold_profile_scope(state, &scope).await?;
    let Some(bytes) = upscale(&exe, original).await else {
        return Ok(());
    };
    hold_profile_scope(state, &scope).await?;
    let result_digest = digest(&bytes);
    let ticket: Ticket = {
        let mut current = state.lock_session().await;
        let session = matching_session(&mut current, state, &scope)?;
        session.request_json(state,"v1/storage/background-artwork/result-ticket",8192,|url|state.http.post(url).json(&json!({
            "source_digest":job.source_digest,"lease_until":job.lease_until,"digest":result_digest,"size_bytes":bytes.len()
        }))).await?
    };
    if let Some(grant) = ticket.upload {
        upload(state, &scope, grant, bytes).await?;
    }
    Ok(())
}
