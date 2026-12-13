use uuid::Uuid;

use super::fixtures::{recording_id, seed_catalog};
use super::helpers::{all_items, collections, kind_of};
use super::support::{login, setup, user_id};

#[tokio::test]
async fn catalog_candidates_do_not_require_downloads() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    let device = Uuid::new_v4();
    let token = login(&router, "Владелец", device).await;
    let owner = user_id(&database, "Владелец").await;
    seed_catalog(&database, &owner, &device.to_string()).await;
    let teen_one = recording_id(40);
    let unresolved = recording_id(49);
    sqlx::raw_sql(sqlx::AssertSqlSafe(format!(
        "UPDATE users SET created_at = 1 WHERE id = '{owner}';
         DELETE FROM device_availability;
         DELETE FROM recording_credits WHERE recording_id = '{unresolved}';
         INSERT INTO recording_sources (id, recording_id, provider, external_key)
            VALUES ('4f2f6d9c-9a1f-4d1e-9d3e-0a1b2c3d4e99', '{teen_one}', 'youtube', 'dQw4w9WgXcQ');",
    )))
    .execute(&database)
    .await
    .unwrap();

    let listing = collections(&router, &token, "").await;
    let daily = kind_of(&listing, "daily_mix");
    let items = all_items(&router, &token, daily["id"].as_str().unwrap(), 50).await;
    let ids: Vec<&str> = items
        .iter()
        .map(|item| item["recording_id"].as_str().unwrap())
        .collect();
    assert_eq!(ids.len(), 6);
    assert!(ids.contains(&teen_one.as_str()));
    assert!(!ids.contains(&unresolved.as_str()));
    let item = items
        .iter()
        .find(|item| item["recording_id"] == teen_one)
        .unwrap();
    assert_eq!(
        item["provider_source_ids"][0],
        "4f2f6d9c-9a1f-4d1e-9d3e-0a1b2c3d4e99"
    );
    assert_eq!(item["recording"]["id"], teen_one);
}
