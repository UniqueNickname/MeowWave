//! Optional local audio diagnostics. Never persist source paths or audio data.
use std::{
    path::PathBuf,
    time::{Duration, Instant},
};

use meowwave_native_music::local_audio_scan::ScanEnd;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sqlx::SqliteConnection;
use uuid::Uuid;

use super::{review, Response};
use crate::library::{import_collections::logs, local_profile::ProfileScope};

const MAX_ROWS: usize = 25_000;
const MAX_EVENTS: usize = 24;
const CHECKPOINT_INTERVAL: Duration = Duration::from_secs(10);

#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Phase {
    Analyzing,
    Paused,
    Analyzed,
    AnalysisFailed,
    Preparing,
    NoMatches,
    ImportQueued,
    ImportError,
}

#[derive(Deserialize)]
pub(crate) struct RowUpdate {
    index: usize,
    state: String,
    issue: Option<String>,
    #[serde(default)]
    events: Vec<Value>,
    #[serde(default)]
    keys: Value,
}

fn text(value: &Value, limit: usize) -> String {
    let value = value.as_str().unwrap_or_default();
    // Metadata may itself contain a path or URL. Don't persist such values.
    if value.contains("://")
        || value.contains('\\')
        || value.starts_with('/')
        || value.as_bytes().get(1) == Some(&b':')
    {
        return String::new();
    }
    value
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .filter(|value| !value.is_control())
        .take(limit)
        .collect()
}

fn names(value: &Value) -> Vec<String> {
    value
        .as_array()
        .into_iter()
        .flatten()
        .take(20)
        .map(|name| text(name, 128))
        .collect()
}

fn candidate(value: &Value) -> Value {
    json!({
        "title": text(&value["title"], 300),
        "artists": names(&value["artists"]),
        "album": text(&value["album"], 300),
        "duration_ms": value["duration_ms"].as_u64(),
        "provider": label(&value["provider"], false),
        "evidence": label(&value["evidence"], false),
        "title_key": text(&value["title_key"], 300),
        "credit_keys": names(&value["credit_keys"]),
        "album_key": text(&value["album_key"], 300),
    })
}

fn label(value: &Value, upper: bool) -> Option<&str> {
    value.as_str().filter(|value| {
        !value.is_empty()
            && value.len() <= 64
            && value.bytes().all(|c| {
                c.is_ascii_digit()
                    || c == b'_'
                    || c == b'-'
                    || if upper {
                        c.is_ascii_uppercase()
                    } else {
                        c.is_ascii_lowercase()
                    }
            })
    })
}

fn event(value: &Value) -> Option<Value> {
    let stage = value["stage"].as_str()?;
    if !matches!(
        stage,
        "digest"
            | "cache"
            | "index"
            | "ai"
            | "album"
            | "catalog"
            | "provider"
            | "fallback"
            | "result"
    ) {
        return None;
    }
    let code = label(&value["code"], true)?;
    let count = value["count"].as_u64();
    let timestamp = value["at"].as_str().filter(|value| {
        value.len() <= 32
            && value
                .bytes()
                .all(|c| c.is_ascii_digit() || b"-:TZ.+".contains(&c))
    });
    let mut result = json!({ "stage": stage, "code": code, "count": count, "at": timestamp });
    if value["candidate"].is_object() {
        result["candidate"] = candidate(&value["candidate"]);
    }
    Some(result)
}

pub(super) struct Report {
    path: PathBuf,
    document: Value,
    last_write: Instant,
    failed: bool,
}

impl Report {
    pub(super) fn start(scope: &ProfileScope, id: Uuid) -> Option<Self> {
        Self::start_enabled(scope, id, meowwave_native_music::search_trace::enabled())
    }

    fn start_enabled(scope: &ProfileScope, id: Uuid, enabled: bool) -> Option<Self> {
        let root = logs::directory(&scope.path, scope.device, enabled)?;
        let mut report = Self {
            path: root.join(format!("local-scan-{id}.json")),
            document: json!({
                "version": 1, "kind": "local_audio_scan", "scan_id": id,
                "phase": "scanning", "scan_end": null, "total": 0, "files": [],
            }),
            last_write: Instant::now(),
            failed: false,
        };
        report.flush();
        Some(report)
    }

