use axum::http::Method;
use axum::http::StatusCode;
use serde_json::json;
use serde_json::Value;
use uuid::Uuid;

use super::fixtures::{seed_catalog, REC_FRESH_ONE, RELEASE_NEW};
use super::helpers::{all_items, collections, kind_of};
use super::support::{call, login, setup, user_id};

#[tokio::test]
async fn confirmed_year_only_releases_join_decade_but_not_weekly_releases() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    let device = Uuid::new_v4();
    let token = login(&router, "Владелец", device).await;
    let owner = user_id(&database, "Владелец").await;
    seed_catalog(&database, &owner, &device.to_string()).await;
    sqlx::query("UPDATE release_groups SET date_precision='year' WHERE first_date LIKE '201%'")
        .execute(&database)
        .await
        .unwrap();
    let page = collections(&router, &token, "").await;
    let decade = page["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["template_id"] == "decade_2010s")
        .expect("year is enough for a decade");
    let tracks = all_items(&router, &token, decade["id"].as_str().unwrap(), 50).await;
    assert_eq!(tracks.len(), 10);
    let weekly = kind_of(&page, "weekly_releases");
    let tracks = all_items(&router, &token, weekly["id"].as_str().unwrap(), 50).await;
    assert_eq!(tracks.len(), 1);
    assert_eq!(tracks[0]["release_id"], json!(RELEASE_NEW));
}

