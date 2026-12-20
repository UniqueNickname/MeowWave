use axum::http::{Method, StatusCode};
use serde_json::json;
use uuid::Uuid;

use super::fixtures::{seed_catalog, REC_FRESH_ONE};
use super::helpers::{all_items, collections};
use super::support::{call, login, setup, user_id};

#[tokio::test]
async fn each_specialized_snapshot_is_listed_saved_and_replayed_independently() {
    let folder = tempfile::tempdir().unwrap();
    let (db, router) = setup(folder.path()).await;
    let device = Uuid::new_v4();
    let token = login(&router, "Владелец", device).await;
    let owner = user_id(&db, "Владелец").await;
    seed_catalog(&db, &owner, &device.to_string()).await;
    for kind in ["discovery", "forgotten"] {
        let run = Uuid::new_v4().to_string();
        sqlx::query(
            "INSERT INTO recommendation_runs
             (id,user_id,kind,slot,config_version,state,published_at)
             VALUES (?1,?2,?3,'2026-12-18','fixture','partial',1)",
        )
        .bind(&run)
        .bind(&owner)
        .bind(kind)
        .execute(&db)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO recommendation_run_items (run_id,position,recording_id) VALUES (?,0,?)",
        )
        .bind(&run)
        .bind(REC_FRESH_ONE)
        .execute(&db)
        .await
        .unwrap();
        let page = collections(&router, &token, &format!("?kind={kind}")).await;
        assert_eq!(page["items"].as_array().unwrap().len(), 1);
        assert_eq!(page["items"][0]["id"], run);
        let items = all_items(&router, &token, &run, 50).await;
        assert_eq!(items[0]["recording_id"], REC_FRESH_ONE);
        let path = format!("/v1/me/recommendations/collections/{run}/playlist");
        let key = Uuid::new_v4();
        let payload = json!({"title": kind});
        let (status, playlist) = call(
            &router,
            Method::POST,
            &path,
            Some(&token),
            Some(key),
            Some(payload.clone()),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED, "{playlist}");
        let (_, replay) = call(
            &router,
            Method::POST,
            &path,
            Some(&token),
            Some(key),
            Some(payload),
        )
        .await;
        assert_eq!(playlist, replay);
    }
}
