"""Staging transactions and publication-specific SQLite checks."""
from contextlib import closing
import json
from pathlib import Path
import sqlite3

from inputs import CatalogError
from rows import canonical_json

APPLICATION_ID = 1297564483  # 0x4d574343 ('MWCC')
FORMAT_VERSION = 1
SQL_DIR = Path(__file__).resolve().parent


def script(name):
    return (SQL_DIR / name).read_text(encoding="utf-8")


def connect_stage(path, descriptor):
    if path.is_symlink() or (path.exists() and not path.is_file()):
        raise CatalogError("CATALOG_STAGING: expected a regular local file")
    db = sqlite3.connect(path)
    try:
        fresh = not path.stat().st_size
        if fresh:
            db.execute("PRAGMA auto_vacuum=INCREMENTAL")
        else:
            check_staging_manifest(read_manifest(db), descriptor)
        db.execute("PRAGMA journal_mode=DELETE")
        db.execute("PRAGMA synchronous=FULL")
        db.execute("PRAGMA foreign_keys=ON")
        db.execute("PRAGMA cache_size=-65536")
        db.execute("PRAGMA temp_store=FILE")
        if fresh:
            db.executescript("BEGIN IMMEDIATE;\n" + script("schema.sql"))
            with db:
                write_manifest(db, descriptor)
                db.execute("INSERT INTO checkpoint VALUES (1,0,0,0,0)")
        return db
    except BaseException:
        db.close()
        raise



def check_staging_manifest(manifest, descriptor):
    if (
        manifest.get("snapshot_id") != descriptor["snapshot_id"]
        or manifest.get("input_id") != descriptor["input_id"]
        or manifest.get("normalization_version") != descriptor["normalization_version"]
        or manifest.get("state") not in {"staging", "ready"}
    ):
        raise CatalogError("CATALOG_STAGING: state belongs to another input or version")


def write_manifest(db, value):
    db.execute(
        "INSERT INTO manifest VALUES (1,?) ON CONFLICT(singleton) DO UPDATE SET value=excluded.value",
        (canonical_json(value),),
    )


def read_manifest(db):
    if (
        db.execute("PRAGMA application_id").fetchone()[0] != APPLICATION_ID
        or db.execute("PRAGMA user_version").fetchone()[0] != FORMAT_VERSION
    ):
        raise CatalogError("CATALOG_FORMAT: incompatible SQLite file")
    row = db.execute("SELECT value FROM manifest WHERE singleton=1").fetchone()
    try:
        value = json.loads(row[0]) if row and len(row[0]) <= 32768 else None
    except (ValueError, TypeError):
        value = None
    if not isinstance(value, dict) or value.get("format_version") != FORMAT_VERSION:
        raise CatalogError("CATALOG_FORMAT: invalid manifest")
    return value


def published_manifest(path):
    if path.is_symlink() or not path.is_file():
        raise CatalogError("CATALOG_SELECTOR: published file missing or not regular")
    with closing(sqlite3.connect(path.as_uri() + "?mode=ro", uri=True)) as db:
        db.execute("PRAGMA trusted_schema=OFF")
        db.execute("PRAGMA query_only=ON")
        value = read_manifest(db)
        if value.get("state") != "ready" or path.name != f"catalog-{value.get('snapshot_id')}.sqlite":
            raise CatalogError("CATALOG_SELECTOR: snapshot mismatches its filename")
        return value


