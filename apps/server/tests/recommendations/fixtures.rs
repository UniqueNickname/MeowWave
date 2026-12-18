use sqlx::SqlitePool;

const ARTIST_A: &str = "4f2f6d9c-9a1f-4d1e-9d3e-0a1b2c3d4e01";
const ARTIST_B: &str = "4f2f6d9c-9a1f-4d1e-9d3e-0a1b2c3d4e02";
const ARTIST_C: &str = "4f2f6d9c-9a1f-4d1e-9d3e-0a1b2c3d4e03";
pub(super) const RELEASE_NEW: &str = "4f2f6d9c-9a1f-4d1e-9d3e-0a1b2c3d4e21";
const RELEASE_2010S: &str = "4f2f6d9c-9a1f-4d1e-9d3e-0a1b2c3d4e22";
const RELEASE_2020S: &str = "4f2f6d9c-9a1f-4d1e-9d3e-0a1b2c3d4e23";
pub(super) const REC_FRESH_ONE: &str = "4f2f6d9c-9a1f-4d1e-9d3e-0a1b2c3d4e31";
const REC_FRESH_TWO: &str = "4f2f6d9c-9a1f-4d1e-9d3e-0a1b2c3d4e32";
pub(super) const REC_EXPLICIT: &str = "4f2f6d9c-9a1f-4d1e-9d3e-0a1b2c3d4e60";
type SeedEntry = (String, &'static str, i64, i64);
// Каталог: десять записей 2010-х у исполнителя A (10 в лимит источника),
// девять записей 2020-х и одна явная у B, два свежих релиза три дня назад у C.
// Всего 22 доступные записи.
pub(super) async fn seed_catalog(database: &SqlitePool, user_id: &str, device_id: &str) {
    // The small synthetic decade fixtures have ten tracks each; production
    // templates require fifteen. Keep the fixture threshold explicit.
    sqlx::query("UPDATE recommendation_templates SET min_candidates = 10 WHERE id IN ('decade_2010s', 'decade_2020s')")
        .execute(database)
        .await
        .unwrap();
    let teens: Vec<String> = (40..50)
        .map(|index| format!("4f2f6d9c-9a1f-4d1e-9d3e-0a1b2c3d4e{index}"))
        .collect();
    let twenties: Vec<String> = (50..59)
        .map(|index| format!("4f2f6d9c-9a1f-4d1e-9d3e-0a1b2c3d4e{index}"))
        .collect();
    let groups: Vec<(&str, Vec<SeedEntry>)> = vec![
        (
            RELEASE_2010S,
            teens
                .iter()
                .enumerate()
                .map(|(index, id)| (id.clone(), ARTIST_A, 2000 + index as i64, 0))
                .collect(),
        ),
        (
            RELEASE_2020S,
            twenties
                .iter()
                .enumerate()
                .map(|(index, id)| (id.clone(), ARTIST_B, 1000 + index as i64, 0))
                .chain(std::iter::once((
                    REC_EXPLICIT.to_owned(),
                    ARTIST_B,
                    1200,
                    1,
                )))
                .collect(),
        ),
        (
            RELEASE_NEW,
            vec![
                (REC_FRESH_ONE.to_owned(), ARTIST_C, 900, 0),
                (REC_FRESH_TWO.to_owned(), ARTIST_C, 901, 0),
            ],
        ),
    ];
    let mut recordings = Vec::new();
    let mut credits = Vec::new();
    let mut tracks = Vec::new();
    let mut availability = Vec::new();
    for (release, entries) in &groups {
        for (position, (id, artist, added_at, explicit)) in entries.iter().enumerate() {
            recordings.push(format!(
                "('{id}', NULL, 'Track {position}', 'track {position}', 100000, 'master', \
                 {explicit}, {added_at}, 1, NULL)"
            ));
            credits.push(format!("('{id}', 0, '{artist}', 'credited')"));
            tracks.push(format!("('{release}', 1, {}, '{id}')", position + 1));
            availability.push(format!(
                "('{user_id}', '{device_id}', '{id}', 'available', 1, 1)"
            ));
        }
    }
    let recordings = recordings.join(",");
    let credits = credits.join(",");
    let tracks = tracks.join(",");
    let availability = availability.join(",");
    sqlx::raw_sql(sqlx::AssertSqlSafe(format!(
        "INSERT INTO artists (id, name, sort_key, country, created_at) VALUES
            ('{ARTIST_A}', 'Aria', 'aria', 'RU', 1),
            ('{ARTIST_B}', 'Sega', 'sega', NULL, 1),
            ('{ARTIST_C}', 'Nova', 'nova', NULL, 1);
         INSERT INTO recordings (id, work_id, title, sort_key, duration_ms, version_kind, explicit, added_at, revision, merged_to) VALUES
            {recordings};
         INSERT INTO recording_credits (recording_id, position, artist_id, role) VALUES
            {credits};
         INSERT INTO release_groups (id, title, sort_key, type, first_date, date_precision, created_at) VALUES
            ('4f2f6d9c-9a1f-4d1e-9d3e-0a1b2c3d4e11', 'Now', 'now', 'album', date('now','-3 days'), 'day', 1),
            ('4f2f6d9c-9a1f-4d1e-9d3e-0a1b2c3d4e12', 'Old', 'old', 'album', '2015-06-01', 'day', 1),
            ('4f2f6d9c-9a1f-4d1e-9d3e-0a1b2c3d4e13', 'Recent', 'recent', 'album', '2022-03-03', 'day', 1);
         INSERT INTO releases (id, group_id, title, release_date, date_precision, territory, cover_ref, revision) VALUES
            ('{RELEASE_NEW}', '4f2f6d9c-9a1f-4d1e-9d3e-0a1b2c3d4e11', 'Now', date('now','-3 days'), 'day', NULL, NULL, 1),
            ('{RELEASE_2010S}', '4f2f6d9c-9a1f-4d1e-9d3e-0a1b2c3d4e12', 'Old', '2015-06-01', 'day', NULL, NULL, 1),
            ('{RELEASE_2020S}', '4f2f6d9c-9a1f-4d1e-9d3e-0a1b2c3d4e13', 'Recent', '2022-03-03', 'day', NULL, NULL, 1);
         INSERT INTO release_tracks (release_id, disc, position, recording_id) VALUES
            {tracks};
         INSERT INTO device_availability (user_id, device_id, recording_id, state, version, checked_at) VALUES
            {availability};
         INSERT INTO likes (user_id, entity_id, active, version, changed_at) VALUES
            ('{user_id}', '{REC_FRESH_ONE}', 1, 1, 100);
         INSERT INTO taste_profiles
            (user_id, version, source_watermark, credit_revision, config_version, profile, updated_at, valid_until)
         VALUES
            ('{user_id}', 1, 1, 1, 'listening-v3',
             json_object('long', json_object('artists', json_array(
               json_object('id', '{ARTIST_A}', 'weight', 0.8, 'negative', 0.0),
               json_object('id', '{ARTIST_B}', 'weight', 0.7, 'negative', 0.0),
               json_object('id', '{ARTIST_C}', 'weight', 0.6, 'negative', 0.0)))),
             1, 99999999999);",
    )))
    .execute(database)
    .await
    .unwrap();
}
// Знакомые записи (лайки) для проверки стартовых долей ADR-15.
pub(super) async fn seed_likes(database: &SqlitePool, user: &str, ids: &[&str]) {
    let values = ids
        .iter()
        .map(|id| format!("('{user}', '{id}', 1, 1, 100)"))
        .collect::<Vec<_>>()
        .join(",");
    sqlx::raw_sql(sqlx::AssertSqlSafe(format!(
        "INSERT INTO likes (user_id, entity_id, active, version, changed_at) VALUES {values};"
    )))
    .execute(database)
    .await
    .unwrap();
}
// История выдач (MY_WAVE.md, RADIO.md): выдача фиксируется на сутки и мягко
// исключается в новых сессиях; при нехватке кандидатов окно сужается или снимается.
pub(super) async fn seed_issuances(
    database: &SqlitePool,
    user: &str,
    mechanism: &str,
    day_offset: i64,
    ids: &[String],
) {
    let values = ids
        .iter()
        .map(|id| {
            format!(
                "('{user}', '{mechanism}', date('now','-{day_offset} day'), '{id}', \
                 cast(strftime('%s','now') as integer) * 1000 - {} * 86400000)",
                day_offset
            )
        })
        .collect::<Vec<_>>()
        .join(",");
    sqlx::raw_sql(sqlx::AssertSqlSafe(format!(
        "INSERT INTO recommendation_issuances \
           (user_id, mechanism, day, recording_id, issued_at) VALUES {values};"
    )))
    .execute(database)
    .await
    .unwrap();
}
// Квалифицированные прослушивания час назад (окно RADIO.md — 72 часа).
pub(super) async fn seed_recent_listens(
    database: &SqlitePool,
    user: &str,
    device: &str,
    ids: &[String],
) {
    let values = ids
        .iter()
        .enumerate()
        .map(|(index, id)| {
            format!(
                "('{device}', 'attempt-{index}', '{user}', '{id}', 1, \
                 cast(strftime('%s','now') as integer) * 1000 - 3600000, \
                 cast(strftime('%s','now') as integer) * 1000, 50000, 1, 100000, 50000, \
                 '[[0,50000]]', '{{}}', 'finish', NULL)"
            )
        })
        .collect::<Vec<_>>()
        .join(",");
    sqlx::raw_sql(sqlx::AssertSqlSafe(format!(
        "INSERT INTO playback_attempts
           (device_id, attempt_id, user_id, recording_id, first_seq, started_at, ended_at,
            listened_ms, duration_seq, duration_ms, unique_ms, union_ranges, context, terminal, replay_of)
         VALUES {values};"
    )))
    .execute(database)
    .await
    .unwrap();
}
pub(super) fn recording_id(index: u32) -> String {
    format!("4f2f6d9c-9a1f-4d1e-9d3e-0a1b2c3d4e{index}")
}
