"""Portable, private deployment state and package verification (Linux/Termux)."""
import contextlib
import fcntl
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import sqlite3
import time
import uuid

SERVICES = ("server", "storage")
TARGET = "aarch64-unknown-linux-gnu"
ID = re.compile(r"[a-zA-Z0-9][a-zA-Z0-9._-]{0,100}\Z")
HEX = re.compile(r"[0-9a-f]{64}\Z")


def token(value):
    if not isinstance(value, str) or not ID.fullmatch(value) or value in (".", ".."):
        raise ValueError("Invalid identifier")
    return value


def digest(path):
    with path.open("rb") as source:
        return hashlib.file_digest(source, "sha256").hexdigest()


def read(path):
    return json.loads(path.read_text(encoding="utf-8"))


def sync_dir(path):
    fd = os.open(path, os.O_RDONLY | os.O_DIRECTORY)
    try:
        os.fsync(fd)
    finally:
        os.close(fd)


def atomic(path, value):
    path.parent.mkdir(parents=True, exist_ok=True)
    temp = path.with_name(f".{path.name}.{uuid.uuid4().hex}.tmp")
    try:
        with temp.open("x", encoding="utf-8") as out:
            json.dump(value, out, ensure_ascii=False, indent=2)
            out.write("\n")
            out.flush()
            os.fsync(out.fileno())
        os.replace(temp, path)
        sync_dir(path.parent)
    finally:
        temp.unlink(missing_ok=True)


@contextlib.contextmanager
def lock(path, blocking=False):
    with path.open("a+b") as handle:
        fcntl.flock(handle, fcntl.LOCK_EX | (0 if blocking else fcntl.LOCK_NB))
        yield


def regular(path):
    if path.is_symlink() or not path.is_file():
        raise ValueError(f"Expected regular file: {path.name}")
    return path


def verify_release(directory, *, allow_test=False):
    if directory.is_symlink() or not directory.is_dir():
        raise ValueError("Invalid release directory")
    obj = read(regular(directory / "manifest.json"))
    if obj.get("format") != 1 or obj.get("target") != TARGET:
        raise ValueError("Unsupported package format or target")
    token(obj["id"])
    if obj["id"] != directory.name:
        raise ValueError("Package identity mismatch")
    if not HEX.fullmatch(obj["protocol"]):
        raise ValueError("Invalid protocol fingerprint")
    files = obj["services"]
    if not files or not set(files) <= set(SERVICES):
        raise ValueError("Invalid service list")
    expected = {"manifest.json"} | {f"meowwave-{s}" for s in files}
    if {p.name for p in directory.iterdir()} != expected:
        raise ValueError("Unexpected package contents")
    for service, info in files.items():
        binary = regular(directory / f"meowwave-{service}")
        if (not HEX.fullmatch(info["sha256"]) or not HEX.fullmatch(info["schema"])
                or binary.stat().st_size != info["size"] or digest(binary) != info["sha256"]):
            raise ValueError(f"Corrupt package: {service}")
        with binary.open("rb") as inp:
            header = inp.read(20)
        if not allow_test and (header[:6] != b"\x7fELF\x02\x01"
                               or header[18:20] != b"\xb7\x00"):
            raise ValueError("Expected AArch64 little-endian ELF")
    return obj


def sqlite_copy(source, target):
    """SQLite backup includes committed WAL pages; never copy live WAL as a file."""
    regular(source)
    if target.exists():
        raise ValueError("Snapshot target already exists")
    with contextlib.closing(sqlite3.connect(source.resolve().as_uri() + "?mode=ro", uri=True, timeout=15)) as src:
        with contextlib.closing(sqlite3.connect(target)) as dst:
            src.backup(dst)
            if dst.execute("PRAGMA quick_check").fetchall() != [("ok",)]:
                raise ValueError("SQLite snapshot failed quick_check")
            dst.execute("PRAGMA journal_mode=DELETE")
    with target.open("rb") as inp:
        os.fsync(inp.fileno())


def copy_atomic(source, target):
    regular(source)
    temp = target.with_name(f".{target.name}.{uuid.uuid4().hex}.copy")
    try:
        shutil.copyfile(source, temp)
        os.chmod(temp, 0o600)
        with temp.open("rb") as inp:
            os.fsync(inp.fileno())
        os.replace(temp, target)
        sync_dir(target.parent)
    finally:
        temp.unlink(missing_ok=True)


def new_id():
    return time.strftime("%Y%m%dT%H%M%SZ", time.gmtime()) + "-" + uuid.uuid4().hex[:12]