#[tokio::test]
async fn collections_are_published_once_and_paginated() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    let device = Uuid::new_v4();
    let token = login(&router, "Владелец", device).await;
    let owner = user_id(&database, "Владелец").await;
    seed_catalog(&database, &owner, &device.to_string()).await;

    let first = collections(&router, &token, "").await;
    let daily = kind_of(&first, "daily_mix");
    assert_eq!(daily["state"], json!("partial"));
    assert_eq!(daily["config_version"], json!("recommendations-daily-v6"));
    Uuid::parse_str(daily["id"].as_str().unwrap()).unwrap();
    let thematic: Vec<&Value> = first["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|item| item["kind"] == "thematic")
        .collect();
    assert_eq!(thematic.len(), 2);
    assert!(thematic
        .iter()
        .any(|item| item["template_id"] == json!("decade_2010s")
            && item["title_vars"]["decade"] == json!("2010")));

    // Повторный список не пересоздаёт снимки того же слота.
    let second = collections(&router, &token, "").await;
    assert_eq!(first, second);

    let filtered = collections(&router, &token, "?kind=thematic").await;
    assert_eq!(filtered["items"].as_array().unwrap().len(), 2);
    assert!(filtered["items"]
        .as_array()
        .unwrap()
        .iter()
        .all(|item| item["kind"] == "thematic"));
    let (status, body) = call(
        &router,
        Method::GET,
        "/v1/me/recommendations/collections?kind=bogus",
        Some(&token),
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(body["code"], json!("VALIDATION_FAILED"));

    // The three release groups each contribute two tracks across both segments.
    let daily_items = all_items(&router, &token, daily["id"].as_str().unwrap(), 2).await;
    assert_eq!(daily_items.len(), 6);
    let familiar = daily["title_vars"]["familiar_count"].as_u64().unwrap();
    let fresh = daily["title_vars"]["new_count"].as_u64().unwrap();
    assert_eq!(familiar + fresh, daily_items.len() as u64);
    assert!(familiar >= 1);
    let positions: Vec<i64> = daily_items
        .iter()
        .map(|item| item["position"].as_i64().unwrap())
        .collect();
    assert_eq!(positions, (0..6).collect::<Vec<i64>>());
    assert!(daily_items
        .iter()
        .all(|item| item["provider_source_ids"] == json!([])));
    let ids: Vec<&str> = daily_items
        .iter()
        .map(|item| item["recording_id"].as_str().unwrap())
        .collect();
    assert!(ids.contains(&REC_FRESH_ONE));

    // Недельная подборка: одна ведущая запись на релиз из окна шести дней.
    let weekly = kind_of(&first, "weekly_releases");
    let weekly_items = all_items(&router, &token, weekly["id"].as_str().unwrap(), 50).await;
    assert_eq!(weekly_items.len(), 1);
    assert_eq!(weekly_items[0]["release_id"], json!(RELEASE_NEW));

    let teens = thematic
        .iter()
        .find(|item| item["template_id"] == json!("decade_2010s"))
        .unwrap();
    let teen_items = all_items(&router, &token, teens["id"].as_str().unwrap(), 50).await;
    assert_eq!(teen_items.len(), 10);

    let (status, body) = call(
        &router,
        Method::GET,
        &format!(
            "/v1/me/recommendations/collections/{}/items",
            Uuid::new_v4()
        ),
        Some(&token),
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(body["code"], json!("RECOMMENDATION_NOT_FOUND"));
}

#[tokio::test]
async fn daily_mix_and_weekly_snapshots_ignore_catalog_and_config_changes() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    let device = Uuid::new_v4();
    let token = login(&router, "Владелец", device).await;
    let owner = user_id(&database, "Владелец").await;
    seed_catalog(&database, &owner, &device.to_string()).await;
    let listing = collections(&router, &token, "").await;
    let daily = kind_of(&listing, "daily_mix");
    let id = daily["id"].as_str().unwrap();
    let weekly = kind_of(&listing, "weekly_releases");
    let weekly_id = weekly["id"].as_str().unwrap();
    let original_items = all_items(&router, &token, id, 50).await;
    let original_weekly = all_items(&router, &token, weekly_id, 50).await;
    sqlx::query(
        "UPDATE recommendation_runs SET config_version = 'recommendations-v3' WHERE id = ?",
    )
    .bind(id)
    .execute(&database)
    .await
    .unwrap();

    let updated = collections(&router, &token, "?kind=daily_mix").await;
    assert_eq!(
        kind_of(&updated, "daily_mix")["config_version"],
        "recommendations-v3"
    );

    let external = Uuid::new_v4();
    let artist = Uuid::new_v4();
    sqlx::raw_sql(sqlx::AssertSqlSafe(format!(
        "UPDATE recommendation_runs SET published_at = published_at - 1000 WHERE kind = 'daily_mix';
         INSERT INTO artists (id, name, sort_key, created_at) VALUES ('{artist}', 'New artist', 'new artist', 0);
         INSERT INTO recordings (id, title, sort_key, duration_ms, version_kind, added_at, revision)
         VALUES ('{external}', 'New track', 'new track', 180000, 'master', CAST(unixepoch('subsec') * 1000 AS INTEGER), 1);
         INSERT INTO recording_credits VALUES ('{external}', 1, '{artist}', 'credited');",
    )))
    .execute(&database)
    .await
    .unwrap();
    let refreshed = collections(&router, &token, "?kind=daily_mix").await;
    assert_eq!(kind_of(&refreshed, "daily_mix")["id"], id);
    let items = all_items(&router, &token, id, 50).await;
    assert_eq!(items, original_items);
    sqlx::query("UPDATE recommendation_release_revision SET revision=revision+1")
        .execute(&database)
        .await
        .unwrap();
    let new_weekly = collections(&router, &token, "?kind=weekly_releases").await;
    assert_eq!(kind_of(&new_weekly, "weekly_releases"), weekly);
    assert_eq!(
        all_items(&router, &token, weekly_id, 50).await,
        original_weekly
    );
    assert_eq!(
        refreshed,
        collections(&router, &token, "?kind=daily_mix").await
    );
}

#[tokio::test]
async fn daily_mix_keeps_the_previous_snapshot_when_publication_fails() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    let device = Uuid::new_v4();
    let token = login(&router, "Владелец", device).await;
    let owner = user_id(&database, "Владелец").await;
    seed_catalog(&database, &owner, &device.to_string()).await;
    let previous_id = Uuid::new_v4().to_string();
    sqlx::query(
        "INSERT INTO recommendation_runs
        (id, user_id, kind, slot, config_version, state, published_at)
        VALUES (?, ?, 'daily_mix', '2000-01-01', 'fixture', 'ready', 1)",
    )
    .bind(&previous_id)
    .bind(&owner)
    .execute(&database)
    .await
    .unwrap();

    let listing = collections(&router, &token, "?kind=daily_mix").await;
    assert_eq!(kind_of(&listing, "daily_mix")["id"], previous_id);

    // Seed independent, relevant candidates before failing publication.
    sqlx::raw_sql(sqlx::AssertSqlSafe(format!(
        "WITH RECURSIVE seq(i) AS (SELECT 1 UNION ALL SELECT i+1 FROM seq WHERE i<14)
         INSERT INTO artists (id,name,sort_key,created_at)
             SELECT printf('20000000-0000-4000-8000-%012d',i), printf('Artist %02d',i), printf('artist %02d',i), 0 FROM seq;
         WITH RECURSIVE seq(i) AS (SELECT 1 UNION ALL SELECT i+1 FROM seq WHERE i<14)
         INSERT INTO recordings (id,title,sort_key,duration_ms,version_kind,added_at,revision)
             SELECT printf('30000000-0000-4000-8000-%012d',i), 'Track', 'track', 180000, 'master', 0, 1 FROM seq;
         INSERT INTO recording_credits
             SELECT replace(id,'20000000-','30000000-'), 1, id, 'credited' FROM artists WHERE id LIKE '20000000-%';
         INSERT INTO recommendation_track_relations(seed_id,candidate_id,position)
             SELECT '{REC_FRESH_ONE}',id,row_number() OVER (ORDER BY id)
             FROM recordings WHERE id LIKE '30000000-%';
         DELETE FROM taste_profiles;
         CREATE TRIGGER break_daily_item BEFORE INSERT ON recommendation_run_items
         BEGIN SELECT RAISE(ABORT, 'fixture'); END;",
    ))).execute(&database).await.unwrap();
    let listing = collections(&router, &token, "?kind=daily_mix").await;
    assert_eq!(kind_of(&listing, "daily_mix")["id"], previous_id);
    sqlx::query("DROP TRIGGER break_daily_item")
        .execute(&database)
        .await
        .unwrap();
    let published = collections(&router, &token, "?kind=daily_mix").await;
    let daily = kind_of(&published, "daily_mix");
    assert_ne!(daily["id"], previous_id);
    assert!(
        all_items(&router, &token, daily["id"].as_str().unwrap(), 50)
            .await
            .len()
            >= 12
    );
}

