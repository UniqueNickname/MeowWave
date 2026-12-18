"""Read only approved local files; do not open remote sources."""
from dataclasses import dataclass
import hashlib
import json
from pathlib import Path

from rows import FIELDS, canonical_json, display

SHARDS = tuple(f"train-{i:05d}-of-00003.parquet" for i in range(3))
MAPPING = "artist_genre_map.json"
MAX_GROUP_BYTES = 256 * 1024 * 1024
BATCH_ROWS = 4096


class CatalogError(Exception):
    """A concise error message safe to display without data or local paths."""


@dataclass(frozen=True)
class Inputs:
    paths: tuple
    footer: tuple
    mapping: Path | None
    genres: dict
    descriptor: dict

    @property
    def input_id(self):
        return hashlib.sha256(canonical_json(self.descriptor).encode()).hexdigest()


def plain_file(path):
    return path.is_file() and not path.is_symlink()


def open_parquet(path):
    import pyarrow.parquet as pq

    return pq.ParquetFile(
        path, memory_map=False, pre_buffer=False, page_checksum_verification=True,
        thrift_string_size_limit=16 * 1024 * 1024, thrift_container_size_limit=4_000_000,
    )


def file_signature(path, name):
    before = path.stat()
    with path.open("rb") as stream:
        digest = hashlib.file_digest(stream, "sha256").hexdigest()
    after = path.stat()
    if (before.st_size, before.st_mtime_ns) != (after.st_size, after.st_mtime_ns):
        raise CatalogError(f"INPUT_CHANGED: {name}")
    return {"name": name, "bytes": after.st_size, "sha256": digest}


def discover(root):
    folders = [directory for directory in (root, root / "data") if directory.is_dir()]
    if (root / "data").is_symlink():
        folders = [root]
    candidates = [
        (directory, tuple(sorted(path.name for path in directory.glob("train-*.parquet"))))
        for directory in folders
    ]
    candidates = [(directory, names) for directory, names in candidates if names]
    if len(candidates) != 1 or candidates[0][1] != SHARDS:
        raise CatalogError("INPUT_SHARDS: expected exactly train-00000…00002-of-00003 in one directory")
    directory = candidates[0][0]
    paths = tuple(directory / name for name in SHARDS)
    if not all(plain_file(path) for path in paths):
        raise CatalogError("INPUT_SHARDS: shards must be regular local files")
    options = [p for p in {root / MAPPING, directory / MAPPING} if p.exists() or p.is_symlink()]
    if len(options) > 1 or (options and not plain_file(options[0])):
        raise CatalogError("INPUT_GENRES: expected one optional regular JSON file")
    return paths, options[0] if options else None


def mapping_values(path):
    if path is None:
        return {}
    with path.open("rb") as stream:
        payload = stream.read(4 * 1024 * 1024 + 1)
    if len(payload) > 4 * 1024 * 1024:
        raise CatalogError("INPUT_GENRES: mapping exceeds size limit")
    try:
        value = json.loads(payload)
    except (UnicodeError, ValueError) as error:
        raise CatalogError("INPUT_GENRES: malformed UTF-8 JSON") from error
    if not isinstance(value, dict) or len(value) > 32768:
        raise CatalogError("INPUT_GENRES: expected an index-to-name JSON object")
    normalized = {}
    for code, label in value.items():
        if not code.isascii() or not code.isdecimal() or len(code) > 5 or not 0 <= int(code) <= 32767:
            raise CatalogError("INPUT_GENRES: invalid index")
        if int(code) == 0:
            continue
        clean = display(label)
        if clean is None or str(int(code)) in normalized:
            raise CatalogError("INPUT_GENRES: invalid or duplicate genre")
        normalized[str(int(code))] = clean
    return normalized


def inspect(root):
    paths, mapping = discover(root)
    description, footers = [], []
    for path in paths:
        signature = file_signature(path, path.name)
        try:
            with open_parquet(path) as parquet:
                fields = parquet.schema_arrow
                if len(fields) != len(FIELDS) or {field.name: str(field.type) for field in fields} != FIELDS:
                    raise CatalogError(f"INPUT_SCHEMA: {path.name} must match the 27-field schema")
                count = parquet.metadata.num_rows
                groups = parquet.num_row_groups
                if groups > 200_000 or count > 100_000_000:
                    raise CatalogError(f"INPUT_SIZE: {path.name} exceeds the supported limits")
                for group in range(groups):
                    info = parquet.metadata.row_group(group)
                    if info.total_byte_size > MAX_GROUP_BYTES or info.num_rows > 200_000:
                        raise CatalogError(f"INPUT_GROUP: {path.name} has an oversized row group")
        except (OSError, ValueError, TypeError) as error:
            raise CatalogError(f"INPUT_PARQUET: unreadable footer in {path.name}") from error
        footers.append((count, groups))
        description.append({**signature, "rows": count, "groups": groups})
    genre_signature = file_signature(mapping, MAPPING) if mapping else None
    return Inputs(paths, tuple(footers), mapping, mapping_values(mapping), {
        "source_namespace": "spotify", "input_format": "embeat-compatible-parquet-v1",
        "shards": description, "genre_map": genre_signature,
    })


def verify_unchanged(inputs):
    for path, expected in zip(inputs.paths, inputs.descriptor["shards"]):
        actual = file_signature(path, path.name)
        if actual != {key: expected[key] for key in actual}:
            raise CatalogError(f"INPUT_CHANGED: {path.name}")
    if inputs.mapping and file_signature(inputs.mapping, MAPPING) != inputs.descriptor["genre_map"]:
        raise CatalogError("INPUT_CHANGED: genre mapping")
