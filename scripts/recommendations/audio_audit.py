"""Inspect one already-local MeowWave analyzer manifest; never load an ONNX graph."""
import argparse
import hashlib
import json
from pathlib import Path
import re
import sys


MAX_MANIFEST = 64 * 1024
MAX_PACKAGE_FILE = 512 * 1024 * 1024
HEX_SHA = re.compile(r"[0-9a-f]{64}")
PROFILE = {
    "id": "d5c586c1-1269-5936-94c5-9c1f6c59884f",
    "version": "clap-htsat-base-int8-mf-v1",
    "dim": 512,
    "artifact_digest": "baa68c1c2509ac24a519d5bdee8b49ec84baad8c1a908c3314af52d7cc27ebaa",
    "license": "Apache-2.0",
}
AUDIO_CONTRACT = {
    "runtime": "onnxruntime",
    "sample_rate": 48000,
    "channels": 1,
    "window_ms": 10000,
    "aggregation": "window_mean_l2",
    "preprocessing": "media_foundation_mono_48khz_repeatpad_v1",
    "model_revision": "02f1323bfd1363e2c74de5f4da73d84e324afd00",
    "onnxruntime_version": "1.24.4",
}
ATTRIBUTES = (
    "tempo_bpm", "energy", "vocal_instrumental", "speechiness",
    "mood", "genre", "key_mode", "time_signature", "danceability",
    "acousticness", "liveness", "valence", "loudness_db"
)


def unique_keys(items):
    result = {}
    for key, value in items:
        if key in result:
            raise ValueError("duplicate JSON key")
        result[key] = value
    return result


def invalid_constant(_value):
    raise ValueError("invalid JSON constant")


def read_manifest(path):
    with path.open("rb") as source:
        raw = source.read(MAX_MANIFEST + 1)
    if len(raw) > MAX_MANIFEST:
        raise ValueError("manifest exceeds size limit")
    result = json.loads(
        raw.decode("utf-8-sig"), object_pairs_hook=unique_keys,
        parse_constant=invalid_constant,
    )
    if not isinstance(result, dict):
        raise ValueError("manifest is not an object")
    return result


def object_field(obj, key):
    value = obj.get(key)
    return value if isinstance(value, dict) else {}


def expected_values(obj, expected):
    return all(type(obj.get(k)) is type(v) and obj[k] == v for k, v in expected.items())


def valid_sha(value):
    return isinstance(value, str) and HEX_SHA.fullmatch(value) is not None


def package_digests(obj):
    windows = object_field(object_field(obj, "manifest"), "windows")
    digests = {
        "audio.onnx": obj.get("artifact_digest"),
        "meowwave-analyzer.exe": windows.get("runner_sha256"),
        "onnxruntime.dll": windows.get("onnxruntime_sha256"),
    }
    return digests if all(map(valid_sha, digests.values())) else None


def verify_package(path, obj, client_data_root=None):
    digests = package_digests(obj)
    if digests is None:
        return "invalid_manifest"
    try:
        root = path.resolve().parent if client_data_root is None else client_data_root.resolve(strict=True)
        directory = root / "analysis" / digests["audio.onnx"]
        if directory.resolve() != directory:
            return "file_unavailable"
        for name, expected in digests.items():
            artifact = directory / name
            if artifact.resolve() != artifact or not artifact.is_file():
                return "file_unavailable"
            if artifact.stat().st_size > MAX_PACKAGE_FILE:
                return "file_too_large"
            digest = hashlib.sha256()
            size = 0
            with artifact.open("rb") as source:
                for block in iter(lambda: source.read(1024 * 1024), b""):
                    size += len(block)
                    if size > MAX_PACKAGE_FILE:
                        return "file_too_large"
                    digest.update(block)
            if digest.hexdigest() != expected:
                return "hash_mismatch"
    except (OSError, RuntimeError):
        return "file_unavailable"
    return "hashes_match_manifest"


def audit(obj, integrity="not_checked"):
    manifest = object_field(obj, "manifest")
    windows = object_field(manifest, "windows")
    pinned = (
        expected_values(obj, PROFILE)
        and expected_values(manifest, AUDIO_CONTRACT)
        and windows.get("directml") is False
        and package_digests(obj) is not None
    )
    supported = pinned and integrity in {"not_checked", "hashes_match_manifest"}
    return {
        "audit_version": 1,
        "profile": "pinned_clap_audio_only" if pinned else "unverified",
        "package_integrity": integrity,
        "runtime_inference": "not_executed",
        "registry_trust": "not_checked",
        "audio_similarity": "supported_with_active_registry_trust" if supported else "unverified",
        "text_audio": "not_available" if pinned else "unverified",
        "characteristics": dict.fromkeys(ATTRIBUTES, "unknown"),
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("manifest", type=Path, help="existing bundle/model.json")
    parser.add_argument("--verify-files", action="store_true", help="hash the three local package files without executing them")
    parser.add_argument("--client-data-root", type=Path, help="explicit installed client root; verify those files instead of the bundle copy")
    args = parser.parse_args()
    try:
        obj = read_manifest(args.manifest)
    except (OSError, ValueError, RecursionError):
        print(json.dumps({"audit_version": 1, "error": "invalid_or_unavailable_manifest"}))
        return 2
    integrity = "not_checked"
    if args.verify_files or args.client_data_root is not None:
        integrity = verify_package(args.manifest, obj, args.client_data_root)
    report = audit(obj, integrity)
    print(json.dumps(report, indent=2, sort_keys=True))
    return 0 if report["audio_similarity"] != "unverified" else 2


if __name__ == "__main__":
    sys.exit(main())
