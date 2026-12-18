"""Generate reproducible synthetic inputs; no songs, account data or datasets."""
import argparse
from pathlib import Path

import pyarrow as pa
import pyarrow.parquet as pq

from inputs import SHARDS
from rows import FIELDS


def schema():
    return pa.schema([
        (name, pa.float32() if kind == "float" else getattr(pa, kind)())
        for name, kind in FIELDS.items()
    ])


def row(i, **changes):
    values = dict.fromkeys(FIELDS)
    values.update(
        track_id=f"x{i:021d}", track_name=f"Étoile Тест 青い星 {i}",
        isrc=f"XXZZZ{i % 10_000_000:07d}", artist_id=f"a{i % 500:021d}",
        artist_idx=(i % 500) + 1, artist_name=f"Исполнитель {i % 500}",
        album_id=f"b{i // 12:021d}", album_name=f"Синтетический альбом {i // 12}",
        release_year=2001, explicit=i % 2, popularity=0.25,
        duration=113, time_signature=4, tempo=115, key=i % 12,
        mode=0, artist_genre_idx=1, loudness=-12.5, energy=0.0, valence=0.5,
    )
    return {**values, **changes}


def three_shards(root, rows_by_shard, *, field_types=None, group=2):
    root.mkdir(parents=True, exist_ok=True)
    for shard, rows in zip(SHARDS, rows_by_shard, strict=True):
        table = pa.Table.from_pylist(rows, schema=field_types if field_types is not None else schema())
        pq.write_table(table, root / shard, row_group_size=group)


def generate(root, count):
    root.mkdir(parents=True, exist_ok=True)
    if any((root / name).exists() for name in SHARDS):
        raise FileExistsError("refusing to overwrite existing Parquet")
    fields = schema()
    for shard, name in enumerate(SHARDS):
        first, stop = shard * count // 3, (shard + 1) * count // 3
        with pq.ParquetWriter(root / name, fields) as writer:
            for begin in range(first, stop, 2048):
                sample = [row(i) for i in range(begin, min(begin + 2048, stop))]
                writer.write_table(pa.Table.from_pylist(sample, schema=fields), row_group_size=1024)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("directory", type=Path)
    parser.add_argument("--rows", type=int, choices=(10_000, 100_000, 1_000_000), default=10_000)
    args = parser.parse_args()
    generate(args.directory, args.rows)
    print(f"Generated {args.rows} synthetic rows across 3 shards")


if __name__ == "__main__":
    main()
