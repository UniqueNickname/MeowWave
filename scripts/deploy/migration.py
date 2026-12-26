"""Explicit offline migration: copy verified data, never move/delete the source."""
import os
from pathlib import Path, PurePosixPath
import shutil

from common import SERVICES, atomic, digest, new_id, read, regular, sqlite_copy, sync_dir, token


def walk(root):
    for directory, dirs, files in os.walk(root, followlinks=False):
        for name in dirs + files:
            path = Path(directory) / name
            if path.is_symlink():
                raise ValueError(f"Refusing a linked migration path: {path.name}")
        for name in files:
            path = Path(directory) / name
            if not path.is_file():
                raise ValueError("Nonregular migration file")
            yield path


def verify(package):
    index = read(regular(package / "migration.json"))
    if index.get("format") != 1 or index["id"] != package.name:
        raise ValueError("Invalid migration manifest")
    paths = index["files"]
    actual = {p.relative_to(package).as_posix() for p in walk(package)}
    if actual != set(paths) | {"migration.json"}:
        raise ValueError("Migration tree differs from manifest")
    for name, checksum in paths.items():
        relative = PurePosixPath(name)
        if relative.is_absolute() or ".." in relative.parts or relative.parts[0] not in SERVICES:
            raise ValueError("Unsafe migration path")
        if digest(regular(package / relative)) != checksum:
            raise ValueError(f"Migration data corruption: {relative.name}")
    for service in SERVICES:
        db = package / service / f"{service}.sqlite"
        regular(db)
    return index


def stage(cache, server_root, server_db, storage_root, migration_id=None):
    if Path(server_db).name != server_db or not server_db.endswith(".sqlite"):
        raise ValueError("Server DB must be a basename ending in .sqlite")
    ident = token(migration_id) if migration_id else "migration-" + new_id()
    package = cache / "migrations" / ident
    if (package / "migration.json").is_file():
        verify(package)
        return package
    package.mkdir(parents=True, exist_ok=True)
    print(f"Migration ID: {ident}", flush=True)
    source_roots = {"server": server_root.resolve(), "storage": storage_root.resolve()}
    entries = {}
    for service, source in source_roots.items():
        if not source.is_dir() or source == package or source in package.parents:
            raise ValueError("Invalid source directory")
        source_db = source / (server_db if service == "server" else "storage.sqlite")
        regular(source_db)
        if source_db.with_name(source_db.name + ".pre-restore").exists():
            raise ValueError("Complete pending database restore before migrating")
        source_fingerprints = {}
        for file in walk(source):
            name = file.relative_to(source).as_posix()
            if name in (source_db.name + "-shm", "storage.lock") or name.startswith("temporary/"):
                continue
            source_fingerprints[name] = digest(file)
        target = package / service
        target.mkdir(exist_ok=True)
        for file in walk(source):
            name = file.relative_to(source).as_posix()
            if (name in (source_db.name, source_db.name + "-wal", source_db.name + "-shm")
                    or service == "storage" and (name == "storage.lock" or name.startswith("temporary/"))):
                continue
            if service == "server" and name == server_db + ".offline-key":
                name = "server.sqlite.offline-key"
            destination = target / name
            destination.parent.mkdir(parents=True, exist_ok=True)
            checksum = digest(file)
            if not destination.exists() or digest(destination) != checksum:
                shutil.copyfile(file, destination)
            if digest(destination) != checksum or digest(file) != checksum:
                raise RuntimeError("Source changed during migration; stop writers and retry")
            entries[f"{service}/{name}"] = checksum
        # Always recreate the SQLite backup on an incomplete local staging run.
        target_db = target / f"{service}.sqlite"
        target_db.unlink(missing_ok=True)
        sqlite_copy(source_db, target_db)
        entries[f"{service}/{target_db.name}"] = digest(target_db)
        after = {file.relative_to(source).as_posix(): digest(file) for file in walk(source)
                 if file.relative_to(source).as_posix() not in (source_db.name + "-shm", "storage.lock")
                 and not file.relative_to(source).as_posix().startswith("temporary/")}
        if after != source_fingerprints:
            raise RuntimeError("Source changed during migration; keep writers stopped and retry")
    # Reject stale files from a previous interrupted staging run rather than
    # silently copying them. The original source is never edited.
    actual = {p.relative_to(package).as_posix() for p in walk(package)}
    if actual != set(entries):
        raise ValueError("Staging contains obsolete files; use a new migration ID")
    atomic(package / "migration.json", {"format": 1, "id": ident, "files": entries})
    verify(package)
    print(f"Migration staged: {ident}", flush=True)
    return package


def import_data(runtime, ident):
    """Restartable import before initial deployment; never overwrite existing data."""
    if runtime.state()["versions"] or any(runtime.active(s) for s in SERVICES):
        raise ValueError("Import is only allowed before the initial deployment")
    package = runtime.root / "incoming" / token(ident)
    index = verify(package)
    marker = runtime.root / "migration.json"
    if marker.exists() and read(marker)["id"] != ident:
        raise ValueError("A different migration has already been started")
    # Verify both destinations before making any change. An already committed
    # directory is accepted only if its full manifest matches.
    expected = {}
    for service in SERVICES:
        dest = runtime.data[service]
        expected[service] = {name.split("/", 1)[1]: sha for name, sha in index["files"].items()
                             if name.startswith(service + "/")}
        actual = {p.relative_to(dest).as_posix(): digest(p) for p in walk(dest)}
        if actual and actual != expected[service]:
            raise ValueError("Destination has conflicting data; no overwrite")
    atomic(marker, {"id": ident, "phase": "copying"})
    for service in SERVICES:
        dest = runtime.data[service]
        if any(dest.iterdir()):
            continue  # independently verified above
        staging = dest.parent / f".meowwave-import-{ident}-{service}"
        staging.mkdir(mode=0o700, exist_ok=True)
        if staging.is_symlink():
            raise ValueError("Invalid import staging directory")
        if any(p.relative_to(staging).as_posix() not in expected[service] for p in walk(staging)):
            raise ValueError("Partial import has unexpected files")
        for relative, checksum in expected[service].items():
            target = staging / relative
            target.parent.mkdir(parents=True, exist_ok=True)
            if not target.exists() or digest(target) != checksum:
                shutil.copyfile(package / service / relative, target)
            if digest(target) != checksum:
                raise RuntimeError("Destination verification failed")
            with target.open("rb") as inp:
                os.fsync(inp.fileno())
        actual = {p.relative_to(staging).as_posix(): digest(p) for p in walk(staging)}
        if actual != expected[service]:
            raise ValueError("Partial import has unexpected files")
        # Same filesystem atomic rename; empty directory can be replaced.
        for directory in sorted((p for p in staging.rglob("*") if p.is_dir()), reverse=True):
            sync_dir(directory)
        sync_dir(staging)
        os.replace(staging, dest)
        sync_dir(dest.parent)
    atomic(marker, {"id": ident, "phase": "verified"})
    print("Migration imported and verified. Do not start the old Server/Storage concurrently.")
