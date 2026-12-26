use super::*;
use std::sync::Arc;
use tokio::{sync::Notify, time::sleep};

fn key(artist: &str, policy: i64) -> Key {
    Key {
        artist: artist.into(),
        context: policy.to_string(),
        direct_artwork: None,
    }
}

fn art(title: &str) -> DiscoveryResult {
    DiscoveryResult {
        artists: vec![crate::metadata::deezer::DiscoveryArtist {
            id: "17".into(),
            name: "Fixture".into(),
            artwork: None,
            release_count: Some(1),
        }],
        albums: vec![crate::metadata::deezer::DiscoveryAlbum {
            import_track_count: None,
            id: "18".into(),
            title: title.into(),
            artist: None,
            artwork: None,
            release_date: None,
            release_type: None,
        }],
        ..Default::default()
    }
}

async fn expire(db: &SqlitePool, key: &Key) {
    sqlx::query("UPDATE artist_discography_snapshots SET refresh_at=0 WHERE artist_id=?")
        .bind(&key.artist)
        .execute(db)
        .await
        .unwrap();
}

#[tokio::test]
async fn cold_waits_but_warm_reopens_after_restart_before_revalidation() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("cold.sqlite");
    let db = crate::open_database(&path).await.unwrap();
    let key = key("cold-warm", 11);
    let cold = Arc::new(Notify::new());
    let permit = cold.clone();
    let initial = tokio::spawn(load(db.clone(), key.clone(), async move {
        permit.notified().await;
        Ok((art("Original"), true))
    }));
    tokio::task::yield_now().await;
    assert!(!initial.is_finished());
    cold.notify_one();
    assert_eq!(initial.await.unwrap().unwrap().albums[0].title, "Original");
    expire(&db, &key).await;
    db.close().await;

    let db = crate::open_database(&path).await.unwrap();
    let entered = Arc::new(Notify::new());
    let unblock = Arc::new(Notify::new());
    let started = entered.clone();
    let permit = unblock.clone();
    let saved = timeout(
        Duration::from_secs(2),
        load(db.clone(), key.clone(), async move {
            started.notify_one();
            permit.notified().await;
            Ok((art("Refreshed"), true))
        }),
    )
    .await
    .expect("the provider is still blocked")
    .unwrap();
    assert_eq!(saved.albums[0].title, "Original");
    timeout(Duration::from_secs(2), entered.notified())
        .await
        .unwrap();
    let reopened = load(db.clone(), key.clone(), async {
        panic!("refresh already in flight")
    })
    .await
    .unwrap();
    assert_eq!(reopened.albums[0].title, "Original");
    unblock.notify_one();
    timeout(Duration::from_secs(2), async {
        loop {
            if lookup(&db, &key).await.unwrap().0.albums[0].title == "Refreshed" {
                break;
            }
            sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap();
    let refreshed = load(db, key, async { panic!("fresh cache is reused") })
        .await
        .unwrap();
    assert_eq!(refreshed.albums[0].title, "Refreshed");
}

#[tokio::test]
async fn partial_refresh_does_not_replace_snapshot_and_another_policy_misses() {
    let folder = tempfile::tempdir().unwrap();
    let db = crate::open_database(&folder.path().join("partial.sqlite"))
        .await
        .unwrap();
    let original = key("warm-partial", 1);
    load(db.clone(), original.clone(), async {
        Ok((art("Complete"), true))
    })
    .await
    .unwrap();
    expire(&db, &original).await;
    let entered = Arc::new(Notify::new());
    let notify = entered.clone();
    let saved = load(db.clone(), original.clone(), async move {
        let mut partial = art("Incomplete");
        partial.partial = true;
        notify.notify_one();
        Ok((partial, true))
    })
    .await
    .unwrap();
    assert_eq!(saved.albums[0].title, "Complete");
    timeout(Duration::from_secs(2), entered.notified())
        .await
        .unwrap();
    let guard = FLIGHT.enter(&original.artist).await.unwrap();
    let saved = lookup(&db, &original).await.unwrap();
    assert_eq!(saved.0.albums[0].title, "Complete");
    assert!(saved.1 > now_ms().unwrap());
    drop(guard);
    let changed = key(&original.artist, 2);
    assert!(lookup(&db, &changed).await.is_none());
    let result = load(db, changed, async { Ok((art("Current policy"), true)) })
        .await
        .unwrap();
    assert_eq!(result.albums[0].title, "Current policy");
}

#[tokio::test]
async fn first_nonempty_partial_is_a_provisional_snapshot_not_an_empty_one() {
    let folder = tempfile::tempdir().unwrap();
    let db = crate::open_database(&folder.path().join("provisional.sqlite"))
        .await
        .unwrap();
    let key = key("provisional", 1);
    load(db.clone(), key.clone(), async {
        Ok((DiscoveryResult::default(), true))
    })
    .await
    .unwrap();
    assert!(lookup(&db, &key).await.is_none());
    let provisional = load(db.clone(), key.clone(), async {
        let mut incomplete = art("Provisional");
        incomplete.partial = true;
        Ok((incomplete, true))
    })
    .await
    .unwrap();
    assert!(provisional.partial);
    let reopened = load(db, key, async {
        panic!("the provisional snapshot is already warm")
    })
    .await
    .unwrap();
    assert_eq!(reopened.albums[0].title, "Provisional");
}

#[test]
fn newly_disabled_direct_artwork_is_not_republished_from_provider_cache() {
    let key = Key {
        direct_artwork: Some(false),
        ..key("unlinked", 2)
    };
    let mut warm = art("Fixture release");
    warm.artists[0].artwork = Some("fixture".into());
    warm.albums[0].artwork = Some("fixture".into());
    warm.albums[0].artist = Some(warm.artists[0].clone());
    strip_for_policy(&key, &mut warm);
    assert!(warm.artists[0].artwork.is_none());
    assert!(warm.albums[0].artwork.is_none());
    assert!(warm.albums[0].artist.as_ref().unwrap().artwork.is_none());
}

#[tokio::test]
async fn forced_partial_snapshot_keeps_coverage_but_publishes_confirmed_alias() {
    let folder = tempfile::tempdir().unwrap();
    let db = crate::open_database(&folder.path().join("force-partial.sqlite"))
        .await
        .unwrap();
    let key = key("force-partial", 1);
    let mut previous = art("Primary");
    let mut guest = previous.albums[0].clone();
    guest.id = "19".into();
    previous.albums.push(guest);
    persist(&db, &key, &previous, 1, false).await.unwrap();
    let mut current = art("Primary");
    current.partial = true;
    assert!(!covers_previous(&current, &previous));
    current
        .release_card_aliases
        .insert("19".into(), "18".into());
    assert!(covers_previous(&current, &previous));
    persist(&db, &key, &current, 2, covers_previous(&current, &previous))
        .await
        .unwrap();
    let (saved, _) = lookup(&db, &key).await.unwrap();
    assert_eq!(saved.albums.len(), 1);
    assert_eq!(saved.release_card_aliases["19"], "18");
}
