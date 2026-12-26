#!/usr/bin/env python3
"""Linux loopback smoke test: production Server and two Storage processes.

Only generated synthetic audio and a local fake extractor are used. Build the
two workspace binaries first. No user account, existing database or network
audio source is accessed.
"""

import argparse
import base64
import errno
import hashlib
import json
import os
import pathlib
import pty
import re
import select
import signal
import socket
import sqlite3
import subprocess as sp
import tempfile
import time
import urllib.error
import urllib.request
import uuid

from smoke_parallel import verify_parallel, verify_lease_recovery
from smoke_trace import verify_trace

parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument(
    "--bin-dir",
    type=pathlib.Path,
    default=pathlib.Path(__file__).resolve().parents[2] / "target/debug",
)
parser.add_argument("--keep", action="store_true", help="keep synthetic test data for debugging")
parser.add_argument("--without-search-logs", action="store_true", help="verify opt-out of search diagnostics")
args = parser.parse_args()
BIN = args.bin_dir.resolve()
ROOT = pathlib.Path(tempfile.mkdtemp(prefix="mw-synthetic-"))
SERVER = str(BIN / "meowwave-server")
STORAGE = str(BIN / "meowwave-storage")
PROCS = []


def port():
    with socket.socket() as s:
        s.bind(("127.0.0.1", 0))
        return s.getsockname()[1]


SERVER_PORT, OWNER_PORT = port(), port()
while OWNER_PORT == SERVER_PORT:
    OWNER_PORT = port()
BASE = f"http://127.0.0.1:{SERVER_PORT}"
OWNER = f"http://127.0.0.1:{OWNER_PORT}"
ENV = {
    **{k: v for k, v in os.environ.items() if not k.startswith("MEOWWAVE_")},
    "MEOWWAVE_DB_PATH": str(ROOT / "server.sqlite"),
    "MEOWWAVE_BIND": f"127.0.0.1:{SERVER_PORT}",
    "MEOWWAVE_DEEZER_ENABLED": "false",
    "MEOWWAVE_LRCLIB_ENABLED": "false",
}
PASS = "synthetic local smoke password 123"


def api(path, body=None, token=None, method=None, raw=False, origin=BASE):
    h = {}
    if token:
        h["Authorization"] = "Bearer " + token
    if body is not None:
        h["Content-Type"] = "application/json"
        h["Idempotency-Key"] = str(uuid.uuid4())
    req = urllib.request.Request(
        origin + path,
        data=None if body is None else json.dumps(body).encode(),
        headers=h,
        method=method,
    )
    try:
        with urllib.request.urlopen(req, timeout=10) as r:
            v = r.read()
            return v if raw else (json.loads(v) if v else None)
    except urllib.error.HTTPError as e:
        raise RuntimeError(f"{path}: HTTP {e.code}: {e.read().decode()[:250]}") from None


def wait(check, timeout=90):
    end = time.monotonic() + timeout
    error = None
    while time.monotonic() < end:
        try:
            v = check()
            if v:
                return v
        except Exception as e:
            error = e
        time.sleep(1)
    raise RuntimeError(f"timeout: {error}")


def pty_cmd(program, args, prompts, env=ENV):
    pid, fd = pty.fork()
    if pid == 0:
        os.chdir(ROOT)
        os.execve(program, [program, *args], env)
    pending = list(prompts)
    output = b""
    deadline = time.monotonic() + 40
    completed = False
    try:
        while time.monotonic() < deadline:
            if not select.select([fd], [], [], 0.5)[0]:
                continue
            try:
                chunk = os.read(fd, 4096)
            except OSError as error:
                if error.errno != errno.EIO:
                    raise
                break
            if not chunk:
                break
            output += chunk
            if pending and pending[0][0].encode() in output:
                prompt, answer = pending.pop(0)
                output = output.split(prompt.encode(), 1)[1]
                os.write(fd, (answer + "\n").encode())
        else:
            raise TimeoutError("interactive fixture command timed out")
        _, status = os.waitpid(pid, 0)
        completed = True
        assert (
            not pending and os.waitstatus_to_exitcode(status) == 0
        ), f"fixture command failed: {pathlib.Path(program).name} {args[0]}"
    finally:
        os.close(fd)
        if not completed:
            try:
                os.kill(pid, signal.SIGKILL)
                os.waitpid(pid, 0)
            except ProcessLookupError:
                pass


