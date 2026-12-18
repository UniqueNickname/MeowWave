import copy
import hashlib
import json
from pathlib import Path
import tempfile
import unittest

from audio_audit import audit, read_manifest, verify_package


VERSION = "clap-htsat-base-int8-mf-v1"
ID = "d5c586c1-1269-5936-94c5-9c1f6c59884f"
PIN = "baa68c1c2509ac24a519d5bdee8b49ec84baad8c1a908c3314af52d7cc27ebaa"


def fixture():
    return {
        "id": ID, "version": VERSION, "dim": 512, "artifact_digest": PIN,
        "license": "Apache-2.0",
        "manifest": {
            "runtime": "onnxruntime", "sample_rate": 48000, "channels": 1,
            "window_ms": 10000, "aggregation": "window_mean_l2",
            "preprocessing": "media_foundation_mono_48khz_repeatpad_v1",
            "model_revision": "02f1323bfd1363e2c74de5f4da73d84e324afd00",
            "onnxruntime_version": "1.24.4",
            "windows": {"runner_sha256": "a" * 64, "onnxruntime_sha256": "b" * 64, "directml": False},
        },
    }


class AuditTests(unittest.TestCase):
    def test_pinned_audio_graph_allows_similarity_only_not_semantic_predictions(self):
        report = audit(fixture())
        self.assertEqual(report["profile"], "pinned_clap_audio_only")
        self.assertEqual(report["audio_similarity"], "supported_with_active_registry_trust")
        self.assertEqual(report["package_integrity"], "not_checked")
        self.assertEqual(report["runtime_inference"], "not_executed")
        self.assertEqual(report["registry_trust"], "not_checked")
        self.assertEqual(report["text_audio"], "not_available")
        self.assertEqual(set(report["characteristics"].values()), {"unknown"})

    def test_wrong_space_or_preprocessing_cannot_claim_pinned_result(self):
        for key, value in [("id", "other"), ("version", "clap-new"), ("dim", 64), ("artifact_digest", "a" * 64)]:
            with self.subTest(key=key):
                v = fixture()
                v[key] = value
                self.assertEqual(audit(v)["audio_similarity"], "unverified")
        v = fixture()
        v["manifest"]["sample_rate"] = 44100
        self.assertEqual(audit(v)["profile"], "unverified")

    def test_file_hashes_verify_bytes_not_rights_or_inference(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            v = fixture()
            fake = b"synthetic fixture; not an executable or model"
            digest = hashlib.sha256(fake).hexdigest()
            v["artifact_digest"] = digest
            for key in ["runner_sha256", "onnxruntime_sha256"]:
                v["manifest"]["windows"][key] = digest
            files = root / "analysis" / digest
            files.mkdir(parents=True)
            for name in ["audio.onnx", "onnxruntime.dll", "meowwave-analyzer.exe"]:
                (files / name).write_bytes(fake)
            selected = root / "model.json"
            selected.write_text(json.dumps(v), encoding="utf-8-sig")
            loaded = read_manifest(selected)
            self.assertEqual(verify_package(selected, loaded), "hashes_match_manifest")
            installed = root / "separate-install"
            (installed / "analysis").mkdir(parents=True)
            self.assertEqual(verify_package(selected, loaded, installed), "file_unavailable")
            self.assertEqual(verify_package(selected, loaded, root), "hashes_match_manifest")
            report = audit(loaded, "hashes_match_manifest")
            self.assertEqual(report["profile"], "unverified")
            self.assertEqual(report["registry_trust"], "not_checked")
            (files / "audio.onnx").write_bytes(b"changed")
            self.assertEqual(verify_package(selected, loaded), "hash_mismatch")
            (files / "audio.onnx").unlink()
            self.assertEqual(verify_package(selected, loaded), "file_unavailable")

    def test_a_verification_failure_never_claims_similarity(self):
        self.assertEqual(audit(fixture(), "hash_mismatch")["audio_similarity"], "unverified")

    def test_contract_matches_the_pinned_packager(self):
        repo = Path(__file__).resolve().parents[2]
        builder = (repo / "scripts/windows-analyzer/build-package.ps1").read_text()
        stock = fixture()
        for item in [stock["id"], stock["version"], stock["artifact_digest"], stock["license"],
                     stock["manifest"]["preprocessing"], stock["manifest"]["model_revision"],
                     stock["manifest"]["onnxruntime_version"]]:
            self.assertIn("'" + item + "'", builder)
        self.assertIn("audio.int8.onnx", builder)
        self.assertNotIn("text.onnx", builder)
        self.assertNotIn("tokenizer.json", builder)

    def test_invalid_and_oversized_manifest_fail_closed(self):
        bad = copy.deepcopy(fixture())
        bad["dim"] = True
        self.assertEqual(audit(bad)["profile"], "unverified")
        bad["artifact_digest"] = "../../not-a-digest"
        self.assertEqual(verify_package(Path("model.json"), bad), "invalid_manifest")
        with tempfile.TemporaryDirectory() as d:
            path = Path(d) / "model.json"
            path.write_bytes(b" " * 70_000)
            with self.assertRaises(ValueError):
                read_manifest(path)
            path.write_text('{"dim": 512, "dim": 64}')
            with self.assertRaises(ValueError):
                read_manifest(path)


if __name__ == "__main__":
    unittest.main()
