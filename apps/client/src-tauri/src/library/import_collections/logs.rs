//! Device/profile-local diagnostics; never serialize the full checkpoint or credentials.
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    fs,
    io::Write,
    path::{Path, PathBuf},
};
use uuid::Uuid;

const MAX_EVENTS: usize = 24;
const MAX_JOB_EVENTS: usize = 64;

fn text(value: &Value, limit: usize) -> String {
    value
        .as_str()
        .unwrap_or_default()
        .chars()
        .take(limit)
        .collect()
}

fn code(value: &Value) -> Option<&str> {
    value.as_str().filter(|s| {
        (3..=64).contains(&s.len())
            && s.as_bytes()[0].is_ascii_uppercase()
            && s.bytes()
                .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == b'_')
    })
}

fn event(value: &Value) -> Option<Value> {
    let stage = value["stage"].as_str()?;
    if !matches!(
        stage,
        "job"
            | "preview"
            | "artist"
            | "track"
            | "lookup"
            | "publish"
            | "create_playlist"
            | "append_playlist"
            | "confirm"
            | "checkpoint"
    ) {
        return None;
    }
    let timestamp = value["at"].as_str().filter(|s| {
        s.len() <= 32
            && s.bytes()
                .all(|c| c.is_ascii_digit() || b"-:TZ.+".contains(&c))
    })?;
    let provider = value["provider"].as_str().filter(|s| {
        s.len() <= 32
            && s.bytes()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
    });
    let mut result = json!({ "at": timestamp, "stage": stage, "code": code(&value["code"])? });
    if let Some(provider) = provider {
        result["provider"] = json!(provider);
    }
    if let Some(count) = value["count"].as_u64() {
        result["count"] = json!(count);
    }
    if let Some(line) = value["line"].as_str() {
        result["line"] = json!(line.chars().take(128).collect::<String>());
    }
    Some(result)
}

fn events(value: &Value, max: usize) -> Vec<Value> {
    value
        .as_array()
        .into_iter()
        .flatten()
        .rev()
        .take(max)
        .filter_map(event)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect()
}

fn rows_by_id(value: &Value) -> BTreeMap<&str, &Value> {
    value
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|item| Some((item["line_id"].as_str()?, item)))
        .collect()
}

fn has_line(value: &Value, line: &str) -> bool {
    value
        .as_array()
        .is_some_and(|rows| rows.iter().any(|row| row.as_str() == Some(line)))
}

fn row_status(job: &Value, line: &str, imported: bool, preview: Option<&&Value>) -> &'static str {
    if imported {
        return "imported";
    }
    if preview.is_some_and(|item| item["state"] == "duplicate") {
        return "duplicate";
    }
    let lookup = &job["rows"][line];
    match job["yandexDone"][line].as_str() {
        Some("missing") => return "missing",
        Some("unavailable") => return "unavailable",
        Some("imported") => return "pending_append",
        _ => {}
    }
    if job["autoYandex"] == true {
        return if lookup["recordingId"].is_string() {
            "pending_append"
        } else {
            "pending"
        };
    }
    if job["selected"][line] == ""
        || (job["phase"] == "completed" && has_line(&job["result"]["skipped"], line))
    {
        return "skipped";
    }
    if has_line(&job["result"]["unresolved"], line)
        || (lookup.is_object()
            && !lookup["recordingId"].is_string()
            && !lookup["pending"].is_object()
            && lookup["choices"].as_array().is_some_and(Vec::is_empty))
    {
        return if lookup["partial"] == true
            || lookup["failed"] == true
            || lookup["disabled"] == true
        {
            "unavailable"
        } else {
            "missing"
        };
    }
    if job["selected"][line].is_string()
        || lookup["recordingId"].is_string()
        || preview.is_some_and(|item| item["state"] == "exact")
    {
        return "ready";
    }
    "pending"
}

fn report(job: &Value, id: Uuid) -> Value {
    let imported = rows_by_id(&job["result"]["imported"]);
    let preview = rows_by_id(&job["report"]["preview"]["items"]);
    let rows: Vec<Value> = job["items"]
        .as_array()
        .into_iter()
        .flatten()
        .take(1000)
        .enumerate()
        .filter_map(|(index, item)| {
            let line = item["line_id"].as_str()?;
            let artists: Vec<_> = item["artists"]
                .as_array()
                .into_iter()
                .flatten()
                .take(20)
                .map(|artist| text(artist, 300))
                .collect();
            let recording_id = imported
                .get(line)
                .and_then(|item| item["recording_id"].as_str())
                .and_then(|id| Uuid::parse_str(id).ok());
            Some(json!({
                "position": index + 1, "line": text(&item["line_id"], 128),
                "title": text(&item["title"], 300), "artists": artists,
                "album": text(&job["sourceAlbums"][line], 300),
                "status": row_status(job, line, imported.contains_key(line), preview.get(line)),
                "recording_id": recording_id,
                "events": events(&job["diagnostics"]["lines"][line], MAX_EVENTS),
            }))
        })
        .collect();
    json!({
        "version": 1, "job_id": id, "title": text(&job["title"], 200),
        "source": text(&job["source"], 16), "phase": text(&job["phase"], 20),
        "total": rows.len(), "imported": imported.len(),
        "events": events(&job["diagnostics"]["job"], MAX_JOB_EVENTS),
        "last_failure": event(&job["lastFailure"]), "tracks": rows,
    })
}