#[tokio::test]
async fn weekly_releases_use_the_first_confirmed_day_and_canonical_group() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    let device = Uuid::new_v4();
    let token = login(&router, "Владелец", device).await;
    let owner = user_id(&database, "Владелец").await;
    seed_catalog(&database, &owner, &device.to_string()).await;
    let boundary = Uuid::new_v4();
    let outside = Uuid::new_v4();
    let reissue = Uuid::new_v4();
    let incomplete = Uuid::new_v4();
    for (id, offset, precision) in [
        (boundary, "-6 days", "day"),
        (outside, "-7 days", "day"),
        (incomplete, "-1 day", "month"),
        (Uuid::new_v4(), "-2 days", "year"),
    ] {
        let group = Uuid::new_v4();
        sqlx::query("INSERT INTO release_groups (id, title, sort_key, type, first_date, date_precision, created_at)
            VALUES (?, 'Single', 'single', 'single', date('now', '-305 minutes', ?), ?, 0)")
            .bind(group.to_string()).bind(offset).bind(precision).execute(&database).await.unwrap();
        sqlx::query(
            "INSERT INTO releases (id, group_id, title, release_date, date_precision, revision)
            VALUES (?, ?, 'Single', date('now', '-305 minutes', ?), ?, 1)",
        )
        .bind(id.to_string())
        .bind(group.to_string())
        .bind(offset)
        .bind(precision)
        .execute(&database)
        .await
        .unwrap();
        sqlx::query("INSERT INTO release_tracks VALUES (?, 1, 1, ?)")
            .bind(id.to_string())
            .bind(REC_FRESH_ONE)
            .execute(&database)
            .await
            .unwrap();
    }
    sqlx::query(
        "INSERT INTO releases (id, group_id, title, release_date, date_precision, revision)
        SELECT ?, group_id, 'Reissue', date('now'), 'day', 1 FROM releases WHERE id = ?",
    )
    .bind(reissue.to_string())
    .bind(RELEASE_NEW)
    .execute(&database)
    .await
    .unwrap();
    sqlx::query("INSERT INTO release_tracks VALUES (?, 1, 1, ?)")
        .bind(reissue.to_string())
        .bind(REC_FRESH_ONE)
        .execute(&database)
        .await
        .unwrap();

    let listing = collections(&router, &token, "?kind=weekly_releases").await;
    let weekly = kind_of(&listing, "weekly_releases");
    let id = weekly["id"].as_str().unwrap();
    let items = all_items(&router, &token, id, 1).await;
    assert_eq!(items.len(), 2);
    assert_eq!(items[0]["release_id"], RELEASE_NEW);
    assert_eq!(items[1]["release_id"], boundary.to_string());
    assert_ne!(items[0]["release_group_id"], items[1]["release_group_id"]);
    let url = format!("/v1/me/recommendations/collections/{id}/items?view=home");
    let (status, home) = call(&router, Method::GET, &url, Some(&token), None, None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(home["items"].as_array().unwrap().len(), 2);
    assert_eq!(
        home,
        call(&router, Method::GET, &url, Some(&token), None, None)
            .await
            .1
    );
}

#[tokio::test]
async fn personalized_collections_do_not_pad_with_unrelated_or_conflicting_releases() {
    let dir = tempfile::tempdir().unwrap();
    let (database, router) = setup(dir.path()).await;
    let device = Uuid::new_v4();
    let token = login(&router, "Владелец", device).await;
    let owner = user_id(&database, "Владелец").await;
    seed_catalog(&database, &owner, &device.to_string()).await;
    let artist = Uuid::new_v4();
    let recording = Uuid::new_v4();
    let unrelated = Uuid::new_v4();
    let unrelated_group = Uuid::new_v4();
    let conflicting = Uuid::new_v4();
    let conflicting_group = Uuid::new_v4();
    sqlx::raw_sql(sqlx::AssertSqlSafe(format!(
        "INSERT INTO artists (id,name,sort_key,created_at) VALUES ('{artist}','Other','other',0);
         INSERT INTO recordings (id,title,sort_key,duration_ms,version_kind,added_at,revision)
            VALUES ('{recording}','Other song','other song',100000,'master',99999999,1);
         INSERT INTO recording_credits VALUES ('{recording}',0,'{artist}','credited');
         INSERT INTO release_groups (id,title,sort_key,type,first_date,date_precision,created_at) VALUES
            ('{unrelated_group}','Other','other','single',date('now','-305 minutes'), 'day',0),
            ('{conflicting_group}','Different date','date','single',date('now','-305 minutes'), 'day',0);
         INSERT INTO releases (id,group_id,title,release_date,date_precision,revision) VALUES
            ('{unrelated}','{unrelated_group}','Other',date('now','-305 minutes'),'day',1),
            ('{conflicting}','{conflicting_group}','Different date',date('now','-305 minutes','-1 day'),'day',1);
         INSERT INTO release_tracks VALUES
            ('{unrelated}',1,1,'{recording}'), ('{conflicting}',1,1,'{REC_FRESH_ONE}');"
    ))).execute(&database).await.unwrap();
    let listing = collections(&router, &token, "").await;
    let daily = kind_of(&listing, "daily_mix");
    let daily = all_items(&router, &token, daily["id"].as_str().unwrap(), 50).await;
    assert!(daily
        .iter()
        .all(|item| item["recording_id"] != recording.to_string()));
    let weekly = kind_of(&listing, "weekly_releases");
    let weekly = all_items(&router, &token, weekly["id"].as_str().unwrap(), 50).await;
    assert_eq!(weekly.len(), 1);
    assert_eq!(weekly[0]["release_id"], RELEASE_NEW);
}

#[tokio::test]
async fn collection_list_uses_latest_but_preserves_original_direct_snapshot() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    let device = Uuid::new_v4();
    let token = login(&router, "Владелец", device).await;
    let owner = user_id(&database, "Владелец").await;
    seed_catalog(&database, &owner, &device.to_string()).await;
    let daily = kind_of(
        &collections(&router, &token, "?kind=daily_mix").await,
        "daily_mix",
    );
    let original_id = daily["id"].as_str().unwrap();
    let original = all_items(&router, &token, original_id, 50).await;
    assert!(!original.is_empty());
    let newer = Uuid::new_v4().to_string();
    let hidden = Uuid::new_v4().to_string();
    for (id, kind, revision) in [(&newer, "daily_mix", 2), (&hidden, "radio_seeds", 1)] {
        sqlx::query(
            "INSERT INTO recommendation_runs
             (id,user_id,kind,slot,config_version,state,published_at,generation_revision)
             VALUES (?,?,?,?,'recommendations-v5','ready',unixepoch()*1000,?)",
        )
        .bind(id)
        .bind(&owner)
        .bind(kind)
        .bind(daily["slot"].as_str().unwrap())
        .bind(revision)
        .execute(&database)
        .await
        .unwrap();
    }
    let latest = collections(&router, &token, "?kind=daily_mix").await;
    assert_eq!(latest["items"].as_array().unwrap().len(), 1);
    assert_eq!(latest["items"][0]["id"], newer);
    assert_eq!(all_items(&router, &token, original_id, 50).await, original);
    let (status, _) = call(
        &router,
        Method::GET,
        &format!("/v1/me/recommendations/collections/{hidden}/items"),
        Some(&token),
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn acoustic_copy_survives_series_retirement() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    let device = Uuid::new_v4();
    let token = login(&router, "Владелец", device).await;
    let owner = user_id(&database, "Владелец").await;
    seed_catalog(&database, &owner, &device.to_string()).await;
    let series = Uuid::new_v4().to_string();
    let run = Uuid::new_v4().to_string();
    sqlx::query("INSERT INTO recommendation_acoustic_series VALUES (?1,?2,1,'2026-12-18',1)")
        .bind(&owner)
        .bind(&series)
        .execute(&database)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO recommendation_runs
         (id,user_id,kind,slot,series_id,config_version,state,published_at)
         VALUES (?1,?2,'acoustic','2026-12-18',?3,'fixture','partial',1)",
    )
    .bind(&run)
    .bind(&owner)
    .bind(&series)
    .execute(&database)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO recommendation_run_items(run_id,position,recording_id) VALUES (?1,0,?2)",
    )
    .bind(&run)
    .bind(REC_FRESH_ONE)
    .execute(&database)
    .await
    .unwrap();
    let visible = collections(&router, &token, "?kind=acoustic").await;
    assert_eq!(visible["items"][0]["series_id"], series);
    let path = format!("/v1/me/recommendations/collections/{run}/playlist");
    let request = Uuid::new_v4();
    let payload = json!({"title":"Cool mix"});
    let (status, playlist) = call(
        &router,
        Method::POST,
        &path,
        Some(&token),
        Some(request),
        Some(payload.clone()),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{playlist}");

    sqlx::query("UPDATE recommendation_acoustic_series SET active_slot=NULL, active_revision=NULL")
        .execute(&database)
        .await
        .unwrap();
    assert_eq!(
        collections(&router, &token, "?kind=acoustic").await["items"],
        json!([])
    );
    let (_, replay) = call(
        &router,
        Method::POST,
        &path,
        Some(&token),
        Some(request),
        Some(payload),
    )
    .await;
    assert_eq!(replay, playlist);
    let saved: String =
        sqlx::query_scalar("SELECT recording_id FROM playlist_items WHERE playlist_id=?")
            .bind(playlist["id"].as_str().unwrap())
            .fetch_one(&database)
            .await
            .unwrap();
    assert_eq!(saved, REC_FRESH_ONE);
}
