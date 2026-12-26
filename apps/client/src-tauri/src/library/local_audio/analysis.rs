//! Windows-only analysis of verified permanent downloads.

use std::{
    fs::File,
    path::PathBuf,
    time::{Duration, Instant},
};

use serde::Deserialize;
use serde_json::{json, Value};
use uuid::Uuid;

use super::{AuthClient, LocalAudioProfile};
use crate::{
    auth::{api::send_json_bounded, endpoint, AuthError},
    library::profile_db,
};

pub(crate) mod activity;
mod pool;
mod runtime;
pub(crate) mod settings;
mod slots;
#[cfg(test)]
mod tests;
mod timing;

const BASE: &str = "v1/me/embedding-analysis";
const SCAN: Duration = Duration::from_secs(8);
const MAX_RUNTIME: Duration = Duration::from_secs(300);
const RESP_LIMIT: usize = 96 * 1024;

#[derive(Deserialize)]
struct ActiveModel {
    model: Option<Model>,
    // Older servers omit this field; retain compatibility.
    parallelism_limit: Option<u8>,
}

#[derive(Deserialize)]
struct Model {
    id: String,
    version: String,
    dim: usize,
    artifact_digest: String,
    manifest: runtime::Manifest,
}

#[derive(Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
enum Claim {
    Leased { id: Uuid, fence: i64 },
    Cached,
    Busy { reason: Option<String> },
}

struct Scope {
    path: PathBuf,
    device: Uuid,
}

impl Scope {
    async fn read(auth: &AuthClient) -> Option<Self> {
        let current = auth.lock_session().await;
        let session = current.as_ref().filter(|s| s.can_read_offline())?;
        Some(Self {
            path: profile_db::profile_path(&auth.data_root, &session.origin, session.user.id)
                .ok()?,
            device: session.device,
        })
    }

    async fn current(&self, auth: &AuthClient) -> bool {
        Self::read(auth)
            .await
            .is_some_and(|s| self.device == s.device && self.path == s.path)
    }

    async fn request<T: serde::de::DeserializeOwned>(
        &self,
        auth: &AuthClient,
        path: &str,
        body: Option<Value>,
    ) -> Result<T, AuthError> {
        let (origin, access) = {
            let current = auth.lock_session().await;
            let session = current
                .as_ref()
                .filter(|s| {
                    s.device == self.device
                        && s.can_read_offline()
                        && profile_db::profile_path(&auth.data_root, &s.origin, s.user.id)
                            .ok()
                            .as_ref()
                            == Some(&self.path)
                })
                .ok_or(AuthError::AuthSessionExpired)?;
            (session.origin.clone(), session.access.clone())
        };
        let url = endpoint(&origin, path)?;
        let request = match body {
            None => auth.http.get(url),
            Some(body) => auth.http.post(url).json(&body),
        };
        let result = send_json_bounded(
            request
                .bearer_auth(access.as_str())
                .timeout(Duration::from_secs(8)),
            RESP_LIMIT,
        )
        .await;
        auth.note_transport(&result);
        result
    }
}

#[derive(Default)]
pub(crate) struct ModelProbe {
    checked: Option<Instant>,
}

fn paused(auth: &AuthClient) -> bool {
    auth.data_root.join("analysis").join("paused").exists()
}

