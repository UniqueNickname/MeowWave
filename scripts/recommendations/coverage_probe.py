#!/usr/bin/env python3
"""Print anonymous recommendation coverage from a standalone server DB backup."""

import argparse
from contextlib import closing
import json
from pathlib import Path
import sqlite3


def measure(backup: Path) -> dict:
    backup = backup.resolve(strict=True)
    if not backup.is_file() or any(
        Path(str(backup) + suffix).exists() for suffix in ("-wal", "-shm", "-journal")
    ):
        raise ValueError("standalone_backup_required")
    with closing(sqlite3.connect(backup.as_uri() + "?mode=ro&immutable=1", uri=True)) as db:
        db.row_factory = sqlite3.Row
        db.execute("PRAGMA query_only=ON")
        db.execute("PRAGMA trusted_schema=OFF")
        db.set_progress_handler(_query_budget(), 1000)
        active = db.execute("SELECT count(*) FROM recordings WHERE merged_to IS NULL").fetchone()[0]
        models = [dict(row) for row in db.execute("""
            SELECT m.name, m.version, m.dim, count(r.id) AS compatible_trusted_rows
            FROM embedding_models m
            LEFT JOIN embeddings e
                ON e.model_id=m.id AND e.version=m.version AND e.dim=m.dim
                AND e.trust=1 AND length(e.vector)=4*m.dim
            LEFT JOIN recordings r ON r.id=e.recording_id AND r.merged_to IS NULL
            WHERE m.status='allowed'
            GROUP BY m.id ORDER BY m.name,m.version,m.id
        """)]
        links = db.execute("""
            SELECT count(*) FROM (
                SELECT r.id
                FROM catalog_external_ids l JOIN recordings r ON r.id=l.recording_id
                WHERE l.provider='spotify' AND l.entity_kind='recording' AND r.merged_to IS NULL
                    AND NOT EXISTS (
                        SELECT 1 FROM metadata_evidence e
                        WHERE e.kind='recording' AND e.entity_id=r.id
                            AND e.field='local_catalog_ref' AND e.origin='local_catalog'
                            AND json_extract(e.value,'$.provisional')=1
                    )
                GROUP BY r.id HAVING count(*)=1 AND max(l.verified)=1
                    AND length(max(l.external_id))=22
                    AND max(l.external_id) NOT GLOB '*[^A-Za-z0-9]*'
            )
        """).fetchone()[0]
    return {
        "measurement": "recommendations-coverage-v1",
        "active_recordings_denominator": active,
        "allowed_models": models,
        "catalog_verified_link_rows": links,
        "snapshot_feature_coverage": None,
        "listening_relevance": None,
    }


def _query_budget():
    remaining = 100_000

    def tick():
        nonlocal remaining
        remaining -= 1
        return int(remaining <= 0)

    return tick


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("server_backup", type=Path, help="standalone exported SQLite backup, not a live DB")
    args = parser.parse_args()
    try:
        result = measure(args.server_backup)
    except (OSError, ValueError, sqlite3.Error):
        parser.exit(1, "Coverage unavailable: use a standalone Catalog 09 server backup; no results exported.\n")
    print(json.dumps(result, ensure_ascii=False, sort_keys=True))


if __name__ == "__main__":
    main()
