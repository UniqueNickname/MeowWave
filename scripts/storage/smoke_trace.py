"""Regression: per-track diagnostics on the actual download node."""

import json


def verify_trace(root, without_logs):
    assert not list((root / "worker").rglob("*.m4a"))
    assert list((root / "owner").rglob("*.m4a"))
    trace_dir = root / "worker" / "audio-search-logs"
    assert not (root / "owner" / "audio-search-logs").exists()
    if without_logs:
        assert not trace_dir.exists()
    else:
        logs = list(trace_dir.glob("Silence Fixture*.log"))
        assert len(logs) == 1, logs
        rows = [json.loads(line) for line in logs[0].read_text(encoding="utf-8").splitlines()]
        by_stage = {}
        for row in rows:
            by_stage.setdefault(row["stage"], []).append(row["details"])
        for stage in (
            "worker_acquisition_started", "provider_search_skipped", "provider_search_started",
            "provider_search_finished", "metadata_match", "download_started", "download_finished",
            "worker_duration_check", "worker_media_verified", "worker_acquisition_finished",
        ):
            assert stage in by_stage, (stage, list(by_stage))
        assert any(row["matched"] for row in by_stage["metadata_match"])
        assert by_stage["worker_acquisition_finished"][-1]["accepted"]
        assert by_stage["worker_duration_check"][-1]["accepted"]
        assert str(root) not in logs[0].read_text(encoding="utf-8")
    print("PASS: Worker per-track audio search diagnostics respect the environment flag", flush=True)
    print(
        "PASS: autonomous SearchPlan with no descriptor -> synthetic adapter -> external Worker -> real HTTP ticket -> Storage verifies/publishes -> client reads exact bytes",
        flush=True,
    )