pub(crate) async fn analyze_next(auth: &AuthClient, probe: &mut ModelProbe) -> Result<(), ()> {
    let root = auth.data_root.join("analysis");
    let Some(scope) = Scope::read(auth).await else {
        return Ok(());
    };
    let parallelism = {
        let mut profile = LocalAudioProfile::open(auth, Some(&scope.path))
            .await
            .map_err(|_| ())?;
        if profile.device != scope.device {
            return Err(());
        }
        let limit = settings::read(&mut profile.database, scope.device)
            .await
            .map_err(|_| ())?;
        auth.work
            .analysis_activity
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .begin(&scope, limit);
        limit
    };
    if paused(auth) {
        activity::phase(auth, "paused");
        return Ok(());
    }
    if !root.is_dir() {
        activity::phase(auth, "package_missing");
        return Ok(());
    }
    let has_audio = {
        let mut profile = LocalAudioProfile::open(auth, Some(&scope.path))
            .await
            .map_err(|_| ())?;
        sqlx::query_scalar::<_, bool>("SELECT EXISTS(SELECT 1 FROM managed_audio)")
            .fetch_one(&mut profile.database)
            .await
            .map_err(|_| ())?
    };
    if !has_audio {
        activity::phase(auth, "idle");
        return Ok(());
    }
    let known = auth
        .work
        .analysis_activity
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .current
        .as_ref()
        .and_then(|current| current.model_key.clone());
    if probe
        .checked
        .is_some_and(|checked| checked.elapsed() < Duration::from_secs(300))
    {
        if let Some(key) = known {
            if !has_pending(auth, &scope, &key).await? {
                activity::phase(auth, "idle");
                return Ok(());
            }
        }
    }
    let model: ActiveModel = match scope.request(auth, &format!("{BASE}/model"), None).await {
        Ok(model) => {
            probe.checked = Some(Instant::now());
            model
        }
        Err(error) => {
            activity::phase(
                auth,
                if error == AuthError::AuthForbidden {
                    "not_trusted"
                } else {
                    "server_unavailable"
                },
            );
            return Ok(());
        }
    };
    let server_limit = model.parallelism_limit;
    auth.work
        .analysis_activity
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .server_limit(server_limit);
    if server_limit == Some(0) {
        activity::phase(auth, "server_capacity_disabled");
        return Ok(());
    }
    let Some(model) = model
        .model
        .filter(|m| (1..=2048).contains(&m.dim) && runtime::digest_format(&m.artifact_digest))
    else {
        auth.work
            .analysis_activity
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .model(None);
        activity::phase(auth, "model_missing");
        return Ok(());
    };
    let key = serde_json::to_string(&(&model.id, &model.version, &model.artifact_digest))
        .map_err(|_| ())?;
    auth.work
        .analysis_activity
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .model(Some(key.clone()));
    let package_dir = root.join(&model.artifact_digest);
    if !package_dir.is_dir() {
        activity::phase(auth, "package_missing");
        return Ok(());
    }
    // Avoid rehashing the model on every idle tick.
    if !has_pending(auth, &scope, &key).await? {
        activity::phase(auth, "idle");
        return Ok(());
    }
    let digest = model.artifact_digest.clone();
    let manifest = model.manifest.clone();
    let package = match tauri::async_runtime::spawn_blocking(move || {
        runtime::Package::load(&package_dir, &digest, &manifest)
    })
    .await
    {
        Ok(Ok(package)) => package,
        _ => {
            activity::phase(auth, "package_invalid");
            return Ok(());
        }
    };
    if paused(auth) || !scope.current(auth).await {
        activity::phase(auth, "paused");
        return Ok(());
    }
    activity::phase(auth, "claiming");
    pool::run(auth, &scope, &model, &package, &key, parallelism).await
}

async fn has_pending(auth: &AuthClient, scope: &Scope, model: &str) -> Result<bool, ()> {
    let mut profile = LocalAudioProfile::open(auth, Some(&scope.path))
        .await
        .map_err(|_| ())?;
    sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM managed_audio a LEFT JOIN local_embedding_analysis j
          ON j.device_id=?1 AND j.model_key=?2 AND j.recording_id=a.recording_id
          AND j.asset_id=a.asset_id
          WHERE j.recording_id IS NULL OR (j.complete=0 AND j.retry_after<=unixepoch()))",
    )
    .bind(scope.device.to_string())
    .bind(model)
    .fetch_one(&mut profile.database)
    .await
    .map_err(|_| ())
}

struct VerifiedFile {
    recording: Uuid,
    path: PathBuf,
    asset_id: String,
    digest: String,
    _read_lease: File,
}

async fn next_file(
    auth: &AuthClient,
    scope: &Scope,
    model: &str,
    slot: usize,
) -> Result<Option<VerifiedFile>, ()> {
    let mut profile = LocalAudioProfile::open(auth, Some(&scope.path))
        .await
        .map_err(|_| ())?;
    if profile.device != scope.device {
        return Err(());
    }
    let device = scope.device.to_string();
    let reserved = auth
        .work
        .analysis_activity
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .reserved();
    let row: Option<(String, String)> = sqlx::query_as(
        "SELECT a.recording_id, a.asset_id FROM managed_audio a
         LEFT JOIN local_embedding_analysis j
           ON j.device_id = ?1 AND j.model_key = ?2 AND j.recording_id = a.recording_id AND j.asset_id = a.asset_id
         WHERE (j.recording_id IS NULL OR (j.complete = 0 AND j.retry_after <= unixepoch()))
           AND a.recording_id NOT IN (SELECT value FROM json_each(?3))
         ORDER BY a.saved_at DESC, a.recording_id LIMIT 1",
    )
    .bind(&device).bind(model).bind(reserved).fetch_optional(&mut profile.database).await.map_err(|_| ())?;
    let Some((id, asset_id)) = row else {
        return Ok(None);
    };
    let recording = Uuid::parse_str(&id).map_err(|_| ())?;
    auth.work
        .analysis_activity
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .recording(slot, recording);
    sqlx::query(
        "INSERT INTO local_embedding_analysis VALUES (?1, ?2, ?3, ?4, 0, unixepoch() + 300)
         ON CONFLICT(device_id, recording_id, model_key) DO UPDATE SET asset_id = excluded.asset_id,
            complete = 0, retry_after = excluded.retry_after",
    )
    .bind(device)
    .bind(&id)
    .bind(&asset_id)
    .bind(model)
    .execute(&mut profile.database)
    .await
    .map_err(|_| ())?;
    let Some(asset) = profile.managed(recording).await.map_err(|_| ())? else {
        activity::slot_phase(auth, slot, "retry");
        return Ok(None);
    };
    let directory = profile.managed_directory().map_err(|_| ())?;
    let path = super::managed::asset_path(&directory, &asset.extension, &asset.relative_path)
        .map_err(|_| ())?;
    drop(profile);
    let read = runtime::open_read_lease(&path).map_err(|_| ())?;
    if read.metadata().map_err(|_| ())?.len() != asset.size_bytes as u64 {
        activity::slot_phase(auth, slot, "retry");
        return Ok(None);
    }
    let hash = file_digest(&read).await?;
    if hash.as_slice() != asset.sha256 {
        activity::slot_phase(auth, slot, "retry");
        return Ok(None);
    }
    Ok(Some(VerifiedFile {
        recording,
        path,
        asset_id,
        digest: runtime::hex(&hash),
        _read_lease: read,
    }))
}