    fn rows(&mut self) -> &mut Vec<Value> {
        self.document["files"].as_array_mut().expect("report rows")
    }

    fn flush(&mut self) {
        self.last_write = Instant::now();
        self.failed = logs::write_report(&self.path, &self.document).is_err();
    }

    fn checkpoint(&mut self) {
        if self.last_write.elapsed() >= CHECKPOINT_INTERVAL {
            self.flush();
        }
    }

    pub(super) fn scanned(&mut self, bytes: &[u8], flag: review::RowFlag) {
        let Ok(value) = serde_json::from_slice::<Value>(bytes) else {
            return;
        };
        let index = self.rows().len();
        if index >= MAX_ROWS {
            return;
        }
        let tags = &value["tags"];
        let normalized = json!({
            "title": text(&tags["title"], 300),
            "artists": names(&tags["artists"]),
            "album": text(&tags["album"], 300),
            "album_artists": names(&tags["album_artists"]),
            "composers": names(&tags["composers"]),
            "duration_ms": tags["duration_ms"].as_u64(),
            "disc": tags["disc"].as_u64(),
            "track": tags["track"].as_u64(),
        });
        let issues: Vec<_> = value["issues"]
            .as_array()
            .into_iter()
            .flatten()
            .take(16)
            .filter_map(|issue| label(issue, false))
            .collect();
        self.rows().push(json!({
            "index": index,
            "filename": text(&value["name"], 300),
            "tags": normalized,
            "scan_status": flag,
            "scan_issues": issues,
            "matching": null,
            "review_status": null,
        }));
        self.document["total"] = json!(index + 1);
        self.checkpoint();
    }

    pub(super) fn scan_end(&mut self, end: ScanEnd) {
        self.document["phase"] = json!("scanned");
        self.document["scan_end"] = json!(end);
        self.flush();
    }

    fn matching(&mut self, rows: Vec<RowUpdate>, phase: Option<Phase>) {
        for update in rows.into_iter().take(50) {
            let Some(row) = self.rows().get_mut(update.index) else {
                continue;
            };
            if !matches!(
                update.state.as_str(),
                "unique"
                    | "ambiguous"
                    | "unknown"
                    | "duplicate"
                    | "conflict"
                    | "insufficient"
                    | "pending"
            ) {
                continue;
            }
            let issue = update
                .issue
                .as_deref()
                .filter(|issue| matches!(*issue, "offline" | "catalog" | "sources" | "deferred"));
            let mut events = row["matching"]["events"]
                .as_array()
                .cloned()
                .unwrap_or_default();
            events.extend(update.events.iter().take(MAX_EVENTS).filter_map(event));
            if events.len() > MAX_EVENTS {
                events.drain(..events.len() - MAX_EVENTS);
            }
            row["matching"] = json!({
                "state": update.state, "issue": issue, "events": events,
                "keys": {
                    "title": text(&update.keys["title"], 300),
                    "artists": names(&update.keys["artists"]),
                    "album": text(&update.keys["album"], 300),
                },
            });
        }
        if let Some(phase) = phase {
            self.document["phase"] = json!(phase);
            self.flush();
        } else {
            self.checkpoint();
        }
    }

    pub(super) fn review(&mut self, draft: &review::Draft) {
        let Ok(value) = serde_json::to_value(draft) else {
            return;
        };
        let confirmed = value["confirmed"].as_array();
        let selected: std::collections::BTreeSet<_> = confirmed
            .into_iter()
            .flatten()
            .filter_map(|row| row["index"].as_u64())
            .collect();
        for row in self.rows() {
            let index = row["index"].as_u64().unwrap_or_default();
            let entry = &value["decisions"][index.to_string()];
            row["review_status"] = if selected.contains(&index) {
                json!("confirmed")
            } else if entry["excluded"] == true {
                json!("excluded")
            } else if confirmed.is_some() {
                json!("not_selected")
            } else if entry["choice"]["recording_id"].is_string() {
                json!("selected")
            } else {
                Value::Null
            };
        }
        if confirmed.is_some() {
            self.flush();
        } else {
            self.checkpoint();
        }
    }
}