/// Reuse the audio-debug switch; disabled means no path is exposed,
/// no directory is created and no existing journal is touched.
pub(crate) fn directory(profile_database: &Path, device: Uuid, enabled: bool) -> Option<PathBuf> {
    if !enabled {
        return None;
    }
    Some(
        profile_database
            .parent()?
            .join("import-logs")
            .join(device.to_string()),
    )
}

pub(super) fn write(root: &Path, rows: &[Value]) -> std::io::Result<()> {
    fs::create_dir_all(root)?;
    for job in rows {
        let Some(id) = job["id"].as_str().and_then(|id| Uuid::parse_str(id).ok()) else {
            continue;
        };
        write_report(&root.join(format!("{id}.json")), &report(job, id))?;
    }
    Ok(())
}

/// Atomic replacement shared by playlist and local audio diagnostic reports.
pub(crate) fn write_report(path: &Path, report: &Value) -> std::io::Result<()> {
    let root = path.parent().ok_or(std::io::ErrorKind::InvalidInput)?;
    fs::create_dir_all(root)?;
    let bytes = serde_json::to_vec_pretty(report).map_err(std::io::Error::other)?;
    if fs::metadata(path).is_ok_and(|metadata| metadata.len() == bytes.len() as u64)
        && fs::read(path).is_ok_and(|old| old == bytes)
    {
        return Ok(());
    }
    let mut tmp = tempfile::NamedTempFile::new_in(root)?;
    tmp.write_all(&bytes)?;
    tmp.as_file().sync_all()?;
    tmp.persist(path).map_err(|error| error.error)?;
    Ok(())
}

// A compact status-history summary remains in the existing checkpoint
// even when file debugging is off. Full history lives only in the optional file.
pub(super) fn compact_history(jobs: &mut Value) {
    if let Some(rows) = jobs.as_array_mut() {
        for job in rows {
            if !job["diagnostics"].is_object() {
                continue;
            }
            let lines: BTreeMap<String, Vec<Value>> = job["diagnostics"]["lines"]
                .as_object()
                .into_iter()
                .flatten()
                .take(1000)
                .map(|(line, value)| (line.clone(), events(value, 6)))
                .filter(|(_, entries)| !entries.is_empty())
                .collect();
            job["diagnostics"] = json!({
                "job": events(&job["diagnostics"]["job"], 16), "lines": lines
            });
        }
    }
}

fn merge_events(mut old: Vec<Value>, stored: Vec<Value>, limit: usize) -> Vec<Value> {
    for item in stored {
        if !old.contains(&item) {
            old.push(item);
        }
    }
    old.sort_by(|a, b| a["at"].as_str().cmp(&b["at"].as_str()));
    if old.len() > limit {
        old.drain(..old.len() - limit);
    }
    old
}

// Checkpoints may already approach the 16 MiB limit. Keep history in the
// separate journal rather than enlarging the existing checkpoint budget.
pub(super) fn strip_history(jobs: &mut Value) {
    if let Some(rows) = jobs.as_array_mut() {
        for job in rows {
            if let Some(obj) = job.as_object_mut() {
                obj.remove("diagnostics");
            }
        }
    }
}

