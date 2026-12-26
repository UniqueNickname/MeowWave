"""Crash-recoverable switching. Never restore an old snapshot after publication."""
from copy import deepcopy
import os
import hashlib
import contextlib
import shutil
import sqlite3
import subprocess

from common import (SERVICES, atomic, copy_atomic, digest, new_id, read, regular,
                    sqlite_copy, sync_dir, token, verify_release)


class Transaction:
    def __init__(self, runtime, *, allow_test=False):
        self.r = runtime
        self.allow_test = allow_test

    def save(self, state):
        atomic(self.r.state_path, state)

    def manifest(self, version):
        return verify_release(self.r.release(version), allow_test=self.allow_test)

    def compatible(self, versions):
        if set(versions) != set(SERVICES):
            raise ValueError("Initial installation requires both Server and Storage")
        if len({self.manifest(v)["protocol"] for v in versions.values()}) != 1:
            raise ValueError("Server/Storage API fingerprint differs; update both together")

    def snapshot(self, purpose="deployment"):
        directory = self.r.root / "snapshots" / new_id()
        directory.mkdir()
        entries = {}
        for service in SERVICES:
            db = self.r.db(service)
            if db.exists():
                # Never override a pending restore owned by the application.
                if db.with_name(db.name + ".pre-restore").exists():
                    raise RuntimeError("Server restore is in progress; finish before deployment")
                target = directory / f"{service}.sqlite"
                sqlite_copy(db, target)
                entries[service] = digest(target)
            else:
                entries[service] = None
        # The offline signing key and Storage pairing must remain the same.
        other = {}
        for key, path in self.key_paths().items():
            if path.exists():
                copy_atomic(path, directory / key)
                other[key] = digest(directory / key)
            else:
                other[key] = None
        copy_atomic(self.r.config_path, directory / "runtime.json")
        atomic(directory / "snapshot.json", {"format": 1, "id": directory.name,
                                             "purpose": purpose, "databases": entries, "keys": other,
                                             "config": digest(directory / "runtime.json")})
        sync_dir(directory.parent)
        return directory.name

    def key_paths(self):
        server = self.r.db("server")
        return {"offline-key": server.with_name(server.name + ".offline-key"),
                "node-credential.json": self.r.data["storage"] / "node-credential.json"}

    def restore_snapshot(self, snapshot):
        directory = self.r.root / "snapshots" / token(snapshot)
        from backup import validate_snapshot
        entries = validate_snapshot(directory, allow_extra=True)
        paths = {f"{s}.sqlite": (self.r.db(s), entries[f"{s}.sqlite"]) for s in SERVICES}
        paths.update({key: (path, entries[key]) for key, path in self.key_paths().items()})
        abandoned = directory / "failed-activation"
        abandoned.mkdir(exist_ok=True)
        for key, (path, checksum) in paths.items():
            # Never silently discard a new database or WAL; keep forensic copies.
            for suffix in ("", "-wal", "-shm") if key.endswith(".sqlite") else ("",):
                live = path.with_name(path.name + suffix)
                if live.exists():
                    copy_atomic(regular(live), abandoned / f"{key}{suffix}.{new_id()}")
                    live.unlink()
                    sync_dir(live.parent)
            if checksum is not None:
                copy_atomic(directory / key, path)
        sync_dir(abandoned)

    def preflight(self, versions, snapshot):
        directory = self.r.root / "snapshots" / token(snapshot)
        check_root = directory / "check"
        check_root.mkdir()
        for service in SERVICES:
            info = self.manifest(versions[service])["services"][service]
            if not info.get("preflight"):
                print(f"{service}: legacy branch has no migration probe; gated startup will validate")
                continue
            staging = check_root / service
            staging.mkdir()
            check_db = staging / self.r.db(service).name
            source = directory / f"{service}.sqlite"
            if source.exists():
                copy_atomic(source, check_db)
            extra = ["deploy-check", str(check_db)] if service == "server" else [
                "deploy-check", str(staging), str(self.r.config["storage_budget"]),
                str(self.r.config["storage_reserve"])]
            args, env = self.r.command(service, versions[service], extra=extra)
            subprocess.run(args, env=env, cwd=staging, check=True, timeout=600,
                           stdin=subprocess.DEVNULL)
        shutil.rmtree(check_root)

    def verify_storage_origin(self):
        credential = self.key_paths()["node-credential.json"]
        if credential.exists():
            expected = f'http://127.0.0.1:{self.r.config["ports"]["server"]}'
            if read(credential).get("server", "").rstrip("/") != expected:
                raise ValueError("Pair Storage to the local Server gate before starting it")

    def verify_storage_pairing(self):
        credential = read(self.key_paths()["node-credential.json"])
        with contextlib.closing(sqlite3.connect(
            self.r.db("server").resolve().as_uri() + "?mode=ro", uri=True, timeout=5
        )) as server:
            row = server.execute(
                "SELECT 1 FROM storage_nodes WHERE id=? AND generation=? AND credential_hash=? "
                "AND enabled=1 AND revoked_at IS NULL AND role='builtin'",
                (credential["node_id"], credential["generation"],
                 hashlib.sha256(credential["credential"].encode()).digest()),
            ).fetchone()
        if row is None:
            raise RuntimeError("Storage pairing is not valid for the candidate Server")

    def launch(self, versions, wanted):
        enabled = [s for s in SERVICES if wanted.get(s)]
        if "storage" in enabled:
            self.verify_storage_origin()
        if "server" in enabled:
            self.r.start("server", versions["server"])
            self.r.wait_ready(["server"])
        if "storage" in enabled:
            self.verify_storage_pairing()
            self.r.start("storage", versions["storage"])
            self.r.wait_ready(["storage"])


    def recover(self):
        state = self.r.state()
        if state["phase"] == "stable":
            return
        previous = state["previous"]
        if (digest(self.r.config_path) != self.r.config_digest
                or state.get("config_digest", self.r.config_digest) != self.r.config_digest):
            raise RuntimeError("Restore the previous runtime config before recovery")
        self.r.stop()
        if state["phase"] == "activating":
            self.restore_snapshot(state["snapshot"])
        # Keep gates closed until old services become healthy again.
        state["phase"] = "recovering"
        self.save(state)
        self.launch(previous["versions"], previous["wanted"])
        self.save(previous)

    def activate(self, versions, wanted, *, history=True):
        self.compatible(versions)
        if wanted.get("storage"):
            self.verify_storage_origin()
        old = self.r.state()
        if old["phase"] != "stable":
            raise RuntimeError("Recover incomplete activation first")
        state = {"phase": "stopping", "previous": old, "config_digest": self.r.config_digest}
        self.save(state)
        try:
            self.r.stop()
            state["snapshot"] = self.snapshot()
            self.preflight(versions, state["snapshot"])
            state["phase"] = "activating"
            self.save(state)
            # Migrations run when candidate opens its DB. All external gates
            # remain closed until both required processes pass readiness.
            verification = {**wanted, "server": True}
            self.launch(versions, verification)
            if not wanted["server"]:
                self.r.stop(("server",))
            past = deepcopy(old["history"])
            if history and old["versions"] and old["versions"] != versions:
                past.insert(0, old["versions"])
            keep = int(self.r.config.get("keep_releases", 3))
            if not 2 <= keep <= 30:
                raise ValueError("keep_releases must be 2..30")
            past = past[: keep - 1]
            if digest(self.r.config_path) != self.r.config_digest:
                raise RuntimeError("Configuration changed during activation; restore it before retry")
            self.save({"phase": "stable", "versions": versions, "wanted": wanted, "layout": self.r.layout,
                       "history": past, "last_snapshot": state["snapshot"]})
        except Exception:
            self.recover()
            raise
        try:
            self.prune()
        except (OSError, ValueError) as error:
            print(f"Installed successfully; release cleanup needs attention: {error}")

    def install(self, package):
        marker = self.r.root / "migration.json"
        if marker.exists() and read(marker)["phase"] != "verified":
            raise ValueError("Complete the interrupted data migration before deployment")
        ident = token(package)
        incoming = self.r.root / "incoming" / ident
        obj = verify_release(incoming, allow_test=self.allow_test)
        versions = dict(self.r.state()["versions"])
        for s in obj["services"]:
            versions[s] = ident
        # Verify incoming and counterpart before stopping; promote only verified bytes.
        existing = self.r.release(ident)
        if existing.exists():
            if self.manifest(ident) != obj:
                raise ValueError("Release ID already exists with different content")
            if all(self.r.state()["versions"].get(s) == ident for s in obj["services"]):
                print("Release is already active.")
                return
            # Interrupted install promoted the package before entering the
            # transaction, or the candidate failed. A deliberate retry may use it.
            self.finish_install(versions)
            return
        if set(versions) != set(SERVICES):
            raise ValueError("First installation must include both services")
        if any(self.manifest(v)["protocol"] != obj["protocol"] for v in versions.values() if v != ident):
            raise ValueError("Update both services: incompatible API fingerprint")
        for s in obj["services"]:
            path = incoming / f"meowwave-{s}"
            path.chmod(0o700)
            with path.open("rb") as binary:
                os.fsync(binary.fileno())
        with (incoming / "manifest.json").open("rb") as manifest:
            os.fsync(manifest.fileno())
        sync_dir(incoming)
        os.replace(incoming, existing)
        sync_dir(existing.parent)
        sync_dir(incoming.parent)
        self.finish_install(versions)

    def finish_install(self, versions):
        wanted = dict(self.r.state()["wanted"])
        # An empty installation starts Server; Storage starts after explicit pairing.
        if not self.r.state()["versions"]:
            wanted["server"] = True
            credential = self.key_paths()["node-credential.json"]
            if credential.exists():
                expected = f'http://127.0.0.1:{self.r.config["ports"]["server"]}'
                wanted["storage"] = read(credential).get("server", "").rstrip("/") == expected
        self.activate(versions, wanted)

    def rollback(self, selected):
        state = self.r.state()
        if not state["history"]:
            raise ValueError("No previous release")
        versions = dict(state["versions"])
        for service in selected:
            previous = (state["history"][0].get(service) if set(selected) == set(SERVICES)
                        else next((h[service] for h in state["history"]
                             if h.get(service) != versions[service]), None))
            if not previous:
                raise ValueError(f"No previous {service} release")
            current = self.manifest(versions[service])["services"][service]
            target = self.manifest(previous)["services"][service]
            if current["schema"] != target["schema"]:
                raise ValueError("Schema changed: refusing to discard data since deployment; "
                                 "use documented offline recovery or build a forward fix")
            versions[service] = previous
        self.activate(versions, state["wanted"])

    def prune(self):
        state = self.r.state()
        referenced = set(state["versions"].values())
        for entry in state["history"]:
            referenced.update(entry.values())
        # Keep only verified, unreferenced release directories; never delete data.
        for entry in (self.r.root / "releases").iterdir():
            if entry.name not in referenced and entry.is_dir() and not entry.is_symlink():
                self.manifest(entry.name)
                shutil.rmtree(entry)
        # Bound normal deployment snapshots; never prune manual exports or
        # failed-activation evidence. Last good snapshot remains available.
        keep = int(self.r.config.get("keep_snapshots", 5))
        if not 3 <= keep <= 30:
            raise ValueError("keep_snapshots must be 3..30")
        snapshots = []
        for entry in (self.r.root / "snapshots").iterdir():
            if (entry.is_dir() and not entry.is_symlink() and (entry / "snapshot.json").is_file()
                    and read(entry / "snapshot.json").get("purpose") == "deployment"
                    and not (entry / "failed-activation").exists() and not (entry / "check").exists()):
                snapshots.append(entry)
        for entry in sorted(snapshots, key=lambda p: p.stat().st_mtime, reverse=True)[keep:]:
            from backup import validate_snapshot
            validate_snapshot(entry)
            shutil.rmtree(entry)

    def manage(self, action, selected):
        state = self.r.state()
        if not state["versions"]:
            raise ValueError("Deploy both services first")
        wanted = dict(state["wanted"])
        if action == "stop" and "server" in selected:
            selected = SERVICES
        for service in selected:
            wanted[service] = action != "stop"
        if wanted["storage"] and not wanted["server"]:
            raise ValueError("Start Server before Storage")
        if wanted["storage"]:
            if not self.key_paths()["node-credential.json"].exists():
                if set(selected) == set(SERVICES):
                    print("Storage is not paired; starting Server only.")
                    wanted["storage"] = False
                else:
                    raise ValueError("Pair Storage before starting it")
            else:
                self.verify_storage_origin()
        # Starting a previously stopped component may be its first live
        # migration after an update: protect that activation with a snapshot.
        if any(wanted[s] and not state["wanted"].get(s) for s in SERVICES):
            self.activate(state["versions"], wanted, history=False)
            return
        # Routine process management, not a binary or schema switch.
        self.save({"phase": "stopping", "previous": state, "config_digest": self.r.config_digest})
        try:
            self.r.stop()
            self.launch(state["versions"], wanted)
            self.save({**state, "wanted": wanted})
        except Exception:
            self.recover()
            raise

    def backup(self):
        state = self.r.state()
        self.save({"phase": "stopping", "previous": state, "config_digest": self.r.config_digest})
        try:
            self.r.stop()
            snapshot = self.snapshot("manual")
        finally:
            self.recover()
        print(snapshot)