pub(super) fn update(
    report: Option<&mut Report>,
    rows: Vec<RowUpdate>,
    phase: Option<Phase>,
) -> Response {
    if !meowwave_native_music::search_trace::enabled() {
        return Response::Diagnostics {
            path: None,
            failed: false,
        };
    }
    let Some(report) = report else {
        return Response::Diagnostics {
            path: None,
            failed: false,
        };
    };
    if !rows.is_empty() || phase.is_some() {
        report.matching(rows, phase);
    }
    Response::Diagnostics {
        path: Some(report.path.to_string_lossy().into_owned()),
        failed: report.failed,
    }
}

pub(super) fn copy_status(scope: &ProfileScope, job: Option<super::queue::Status>) -> Response {
    let log_path = logs::directory(
        &scope.path,
        scope.device,
        meowwave_native_music::search_trace::enabled(),
    )
    .and_then(|root| {
        let id = Uuid::parse_str(&job.as_ref()?.id).ok()?;
        let path = root.join(format!("local-copy-{id}.json"));
        path.is_file().then(|| path.to_string_lossy().into_owned())
    });
    Response::ImportStatus { job, log_path }
}

/// Durable queue report, rebuilt exclusively from real SQLite state and joined
/// to the scan report by scan_id and row index. No source path is selected.
pub(crate) async fn copy_report(
    scope: &ProfileScope,
    db: &mut SqliteConnection,
    id: &str,
    force: bool,
) {
    copy_report_enabled(
        scope,
        db,
        id,
        force,
        meowwave_native_music::search_trace::enabled(),
    )
    .await;
}

type CopyJobRow = (String, String, i64, bool, i64);
type CopyFileRow = (i64, String, Option<String>, i64);

async fn copy_report_enabled(
    scope: &ProfileScope,
    db: &mut SqliteConnection,
    id: &str,
    force: bool,
    enabled: bool,
) {
    let Some(root) = logs::directory(&scope.path, scope.device, enabled) else {
        return;
    };
    let Ok(job_id) = Uuid::parse_str(id) else {
        return;
    };
    let result: Result<Option<CopyJobRow>, _> = sqlx::query_as(
        "SELECT j.scan_id,j.state,COALESCE(j.scan_total,0),j.offer_to_storage,
                SUM(f.state IN ('done','failed','canceled'))
         FROM local_audio_import_jobs j JOIN local_audio_import_files f ON f.job_id=j.id
         WHERE j.id=? AND j.device_id=? GROUP BY j.id",
    )
    .bind(id)
    .bind(scope.device.to_string())
    .fetch_optional(&mut *db)
    .await;
    let Ok(Some((scan, state, scan_total, storage, completed))) = result else {
        return;
    };
    // Persist control changes and the terminal result, but avoid rewriting a
    // large JSON document on every successful copy.
    if !force && !matches!(state.as_str(), "finished" | "canceled") && completed % 25 != 0 {
        return;
    }
    let Ok(scan_id) = Uuid::parse_str(&scan) else {
        return;
    };
    let result: Result<Vec<CopyFileRow>, _> = sqlx::query_as(
        "SELECT f.ordinal,f.state,f.error,f.attempts FROM local_audio_import_files f
         JOIN local_audio_import_jobs j ON j.id=f.job_id
         WHERE j.id=? AND j.device_id=? ORDER BY f.ordinal LIMIT 25000",
    )
    .bind(id)
    .bind(scope.device.to_string())
    .fetch_all(&mut *db)
    .await;
    let Ok(rows) = result else {
        return;
    };
    let files: Vec<_> = rows
        .into_iter()
        .map(|(index, state, reason, attempts)| {
            json!({"index": index, "state": state, "error": reason, "attempts": attempts})
        })
        .collect();
    let report = json!({
        "version": 1, "kind": "local_audio_copy", "job_id": job_id, "scan_id": scan_id,
        "scan_report": format!("local-scan-{scan_id}.json"), "scan_total": scan_total,
        "offer_to_storage": storage, "state": state, "total": files.len(), "files": files,
    });
    let _ = logs::write_report(&root.join(format!("local-copy-{job_id}.json")), &report);
}

#[cfg(test)]
mod tests;
