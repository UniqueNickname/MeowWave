//! Diagnostic labels for the existing verified-file boundary; no raw paths or metadata.
use super::{Candidate, MAX_AUDIO};
use crate::{search_trace, ExternalTrack, MusicError, MusicProvider};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

pub(super) fn failure(phase: &'static str, reason: &'static str) -> MusicError {
    search_trace::event("flacora_validation_failure", || {
        json!({
            "phase": phase, "reason": reason,
        })
    });
    MusicError::ProviderFailed
}

pub(super) fn selected_file(output: &Path, events: &[Value]) -> Result<PathBuf, MusicError> {
    let saved: Vec<_> = events
        .iter()
        .filter(|e| e["event"] == "saved")
        .filter_map(|e| e["path"].as_str())
        .collect();
    let [saved] = saved.as_slice() else {
        search_trace::event(
            "flacora_saved_file_count",
            || json!({"valid_path_events": saved.len()}),
        );
        return Err(failure("saved_file", "expected_one_saved_path"));
    };
    let path = PathBuf::from(saved);
    let root = output
        .canonicalize()
        .map_err(|_| failure("saved_file", "output_directory_unavailable"))?;
    let path = if path.is_absolute() {
        path
    } else {
        root.join(path)
    };
    let canonical = path
        .canonicalize()
        .map_err(|_| failure("saved_file", "saved_path_unavailable"))?;
    let meta = std::fs::symlink_metadata(&path)
        .map_err(|_| failure("saved_file", "saved_file_metadata_failed"))?;
    if !canonical.starts_with(&root) {
        return Err(failure("saved_file", "outside_output_directory"));
    }
    if !meta.is_file() || meta.file_type().is_symlink() {
        return Err(failure("saved_file", "not_regular_file"));
    }
    if !(1..=MAX_AUDIO).contains(&meta.len()) {
        return Err(failure("saved_file", "size_out_of_bounds"));
    }
    if canonical
        .extension()
        .and_then(|x| x.to_str())
        .is_none_or(|x| !x.eq_ignore_ascii_case("flac"))
    {
        return Err(failure("saved_file", "unexpected_extension"));
    }
    // canonicalize() returns a verbatim path on Windows. Keep it for the
    // confinement check, but hand the player a normal path rooted at our own output.
    let relative = canonical
        .strip_prefix(&root)
        .map_err(|_| failure("saved_file", "outside_output_directory"))?;
    let selected = output.join(relative);
    if selected
        .canonicalize()
        .map_err(|_| failure("saved_file", "selected_path_unavailable"))?
        != canonical
    {
        return Err(failure("saved_file", "selected_path_changed"));
    }
    Ok(selected)
}

pub(super) fn verify(path: &Path, c: &Candidate) -> Result<(), MusicError> {
    let open =
        || std::fs::File::open(path).map_err(|_| failure("verification", "file_open_failed"));
    let audio = crate::audio_quality::measure(open()?)
        .ok_or_else(|| failure("verification", "media_measurement_failed"))?;
    if audio.codec != "flac" || audio.container != "flac" {
        return Err(failure("verification", "unexpected_audio_format"));
    }
    let tags = crate::local_audio_scan::read_layout_tags(open()?)
        .ok_or_else(|| failure("verification", "read_tags_failed"))?;
    let actual = ExternalTrack {
        provider: MusicProvider::Flacora,
        external_id: c.track.external_id.clone(),
        title: tags
            .title
            .ok_or_else(|| failure("verification", "missing_title_tag"))?,
        channel: None,
        artists: tags.artists,
        duration_ms: tags.duration_ms,
    };
    // Storage checks the measured file against the job duration before registration.
    let expected_ms = c.track.duration_ms;
    let matched = match expected_ms {
        Some(ms) => {
            crate::matching::matches_track(&c.track.artists[0], &c.track.title, ms, &actual)
        }
        None => {
            actual.duration_ms.is_some_and(|ms| ms > 0)
                && crate::matching::matches_identity(&c.track.artists[0], &c.track.title, &actual)
        }
    };
    let isrc_mismatch = c
        .isrc
        .as_ref()
        .is_some_and(|expected| tags.isrc.as_ref().is_some_and(|actual| actual != expected));
    search_trace::event("flacora_verification", || {
        json!({
            "expected_ms": expected_ms, "actual_ms": actual.duration_ms,
            "duration_matches": expected_ms.zip(actual.duration_ms).map(|(expected, ms)| crate::matching::duration_matches(expected, ms)),
            "matched": matched, "isrc_mismatch": isrc_mismatch,
        })
    });
    if !matched {
        return Err(failure("verification", "recording_mismatch"));
    }
    if isrc_mismatch {
        return Err(failure("verification", "isrc_mismatch"));
    }
    Ok(())
}