pub(super) fn restore_history(root: &Path, jobs: &mut Value) {
    let Some(rows) = jobs.as_array_mut() else {
        return;
    };
    for job in rows {
        let Some(id) = job["id"].as_str().and_then(|id| Uuid::parse_str(id).ok()) else {
            continue;
        };
        let path = root.join(format!("{id}.json"));
        let Ok(file) = fs::File::open(path) else {
            continue;
        };
        use std::io::Read;
        let Ok(value) = serde_json::from_reader::<_, Value>(file.take(16 * 1024 * 1024)) else {
            continue;
        };
        if value["job_id"].as_str() != Some(id.to_string().as_str()) || value["version"] != 1 {
            continue;
        }
        // Validate the log again when loading it from disk. Status/IDs
        // always come from the authoritative SQLite checkpoint, not this file.
        let mut lines: BTreeMap<String, Vec<Value>> = value["tracks"]
            .as_array()
            .into_iter()
            .flatten()
            .take(1000)
            .filter_map(|row| {
                Some((
                    row["line"].as_str()?.to_owned(),
                    events(&row["events"], MAX_EVENTS),
                ))
            })
            .filter(|(_, events)| !events.is_empty())
            .collect();
        if let Some(stored) = job["diagnostics"]["lines"].as_object() {
            for (line, value) in stored {
                let prior = lines.remove(line).unwrap_or_default();
                lines.insert(
                    line.clone(),
                    merge_events(prior, events(value, MAX_EVENTS), MAX_EVENTS),
                );
            }
        }
        let job_events = merge_events(
            events(&value["events"], MAX_JOB_EVENTS),
            events(&job["diagnostics"]["job"], MAX_JOB_EVENTS),
            MAX_JOB_EVENTS,
        );
        job["diagnostics"] = json!({ "job": job_events, "lines": lines });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn debug_disabled_does_not_create_or_touch_files_and_keeps_summary() {
        let root = tempfile::tempdir().unwrap();
        let db = root.path().join("sync.sqlite");
        let device = Uuid::new_v4();
        let id = Uuid::new_v4();
        assert!(directory(&db, device, false).is_none());
        assert!(!root.path().join("import-logs").exists());
        let path = directory(&db, device, true).unwrap();
        let mut jobs = json!([{
            "id": id, "title":"Fixture", "items":[{"line_id":"one","title":"Track"}],
            "diagnostics":{"lines":{"one":[{"at":"2026-12-23T03:00:00Z","stage":"lookup","code":"PROVIDER_NO_MATCH"}]}},
            "lastFailure":{"at":"2026-12-23T03:00:00Z","stage":"lookup","code":"SERVICE_UNAVAILABLE"}
        }]);
        compact_history(&mut jobs);
        assert_eq!(
            jobs[0]["diagnostics"]["lines"]["one"][0]["code"],
            "PROVIDER_NO_MATCH"
        );
        assert_eq!(jobs[0]["lastFailure"]["code"], "SERVICE_UNAVAILABLE");
        write(&path, jobs.as_array().unwrap()).unwrap();
        let file = path.join(format!("{id}.json"));
        let before = fs::read(&file).unwrap();
        assert!(directory(&db, device, false).is_none());
        assert_eq!(fs::read(&file).unwrap(), before);
        jobs[0]["diagnostics"]["lines"]["one"] = json!([
            {"at":"2026-12-23T03:01:00Z","stage":"track","code":"NO_MATCH"}
        ]);
        restore_history(&path, &mut jobs);
        assert_eq!(
            jobs[0]["diagnostics"]["lines"]["one"][0]["code"],
            "PROVIDER_NO_MATCH"
        );
        assert_eq!(
            jobs[0]["diagnostics"]["lines"]["one"][1]["code"],
            "NO_MATCH"
        );
    }

    #[test]
    fn logs_only_allowed_fields_and_preserves_prior_file() {
        let root = tempfile::tempdir().unwrap();
        let id = Uuid::new_v4();
        let job = json!({
            "id":id, "title":"Fixture", "source":"json", "phase":"error", "autoYandex":true,
            "items":[{"line_id":"one","title":"Track","artists":["Artist"],"provider_ref":"TOKEN_DO_NOT_LOG"}],
            "sourceAlbums":{"one":"Album"},
            "yandexDone":{"one":"imported"}, "result":{"imported":[]},
            "diagnostics":{"lines":{"one":[{"at":"2026-12-23T03:00:00Z","stage":"append_playlist","code":"TRACK_NOT_FOUND","secret":"TOKEN_DO_NOT_LOG"}]}},
            "lastFailure":{"at":"2026-12-23T03:00:00Z","stage":"append_playlist","code":"TRACK_NOT_FOUND","line":"one"},
        });
        write(root.path(), &[job.clone(), json!({"id":"../../escape"})]).unwrap();
        let path = root.path().join(format!("{id}.json"));
        let file = fs::read_to_string(&path).unwrap();
        assert!(!file.contains("TOKEN_DO_NOT_LOG"));
        let value: Value = serde_json::from_str(&file).unwrap();
        assert_eq!(value["tracks"][0]["status"], "pending_append");
        assert_eq!(value["tracks"][0]["events"][0]["code"], "TRACK_NOT_FOUND");
        assert_eq!(value["last_failure"]["line"], "one");
        assert_eq!(fs::read_dir(root.path()).unwrap().count(), 1);
        let mut checkpoint = json!([job]);
        strip_history(&mut checkpoint);
        assert!(checkpoint[0]["diagnostics"].is_null());
        restore_history(root.path(), &mut checkpoint);
        assert_eq!(
            checkpoint[0]["diagnostics"]["lines"]["one"][0]["code"],
            "TRACK_NOT_FOUND"
        );
        assert_eq!(checkpoint[0]["yandexDone"]["one"], "imported");
        write(root.path(), &[]).unwrap();
        assert_eq!(fs::read_to_string(path).unwrap(), file);
    }
}