def run(program, args, name, env=ENV):
    log = open(ROOT / (name + ".log"), "wb")
    p = sp.Popen(
        [program, *args], cwd=ROOT, env=env, stdout=log, stderr=sp.STDOUT, start_new_session=True
    )
    PROCS.append(p)
    log.close()
    return p


def sql(query, values=()):
    with sqlite3.connect(ROOT / "server.sqlite", timeout=10) as db:
        return db.execute(query, values).fetchall()


def policy(allowed):
    return json.dumps(
        {
            "descriptors": {
                n: {"enabled": n in allowed}
                for n in (
                    "youtube",
                    "soundcloud",
                    "hitmos_fm",
                    "bandcamp",
                    "netease",
                    "flacora",
                    "monochrome",
                )
            }
        }
    )


def setup_node(root, role, endpoint, token, env):
    root.mkdir()
    args = [str(root), "1000000000", "0"]
    output = sp.check_output([STORAGE, "check", *args], cwd=ROOT, env=env, text=True)
    node = re.search(r"Storage node ([0-9a-f-]{36})", output).group(1)
    pairing = api(
        "/v1/admin/storage/pairings",
        {
            "node_id": node,
            "endpoint": endpoint,
            "role": role,
            "display_name": role + " smoke",
        },
        token,
    )
    pty_cmd(STORAGE, ["pair", *args, BASE], [("Pairing token: ", pairing["token"])], env)
    return node, args