def ingest_batch(db, batch):
    if not batch:
        return
    db.executemany("INSERT INTO incoming VALUES (" + ",".join("?" for _ in batch[0]) + ")", batch)
    db.execute("""
        INSERT INTO seen(external_id,first_digest,last_digest,occurrences)
        SELECT external_id, min(digest), max(digest), count(*) FROM incoming GROUP BY external_id
        ON CONFLICT(external_id) DO UPDATE SET
            first_digest=min(seen.first_digest, excluded.first_digest),
            last_digest=max(seen.last_digest, excluded.last_digest),
            occurrences=seen.occurrences+excluded.occurrences
    """)
    db.execute("""
        DELETE FROM track WHERE external_id IN (
            SELECT s.external_id FROM incoming i JOIN seen s USING(external_id)
            WHERE s.first_digest<>s.last_digest
        )
    """)
    db.execute("""
        INSERT INTO chosen SELECT min(i.rowid) FROM incoming i JOIN seen s USING(external_id)
        LEFT JOIN track t USING(external_id)
        WHERE s.first_digest=s.last_digest AND t.id IS NULL
        GROUP BY i.external_id
    """)
    db.execute("""
        INSERT INTO artist(external_id,title,search_title,popularity,source_rank,
                           supplied_genres,genre_index,mapped_genre,genre_confidence)
        SELECT i.artist_external_id,i.artist_name,i.artist_search,i.artist_popularity,
               i.artist_rank,i.supplied_genres,i.genre_index,i.mapped_genre,i.genre_confidence
        FROM chosen c JOIN incoming i ON i.rowid=c.incoming_id
        WHERE i.artist_external_id IS NOT NULL ORDER BY c.incoming_id
        ON CONFLICT(external_id) DO NOTHING
    """)
    db.execute("""
        INSERT INTO album(external_id,title,search_title,release_year)
        SELECT i.album_external_id,i.album_name,i.album_search,i.release_year
        FROM chosen c JOIN incoming i ON i.rowid=c.incoming_id
        WHERE i.album_external_id IS NOT NULL ORDER BY c.incoming_id
        ON CONFLICT(external_id) DO NOTHING
    """)
    db.execute("""
        INSERT INTO track(external_id,title,search_title,isrc,popularity,explicit,duration_ms,
                          artist_id,album_id,artist_display,album_display,artist_search,
                          album_search,release_year,unknown)
        SELECT i.external_id,i.title,i.search_title,i.isrc,i.popularity,i.explicit,i.duration_ms,
               a.id,b.id,i.artist_name,i.album_name,i.artist_search,i.album_search,i.release_year,i.unknown
        FROM chosen c JOIN incoming i ON i.rowid=c.incoming_id
        LEFT JOIN artist a ON a.external_id=i.artist_external_id
        LEFT JOIN album b ON b.external_id=i.album_external_id
        ORDER BY c.incoming_id
    """)
    db.execute("""
        INSERT INTO audio_features
        SELECT t.id,i.time_signature,i.tempo,i.key,i.mode,i.danceability,i.energy,i.loudness,
               i.speechiness,i.acousticness,i.instrumentalness,i.liveness,i.valence
        FROM chosen c JOIN incoming i ON i.rowid=c.incoming_id
        JOIN track t ON t.external_id=i.external_id
    """)
    db.execute("DELETE FROM chosen")
    db.execute("DELETE FROM incoming")


def validate(db):
    quick = db.execute("PRAGMA quick_check(1)").fetchone()
    if quick != ("ok",) or db.execute("PRAGMA foreign_key_check").fetchone() is not None:
        raise CatalogError("CATALOG_INTEGRITY: staging did not pass SQLite checks")


def execute_statements(db, sql):
    # Only reviewed local statements, no triggers or runtime-supplied SQL.
    statement = ""
    for line in sql.splitlines(keepends=True):
        statement += line
        if sqlite3.complete_statement(statement):
            db.execute(statement)
            statement = ""
    if statement.strip():
        raise CatalogError("CATALOG_FORMAT: incomplete index statement")


def seal(db, manifest, read_rows, invalid_rows):
    # Build once, after input checkpoints. All DDL and ready flag commit together.
    db.execute("BEGIN IMMEDIATE")
    with db:
        static_indexes, fts = script("indexes.sql").split("-- TEXT INDEXES", 1)
        execute_statements(db, static_indexes)
        counts = db.execute("""
            SELECT coalesce(sum(CASE WHEN first_digest=last_digest THEN occurrences-1 ELSE 0 END),0),
                   coalesce(sum(CASE WHEN first_digest<>last_digest THEN occurrences ELSE 0 END),0),
                   coalesce(sum(first_digest<>last_digest),0) FROM seen
        """).fetchone()
        duplicate, conflict_rows, conflict_ids = counts
        accepted, unknown = db.execute("SELECT count(*),coalesce(sum(unknown),0) FROM track").fetchone()
        if not accepted or read_rows != accepted + duplicate + conflict_rows + invalid_rows:
            raise CatalogError("CATALOG_COUNTS: empty or inconsistent import")
        db.execute("DELETE FROM artist WHERE NOT EXISTS(SELECT 1 FROM track WHERE artist_id=artist.id)")
        db.execute("DELETE FROM album WHERE NOT EXISTS(SELECT 1 FROM track WHERE album_id=album.id)")
        execute_statements(db, fts)
        db.execute("DROP TABLE seen")
        db.execute("DROP TABLE checkpoint")
        validate(db)
        write_manifest(db, {
            **manifest,
            "state": "ready",
            "counts": {
                "input": read_rows, "accepted": accepted, "duplicate": duplicate,
                "rejected": invalid_rows + conflict_rows, "conflicting_ids": conflict_ids,
                "unknown": unknown,
            },
        })
    # Release pages abandoned by staging-only structures; no second SQLite copy.
    db.execute("PRAGMA incremental_vacuum")
