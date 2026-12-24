import hashlib
import io
from pathlib import Path
import sqlite3
import tarfile
import tempfile
import unittest
from unittest.mock import patch
import xml.etree.ElementTree as ET

import deploy
from migrate import set_endpoint
from mobile import resources


class Deployment(unittest.TestCase):
    def test_selective_bundle(self):
        with tempfile.TemporaryDirectory() as tmp:
            binary = Path(tmp) / "server"
            binary.write_bytes(b"ELF")
            data = deploy.bundle({"server": binary}, "123-dirty")
            with tarfile.open(fileobj=io.BytesIO(data)) as archive:
                self.assertNotIn("storage", archive.getnames())
                self.assertEqual(archive.extractfile("server.version").read(), b"123-dirty\n")
                for line in archive.extractfile("SHA256SUMS").read().decode().splitlines():
                    digest, path = line.split("  ")
                    self.assertEqual(hashlib.sha256(archive.extractfile(path).read()).hexdigest(), digest)
                    self.assertNotIn(b"\r", archive.extractfile(path).read())

    def test_local_branch_only(self):
        with self.assertRaises(ValueError):
            with deploy.tree("--detach"):
                self.fail("unexpected checkout")

    def test_invalid_args(self):
        for args in [["--storage", "--server"], ["rollback", "--branch", "x"]]:
            with patch("sys.stderr", io.StringIO()), self.assertRaises(SystemExit):
                deploy.parse(args)

    def test_targeted_certificate(self):
        with tempfile.TemporaryDirectory() as tmp:
            directory = Path(tmp)
            resources(directory, "192.168.1.80", b"certificate")
            xml = ET.parse(directory / "res/xml/phone_network.xml")
            self.assertEqual(xml.find(".//domain").text, "192.168.1.80")
            self.assertEqual(xml.find(".//certificates").get("src"), "@raw/phone")
            self.assertEqual(xml.find(".//domain-config").get("cleartextTrafficPermitted"), "false")
            with self.assertRaises(ValueError):
                resources(directory, "127.0.0.1", b"certificate")

    def test_endpoint_migration_fences_identity(self):
        db = sqlite3.connect(":memory:")
        db.execute("create table storage_nodes(id, generation, credential_hash, endpoint, enabled, revoked_at)")
        db.execute("insert into storage_nodes values ('node',1,?,'old',1,null)",
                   (hashlib.sha256(b"local").digest(),))
        db.commit()
        node = dict(node_id="node", generation=2, credential="local", server="http://127.0.0.1:8787/")
        with self.assertRaises(ValueError):
            set_endpoint(db, node, "192.168.1.80")
        self.assertEqual(db.execute("select endpoint from storage_nodes").fetchone(), ("old",))
        node["generation"] = 1
        set_endpoint(db, node, "192.168.1.80")
        self.assertEqual(db.execute("select endpoint from storage_nodes").fetchone(),
                         ("https://192.168.1.80:8444/",))
        db.close()

    def test_local_build_lock(self):
        with tempfile.TemporaryDirectory() as tmp:
            with patch.object(deploy, "CONFIG", Path(tmp)), deploy.local_lock():
                with self.assertRaises(RuntimeError), deploy.local_lock():
                    self.fail("concurrent build")

    def test_windows_path_case_preserves_registered_digest(self):
        from migrate import normalized_paths
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root / "Example").mkdir()
            (root / "Example" / "track").write_bytes(b"fixture")
            digest = hashlib.sha256(b"fixture").hexdigest()
            rows = [("example/track", digest)]
            self.assertEqual(list(normalized_paths(root, rows)),
                             [("Example/track", "example/track", digest)])
            with self.assertRaises(ValueError):
                list(normalized_paths(root, [("example/track", "bad")]))


if __name__ == "__main__":
    unittest.main()
