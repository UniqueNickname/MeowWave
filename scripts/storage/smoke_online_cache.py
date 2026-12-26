"""Real, synthetic, online-only acquisition, promotion and expiry."""

import hashlib
import sqlite3
import subprocess
import uuid


def verify_online_cache(root, token, artist, api, sql, wait):
    file = root / "parallel-5.m4a"
    subprocess.run(
        [
            "ffmpeg",
            "-hide_banner",
            "-loglevel",
            "error",
            "-f",
            "lavfi",
            "-i",
            "anullsrc=r=44100:cl=mono",
            "-t",
            "5",
            "-c:a",
            "aac",
            "-b:a",
            "128k",
            str(file),
        ],
        check=True,
    )
    recording = str(uuid.uuid4())
    sql(
        "INSERT INTO recordings (id,title,sort_key,duration_ms,version_kind,added_at,revision)"
        " VALUES (?,'Online cache silence','online cache silence',5000,'studio',0,1)",
        (recording,),
    )
    sql("INSERT INTO recording_credits VALUES (?,0,?,'credited')", (recording, artist))
    sql(
        "INSERT INTO recording_sources (id,recording_id,provider,external_key)"
        " VALUES (?,?,'youtube','SYNTHETIC05')",
        (str(uuid.uuid4()), recording),
    )
    digest = hashlib.sha256(file.read_bytes()).hexdigest()
    assert api("/v1/storage/read-ticket", {"recording_id": recording}, token)["grant"] is None
    grant = wait(
        lambda: api("/v1/storage/playback-ticket", {"recording_id": recording}, token).get("grant"),
        timeout=120,
    )
    assert grant["storage_class"] == "cache" and grant["object_key"] == digest
    cache_path = root / "owner" / "online-cache" / digest[:2] / (digest + ".blob")
    assert cache_path.read_bytes() == file.read_bytes()
    assert (
        api(
            "/v1/objects/cache/" + digest,
            token=grant["ticket"],
            origin=grant["endpoint"].rstrip("/"),
            raw=True,
        )
        == file.read_bytes()
    )
    assert api("/v1/storage/read-ticket", {"recording_id": recording}, token)["grant"] is None
    assert sql("SELECT count(*) FROM audio_assets WHERE recording_id=?", (recording,)) == [(0,)]
    assert sql("SELECT count(*) FROM storage_objects WHERE object_key=?", (digest,)) == [(0,)]
    assert sql("SELECT count(*) FROM storage_cache_entries WHERE digest=?", (digest,)) == [(1,)]
    calls = (root / "extractor.log").read_text().splitlines().count("SYNTHETIC05")
    assert calls == 1
    print(
        "PASS: online-only playback uses separate cached bytes and leaves permanent inventory untouched",
        flush=True,
    )

    reply = api(
        "/v1/sync/push",
        {
            "operations": [
                {
                    "local_seq": 7,
                    "op_id": str(uuid.uuid4()),
                    "kind": "storage_audio",
                    "entity_id": recording,
                    "base_version": 0,
                    "payload": {"action": "explicit"},
                }
            ]
        },
        token,
    )
    assert reply["receipts"][0]["status"] == "applied"
    permanent = wait(
        lambda: api("/v1/storage/read-ticket", {"recording_id": recording}, token).get("grant"),
        timeout=120,
    )
    assert permanent["object_key"] == digest
    assert (
        api(
            "/v1/objects/audio/" + digest,
            token=permanent["ticket"],
            origin=permanent["endpoint"].rstrip("/"),
            raw=True,
        )
        == file.read_bytes()
    )
    assert (root / "extractor.log").read_text().splitlines().count("SYNTHETIC05") == calls
    assert cache_path.exists()
    print(
        "PASS: explicit collection request promoted the same cached bytes without another extractor call",
        flush=True,
    )

    # Advance only the isolated fixture's persisted access clocks instead of
    # waiting a production lifetime. Actual Storage housekeeping evicts it.
    sql("DELETE FROM storage_online_requests WHERE recording_id=?", (recording,))
    sql("UPDATE storage_cache_entries SET expires_at=0,protected_until=0 WHERE digest=?", (digest,))
    with sqlite3.connect(root / "owner" / "storage.sqlite", timeout=10) as db:
        db.execute("UPDATE online_cache_entries SET expires_at=0 WHERE digest=?", (digest,))
    wait(lambda: not cache_path.exists(), timeout=90)
    assert sql("SELECT count(*) FROM storage_cache_entries WHERE digest=?", (digest,)) == [(0,)]
    permanent = api("/v1/storage/read-ticket", {"recording_id": recording}, token)["grant"]
    assert permanent["object_key"] == digest
    assert (
        api(
            "/v1/objects/audio/" + digest,
            token=permanent["ticket"],
            origin=permanent["endpoint"].rstrip("/"),
            raw=True,
        )
        == file.read_bytes()
    )
    print("PASS: expired cache eviction leaves promoted permanent bytes readable", flush=True)
