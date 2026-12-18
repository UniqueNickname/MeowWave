use std::{net::TcpListener, time::SystemTime};

use sqlx::{sqlite::SqliteConnectOptions, Connection, SqliteConnection};
use zeroize::Zeroizing;

use super::*;
use crate::{
    auth::{
        offline::tests::signed_grant, OfflineAccess, Role, Session, Status as AccountStatus, User,
    },
    library::{
        catalog::{CatalogEntry, CatalogFilter, CatalogView},
        profile_db::{open_database, profile_path},
    },
};

const SCHEMA: &str = include_str!("../../../../../../../scripts/catalog_import/schema.sql");
const INDEXES: &str = include_str!("../../../../../../../scripts/catalog_import/indexes.sql");
const ARTIST: &str = "AAAAAAAAAAAAAAAAAAAAA1";
const ALBUM: &str = "BBBBBBBBBBBBBBBBBBBBB1";
const FIRST: &str = "CCCCCCCCCCCCCCCCCC0001";

async fn fixture(path: &Path, generation_digit: char) {
    let mut db = SqliteConnection::connect_with(
        &SqliteConnectOptions::new()
            .filename(path)
            .create_if_missing(true),
    )
    .await
    .unwrap();
    sqlx::raw_sql(SCHEMA).execute(&mut db).await.unwrap();
    sqlx::query("INSERT INTO manifest VALUES(1,?)").bind(serde_json::json!({
        "state":"ready", "snapshot_id":generation_digit.to_string().repeat(64), "format_version":1
    }).to_string()).execute(&mut db).await.unwrap();
    sqlx::query("INSERT INTO artist(id,external_id,title,search_title) VALUES(1,?,'Fixture Artist','fixture artist')")
        .bind(ARTIST).execute(&mut db).await.unwrap();
    sqlx::query("INSERT INTO album(id,external_id,title,search_title,release_year) VALUES(1,?,'Fixture Release','fixture release',2025)")
        .bind(ALBUM).execute(&mut db).await.unwrap();
    sqlx::query("WITH RECURSIVE seq(i) AS (SELECT 1 UNION ALL SELECT i+1 FROM seq WHERE i<12)
        INSERT INTO track(id,external_id,title,search_title,artist_id,album_id,artist_display,album_display,artist_search,album_search,unknown)
        SELECT i,printf('CCCCCCCCCCCCCCCCCC%04d',i),printf('Fixture Track %d',i),'fixture track',1,1,
            'Fixture Artist','Fixture Release','fixture artist','fixture release',0 FROM seq")
        .execute(&mut db).await.unwrap();
    sqlx::raw_sql(INDEXES).execute(&mut db).await.unwrap();
    db.close().await.unwrap();
}

fn offline_session() -> Session {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let origin =
        reqwest::Url::parse(&format!("http://{}/", listener.local_addr().unwrap())).unwrap();
    drop(listener);
    let mut session = Session::fixture(
        origin,
        Uuid::new_v4(),
        Zeroizing::new(String::new()),
        Zeroizing::new(String::new()),
        User {
            id: Uuid::new_v4(),
            username: "fixture".into(),
            role: Role::User,
            status: AccountStatus::Active,
            version: 1,
        },
        None,
    );
    let now = SystemTime::UNIX_EPOCH.elapsed().unwrap().as_secs();
    let grant = signed_grant(session.user.id, session.device, now, now + 60, 1);
    session.replace_test_offline(OfflineAccess::from_reply(
        None,
        Some(grant),
        session.user.id,
        session.device,
    ));
    session
}

#[tokio::test]
async fn device_snapshot_browses_offline_switches_atomically_and_never_copies_seed_rows() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("first.sqlite");
    let next = dir.path().join("second.sqlite");
    fixture(&path, 'a').await;
    fixture(&next, 'b').await;
    let before = std::fs::read(&path).unwrap();
    let state = AuthClient::new(dir.path().to_owned()).unwrap();
    let session = offline_session();
    let mut config = Config::read(dir.path()).unwrap();
    config.replace(path.clone()).await.unwrap();
    config.save(dir.path()).unwrap();
    let release = CatalogView::LocalEntity {
        scope: CatalogFilter::Release,
        id: ALBUM.into(),
    };
    let result = page(&state, &session, &release, None)
        .await
        .unwrap()
        .unwrap();
    assert!(result.device_snapshot);
    assert_eq!(result.items.len(), 10);
    assert_eq!(result.catalog_entity.unwrap().external_id, ALBUM);
    let cursor = result.next_cursor.unwrap();
    let result = page(&state, &session, &release, Some(&cursor))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(result.items.len(), 2);
    assert!(result.next_cursor.is_none());
    let artist = CatalogView::LocalEntity {
        scope: CatalogFilter::Artist,
        id: ARTIST.into(),
    };
    let result = page(&state, &session, &artist, None)
        .await
        .unwrap()
        .unwrap();
    assert!(
        matches!(&result.items[0], CatalogEntry::CatalogOnly { entry } if entry.external_id == ALBUM)
    );
    let search = CatalogView::Search {
        query: "Fixture Track".into(),
        filter: Some(CatalogFilter::Recording),
        seed: Some(true),
    };
    assert_eq!(
        page(&state, &session, &search, None)
            .await
            .unwrap()
            .unwrap()
            .items
            .len(),
        10
    );
    assert!(
        !dir.path().join("profiles").exists(),
        "static snapshot was copied into a user profile"
    );

    let invalid = dir.path().join("invalid.sqlite");
    std::fs::write(&invalid, b"not sqlite").unwrap();
    assert!(config.replace(invalid).await.is_err());
    assert_eq!(config.status().await.generation, Some("a".repeat(64)));
    let incompatible = dir.path().join("unsupported.sqlite");
    fixture(&incompatible, 'c').await;
    let mut db =
        SqliteConnection::connect_with(&SqliteConnectOptions::new().filename(&incompatible))
            .await
            .unwrap();
    sqlx::query("PRAGMA user_version=2")
        .execute(&mut db)
        .await
        .unwrap();
    db.close().await.unwrap();
    assert_eq!(
        config.replace(incompatible).await,
        Err(AuthError::CatalogSnapshotIncompatible)
    );

    config.replace(next).await.unwrap();
    config.save(dir.path()).unwrap();
    assert!(matches!(
        page(&state, &session, &release, Some(&cursor)).await,
        Err(AuthError::CursorExpired)
    ));
    config.restore().await.unwrap();
    config.save(dir.path()).unwrap();
    assert!(matches!(
        page(&state, &session, &release, Some(&cursor)).await,
        Err(AuthError::CursorExpired)
    ));
    let result = page(&state, &session, &release, None)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(result.items.len(), 10);
    assert_eq!(std::fs::read(path).unwrap(), before);
}

