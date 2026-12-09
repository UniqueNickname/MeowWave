use serde_json::json;
use uuid::Uuid;

use super::fixtures::{seed_catalog, REC_EXPLICIT};
use super::helpers::{all_items, collections, kind_of};
use super::support::{login, setup, user_id};

#[tokio::test]
async fn availability_filters_the_pool() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    let device = Uuid::new_v4();
    let token = login(&router, "Владелец", device).await;
    let owner = user_id(&database, "Владелец").await;
    seed_catalog(&database, &owner, &device.to_string()).await;
    let teen_one = "4f2f6d9c-9a1f-4d1e-9d3e-0a1b2c3d4e40";
    let teen_two = "4f2f6d9c-9a1f-4d1e-9d3e-0a1b2c3d4e41";
    sqlx::raw_sql(sqlx::AssertSqlSafe(format!(
        "UPDATE device_availability SET state = 'missing'
          WHERE recording_id IN ('{teen_one}', '{teen_two}');",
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
    // 22 - 2 недоступных на устройстве. Явная запись не исключается (ADR-14):
    // explicit остаётся описательным флагом и фильтру не подвержен.
    assert_eq!(ids.len(), 20);
    assert!(ids.contains(&REC_EXPLICIT));
    assert!(!ids.contains(&teen_one) && !ids.contains(&teen_two));

    // Тематический шаблон 2010-х не публикуется: кандидатов меньше минимума.
    let thematic = collections(&router, &token, "?kind=thematic").await;
    assert_eq!(thematic["items"].as_array().unwrap().len(), 1);
    assert_eq!(thematic["items"][0]["template_id"], json!("decade_2020s"));
}