def main():
    pty_cmd(
        SERVER,
        ["bootstrap-admin", "SmokeOwner"],
        [("Administrator password: ", PASS), ("Repeat password: ", PASS)],
    )
    enrollment = (
        sp.check_output([SERVER, "desktop-enroll", "SmokeOwner"], cwd=ROOT, env=ENV, text=True)
        .strip()
        .split(": ")[-1]
    )
    run(SERVER, [], "server")
    wait(lambda: api("/health/ready"))
    device = str(uuid.uuid4())
    proof = (
        base64.urlsafe_b64encode(hashlib.sha256(("synthetic " + device).encode()).digest())
        .decode()
        .rstrip("=")
    )
    token = api(
        "/v1/auth/login",
        {
            "username": "SmokeOwner",
            "password": PASS,
            "device": {
                "id": device,
                "name": "Synthetic local smoke",
                "platform": "windows",
            },
            "desktop_proof": proof,
            "desktop_enrollment": enrollment,
        },
    )["access_token"]
    audio = ROOT / "synthetic.m4a"
    sp.run(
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
            "1",
            "-c:a",
            "aac",
            "-b:a",
            "128k",
            str(audio),
        ],
        check=True,
    )
    adapter = ROOT / "synthetic-adapter"
    adapter.write_text("""#!/usr/bin/env python3
import sys, json, pathlib, shutil, time
args = sys.argv[1:]
if '--version' in args: print('synthetic-fixture-1')
elif '--dump-single-json' in args:
    print(json.dumps({'entries':[{'id':'SYNTHETIC01','title':'Synthetic Artist - Silence Fixture','track':'Silence Fixture','artist':'Synthetic Artist','artists':['Synthetic Artist'],'channel':'Synthetic Artist','duration':1,'live_status':'not_live'}]}))
elif '--simulate' in args: print(args[-1].rsplit('=', 1)[-1])
elif '--output' in args:
    key = args[-1].rsplit('=', 1)[-1]
    fixture = {'SYNTHETIC02':'parallel-2.m4a','SYNTHETIC03':'parallel-3.m4a','SYNTHETIC04':'parallel-4.m4a','SYNTHETIC05':'parallel-5.m4a','SYNTHETIC06':'manual-6.m4a'}.get(key,'synthetic.m4a')
    if fixture.startswith('parallel-'): time.sleep(8)
    with pathlib.Path(__file__).with_name('extractor.log').open('a') as log: log.write(key+'\\n')
    shutil.copyfile(pathlib.Path(__file__).with_name(fixture),args[args.index('--output')+1].replace('%(ext)s','m4a'))
else: sys.exit(1)
""")
    adapter.chmod(0o700)
    owner_env = {
        **ENV,
        "MEOWWAVE_STORAGE_AUDIO_SOURCES": policy([]),
        "MEOWWAVE_YTDLP_PATH": str(adapter),
    }
    worker_env = {
        **ENV,
        "MEOWWAVE_STORAGE_AUDIO_SOURCES": policy(["youtube"]),
        "MEOWWAVE_YTDLP_PATH": str(adapter),
        "MEOWWAVE_AUDIO_SEARCH_DEBUG": "false" if args.without_search_logs else "true",
    }
    owner, owner_args = setup_node(ROOT / "owner", "builtin", OWNER, token, owner_env)
    worker, worker_args = setup_node(
        ROOT / "worker", "external", "http://127.0.0.1:9", token, worker_env
    )
    api(
        "/v1/admin/storage/nodes/" + worker,
        {"preferred": True, "max_concurrent_jobs": 2},
        token,
        method="PUT",
    )
    sql("UPDATE storage_policy SET auto_fill_enabled=1, revision=2, max_concurrent_jobs=2")
    run(STORAGE, ["serve", *owner_args, f"127.0.0.1:{OWNER_PORT}"], "owner", owner_env)
    worker_process = run(STORAGE, ["worker", *worker_args], "worker", worker_env)
    wait(
        lambda: len([row for row in sql("SELECT last_heartbeat FROM storage_nodes") if row[0]]) == 2
    )
    print("Two separate Storage processes paired, online", flush=True)
    artist = str(uuid.uuid4())
    recording = str(uuid.uuid4())
    sql(
        "INSERT INTO artists (id,name,sort_key,created_at) VALUES (?, 'Synthetic Artist','synthetic artist',0)",
        (artist,),
    )
    sql(
        "INSERT INTO recordings (id,title,sort_key,duration_ms,version_kind,added_at,revision) VALUES (?, 'Silence Fixture','silence fixture',1000,'studio',0,1)",
        (recording,),
    )
    sql("INSERT INTO recording_credits VALUES (?,0,?,'credited')", (recording, artist))
    assert not sql("SELECT id FROM recording_sources WHERE recording_id=?", (recording,))
    receipt = api(
        "/v1/sync/push",
        {
            "operations": [
                {
                    "local_seq": 1,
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
    assert receipt["receipts"][0]["status"] == "applied", receipt
    grant = wait(
        lambda: api("/v1/storage/read-ticket", {"recording_id": recording}, token).get("grant"),
        timeout=120,
    )
    data = api(
        "/v1/objects/audio/" + grant["object_key"],
        token=grant["ticket"],
        origin=grant["endpoint"].rstrip("/"),
        raw=True,
    )
    assert data == audio.read_bytes()
    assert grant["object_key"] == hashlib.sha256(data).hexdigest()
    assert sql(
        "SELECT provider,external_key FROM recording_sources WHERE recording_id=?",
        (recording,),
    ) == [("youtube", "SYNTHETIC01")]
    assert sql(
        "SELECT node_id FROM storage_objects WHERE object_key=?", (grant["object_key"],)
    ) == [(owner,)]
    assert sql("SELECT status FROM storage_jobs WHERE recording_id=?", (recording,)) == [
        ("completed",)
    ]
    verify_trace(ROOT, args.without_search_logs)
    if args.without_search_logs:
        return
    nodes = api("/v1/admin/storage/nodes", token=token)["items"]
    info = {node["id"]: node for node in nodes}
    for node_id, role in [(owner, "builtin"), (worker, "external")]:
        node = info[node_id]
        assert node["online"] and node["role"] == role
        assert node["last_heartbeat"] and node["free_slots"] >= 0
        capabilities = node["capabilities"]
        for field in (
            "platform",
            "architecture",
            "version",
            "ffmpeg",
            "ffprobe",
            "ytdlp",
            "sources",
        ):
            assert field in capabilities
    assert info[worker]["preferred"] and info[worker]["max_concurrent_jobs"] == 2

    # Change only the local fixture to a higher bitrate synthetic noise file.
    # This proves actual measured improvement and preservation, not audible
    # quality or authentic source quality.
    old_digest = grant["object_key"]
    old_file = next((ROOT / "owner").rglob("*.m4a"))
    assert old_file.read_bytes() == data
    sp.run(
        [
            "ffmpeg",
            "-y",
            "-hide_banner",
            "-loglevel",
            "error",
            "-f",
            "lavfi",
            "-i",
            "anoisesrc=r=44100:amplitude=0.1:seed=17",
            "-t",
            "1",
            "-c:a",
            "aac",
            "-b:a",
            "192k",
            str(audio),
        ],
        check=True,
    )
    improved_bytes = audio.read_bytes()
    improved_digest = hashlib.sha256(improved_bytes).hexdigest()
    assert improved_digest != old_digest

    def request_improvement(seq):
        op_id = str(uuid.uuid4())
        reply = api(
            "/v1/sync/push",
            {
                "operations": [
                    {
                        "local_seq": seq,
                        "op_id": op_id,
                        "kind": "storage_audio",
                        "entity_id": recording,
                        "base_version": 0,
                        "payload": {"action": "improve_quality"},
                    }
                ]
            },
            token,
        )
        assert reply["receipts"][0]["status"] == "applied", reply
        return op_id

    improvement = request_improvement(2)

    def better_grant():
        result = api("/v1/storage/read-ticket", {"recording_id": recording}, token).get("grant")
        return result if result and result["object_key"] == improved_digest else None

    improved = wait(better_grant, timeout=120)
    assert (
        api(
            "/v1/objects/audio/" + improved_digest,
            token=improved["ticket"],
            origin=improved["endpoint"].rstrip("/"),
            raw=True,
        )
        == improved_bytes
    )
    assert old_file.read_bytes() == data
    assert sql(
        "SELECT count(*) FROM storage_objects WHERE status='ready' AND object_key IN (?,?)",
        (old_digest, improved_digest),
    ) == [(2,)]
    assert (
        api("/v1/storage/improvements/" + improvement, token=token)["job"]["status"] == "completed"
    )
    print("PASS: actual improvement publication retains the old file", flush=True)

    # Repeating the request with unchanged fixture must end without replacing
    # or duplicating the better bytes.
    no_better = request_improvement(3)
    wait(
        lambda: api("/v1/storage/improvements/" + no_better, token=token)["job"]
        == {"status": "failed", "error_code": "NO_BETTER_QUALITY"},
        timeout=120,
    )
    assert (
        api("/v1/storage/read-ticket", {"recording_id": recording}, token)["grant"]["object_key"]
        == improved_digest
    )
    assert sql(
        "SELECT count(*) FROM storage_objects WHERE status='ready' AND object_key IN (?,?)",
        (old_digest, improved_digest),
    ) == [(2,)]
    print(
        "PASS: equal candidate rejected; both verified copies remain available",
        flush=True,
    )
    verify_parallel(ROOT, token, artist, worker, api, sql, wait)

    def restart_worker():
        os.killpg(worker_process.pid, signal.SIGKILL)
        worker_process.wait(timeout=10)
        run(STORAGE, ["worker", *worker_args], "worker-restarted", worker_env)

    verify_lease_recovery(ROOT, token, artist, worker, api, sql, wait, restart_worker)


try:
    main()
except Exception:
    for log in ROOT.glob("*.log"):
        print(f"--- {log.name}: {log.read_text(errors='replace')[-2000:]}")
    raise
finally:
    for p in reversed(PROCS):
        p.terminate()
    for p in reversed(PROCS):
        try:
            p.wait(timeout=10)
        except sp.TimeoutExpired:
            p.kill()
            p.wait()
    if args.keep:
        print("Synthetic test root: " + str(ROOT), flush=True)
    else:
        import shutil

        shutil.rmtree(ROOT)