#[tokio::test]
async fn only_confirmed_links_in_the_same_profile_expose_canonical_actions() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("catalog.sqlite");
    fixture(&path, 'a').await;
    let state = AuthClient::new(dir.path().to_owned()).unwrap();
    let session = offline_session();
    let mut config = Config::default();
    config.replace(path).await.unwrap();
    config.save(dir.path()).unwrap();
    let id = Uuid::new_v4();
    let mut profile = open_database(&profile_path(dir.path(), &session.origin, session.user.id))
        .await
        .unwrap();
    sqlx::query("INSERT INTO cached_entities VALUES('recording',?,1,?)")
        .bind(id.to_string())
        .bind(
            serde_json::json!({
                "id":id,"title":"Fixture Track 1","version_kind":"unknown","artists":[]
            })
            .to_string(),
        )
        .execute(&mut profile)
        .await
        .unwrap();
    sqlx::query("INSERT INTO offline_catalog_links VALUES(?,?)")
        .bind(FIRST)
        .bind(id.to_string())
        .execute(&mut profile)
        .await
        .unwrap();
    let view = CatalogView::LocalEntity {
        scope: CatalogFilter::Recording,
        id: FIRST.into(),
    };
    let canonical = page(&state, &session, &view, None).await.unwrap().unwrap();
    assert!(
        matches!(&canonical.items[0], CatalogEntry::Recording { recording, .. } if recording.id == id)
    );
    let other = offline_session();
    let isolated = page(&state, &other, &view, None).await.unwrap().unwrap();
    assert!(
        matches!(&isolated.items[0], CatalogEntry::CatalogOnly { entry } if entry.external_id == FIRST)
    );
}
