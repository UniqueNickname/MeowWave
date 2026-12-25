"""A user-selected descriptor, validated and transferred by the real Worker."""

import hashlib
import subprocess
import uuid


def verify_manual_source(root, token, artist, api, sql, wait):
    path = root / "manual-6.m4a"
    subprocess.run(
        [
            "ffmpeg", "-hide_banner", "-loglevel", "error", "-f", "lavfi",
            "-i", "anullsrc=r=44100:cl=mono", "-t", "8", "-c:a", "aac",
            "-b:a", "128k", str(path),
        ],
        check=True,
    )
    recording = str(uuid.uuid4())
    sql(
        "INSERT INTO recordings (id,title,sort_key,duration_ms,version_kind,added_at,revision)"
        " VALUES (?,'Manual Silence','manual silence',1000,'studio',0,1)",
        (recording,),
    )
    sql("INSERT INTO recording_credits VALUES (?,0,?,'credited')", (recording, artist))

    def submit(seq, override):
        op_id = str(uuid.uuid4())
        reply = api(
            "/v1/sync/push",
            {"operations": [{
                "local_seq": seq, "op_id": op_id, "kind": "storage_audio",
                "entity_id": recording, "base_version": 0,
                "payload": {"action": "manual_youtube", "youtube_id": "SYNTHETIC06",
                            "ignore_duration": override},
            }]},
            token,
        )
        assert reply["receipts"][0]["status"] == "applied", reply
        return op_id

    unapproved = submit(8, False)
    wait(
        lambda: api("/v1/storage/downloads/" + unapproved, token=token)["job"]
        == {"status": "failed", "error_code": "INVALID_MEDIA"},
        timeout=120,
    )
    assert not sql("SELECT id FROM recording_sources WHERE recording_id=?", (recording,))
    assert api("/v1/storage/read-ticket", {"recording_id": recording}, token)["grant"] is None
    approved = submit(9, True)
    grant = wait(
        lambda: api("/v1/storage/read-ticket", {"recording_id": recording}, token).get("grant"),
        timeout=120,
    )
    assert grant["object_key"] == hashlib.sha256(path.read_bytes()).hexdigest()
    assert api("/v1/objects/audio/" + grant["object_key"], token=grant["ticket"],
               origin=grant["endpoint"].rstrip("/"), raw=True) == path.read_bytes()
    assert api("/v1/storage/downloads/" + approved, token=token)["job"]["status"] == "completed"
    assert sql("SELECT provider,external_key FROM recording_sources WHERE recording_id=?", (recording,)) == [("youtube", "SYNTHETIC06")]
    assert (root / "extractor.log").read_text().splitlines().count("SYNTHETIC06") == 2
    print("PASS: manual exact source rejects duration mismatch unless explicitly approved; real Worker transfers independently verified bytes", flush=True)
