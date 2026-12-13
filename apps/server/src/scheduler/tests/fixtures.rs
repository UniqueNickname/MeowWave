// Постановочные помощники тестов планировщика: пользователи, строки jobs,
// источники слушания и каталог с историей для семян радио.

use sqlx::SqlitePool;

pub(super) async fn add_user(database: &SqlitePool, id: &str) {
    sqlx::query("INSERT INTO users VALUES (?1, ?1, ?1, 'hash', 'user', 'active', 1, 0, 0)")
        .bind(id)
        .execute(database)
        .await
        .unwrap();
}

pub(super) async fn add_job(database: &SqlitePool, kind: &str, scope: &str, slot: &str) {
    sqlx::query(
        "INSERT INTO jobs (id, kind, scope, slot, status, scheduled_at, next_attempt_at)
         VALUES (lower(hex(randomblob(16))), ?1, ?2, ?3, 'queued', 0, 0)",
    )
    .bind(kind)
    .bind(scope)
    .bind(slot)
    .execute(database)
    .await
    .unwrap();
}

pub(super) async fn job_status(database: &SqlitePool, kind: &str) -> (String, Option<String>) {
    sqlx::query_as("SELECT status, error_code FROM jobs WHERE kind = ?1")
        .bind(kind)
        .fetch_one(database)
        .await
        .unwrap()
}

// Сутки 2026-01-01 в миллисекундах UTC: 1 767 225 600 000 .. 1 767 312 000 000.
const DAY_START: i64 = 1_767_225_600_000;
const NEXT_DAY_START: i64 = DAY_START + 86_400_000;

// Аккаунт с устройством, двумя записями и двумя попытками воспроизведения:
// первая целиком внутри суток, вторая пересекает полночь UTC.
pub(super) async fn add_listening_fixture(database: &SqlitePool) {
    add_user(database, "bob").await;
    sqlx::query(
        "INSERT INTO devices (id, user_id, name, platform, last_seen)
         VALUES ('dev-bob', 'bob', 'desktop', 'windows', 0)",
    )
    .execute(database)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO recordings (id, title, sort_key, duration_ms, version_kind, explicit, added_at, revision)
         VALUES ('rec-1', 'One', 'one', 60000, 'master', 0, 0, 1),
                ('rec-2', 'Two', 'two', 30000, 'master', 0, 0, 1)",
    )
    .execute(database)
    .await
    .unwrap();
    for (event, attempt, recording, played_ms, wall_at, terminal, replay_of) in [
        (
            "ev-a",
            "att-a",
            "rec-1",
            30_000,
            DAY_START + 90_000,
            "skip",
            None,
        ),
        (
            "ev-b",
            "att-b",
            "rec-2",
            30_000,
            NEXT_DAY_START + 20_000,
            "finish",
            Some("att-a"),
        ),
    ] {
        sqlx::query(
            "INSERT INTO listening_events
               (device_id, event_id, user_id, attempt_id, recording_id, seq, wall_at, received_at, payload)
             VALUES ('dev-bob', ?1, 'bob', ?2, ?3, 1, ?4, 0, ?5)",
        )
        .bind(event)
        .bind(attempt)
        .bind(recording)
        .bind(wall_at)
        .bind(format!(r#"{{"played_ms": {played_ms}}}"#))
        .execute(database)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO listening_intervals
               (user_id, device_id, attempt_id, recording_id, seq, started_at, ended_at)
             VALUES ('bob', 'dev-bob', ?1, ?2, 1, ?3, ?4)",
        )
        .bind(attempt)
        .bind(recording)
        .bind(wall_at - played_ms)
        .bind(wall_at)
        .execute(database)
        .await
        .unwrap();
        let mut query = sqlx::query(
            "INSERT INTO playback_attempts
               (device_id, attempt_id, user_id, recording_id, first_seq, started_at, ended_at,
                listened_ms, duration_seq, duration_ms, unique_ms, union_ranges, context, terminal, replay_of)
             VALUES ('dev-bob', ?1, 'bob', ?2, 1, ?3, ?4, 30000, 1, ?5, 30000, '[]', '{}', ?6, ?7)",
        )
        .bind(attempt)
        .bind(recording)
        .bind(wall_at - played_ms)
        .bind(wall_at)
        .bind(if recording == "rec-1" { 60_000 } else { 30_000 })
        .bind(terminal);
        query = match replay_of {
            Some(source) => query.bind(source),
            None => query.bind(None::<String>),
        };
        query.execute(database).await.unwrap();
    }
}

pub(super) async fn dirty_days(database: &SqlitePool) -> Vec<String> {
    sqlx::query_scalar("SELECT day FROM listening_dirty_days ORDER BY day")
        .fetch_all(database)
        .await
        .unwrap()
}

pub(super) async fn mark_day_dirty(database: &SqlitePool, user: &str, day: &str) {
    sqlx::query(
        "INSERT INTO listening_dirty_days (user_id, day, marked_at) VALUES (?1, ?2, 0)
         ON CONFLICT (user_id, day) DO NOTHING",
    )
    .bind(user)
    .bind(day)
    .execute(database)
    .await
    .unwrap();
}

