use axum::http::Method;
use axum::http::StatusCode;
use serde_json::json;
use uuid::Uuid;

use super::support::{login, propose, protected, setup, PASSWORD};

#[tokio::test]
async fn searches_normalized_titles_credits_and_aliases() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    let (_, owner) = login(
        &router,
        "127.0.0.1:1234",
        "Владелец",
        PASSWORD,
        Uuid::new_v4(),
    )
    .await;
    let token = owner["access_token"].as_str().unwrap();
    let search = "/v1/catalog/search";
    assert_eq!(
        protected(&router, Method::GET, &format!("{search}?q=wave"), None)
            .await
            .0,
        StatusCode::UNAUTHORIZED
    );
    let recording = json!({
        "title": "Лунная Ｗａｖｅ", "artists": ["Гость"], "version_kind": "live", "provenance": "manual"
    });
    let (_, wave) = propose(&router, Some(token), Uuid::new_v4(), &recording).await;
    let artist = wave["artists"][0]["id"].as_str().unwrap();
    let recording_id = wave["id"].as_str().unwrap();
    let (_, canonical) = protected(
        &router,
        Method::GET,
        &format!("{search}?q=%D0%9B%D0%A3%D0%9D.+%2F+WAV+%D0%93%D0%9E%D0%A1%D0%A2&kind=recording"),
        Some(token),
    )
    .await;
    assert_eq!(canonical["items"][0]["recording"]["id"], recording_id);

    sqlx::query(
        "INSERT INTO names (id, kind, entity_id, value, search_key, name_kind, origin)
                 VALUES ('alias-1', 'artist', ?, 'Moon', 'moon', 'alias', 'manual')",
    )
    .bind(artist)
    .execute(&database)
    .await
    .unwrap();
    let mut second = recording;
    second["title"] = json!("Moon");
    second["artists"] = json!(["Other"]);
    let (_, direct) = propose(&router, Some(token), Uuid::new_v4(), &second).await;
    let (status, page) = protected(
        &router,
        Method::GET,
        &format!("{search}?q=moon&kind=recording&limit=1"),
        Some(token),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(page["items"][0]["recording"]["id"], direct["id"]);
    assert_eq!(page["has_more"], true);
    let cursor = page["next_cursor"].as_str().unwrap();
    let (_, next) = protected(
        &router,
        Method::GET,
        &format!("{search}?q=MOON&kind=recording&cursor={cursor}"),
        Some(token),
    )
    .await;
    assert_eq!(next["items"][0]["recording"]["id"], recording_id);
    assert_eq!(next["has_more"], false);
    let (_, artists) = protected(
        &router,
        Method::GET,
        &format!("{search}?q=moon&kind=artist"),
        Some(token),
    )
    .await;
    assert_eq!(artists["items"][0]["artist"]["id"], artist);
    assert_eq!(
        artists["items"][0]["artist"]["alias_names"],
        json!(["Moon"])
    );

    assert_eq!(
        protected(
            &router,
            Method::GET,
            &format!("{search}?q=other&kind=recording&cursor={cursor}"),
            Some(token),
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
    let (_, literal) = protected(
        &router,
        Method::GET,
        &format!("{search}?q=nope%22+OR+moon"),
        Some(token),
    )
    .await;
    assert_eq!(literal["items"], json!([]));

    sqlx::query("UPDATE recordings SET merged_to = ? WHERE id = ?")
        .bind(direct["id"].as_str().unwrap())
        .bind(recording_id)
        .execute(&database)
        .await
        .unwrap();
    let (_, merged) = protected(
        &router,
        Method::GET,
        &format!("{search}?q=moon&kind=recording"),
        Some(token),
    )
    .await;
    assert_eq!(merged["items"].as_array().unwrap().len(), 1);
    sqlx::query("DELETE FROM names WHERE id = 'alias-1'")
        .execute(&database)
        .await
        .unwrap();
    let (_, removed) = protected(
        &router,
        Method::GET,
        &format!("{search}?q=moon&kind=artist"),
        Some(token),
    )
    .await;
    assert_eq!(removed["items"], json!([]));
}

#[tokio::test]
async fn reads_the_shared_recording_catalog_and_follows_merged_ids() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    let device = Uuid::new_v4();
    let (_, owner) = login(&router, "127.0.0.1:1234", "Владелец", PASSWORD, device).await;
    let token = owner["access_token"].as_str();
    let list = "/v1/catalog/recordings";
    assert_eq!(
        protected(&router, Method::GET, list, None).await.0,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        protected(&router, Method::GET, list, token).await,
        (StatusCode::OK, json!({"items": [], "has_more": false}))
    );

    let first = "00000000-0000-4000-8000-000000000001";
    let second = "00000000-0000-4000-8000-000000000002";
    let redirect = "00000000-0000-4000-8000-000000000003";
    let previous = "00000000-0000-4000-8000-000000000004";
    sqlx::query("INSERT INTO recordings (id, title, sort_key, duration_ms, version_kind, explicit, added_at, revision, merged_to)
                 VALUES (?, 'Утро', 'утро', 12345, 'studio', 0, 1000, 1, NULL),
                        (?, 'Вечер', 'вечер', NULL, 'live', NULL, 1000, 1, NULL),
                        (?, 'Черновик', 'черновик', NULL, 'studio', NULL, 2000, 1, ?),
                        (?, 'Демо', 'демо', NULL, 'studio', NULL, 3000, 1, ?)")
        .bind(first).bind(second).bind(redirect).bind(first).bind(previous).bind(redirect)
        .execute(&database).await.unwrap();
    let lead = "10000000-0000-4000-8000-000000000001";
    let guest = "10000000-0000-4000-8000-000000000002";
    sqlx::query(
        "INSERT INTO artists (id, name, sort_key, country, created_at)
                 VALUES (?, 'Артист', 'артист', 'RU', 0), (?, 'Гость', 'гость', NULL, 0)",
    )
    .bind(lead)
    .bind(guest)
    .execute(&database)
    .await
    .unwrap();
    sqlx::query("INSERT INTO recording_credits VALUES (?, 2, ?, 'featured'), (?, 1, ?, 'main')")
        .bind(first)
        .bind(guest)
        .bind(first)
        .bind(lead)
        .execute(&database)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO names (id, kind, entity_id, value, search_key, name_kind, origin)
                 VALUES ('alias-1', 'artist', ?, 'Artist', 'artist', 'alias', 'manual')",
    )
    .bind(lead)
    .execute(&database)
    .await
    .unwrap();

    let (status, page) = protected(&router, Method::GET, &format!("{list}?limit=1"), token).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(page["items"][0]["id"], second);
    assert_eq!(page["has_more"], true);
    let cursor = page["next_cursor"].as_str().unwrap();
    let (_, next) = protected(
        &router,
        Method::GET,
        &format!("{list}?cursor={cursor}"),
        token,
    )
    .await;
    assert_eq!(next["items"].as_array().unwrap().len(), 1);
    assert_eq!(next["items"][0]["id"], first);
    assert_eq!(next["has_more"], false);
    assert!(next.get("next_cursor").is_none());
    sqlx::query("INSERT INTO users (id, username, username_key, password_hash, role, status, version, created_at, updated_at)
                 SELECT ?, 'Bob', 'bob', password_hash, 'user', 'active', 1, 0, 0 FROM users")
        .bind(Uuid::new_v4().to_string()).execute(&database).await.unwrap();
    let (_, bob) = login(&router, "127.0.0.1:1234", "Bob", PASSWORD, Uuid::new_v4()).await;
    let bob_token = bob["access_token"].as_str();
    let (_, shared) = protected(&router, Method::GET, list, bob_token).await;
    assert_eq!(shared["items"][0], page["items"][0]);
    assert_eq!(
        protected(
            &router,
            Method::GET,
            &format!("{list}?cursor={cursor}"),
            bob_token
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
    let (_, titles) = protected(&router, Method::GET, &format!("{list}?sort=title"), token).await;
    assert_eq!(titles["items"][0]["title"], "Вечер");
    assert_eq!(titles["items"][1]["title"], "Утро");
    assert_eq!(
        protected(
            &router,
            Method::GET,
            &format!("{list}?sort=title&cursor={cursor}"),
            token
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        protected(&router, Method::GET, &format!("{list}?limit=0"), token)
            .await
            .0,
        StatusCode::BAD_REQUEST
    );

    let track = format!("{list}/{previous}");
    let (status, body) = protected(&router, Method::GET, &track, token).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        body,
        json!({
            "id": first, "title": "Утро", "duration_ms": 12345, "version_kind": "studio",
            "explicit": false, "added_at": "1970-01-01T00:00:01Z",
            "metadata": {"revision": 1, "status": "incomplete"}, "artists": [
                {"id": lead, "name": "Артист", "country": "RU", "alias_names": ["Artist"]},
                {"id": guest, "name": "Гость", "alias_names": []}
            ]
        })
    );
    let missing = format!("{list}/{}", Uuid::new_v4());
    let (status, error) = protected(&router, Method::GET, &missing, token).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(error["code"], "TRACK_NOT_FOUND");
    sqlx::query("UPDATE users SET status = 'must_change_password'")
        .execute(&database)
        .await
        .unwrap();
    assert_eq!(
        protected(&router, Method::GET, &track, token).await.0,
        StatusCode::FORBIDDEN
    );
}
