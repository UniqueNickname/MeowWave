"""Offline synthetic fixtures for importer CLI, persistence and version gates."""
from contextlib import closing
import errno
import json
import os
from pathlib import Path
import sqlite3
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

# Test via the same modules and command used by meowwave.cmd.
SCRIPT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(SCRIPT))

import pyarrow as pa  # noqa: E402

from database import APPLICATION_ID, FORMAT_VERSION, ingest_batch  # noqa: E402
from import_catalog import (  # noqa: E402
    atomic_select, build, build_lock, current, descriptor,
)
from inputs import CatalogError, SHARDS, inspect  # noqa: E402
from synthetic import row, schema, three_shards  # noqa: E402


class CatalogImport(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        self.source = self.root / "source"
        self.output = self.root / "catalog"

    def fixture(self, extra=None):
        shared = row(1, artist_genres=None)
        three_shards(self.source / "data", [
            [shared, row(2, isrc=shared["isrc"]), row(4)],
            [shared, row(4, track_name="conflicting ID"), row(8, track_name=None)],
            [row(3, isrc=None, duration=None, key=-1, valence=float("nan"),
                 album_id=None, artist_id=None, release_year=0, artist_genres="тег"),
             *(extra or [])],
        ])
        (self.source / "artist_genre_map.json").write_text('{"1":"Синтетический жанр"}', encoding="utf-8")

    def build(self, **kwargs):
        return build(self.source, self.output, progress=lambda *_: None, **kwargs)

    def db_path(self, value):
        return self.output / f"catalog-{value['snapshot_id']}.sqlite"

    def test_cli_reads_only_catalog_settings_from_windows_dotenv(self):
        self.fixture()
        env_file = self.root / ".env"
        env_file.write_bytes((
            '\ufeff MEOWWAVE_CATALOG_ALLOW_LOCAL_IMPORT = "1" # test permission\r\n'
            f'MEOWWAVE_EMBEAT_PATH="{self.source.as_posix()}"\r\n'
            f'MEOWWAVE_CATALOG_PATH={self.output.as_posix()} # separate output\r\n'
            'MEOWWAVE_DB_PATH=unused-user-database.sqlite\r\n'
        ).encode("utf-8"))
        env = {key: value for key, value in os.environ.items() if not
               key.startswith(("MEOWWAVE_CATALOG_", "MEOWWAVE_EMBEAT_"))}
        cli = [sys.executable, str(SCRIPT / "import_catalog.py")]

        no_permission = subprocess.run([*cli, "setup"], env={
            **env, "MEOWWAVE_CATALOG_ALLOW_LOCAL_IMPORT": "0",
        }, cwd=self.root, capture_output=True, text=True)
        self.assertEqual(no_permission.returncode, 1)
        self.assertIn("CATALOG_RIGHTS", no_permission.stderr)
        self.assertFalse(self.output.exists())

        ready = subprocess.run([*cli, "setup"], env=env, cwd=self.root, capture_output=True, text=True)
        self.assertEqual(ready.returncode, 0, ready.stderr)
        status = subprocess.run([*cli, "status"], env=env, cwd=self.root, capture_output=True, text=True)
        self.assertEqual(status.returncode, 0, status.stderr)
        self.assertEqual(json.loads(status.stdout)["state"], "ready")
        self.assertFalse((self.root / "unused-user-database.sqlite").exists())

    def test_counters_identity_and_features_on_three_shards(self):
        self.fixture()
        m = self.build()
        self.assertEqual(m["counts"], {
            "input": 7, "accepted": 3, "duplicate": 1,
            "rejected": 3, "conflicting_ids": 1, "unknown": 1,
        })
        self.assertEqual(m["source_namespace"], "spotify")
        self.assertIsNotNone(m["genre_map"])
        self.assertNotIn(str(self.source), json.dumps(m))
        with closing(sqlite3.connect(self.db_path(m))) as db:
            self.assertEqual(db.execute("PRAGMA application_id").fetchone(), (APPLICATION_ID,))
            self.assertEqual(db.execute("PRAGMA user_version").fetchone(), (FORMAT_VERSION,))
            self.assertEqual(db.execute("SELECT external_id FROM track ORDER BY external_id").fetchall(),
                             [(row(i)["track_id"],) for i in [1, 2, 3]])
            self.assertEqual(db.execute("SELECT COUNT(*) FROM track WHERE isrc=?",
                                        (row(1)["isrc"],)).fetchone(), (2,))
            self.assertEqual(db.execute("SELECT count(*) FROM track_fts WHERE track_fts MATCH 'etoile'").fetchone(), (3,))
            self.assertEqual(db.execute("SELECT count(*) FROM track_fts WHERE track_fts MATCH 'тест'").fetchone(), (3,))
            self.assertEqual(db.execute("SELECT count(*) FROM artist_fts WHERE artist_fts MATCH 'исполнитель'").fetchone(), (2,))
            self.assertEqual(db.execute("SELECT count(*) FROM album_fts WHERE album_fts MATCH 'синтетический'").fetchone(), (1,))
            self.assertEqual(db.execute(
                "SELECT key, mode, energy, loudness FROM audio_features JOIN track t ON t.id=track_id WHERE external_id=?",
                (row(1)["track_id"],)).fetchone(), (1, 0, 0.0, -12.5))
            self.assertEqual(db.execute(
                "SELECT key, valence, duration_ms, release_year FROM audio_features JOIN track t ON t.id=track_id WHERE external_id=?",
                (row(3)["track_id"],)).fetchone(), (None, None, None, None))
            self.assertEqual(db.execute("SELECT mapped_genre,genre_confidence FROM artist WHERE external_id=?",
                                        (row(1)["artist_id"],)).fetchone(), ("Синтетический жанр", "inferred"))
            self.assertEqual(db.execute("SELECT duration_ms FROM track WHERE external_id=?",
                                        (row(1)["track_id"],)).fetchone(), (113000,))
        self.assertFalse(Path(str(self.db_path(m)) + "-wal").exists())

    def test_same_artist_name_does_not_merge_distinct_external_ids(self):
        first = row(101, artist_name="Example Alias", artist_idx=7)
        second = row(102, artist_name="EXAMPLE ALIAS", artist_idx=7,
                     track_name=first["track_name"], isrc=first["isrc"])
        third = row(103, artist_name=first["artist_name"], artist_id=first["artist_id"])
        missing = row(104, artist_id=None, artist_name=second["artist_name"])
        three_shards(self.source / "data", [[first], [second], [third, missing]])

        manifest = self.build()
        with closing(sqlite3.connect(self.db_path(manifest))) as db:
            joined = db.execute("""
                SELECT t.external_id, a.external_id, a.search_title
                FROM track t LEFT JOIN artist a ON a.id=t.artist_id
                ORDER BY t.external_id
            """).fetchall()
            self.assertEqual(joined, [
                (first["track_id"], first["artist_id"], "example alias"),
                (second["track_id"], second["artist_id"], "example alias"),
                (third["track_id"], first["artist_id"], "example alias"),
                (missing["track_id"], None, None),
            ])
            self.assertEqual(db.execute("""
                SELECT count(*) FROM artist_fts WHERE artist_fts MATCH 'example'
            """).fetchone(), (2,))

    def test_missing_shard_and_wrong_schema_do_not_publish(self):
        self.fixture()
        (self.source / "data" / SHARDS[2]).unlink()
        with self.assertRaisesRegex(CatalogError, "INPUT_SHARDS"):
            self.build()
        fields = schema().set(14, pa.field("duration", pa.int64()))
        three_shards(self.source / "data", [[row(1)], [row(2)], [row(3)]], field_types=fields)
        with self.assertRaisesRegex(CatalogError, "INPUT_SCHEMA"):
            self.build()
        self.assertIsNone(current(self.output))

    def test_repeat_and_rebuild_are_explicit_and_keep_old_generation(self):
        self.fixture()
        first = self.build()
        same = self.build()
        self.assertTrue(same["reused"])
        self.assertEqual(first["snapshot_id"], same["snapshot_id"])
        next_one = self.build(rebuild=True)
        self.assertEqual(next_one["generation"], 2)
        self.assertNotEqual(first["snapshot_id"], next_one["snapshot_id"])
        self.assertTrue(self.db_path(first).is_file())
        self.assertEqual(current(self.output)["snapshot_id"], next_one["snapshot_id"])

    def test_resume_after_completed_checkpoint_and_batch_rollback(self):
        self.fixture()
        def write_then_fail(db, batch):
            ingest_batch(db, batch)
            raise OSError(errno.ENOSPC, "disk")

        with patch("import_catalog.ingest_batch", side_effect=write_then_fail):
            with self.assertRaisesRegex(CatalogError, "CATALOG_INGEST"):
                self.build()
        staged = list(self.output.glob("stage-*.sqlite"))
        self.assertEqual(len(staged), 1)
        with closing(sqlite3.connect(staged[0])) as db:
            self.assertEqual(db.execute("SELECT read_rows FROM checkpoint").fetchone(), (0,))
            self.assertEqual(db.execute("SELECT count(*) FROM track").fetchone(), (0,))
        calls = []

        def interrupted(*values):
            calls.append(values)
            raise KeyboardInterrupt

        with self.assertRaises(KeyboardInterrupt):
            build(self.source, self.output, progress=interrupted)
        with closing(sqlite3.connect(staged[0])) as db:
            self.assertEqual(db.execute("SELECT shard,row_group,read_rows FROM checkpoint").fetchone(), (1, 0, 3))
        self.assertEqual(calls[0][0], 3)
        m = self.build()
        self.assertEqual(m["counts"]["input"], 7)
        self.assertEqual(m["counts"]["accepted"], 3)

    def test_disk_failure_and_pointer_failure_preserve_published_snapshot(self):
        self.fixture()
        original = self.build()
        self.fixture(extra=[row(10)])
        with self.assertRaisesRegex(CatalogError, "CATALOG_REBUILD_REQUIRED"):
            self.build()
        with patch("import_catalog.shutil.disk_usage") as disk:
            disk.return_value.free = 1
            with self.assertRaisesRegex(CatalogError, "CATALOG_DISK"):
                self.build(rebuild=True)
        with patch("import_catalog.atomic_select", side_effect=OSError(errno.ENOSPC, "disk")):
            with self.assertRaises(OSError):
                self.build(rebuild=True)
        self.assertEqual(current(self.output)["snapshot_id"], original["snapshot_id"])
        with patch("import_catalog.ingest", side_effect=AssertionError("must not rebuild sealed file")):
            new = self.build(rebuild=True)
        self.assertEqual(new["counts"]["accepted"], 4)
        self.assertEqual(new["snapshot_id"], current(self.output)["snapshot_id"])

    def test_verify_hash_changes_do_not_publish(self):
        self.fixture()
        def change(*_):
            (self.source / "artist_genre_map.json").write_text('{"1":"Changed"}', encoding="utf-8")
        with self.assertRaisesRegex(CatalogError, "INPUT_CHANGED"):
            build(self.source, self.output, progress=change)
        self.assertIsNone(current(self.output))

    def test_missing_mapping_status_without_inputs_and_genre_evidence(self):
        self.fixture()
        (self.source / "artist_genre_map.json").unlink()
        m = self.build()
        self.assertIsNone(m["genre_map"])
        for parent, _, files in os.walk(self.source):
            for file in files:
                Path(parent, file).unlink()
        env = {**os.environ, "MEOWWAVE_CATALOG_PATH": str(self.output)}
        env.pop("MEOWWAVE_EMBEAT_PATH", None)
        proc = subprocess.run([sys.executable, SCRIPT / "import_catalog.py", "status"],
                              env=env, capture_output=True, text=True, check=True)
        value = json.loads(proc.stdout)
        self.assertEqual(value["state"], "ready")
        self.assertEqual(value["snapshot_id"], m["snapshot_id"])

    def test_cli_requires_authorization_and_can_publish_after_opt_in(self):
        self.fixture()
        env = {**os.environ, "MEOWWAVE_CATALOG_PATH": str(self.output),
               "MEOWWAVE_EMBEAT_PATH": str(self.source)}
        env.pop("MEOWWAVE_CATALOG_ALLOW_LOCAL_IMPORT", None)
        args = [sys.executable, SCRIPT / "import_catalog.py", "setup"]
        denied = subprocess.run(args, env=env, capture_output=True, text=True)
        self.assertIn("CATALOG_RIGHTS", denied.stderr)
        self.assertNotEqual(denied.returncode, 0)
        self.assertFalse(self.output.exists())
        env["MEOWWAVE_CATALOG_ALLOW_LOCAL_IMPORT"] = "1"
        done = subprocess.run(args, env=env, capture_output=True, text=True, check=True)
        self.assertEqual(json.loads(done.stdout.splitlines()[-1])["counts"]["accepted"], 3)

    def test_selector_cannot_escape_and_stale_staging_is_not_readable(self):
        self.output.mkdir()
        (self.output / "current.json").write_text('{"snapshot_id":"../private"}')
        with self.assertRaisesRegex(CatalogError, "CATALOG_SELECTOR"):
            current(self.output)
        self.fixture()
        snap = descriptor(inspect(self.source), 1)["snapshot_id"]
        atomic_select(self.output, snap)
        with self.assertRaisesRegex(CatalogError, "CATALOG_SELECTOR"):
            current(self.output)

    def test_workspace_lock(self):
        self.fixture()
        self.output.mkdir()
        with build_lock(self.output):
            with self.assertRaisesRegex(CatalogError, "CATALOG_BUSY"):
                self.build()


if __name__ == "__main__":
    unittest.main()