// Пользователь с историей прослушивания и каталогом: две записи одного
// ведущего исполнителя (cap), третья — у другого исполнителя и с лайком.
pub(in crate::scheduler) async fn add_radio_seed_fixture(database: &SqlitePool, day: &str) {
    add_user(database, "carol").await;
    sqlx::query(
        "INSERT INTO devices (id, user_id, name, platform, last_seen)
         VALUES ('dev-carol', 'carol', 'desktop', 'windows', 0)",
    )
    .execute(database)
    .await
    .unwrap();
    sqlx::raw_sql(sqlx::AssertSqlSafe(format!(
        "INSERT INTO artists (id, name, sort_key, country, created_at) VALUES
            ('art-1', 'Aria', 'aria', NULL, 1),
            ('art-2', 'Sega', 'sega', NULL, 1),
            ('art-3', 'Nova', 'nova', NULL, 1);
         INSERT INTO recommendation_artist_relations VALUES ('art-1', 'art-2'), ('art-1', 'art-3');
         INSERT INTO recordings (id, title, sort_key, duration_ms, version_kind, explicit, added_at, revision) VALUES
            ('rec-1', 'One', 'one', 60000, 'master', 0, 1, 1),
            ('rec-2', 'Two', 'two', 60000, 'master', 0, 1, 1),
            ('rec-3', 'Three', 'three', 60000, 'master', 0, 1, 1),
            ('rec-4', 'Four', 'four', 60000, 'master', 0, 1, 1);
         INSERT INTO recording_credits (recording_id, position, artist_id, role) VALUES
            ('rec-1', 0, 'art-1', 'credited'),
            ('rec-2', 0, 'art-1', 'credited'),
            ('rec-3', 0, 'art-2', 'credited'),
            ('rec-4', 0, 'art-3', 'credited');
         INSERT INTO release_groups (id, title, sort_key, type, first_date, date_precision, created_at) VALUES
            ('grp-1', 'One', 'one', 'single', '{day}', 'day', 1),
            ('grp-2', 'Two', 'two', 'single', '{day}', 'day', 1),
            ('grp-3', 'Three', 'three', 'single', '{day}', 'day', 1),
            ('grp-4', 'Four', 'four', 'single', '{day}', 'day', 1);
         INSERT INTO releases (id, group_id, title, release_date, date_precision, territory, cover_ref, revision) VALUES
            ('rel-1', 'grp-1', 'One', '{day}', 'day', NULL, NULL, 1),
            ('rel-2', 'grp-2', 'Two', '{day}', 'day', NULL, NULL, 1),
            ('rel-3', 'grp-3', 'Three', '{day}', 'day', NULL, NULL, 1),
            ('rel-4', 'grp-4', 'Four', '{day}', 'day', NULL, NULL, 1);
         INSERT INTO release_tracks (release_id, disc, position, recording_id) VALUES
            ('rel-1', 1, 1, 'rec-1'),
            ('rel-2', 1, 1, 'rec-2'),
            ('rel-3', 1, 1, 'rec-3'),
            ('rel-4', 1, 1, 'rec-4');
         INSERT INTO device_availability (user_id, device_id, recording_id, state, version, checked_at) VALUES
            ('carol', 'dev-carol', 'rec-1', 'available', 1, 1),
            ('carol', 'dev-carol', 'rec-2', 'available', 1, 1),
            ('carol', 'dev-carol', 'rec-3', 'available', 1, 1),
            ('carol', 'dev-carol', 'rec-4', 'available', 1, 1);
         INSERT INTO likes (user_id, entity_id, active, version, changed_at) VALUES
            ('carol', 'rec-3', 1, 1, 1);
         INSERT INTO listening_daily (user_id, day, dimension, bucket, listened_ms, qualified, skips, full, repeats) VALUES
            ('carol', '{day}', 'recording', 'rec-1', 120000, 2, 0, 2, 1),
            ('carol', '{day}', 'recording', 'rec-2', 20000, 1, 0, 0, 0),
            ('carol', '{day}', 'recording', 'rec-3', 60000, 1, 1, 1, 0);",
    )))
    .execute(database)
    .await
    .unwrap();
}

pub(super) async fn daily_seed_rows(database: &SqlitePool) -> Vec<(String, String)> {
    sqlx::query_as(
        "SELECT seed_kind, seed_id FROM radio_stations
         WHERE user_id = 'carol' AND source = 'daily' ORDER BY seed_kind, seed_id",
    )
    .fetch_all(database)
    .await
    .unwrap()
}

// Постановочные помощники для тестов воркера анализа эмбеддингов:
// допущенная модель и записи без совместимого вектора.
pub(super) async fn add_embedding_model(database: &SqlitePool, id: &str, version: &str) {
    sqlx::query(
        "INSERT INTO embedding_models (id, name, version, dim, manifest, artifact_digest, status, license, created_at, updated_at)
         VALUES (?1, ?1, ?2, 4, '{\"sample_rate\":48000,\"normalization\":\"l2\"}',
         'ffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff',
         'allowed', 'CC0-1.0', 0, 0)",
    )
    .bind(id)
    .bind(version)
    .execute(database)
    .await
    .unwrap();
}

pub(super) async fn add_embedding_recording(database: &SqlitePool, id: &str) {
    sqlx::query(
        "INSERT INTO recordings (id, title, sort_key, duration_ms, version_kind, explicit, added_at, revision)
         VALUES (?1, ?1, ?1, 60000, 'master', 0, 0, 1)",
    )
    .bind(id)
    .execute(database)
    .await
    .unwrap();
}

pub(super) async fn add_embedding_vector(
    database: &SqlitePool,
    recording: &str,
    model: &str,
    version: &str,
) {
    sqlx::query(
        "INSERT INTO embeddings (recording_id, model_id, version, dim, vector, checksum, provenance, created_at, trust)
         VALUES (?1, ?2, ?3, 4, x'0000803f0000803f0000803f0000803f',
         '0000000000000000000000000000000000000000000000000000000000000004',
         'embedding analysis', 0, 0)
         ON CONFLICT (recording_id, model_id, version) DO NOTHING",
    )
    .bind(recording)
    .bind(model)
    .bind(version)
    .execute(database)
    .await
    .unwrap();
}
