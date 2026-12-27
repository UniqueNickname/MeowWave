#!/usr/bin/env python3
"""Exercise real ARM64 release binaries under QEMU user-mode, with only local data."""
import argparse
import base64
import errno
import hashlib
import json
import os
from pathlib import Path
import pty
import re
import select
import shutil
import signal
import sqlite3
import subprocess
import sys
import tempfile
import time
import urllib.request
import uuid

from common import atomic, read, verify_release
from runtime import Runtime
from test_deploy import ports

HERE = Path(__file__).parent
PASSWORD = "Synthetic deployment fixture password 123"


def interactive(args, env, cwd, prompts):
    pid, fd = pty.fork()
    if pid == 0:
        os.chdir(cwd)
        os.execve(args[0], args, env)
    pending = list(prompts)
    out = b""
    deadline = time.monotonic() + 120
    complete = False
    try:
        while time.monotonic() < deadline:
            if not select.select([fd], [], [], 0.5)[0]:
                continue
            try:
                chunk = os.read(fd, 4096)
            except OSError as error:
                if error.errno == errno.EIO:
                    break
                raise
            if not chunk:
                break
            out += chunk
            if pending and pending[0][0].encode() in out:
                prompt, answer = pending.pop(0)
                out = out.split(prompt.encode(), 1)[1]
                os.write(fd, (answer + "\n").encode())
        else:
            raise TimeoutError("Interactive command timed out")
        _, status = os.waitpid(pid, 0)
        complete = True
        if pending or os.waitstatus_to_exitcode(status):
            raise RuntimeError("Interactive fixture command failed")
    finally:
        os.close(fd)
        if not complete:
            os.kill(pid, signal.SIGKILL)
            os.waitpid(pid, 0)


def api(origin, path, body=None, token=None):
    headers = {"Content-Type": "application/json", "Idempotency-Key": str(uuid.uuid4())}
    if token:
        headers["Authorization"] = "Bearer " + token
    req = urllib.request.Request(origin + path, headers=headers,
                                 data=json.dumps(body).encode() if body is not None else None)
    with urllib.request.urlopen(req, timeout=60) as response:
        return json.load(response)


def smoke(root, package, emulator, branch_package):
    (root / "config").mkdir()
    config = read(HERE / "runtime.example.json")
    config.update(runtime="linux", emulator=emulator, health_timeout=180,
                  server_env={},
                  storage_budget=1000000000, storage_reserve=0)
    config["ports"], config["internal_ports"] = ports()
    atomic(root / "config/runtime.json", config)
    r = Runtime(root)
    def manager(action, *args):
        subprocess.run([sys.executable, str(HERE / "remote.py"), "--root", str(root),
                        action, *args], check=True)
    manager("init")
    release = verify_release(package)
    def upload(path, name=None):
        target = root / "incoming" / (name or path.name)
        shutil.copytree(path, target)
        if name:
            obj = read(target / "manifest.json")
            obj["id"] = name
            atomic(target / "manifest.json", obj)
        return target.name
    try:
        manager("install", upload(package))
        origin = f"http://127.0.0.1:{config['ports']['server']}"
        assert api(origin, "/health/ready")["status"] == "ok"
        def command(service, extra):
            return r.command(service, r.state()["versions"][service], extra=extra)
        # Bootstrap over the local terminal, never from a real credential.
        args, env = command("server", ["bootstrap-admin", "SmokeOwner"])
        interactive(args, env, r.data["server"],
                    [("Administrator password: ", PASSWORD), ("Repeat password: ", PASSWORD)])
        args, env = command("server", ["desktop-enroll", "SmokeOwner"])
        enrollment = subprocess.check_output(args, cwd=r.data["server"], env=env, text=True).strip().split(": ")[-1]
        device = str(uuid.uuid4())
        proof = base64.urlsafe_b64encode(hashlib.sha256(device.encode()).digest()).decode().rstrip("=")
        token = api(origin, "/v1/auth/login", {"username": "SmokeOwner", "password": PASSWORD,
                    "device": {"id": device, "name": "Synthetic", "platform": "windows"},
                    "desktop_proof": proof, "desktop_enrollment": enrollment})["access_token"]
        cli = [sys.executable, str(HERE / "service_cli.py"), str(root), "server"]
        assert device in subprocess.check_output([*cli, "embedding-devices"], text=True)
        definition = root / "model.json"
        atomic(definition, {
            "id": str(uuid.uuid4()), "name": "CLAP", "version": "1", "dim": 512,
            "artifact_digest": "a" * 64, "license": "Apache-2.0",
            "manifest": {"runtime": "onnxruntime", "windows": {
                "runner_sha256": "b" * 64, "onnxruntime_sha256": "c" * 64,
            }},
        })
        subprocess.run([*cli, "embedding-setup", str(definition), device], check=True)
        assert api(origin, "/v1/me/embedding-analysis/model", token=token)["model"]["id"] == read(definition)["id"]
        storage_args = [str(r.data["storage"]), "1000000000", "0"]
        args, env = command("storage", ["check", *storage_args])
        result = subprocess.check_output(args, cwd=r.data["storage"], env=env, text=True)
        node = re.search(r"Storage node ([0-9a-f-]{36})", result).group(1)
        pairing = api(origin, "/v1/admin/storage/pairings", {"node_id": node, "role": "builtin",
                      "endpoint": f"http://127.0.0.1:{config['ports']['storage']}",
                      "display_name": "Synthetic"}, token)
        args, env = command("storage", ["pair", *storage_args, origin])
        interactive(args, env, r.data["storage"], [("Pairing token: ", pairing["token"])])
        manager("start", "--storage")
        def heartbeat():
            with sqlite3.connect(r.db("server")) as db:
                row = db.execute("SELECT last_heartbeat FROM storage_nodes WHERE id=?", (node,)).fetchone()
                return row and row[0]
        deadline = time.monotonic() + 100
        while not heartbeat():
            if time.monotonic() > deadline:
                raise TimeoutError("Storage did not heartbeat after opening gates")
            time.sleep(1)
        print("Real ARM64 Server and paired Storage online", flush=True)
        key = (r.data["server"] / "server.sqlite.offline-key").read_bytes()
        credential = (r.data["storage"] / "node-credential.json").read_bytes()
        media = r.data["storage"] / "fixture.bin"
        media.write_bytes(b"synthetic deployment fixture")
        update = upload(branch_package) if branch_package else upload(package, "second")
        manager("install", update)
        assert r.state()["versions"]["server"] == update
        manager("rollback")
        assert r.state()["versions"]["server"] == release["id"]
        assert (r.data["server"] / "server.sqlite.offline-key").read_bytes() == key
        assert (r.data["storage"] / "node-credential.json").read_bytes() == credential
        assert media.read_bytes() == b"synthetic deployment fixture"
        assert api(origin, "/health/ready")["status"] == "ok"
        with sqlite3.connect(r.db("server")) as db:
            assert db.execute("SELECT count(*) FROM users").fetchone()[0] == 1
        manager("status")
        print("Real ARM64 update, rollback, account, credential and synthetic file preserved", flush=True)
    finally:
        r.stop()


if __name__ == "__main__":
    os.umask(0o077)
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("package", type=Path)
    parser.add_argument("--branch-package", type=Path)
    parser.add_argument("--qemu", type=Path, required=True)
    parser.add_argument("--sysroot", type=Path, required=True)
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="mw-deploy-arm64-") as directory:
        smoke(Path(directory), args.package.resolve(), [str(args.qemu.resolve()), "-L",
              str(args.sysroot.resolve())], args.branch_package.resolve() if args.branch_package else None)
