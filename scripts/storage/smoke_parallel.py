"""Synthetic fixture for measuring actual external Worker parallelism."""

import hashlib
import subprocess
import uuid


def verify_parallel(root, token, artist, worker, api, sql, wait):
    # Unique non-musical fixtures; their download subprocesses deliberately
    # overlap so the real admin endpoint can observe both active leases.
    recordings = []
    for index in (2, 3):
        file = root / f"parallel-{index}.m4a"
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
                str(index),
                "-c:a",
                "aac",
                "-b:a",
                "128k",
                str(file),
            ],
            check=True,
        )
        recording = str(uuid.uuid4())
        title = f"Parallel Silence {index}"
        sql(
            "INSERT INTO recordings (id,title,sort_key,duration_ms,version_kind,added_at,revision)"
            " VALUES (?,?,?,?,'studio',0,1)",
            (recording, title, title.lower(), index * 1000),
        )
        sql("INSERT INTO recording_credits VALUES (?,0,?,'credited')", (recording, artist))
        sql(
            "INSERT INTO recording_sources (id,recording_id,provider,external_key)"
            " VALUES (?,?,'youtube',?)",
            (str(uuid.uuid4()), recording, f"SYNTHETIC0{index}"),
        )
        recordings.append((recording, title, file))
    operations = [str(uuid.uuid4()) for _ in recordings]
    reply = api(
        "/v1/sync/push",
        {
            "operations": [
                {
                    "local_seq": index + 4,
                    "op_id": operations[index],
                    "kind": "storage_audio",
                    "entity_id": recording,
                    "base_version": 0,
                    "payload": {"action": "explicit"},
                }
                for index, (recording, _, _) in enumerate(recordings)
            ]
        },
        token,
    )
    assert [receipt["status"] for receipt in reply["receipts"]] == ["applied", "applied"]

    def both_running():
        nodes = api("/v1/admin/storage/nodes", token=token)["items"]
        node = next(node for node in nodes if node["id"] == worker)
        if node["active_jobs"] != 2:
            return False
        assert node["free_slots"] == 0
        assert {job["title"] for job in node["active_job_details"]} == {
            title for _, title, _ in recordings
        }
        live = api("/v1/storage/downloads/status", {"op_ids": operations}, token)["jobs"]
        if set(live) != set(operations) or any(row.get("provider") != "youtube" or row.get("stage") != "downloading" for row in live.values()):
            return False
        return True

    wait(both_running, timeout=90)
    for recording, _, file in recordings:
        grant = wait(
            lambda: api("/v1/storage/read-ticket", {"recording_id": recording}, token).get("grant"),
            timeout=120,
        )
        assert grant["object_key"] == hashlib.sha256(file.read_bytes()).hexdigest()
        assert (
            api(
                "/v1/objects/audio/" + grant["object_key"],
                token=grant["ticket"],
                origin=grant["endpoint"].rstrip("/"),
                raw=True,
            )
            == file.read_bytes()
        )
    assert not list((root / "worker").rglob("*.m4a"))
    print(
        "PASS: real Worker claimed two concurrent jobs; admin reported both active titles and zero free slots, scoped client status shows both providers",
        flush=True,
    )


def verify_lease_recovery(root, token, artist, worker, api, sql, wait, restart_worker):
    """Kill a real claimant, wait for real lease expiry, then verify recovery."""
    file = root / "parallel-4.m4a"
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
            "4",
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
        " VALUES (?,'Recovery Silence','recovery silence',4000,'studio',0,1)",
        (recording,),
    )
    sql("INSERT INTO recording_credits VALUES (?,0,?,'credited')", (recording, artist))
    sql(
        "INSERT INTO recording_sources (id,recording_id,provider,external_key)"
        " VALUES (?,?,'youtube','SYNTHETIC04')",
        (str(uuid.uuid4()), recording),
    )
    reply = api(
        "/v1/sync/push",
        {
            "operations": [
                {
                    "local_seq": 6,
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
    wait(
        lambda: sql(
            "SELECT fence FROM storage_jobs WHERE recording_id=? AND status='running' AND node_id=?",
            (recording, worker),
        ),
        timeout=90,
    )
    # The fixture extractor is intentionally sleeping; kill the process group
    # to simulate a powered-off node before a receiver can take the lease.
    restart_worker()
    grant = wait(
        lambda: api("/v1/storage/read-ticket", {"recording_id": recording}, token).get("grant"),
        timeout=180,
    )
    assert grant["object_key"] == hashlib.sha256(file.read_bytes()).hexdigest()
    assert sql("SELECT status,attempt,fence FROM storage_jobs WHERE recording_id=?", (recording,))[
        0
    ][0:2] == ("completed", 2)
    assert sql("SELECT fence FROM storage_jobs WHERE recording_id=?", (recording,))[0][0] >= 3
    assert not list((root / "worker").rglob("*.m4a"))
    print(
        "PASS: real Worker loss recovered after lease expiry; new fenced attempt completed",
        flush=True,
    )

    from smoke_online_cache import verify_online_cache

    verify_online_cache(root, token, artist, api, sql, wait)

    from smoke_manual_source import verify_manual_source

    verify_manual_source(root, token, artist, api, sql, wait)
