"""Private DB/key snapshot export and explicitly authoritative fresh-host recovery."""
from common import SERVICES, atomic, copy_atomic, digest, read, regular, sync_dir, token
import os


def validate_snapshot(directory, *, allow_extra=False):
    index = read(regular(directory / "snapshot.json"))
    if index.get("format") != 1 or index["id"] != directory.name:
        raise ValueError("Invalid snapshot identity")
    keys = {"offline-key", "node-credential.json"}
    if set(index["databases"]) != set(SERVICES) or set(index["keys"]) != keys:
        raise ValueError("Invalid snapshot manifest")
    entries = {s + ".sqlite": index["databases"][s] for s in SERVICES}
    entries.update(index["keys"])
    for name, checksum in entries.items():
        path = directory / name
        if checksum is not None and digest(regular(path)) != checksum:
            raise ValueError("Snapshot hash mismatch")
        if checksum is None and path.exists():
            raise ValueError("Unexpected snapshot file")
    if digest(regular(directory / "runtime.json")) != index["config"]:
        raise ValueError("Snapshot configuration hash mismatch")
    expected = {"snapshot.json", "runtime.json"} | {n for n, value in entries.items() if value is not None}
    if not allow_extra and {p.name for p in directory.iterdir()} != expected:
        raise ValueError("Unexpected snapshot contents")
    return entries


def restore_fresh(runtime, ident):
    # Old snapshots must never replace a newer live account database. This
    # path is for restoring the last authoritative copy to a replacement host.
    if runtime.state()["versions"] or any(runtime.active(s) for s in SERVICES):
        raise ValueError("Fresh-host restore only; use the application restore API on a live installation")
    from transaction import Transaction
    tx = Transaction(runtime)
    directory = runtime.root / "incoming" / token(ident)
    entries = validate_snapshot(directory)
    if entries["server.sqlite"] is None:
        raise ValueError("Server database missing from snapshot")
    paths = {f"{s}.sqlite": runtime.db(s) for s in SERVICES}
    paths.update(tx.key_paths())
    marker = runtime.root / "migration.json"
    if marker.exists() and read(marker)["id"] != ident:
        raise ValueError("A different import has already started")
    for service in SERVICES:
        allowed = {p for n, p in paths.items() if entries[n] is not None and p.parent == runtime.data[service]}
        if any(p not in allowed for p in runtime.data[service].iterdir()):
            raise ValueError("Destination is not empty; refusing to overwrite newer data")
    for name, path in paths.items():
        if path.exists() and (entries[name] is None or digest(regular(path)) != entries[name]):
            raise ValueError("Destination contains a different database or key")
    atomic(marker, {"id": ident, "phase": "copying"})
    for name, path in paths.items():
        if entries[name] is not None and not path.exists():
            staging = path.parent.parent / f".meowwave-restore-{ident}-{path.parent.name}"
            staging.mkdir(mode=0o700, exist_ok=True)
            if staging.is_symlink():
                raise ValueError("Invalid snapshot staging")
            staged = staging / name
            if not staged.exists() or digest(regular(staged)) != entries[name]:
                copy_atomic(directory / name, staged)
            os.replace(staged, path)
            sync_dir(path.parent)
        if entries[name] is not None and digest(path) != entries[name]:
            raise RuntimeError("Restore verification failed")
    atomic(marker, {"id": ident, "phase": "verified"})
    print("Authoritative DB/key snapshot restored; separately restore and verify media.")