async fn file_digest(file: &File) -> Result<[u8; 32], ()> {
    let mut check = file.try_clone().map_err(|_| ())?;
    tauri::async_runtime::spawn_blocking(move || runtime::hash(&mut check, i64::MAX as u64))
        .await
        .map_err(|_| ())?
        .map_err(|_| ())
}

#[allow(clippy::too_many_arguments)]
async fn process(
    auth: &AuthClient,
    scope: &Scope,
    file: &VerifiedFile,
    package: &runtime::Package,
    id: Uuid,
    fence: i64,
    dim: usize,
    slot: usize,
) -> bool {
    let mut result = run(auth, scope, file, package, id, fence, dim, slot).await;
    if result.is_ok() {
        activity::slot_phase(auth, slot, "publishing");
        let still_ready = match LocalAudioProfile::open(auth, Some(&scope.path)).await {
            Ok(mut profile) => profile
                .managed(file.recording)
                .await
                .is_ok_and(|asset| asset.is_some_and(|asset| asset.asset_id == file.asset_id)),
            Err(_) => false,
        };
        let unchanged = if still_ready && !paused(auth) {
            match runtime::open_read_lease(&file.path) {
                Ok(read) => file_digest(&read)
                    .await
                    .is_ok_and(|hash| runtime::hex(&hash) == file.digest),
                Err(_) => false,
            }
        } else {
            false
        };
        if !unchanged {
            result = Err(true);
        }
    }
    let (action, vector) = match result {
        Ok(vector) => ("complete", Some(vector)),
        Err(true) => ("release", None),
        Err(false) => ("fail", None),
    };
    if vector.is_none() {
        activity::slot_phase(auth, slot, "retry");
    }
    let mut body = json!({ "fence": fence });
    if let Some(vector) = vector {
        body["vector"] = json!(vector);
    }
    let response: Result<Value, _> = scope
        .request(auth, &format!("{BASE}/claims/{id}/{action}"), Some(body))
        .await;
    match response {
        Ok(value) => value["state"] == "complete",
        Err(error) => {
            eprintln!(
                "Embedding analysis {}: {action} failed: {error:?}",
                file.recording
            );
            false
        }
    }
}

#[allow(clippy::too_many_arguments)]
async fn run(
    auth: &AuthClient,
    scope: &Scope,
    file: &VerifiedFile,
    package: &runtime::Package,
    id: Uuid,
    fence: i64,
    dim: usize,
    slot: usize,
) -> Result<Vec<f32>, bool> {
    let gpu = auth.data_root.join("analysis").join("directml").is_file();
    let mut process = package.launch(&file.path, gpu).map_err(|error| {
        eprintln!(
            "Embedding analysis {}: launch failed: {error}",
            file.recording
        );
        false
    })?;
    activity::slot_phase(auth, slot, "analyzing");
    let start = Instant::now();
    let mut renewed = start;
    loop {
        if paused(auth) || !file.path.is_file() || !scope.current(auth).await {
            return Err(true);
        }
        if start.elapsed() >= MAX_RUNTIME {
            eprintln!("Embedding analysis {}: analyzer timed out", file.recording);
            return Err(false);
        }
        if let Some(result) = process.result(dim).await.map_err(|error| {
            eprintln!(
                "Embedding analysis {}: analyzer failed: {error}",
                file.recording
            );
            false
        })? {
            return Ok(result);
        }
        if renewed.elapsed() >= Duration::from_secs(27) {
            let response: Result<Value, _> = scope
                .request(
                    auth,
                    &format!("{BASE}/claims/{id}/renew"),
                    Some(json!({"fence": fence})),
                )
                .await;
            if !response.is_ok_and(|value| value["state"] == "leased") {
                eprintln!(
                    "Embedding analysis {}: lease renewal failed",
                    file.recording
                );
                return Err(true);
            }
            renewed = Instant::now();
        }
        tokio::time::sleep(Duration::from_secs(2)).await;
    }
}
