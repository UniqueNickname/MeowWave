import hashlib
from pathlib import Path
import sqlite3
import tempfile
import unittest

from coverage_probe import measure


class CoverageTest(unittest.TestCase):
    def setUp(self):
        self.directory = tempfile.TemporaryDirectory()
        self.addCleanup(self.directory.cleanup)
        self.path = Path(self.directory.name) / "backup ?%20.sqlite"
        with sqlite3.connect(self.path) as db:
            db.executescript("""
                CREATE TABLE recordings(id, merged_to);
                CREATE TABLE embedding_models(id, name, version, dim, status);
                CREATE TABLE embeddings(recording_id, model_id, version, dim, trust, vector);
                CREATE TABLE catalog_external_ids(provider, entity_kind, recording_id, external_id, verified);
                CREATE TABLE metadata_evidence(kind, entity_id, field, origin, value);
                INSERT INTO recordings VALUES ('confirmed',NULL),('untrusted',NULL),
                    ('conflict',NULL),('provisional',NULL),('old','confirmed');
                INSERT INTO embedding_models VALUES ('m','test','v1',1,'allowed'),('n','test','v2',1,'disabled');
                INSERT INTO embeddings VALUES ('confirmed','m','v1',1,1,x'0000803f'),
                    ('untrusted','m','v1',1,0,x'0000803f'),('old','m','v1',1,1,x'0000803f'),
                    ('conflict','m','v1',1,1,x'00'),('confirmed','n','v2',1,1,x'0000803f');
                INSERT INTO catalog_external_ids VALUES
                    ('spotify','recording','confirmed','AAAAAAAAAAAAAAAAAAAAAA',1),
                    ('spotify','recording','untrusted','BBBBBBBBBBBBBBBBBBBBBB',0),
                    ('spotify','recording','conflict','CCCCCCCCCCCCCCCCCCCCCC',1),
                    ('spotify','recording','conflict','DDDDDDDDDDDDDDDDDDDDDD',0),
                    ('spotify','recording','provisional','EEEEEEEEEEEEEEEEEEEEEE',1),
                    ('spotify','recording','old','FFFFFFFFFFFFFFFFFFFFFF',1);
                INSERT INTO metadata_evidence VALUES
                    ('recording','provisional','local_catalog_ref','local_catalog','{"provisional":true}');
            """)

    def test_counts_without_exposing_recordings_or_changing_backup(self):
        before = hashlib.sha256(self.path.read_bytes()).digest()
        result = measure(self.path)
        self.assertEqual(result["active_recordings_denominator"], 4)
        self.assertEqual(result["catalog_verified_link_rows"], 1)
        self.assertEqual(result["allowed_models"], [
            {"name": "test", "version": "v1", "dim": 1, "compatible_trusted_rows": 1}
        ])
        self.assertIsNone(result["snapshot_feature_coverage"])
        self.assertNotIn("confirmed", repr(result))
        self.assertEqual(hashlib.sha256(self.path.read_bytes()).digest(), before)

    def test_refuses_sidecar(self):
        Path(str(self.path) + "-wal").touch()
        with self.assertRaisesRegex(ValueError, "standalone_backup_required"):
            measure(self.path)


if __name__ == "__main__":
    unittest.main()
