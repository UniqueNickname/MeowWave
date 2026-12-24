"""Migrate a stopped, single-node Windows instance to a NEW phone staging area."""
import argparse
import hashlib
import io
import ipaddress
import json
from pathlib import Path
import shlex
import sqlite3
import subprocess as sp
import tarfile

from bootstrap import CONFIG
from mirror import files, remote, verify

FLAGS = {
    "MEOWWAVE_DEEZER_ENABLED", "MEOWWAVE_MUSICBRAINZ_CONTACT",
    "MEOWWAVE_LRCLIB_ENABLED", "MEOWWAVE_LRCLIB_REQUESTS_PER_MINUTE",
    "MEOWWAVE_SHARED_LYRICS_ENABLED", "MEOWWAVE_YANDEX_METADATA_ENABLED",
    "MEOWWAVE_EMBEDDING_CPU_TIME_MS", "MEOWWAVE_EMBEDDING_MEMORY_BYTES",
    "MEOWWAVE_EMBEDDING_ENQUEUE_RATE_PER_MINUTE", "MEOWWAVE_EMBEDDING_CONCURRENT_ANALYSES"
}


def snapshot(file):
    db = sqlite3.connect(":memory:")
    source = sqlite3.connect(file.resolve(strict=True).as_uri() + "?mode=ro", uri=True)
    try:
        source.backup(db)
    finally:
        source.close()
    if db.execute("pragma quick_check").fetchall() != [("ok",)]:
        raise ValueError("Invalid SQLite snapshot")
    return db


def set_endpoint(db, credentials, host):
    host = ipaddress.IPv4Address(host)
    if not host.is_private or host.is_loopback or host.is_unspecified:
        raise ValueError("Expected private LAN address")
    if credentials["server"].rstrip("/") != "http://127.0.0.1:8787":
        raise ValueError("Expected local storage origin")
    digest = hashlib.sha256(credentials["credential"].encode()).digest()
    with db:
        cursor = db.execute(
            "UPDATE storage_nodes SET endpoint=? WHERE id=? AND generation=? AND credential_hash=? "
            "AND enabled=1 AND revoked_at IS NULL",
            (f"https://{host}:8444/", credentials["node_id"], credentials["generation"], digest))
        if cursor.rowcount != 1:
            raise ValueError("Storage registration mismatch")


def normalized_paths(storage, rows):
    actual = {}
    for path, name in files(storage):
        if name.casefold() in actual:
            raise ValueError("Ambiguous names in Storage")
        actual[name.casefold()] = name
    for relative, digest in rows:
        target = actual.get(relative.casefold())
        if target and target != relative:
            with (storage / target).open("rb") as stream:
                if hashlib.file_digest(stream, "sha256").hexdigest() != digest:
                    raise ValueError("Path correction failed hash check")
            yield target, relative, digest


def stopped():
    running = sp.check_output(["tasklist", "/FO", "CSV"], encoding="ascii", errors="ignore")
    if any(f'"meowwave-{s}.exe"' in running.lower() for s in ("server", "storage")):
        raise RuntimeError("Stop Windows Server and Storage first")


def stage(database, storage, usb):
    stopped()
    host = (CONFIG / "target").read_text().strip().split("@")[1]
    db, registry = snapshot(database), snapshot(storage / "storage.sqlite")
    rows = registry.execute("select relative_path,digest from object_paths").fetchall()
    with registry:
        registry.executemany("update object_paths set relative_path=? where relative_path=? and digest=?",
                             normalized_paths(storage, rows))
    key = Path(str(database) + ".offline-key").read_bytes()
    credential = (storage / "node-credential.json").read_bytes()
    node = json.loads(credential)
    if len(key) != 32 or registry.execute("select node_id from identity").fetchall() != [(node["node_id"],)]:
        raise RuntimeError("Invalid key or registry")
    set_endpoint(db, node, host)
    flags = []
    if Path(".env").exists():
        for line in Path(".env").read_text(encoding="utf-8-sig").splitlines():
            name, _, value = line.partition("=")
            if name in FLAGS:
                flags.append(f"export {name}={shlex.quote(value)}")
    ssh = remote(usb)
    cmd = ("umask 077; cd ~/mw/incoming && test -d storage && "
           "test ! -e server.sqlite && tar xzf - && sha256sum -c SHA256SUMS")
    with sp.Popen(ssh + [cmd], stdin=sp.PIPE) as proc:
        with tarfile.open(fileobj=proc.stdin, mode="w|gz", compresslevel=2) as tar:
            hashes = []
            def put(name, data):
                info = tarfile.TarInfo(name)
                info.mode = 0o600
                info.size = len(data)
                tar.addfile(info, io.BytesIO(data))
                hashes.append(hashlib.sha256(data).hexdigest() + "  " + name)
            put("server.sqlite", db.serialize())
            put("server.sqlite.offline-key", key)
            put("storage/storage.sqlite", registry.serialize())
            put("storage/node-credential.json", credential)
            put("runtime.env", ("\n".join(flags) + "\n").encode())
            put("SHA256SUMS", ("\n".join(hashes) + "\n").encode())
        proc.stdin.close()
        if proc.wait():
            raise RuntimeError("Snapshot transfer failed")
    stopped()


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("database", type=Path)
    parser.add_argument("storage", type=Path)
    parser.add_argument("--usb", action="store_true")
    args = parser.parse_args()
    stopped()
    verify(args.storage, args.usb)
    stage(args.database, args.storage, args.usb)
