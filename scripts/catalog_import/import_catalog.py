"""Local, opt-in one-shot catalog builder. No network or user database access."""
import argparse
from contextlib import closing, contextmanager
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import sqlite3
import sys
import tempfile
import time

from config import read_catalog_config
from database import (
    FORMAT_VERSION, connect_stage, ingest_batch, published_manifest, read_manifest,
    script, seal,
)
from inputs import BATCH_ROWS, CatalogError, inspect, open_parquet, verify_unchanged
from rows import FIELDS, NORMALIZATION_VERSION, canonical_json, normalize

SELECTOR = "current.json"
SNAPSHOT_ID = re.compile(r"[a-f0-9]{64}")
MIN_FREE_BYTES = 512 * 1024**2
CHECKPOINT_GROUPS = 32


def print_status(value):
    print(canonical_json(value), flush=True)


def directory_from_env(config, name):
    value = config.get(name)
    if not value:
        raise CatalogError(f"CATALOG_CONFIG: set {name}")
    path = Path(value).expanduser()
    # Keep optional catalog local; do not inadvertently run against a network URL/UNC.
    if "://" in value or value.startswith(("\\\\", "//")):
        raise CatalogError(f"CATALOG_CONFIG: {name} must be a local directory")
    if path.is_symlink():
        raise CatalogError(f"CATALOG_CONFIG: {name} cannot be a symlink")
    return path.resolve()


@contextmanager
def build_lock(root):
    lock = root / ".catalog-build-lock.sqlite"
    if lock.is_symlink() or (lock.exists() and not lock.is_file()):
        raise CatalogError("CATALOG_LOCK: refused non-regular lock file")
    with closing(sqlite3.connect(lock, timeout=0)) as db:
        try:
            db.execute("BEGIN IMMEDIATE")
        except sqlite3.OperationalError as error:
            if error.sqlite_errorcode in (sqlite3.SQLITE_BUSY, sqlite3.SQLITE_LOCKED):
                raise CatalogError("CATALOG_BUSY: another importer holds the workspace") from error
            raise
        try:
            yield
        finally:
            db.rollback()


def current(root):
    path = root / SELECTOR
    if path.is_symlink():
        raise CatalogError("CATALOG_SELECTOR: selector cannot be a symlink")
    if not path.exists():
        return None
    if not path.is_file():
        raise CatalogError("CATALOG_SELECTOR: selector is not a regular file")
    with path.open("rb") as stream:
        raw = stream.read(4097)
    try:
        value = json.loads(raw) if len(raw) <= 4096 else None
    except (ValueError, UnicodeError):
        value = None
    snapshot = value.get("snapshot_id") if isinstance(value, dict) else None
    if not isinstance(snapshot, str) or not SNAPSHOT_ID.fullmatch(snapshot):
        raise CatalogError("CATALOG_SELECTOR: invalid current snapshot ID")
    return published_manifest(root / f"catalog-{snapshot}.sqlite")


def atomic_select(root, snapshot):
    prepared = None
    try:
        with tempfile.NamedTemporaryFile(dir=root, prefix=".catalog-selector-", delete=False) as stream:
            prepared = Path(stream.name)
            stream.write(canonical_json({"snapshot_id": snapshot}).encode() + b"\n")
            stream.flush()
            os.fsync(stream.fileno())
        # Replacing the short pointer never overwrites an open catalog on Windows.
        os.replace(prepared, root / SELECTOR)
        sync_directory(root)
    finally:
        if prepared is not None:
            prepared.unlink(missing_ok=True)


def sync_directory(root):
    if os.name == "nt":
        return  # Windows closes and flushes files before the same-volume replace.
    descriptor = os.open(root, os.O_RDONLY | os.O_DIRECTORY)
    try:
        os.fsync(descriptor)
    finally:
        os.close(descriptor)


def check_space(root, required):
    free = shutil.disk_usage(root).free
    if free < required:
        raise CatalogError(f"CATALOG_DISK: need {required} free bytes, have {free}")


def estimate(inputs):
    rows = sum(rows for rows, _ in inputs.footer)
    source_bytes = sum(shard["bytes"] for shard in inputs.descriptor["shards"])
    # Conservative working-space estimate, not a guarantee for arbitrary text/index sizes.
    return max(3 * source_bytes, 1600 * rows) + MIN_FREE_BYTES


def descriptor(inputs, generation):
    identity = {
        "input_id": inputs.input_id, "format_version": FORMAT_VERSION,
        "normalization_version": NORMALIZATION_VERSION, "generation": generation,
    }
    return {
        **inputs.descriptor, **identity, "builder": "meowwave-catalog-import-v1",
        "state": "staging",
        "snapshot_id": hashlib.sha256(canonical_json(identity).encode()).hexdigest(),
    }


def report_progress(read_rows, invalid_rows, total):
    print_status({"state": "staging", "input": read_rows, "invalid": invalid_rows, "expected": total})


