"""Offline regression tests. No network except loopback; all artifacts are synthetic."""
import json
import os
from pathlib import Path
import shutil
import socket
import sqlite3
import subprocess
import tempfile
import unittest
import urllib.request

from build import snapshot
from common import SERVICES, TARGET, atomic, digest, lock, sqlite_copy
from migration import import_data, stage
from runtime import Runtime
from transaction import Transaction

HERE = Path(__file__).parent
SIGNATURE = "a" * 64
SCHEMA = "b" * 64

FIXTURE = '''#!/usr/bin/env python3
import os, sqlite3, sys, json, http.server
from pathlib import Path
if len(sys.argv) > 1 and sys.argv[1] == "deploy-check":
    sys.exit(0)
storage = len(sys.argv) > 1
db = Path(sys.argv[2]) / "storage.sqlite" if storage else Path(os.environ["MEOWWAVE_DB_PATH"])
with sqlite3.connect(db) as conn:
    conn.execute("CREATE TABLE IF NOT EXISTS fixture(value TEXT)")
    if FAIL:
        conn.execute("INSERT INTO fixture VALUES ('failed candidate')")
if FAIL:
    sys.exit(2)
address = sys.argv[-1] if storage else os.environ["MEOWWAVE_BIND"]
class Handler(http.server.BaseHTTPRequestHandler):
    def do_GET(self):
        self.send_response(404 if storage else 200)
        self.end_headers()
        if not storage:
            self.wfile.write(b'{"status":"ok"}')
http.server.HTTPServer(("127.0.0.1", int(address.split(":")[-1])), Handler).serve_forever()
'''


def ports():
    sockets = [socket.socket() for _ in range(4)]
    try:
        for s in sockets:
            s.bind(("127.0.0.1", 0))
        values = [s.getsockname()[1] for s in sockets]
        return dict(zip(SERVICES, values[:2])), dict(zip(SERVICES, values[2:]))
    finally:
        for s in sockets:
            s.close()


def setup(root):
    (root / "config").mkdir()
    config = json.loads((HERE / "runtime.example.json").read_text())
    config.update(runtime="linux", health_timeout=5)
    config["ports"], config["internal_ports"] = ports()
    atomic(root / "config/runtime.json", config)
    r = Runtime(root)
    r.initialize()
    return r


def fixture_package(r, ident, selected=SERVICES, *, fail=False, protocol=SIGNATURE, schema=SCHEMA):
    directory = r.root / "incoming" / ident
    directory.mkdir()
    services = {}
    for service in selected:
        path = directory / f"meowwave-{service}"
        path.write_text(FIXTURE.replace("FAIL", str(fail)))
        services[service] = {"size": path.stat().st_size, "sha256": digest(path), "schema": schema}
    atomic(directory / "manifest.json", {"id": ident, "format": 1, "target": TARGET,
           "protocol": protocol, "services": services, "branch": "test", "commit": "test",
           "dirty": True, "built_at": "test"})
    return directory


class DeploymentTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.r = setup(Path(self.temp.name))
        self.tx = Transaction(self.r, allow_test=True)

    def tearDown(self):
        try:
            self.r.stop()
        finally:
            self.temp.cleanup()

    def install(self):
        fixture_package(self.r, "one")
        self.tx.install("one")
        self.assertTrue(self.r.probe("server"))
        with sqlite3.connect(self.r.db("server")) as db:
            db.execute("INSERT INTO fixture VALUES ('keep')")
        (self.r.data["storage"] / "audio").mkdir()
        (self.r.data["storage"] / "audio" / "fixture.bin").write_bytes(b"synthetic bytes")

    def values(self):
        with sqlite3.connect(self.r.db("server")) as db:
            return db.execute("SELECT value FROM fixture ORDER BY value").fetchall()

    def test_update_failure_and_rollback_preserve_data(self):
        self.install()
        media = self.r.data["storage"] / "audio" / "fixture.bin"
        fixture_package(self.r, "two", ("server",))
        self.tx.install("two")
        self.assertEqual(self.r.state()["versions"], {"server": "two", "storage": "one"})
        self.assertEqual(self.values(), [("keep",)])
        fixture_package(self.r, "broken", ("server",), fail=True)
        with self.assertRaisesRegex(RuntimeError, "Readiness"):
            self.tx.install("broken")
        self.assertEqual(self.r.state()["versions"]["server"], "two")
        self.assertEqual(self.values(), [("keep",)])
        self.assertEqual(media.read_bytes(), b"synthetic bytes")
        self.tx.rollback(SERVICES)
        self.assertEqual(self.r.state()["versions"], {"server": "one", "storage": "one"})
        self.assertEqual(self.values(), [("keep",)])

    def test_corruption_protocol_and_schema_rejected(self):
        self.install()
        bad = fixture_package(self.r, "corrupt", ("server",))
        (bad / "meowwave-server").write_text("wrong")
        with self.assertRaisesRegex(ValueError, "Corrupt"):
            self.tx.install("corrupt")
        fixture_package(self.r, "protocol", ("server",), protocol="c" * 64)
        with self.assertRaisesRegex(ValueError, "incompatible"):
            self.tx.install("protocol")
        self.assertTrue(self.r.active("server"))
        fixture_package(self.r, "schema", schema="d" * 64)
        self.tx.install("schema")
        with self.assertRaisesRegex(ValueError, "Schema changed"):
            self.tx.rollback(SERVICES)
        self.assertEqual(self.values(), [("keep",)])

    def test_interrupted_activation_restores_and_reopens_gate(self):
        self.install()
        old = self.r.state()
        self.r.stop()
        snapshot_id = self.tx.snapshot()
        self.tx.save({"phase": "activating", "previous": old, "snapshot": snapshot_id})
        with sqlite3.connect(self.r.db("server")) as db:
            db.execute("DELETE FROM fixture")
        self.tx.recover()
        self.assertEqual(self.values(), [("keep",)])
        with urllib.request.urlopen(f"http://127.0.0.1:{self.r.config['ports']['server']}/health/ready") as response:
            self.assertEqual(json.load(response), {"status": "ok"})

    def test_backup_restore_fresh_and_refuse_overwrite(self):
        from backup import restore_fresh, validate_snapshot
        self.install()
        self.r.stop()
        ident = self.tx.snapshot("manual")
        source = self.r.root / "snapshots" / ident
        validate_snapshot(source)
        with tempfile.TemporaryDirectory() as temp:
            fresh = setup(Path(temp))
            shutil.copytree(source, fresh.root / "incoming" / ident)
            restore_fresh(fresh, ident)
            restore_fresh(fresh, ident)
            with sqlite3.connect(fresh.db("server")) as db:
                self.assertEqual(db.execute("SELECT value FROM fixture").fetchall(), [("keep",)])
            with sqlite3.connect(fresh.db("server")) as db:
                db.execute("INSERT INTO fixture VALUES ('newer')")
            with self.assertRaisesRegex(ValueError, "different"):
                restore_fresh(fresh, ident)
        shutil.copytree(source, self.r.root / "incoming" / ident)
        with self.assertRaisesRegex(ValueError, "Fresh-host"):
            restore_fresh(self.r, ident)

    def test_gate_is_closed_before_commit(self):
        self.install()
        old = self.r.state()
        self.tx.save({"phase": "stopping", "previous": old})
        with self.assertRaises((OSError, IOError)):
            urllib.request.urlopen(f"http://127.0.0.1:{self.r.config['ports']['server']}/health/ready", timeout=1)
        self.tx.recover()

    def test_private_deploy_lock(self):
        with lock(self.r.root / "deploy.lock"):
            with self.assertRaises(BlockingIOError):
                with lock(self.r.root / "deploy.lock"):
                    pass

    def test_migration_resume_conflict_and_data_integrity(self):
        with tempfile.TemporaryDirectory() as source:
            root = Path(source)
            server, storage, cache = [root / n for n in ("server", "storage", "cache")]
            for path in (server, storage, cache):
                path.mkdir()
            for db in (server / "dev.sqlite", storage / "storage.sqlite"):
                with sqlite3.connect(db) as conn:
                    conn.execute("CREATE TABLE items(value TEXT)")
                    conn.execute("INSERT INTO items VALUES ('synthetic')")
            (server / "dev.sqlite.offline-key").write_bytes(b"fake key")
            (storage / "audio.bin").write_bytes(b"fake audio")
            package = stage(cache, server, "dev.sqlite", storage, "migration-fixture")
            target = self.r.root / "incoming" / package.name
            shutil.copytree(package, target)
            # Simulate interruption after copying the first bytes of a file.
            partial = self.r.data["storage"].parent / ".meowwave-import-migration-fixture-storage"
            partial.mkdir()
            (partial / "audio.bin").write_bytes(b"partial")
            import_data(self.r, package.name)
            import_data(self.r, package.name)
            self.assertEqual((self.r.data["storage"] / "audio.bin").read_bytes(), b"fake audio")
            self.assertEqual((self.r.data["server"] / "server.sqlite.offline-key").read_bytes(), b"fake key")
            self.assertTrue((server / "dev.sqlite").exists())
            (self.r.data["storage"] / "audio.bin").write_bytes(b"changed")
            with self.assertRaisesRegex(ValueError, "conflicting"):
                import_data(self.r, package.name)