def ingest(db, inputs, root, checkpoint_groups=CHECKPOINT_GROUPS, progress=report_progress):
    start_shard, start_group, read_rows, invalid_rows = db.execute(
        "SELECT shard,row_group,read_rows,invalid_rows FROM checkpoint WHERE singleton=1"
    ).fetchone()
    db.executescript(script("batch.sql"))
    total = sum(count for count, _ in inputs.footer)
    for shard, path in enumerate(inputs.paths):
        if shard < start_shard:
            continue
        groups = inputs.footer[shard][1]
        first = start_group if shard == start_shard else 0
        try:
            with open_parquet(path) as parquet:
                for boundary in range(first, groups, checkpoint_groups):
                    stop = min(boundary + checkpoint_groups, groups)
                    check_space(root, MIN_FREE_BYTES)
                    with db:
                        db.execute("BEGIN IMMEDIATE")
                        for batch in parquet.iter_batches(
                            batch_size=BATCH_ROWS, row_groups=list(range(boundary, stop)),
                            columns=list(FIELDS), use_threads=False,
                        ):
                            rows = []
                            for row in batch.to_pylist():
                                normalized = normalize(row, inputs.genres)
                                if normalized is None:
                                    invalid_rows += 1
                                else:
                                    rows.append(normalized)
                            read_rows += batch.num_rows
                            ingest_batch(db, rows)
                        next_shard, next_group = (shard + 1, 0) if stop == groups else (shard, stop)
                        db.execute("UPDATE checkpoint SET shard=?,row_group=?,read_rows=?,invalid_rows=?",
                                   (next_shard, next_group, read_rows, invalid_rows))
                    progress(read_rows, invalid_rows, total)
        except (OSError, ValueError) as error:
            raise CatalogError(f"CATALOG_INGEST: cannot read {path.name}") from error
    if read_rows != total:
        raise CatalogError("CATALOG_COUNTS: row count differs from input footers")
    return read_rows, invalid_rows


def build(source, root, *, rebuild=False, progress=report_progress):
    if not source.is_dir() or source == root or source / "data" == root:
        raise CatalogError("CATALOG_CONFIG: source and output must be separate directories")
    root.mkdir(parents=True, exist_ok=True)
    with build_lock(root):
        live = current(root)
        inputs = inspect(source)
        if live and not rebuild:
            if (live.get("input_id") != inputs.input_id
                    or live.get("normalization_version") != NORMALIZATION_VERSION):
                raise CatalogError("CATALOG_REBUILD_REQUIRED: current snapshot retained; use --rebuild")
            return {**live, "reused": True}
        generation = (live["generation"] + 1) if live else 1
        manifest = descriptor(inputs, generation)
        snap = manifest["snapshot_id"]
        stage = root / f"stage-{snap}.sqlite"
        target = root / f"catalog-{snap}.sqlite"
        if not (target.exists() or target.is_symlink()):
            staged_bytes = stage.stat().st_size if stage.is_file() and not stage.is_symlink() else 0
            check_space(root, max(MIN_FREE_BYTES, estimate(inputs) - staged_bytes))
            with closing(connect_stage(stage, manifest)) as db:
                ready = read_manifest(db)["state"] == "ready"
                if not ready:
                    read_rows, invalid_rows = ingest(db, inputs, root, progress=progress)
                    verify_unchanged(inputs)
                    check_space(root, max(MIN_FREE_BYTES, read_rows * 400))
                    seal(db, manifest, read_rows, invalid_rows)
                else:
                    verify_unchanged(inputs)
            with stage.open("r+b") as stream:
                os.fsync(stream.fileno())
            os.replace(stage, target)
            sync_directory(root)
        final = published_manifest(target)
        if final.get("input_id") != inputs.input_id or final.get("generation") != generation:
            raise CatalogError("CATALOG_SELECTOR: completed generation does not match input")
        atomic_select(root, snap)
        return {**final, "reused": False}


def summary(root, value):
    return {
        "state": "ready", "snapshot_id": value["snapshot_id"],
        "format_version": value["format_version"],
        "generation": value["generation"], "counts": value["counts"],
        "bytes": (root / f"catalog-{value['snapshot_id']}.sqlite").stat().st_size,
        "reused": value.get("reused"),
    }


def main(args=None):
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest="command", required=True)
    setup = commands.add_parser("setup")
    setup.add_argument("--rebuild", action="store_true", help="prepare and select a new generation")
    commands.add_parser("status")
    parsed = parser.parse_args(args)
    started = time.monotonic()
    try:
        config = read_catalog_config(Path(".env"))
        root = directory_from_env(config, "MEOWWAVE_CATALOG_PATH")
        if parsed.command == "status":
            value = current(root)
            print_status(summary(root, value) if value else {"state": "missing"})
            return 0
        if config.get("MEOWWAVE_CATALOG_ALLOW_LOCAL_IMPORT") != "1":
            raise CatalogError("CATALOG_RIGHTS: confirm local processing permission before setup")
        source = directory_from_env(config, "MEOWWAVE_EMBEAT_PATH")
        value = build(source, root, rebuild=parsed.rebuild)
        print_status({**summary(root, value), "seconds": round(time.monotonic() - started, 2)})
        return 0
    except CatalogError as error:
        print(error, file=sys.stderr)
    except ModuleNotFoundError as error:
        if error.name != "pyarrow":
            raise
        print("CATALOG_DEPENDENCY: install the optional catalog_import requirements", file=sys.stderr)
    except KeyboardInterrupt:
        print("CATALOG_INTERRUPTED: previous snapshot retained; resume with the same command", file=sys.stderr)
        return 130
    except (OSError, sqlite3.Error, KeyError, TypeError, ValueError) as error:
        code = (
            getattr(error, "sqlite_errorname", None) or getattr(error, "errno", None)
            or type(error).__name__
        )
        print(f"CATALOG_IO: {code}; check the paths, SQLite/FTS5 and available disk space", file=sys.stderr)
    return 1


if __name__ == "__main__":
    raise SystemExit(main())