class SourceTests(unittest.TestCase):
    def test_working_tree_and_local_branch_snapshot(self):
        with tempfile.TemporaryDirectory() as root:
            repo = Path(root) / "repo"
            repo.mkdir()
            subprocess.run(["git", "init", "-b", "main", str(repo)], check=True, stdout=subprocess.DEVNULL)
            (repo / "Cargo.toml").write_text("original")
            subprocess.run(["git", "-C", str(repo), "add", "."], check=True)
            subprocess.run(["git", "-C", str(repo), "-c", "user.name=Smoke", "-c",
                            "user.email=smoke@example.invalid", "commit", "-m", "fixture"], check=True,
                           stdout=subprocess.DEVNULL)
            (repo / "Cargo.toml").write_text("working")
            dest = Path(root) / "snapshot"
            dest.mkdir()
            self.assertTrue(snapshot(repo, dest, None)["dirty"])
            self.assertEqual((dest / "Cargo.toml").read_text(), "working")
            subprocess.run(["git", "-C", repo, "branch", "local"], check=True)
            self.assertFalse(snapshot(repo, dest, "local")["dirty"])
            self.assertEqual((dest / "Cargo.toml").read_text(), "original")
            origin = Path(root) / "origin"
            subprocess.run(["git", "clone", "-q", str(repo), str(origin)], check=True)
            subprocess.run(["git", "-C", repo, "remote", "add", "origin", origin], check=True)
            local = subprocess.check_output(["git", "-C", repo, "rev-parse", "main"])
            snapshot(repo, dest, "main")
            (origin / "Cargo.toml").write_text("updated")
            subprocess.run(["git", "-C", origin, "-c", "user.name=Smoke", "-c",
                            "user.email=smoke@example.invalid", "commit", "-qam", "update"], check=True)
            latest = subprocess.check_output(["git", "-C", origin, "rev-parse", "main"])
            self.assertEqual(snapshot(repo, dest, "main")["commit"], latest.decode().strip())
            self.assertEqual((dest / "Cargo.toml").read_text(), "updated")
            self.assertEqual(subprocess.check_output(["git", "-C", repo, "rev-parse", "main"]), local)
            self.assertEqual((repo / "Cargo.toml").read_text(), "working")
            origin.rename(Path(root) / "offline")
            with self.assertRaises(subprocess.CalledProcessError):
                snapshot(repo, dest, "main")

    def test_sqlite_committed_wal_is_backed_up(self):
        with tempfile.TemporaryDirectory() as root:
            source, target = Path(root) / "source.sqlite", Path(root) / "snapshot.sqlite"
            with sqlite3.connect(source) as db:
                db.execute("PRAGMA journal_mode=WAL")
                db.execute("CREATE TABLE values_test(value TEXT)")
                db.execute("INSERT INTO values_test VALUES ('wal')")
                db.commit()
                sqlite_copy(source, target)
                with sqlite3.connect(target) as copied:
                    self.assertEqual(copied.execute("SELECT value FROM values_test").fetchall(), [("wal",)])


if __name__ == "__main__":
    os.umask(0o077)
    unittest.main()
