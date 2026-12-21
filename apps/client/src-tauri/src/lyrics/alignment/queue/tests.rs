use super::*;
use sqlx::{Connection, SqliteConnection};

async fn init(db: &mut SqliteConnection) {
    sqlx::raw_sql(include_str!(
        "../../../../migrations/0074_local_lyrics_alignment.sql"
    ))
    .execute(db)
    .await
    .unwrap();
}

async fn memory() -> SqliteConnection {
    let mut db = SqliteConnection::connect("sqlite::memory:").await.unwrap();
    init(&mut db).await;
    db
}

fn input() -> JobInput {
    JobInput {
        recording_id: Uuid::new_v4(),
        query: LyricsQuery {
            title: "Synthetic test recording".into(),
            artist: "Fixture voice".into(),
            album: None,
            duration_ms: Some(1_000),
            external_id: None,
            version_kind: Some("original".into()),
        },
        source_hash: "a".repeat(64),
        audio_hash: "b".repeat(64),
    }
}

fn aligned() -> Aligned {
    Aligned {
        engine: "test-only".into(),
        coverage: 0.95,
        confidence: 0.81,
        lines: vec![AlignedLine {
            index: 0,
            start_ms: 100,
            end_ms: 200,
            words: vec![AlignedWord {
                from: 0,
                to: 5,
                start_ms: 110,
                end_ms: 190,
            }],
        }],
    }
}

#[tokio::test]
async fn restart_recovers_running_fifo_preserves_pause_and_rejects_stale_results() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("queue.sqlite");
    let mut db = SqliteConnection::connect_with(
        &sqlx::sqlite::SqliteConnectOptions::new()
            .filename(&path)
            .create_if_missing(true),
    )
    .await
    .unwrap();
    init(&mut db).await;
    let first_input = input();
    let first = enqueue(&mut db, &first_input).await.unwrap();
    let second = enqueue(&mut db, &input()).await.unwrap();
    control(&mut db, second.id, Action::Pause).await.unwrap();
    let old_worker = Uuid::new_v4();
    let original_claim = claim(&mut db, old_worker).await.unwrap().unwrap();
    assert_eq!(original_claim.id, first.id);
    assert!(claim(&mut db, old_worker).await.unwrap().is_none());
    db.close().await.unwrap();

    let mut db =
        SqliteConnection::connect_with(&sqlx::sqlite::SqliteConnectOptions::new().filename(&path))
            .await
            .unwrap();
    let new_worker = Uuid::new_v4();
    let recovered = claim(&mut db, new_worker).await.unwrap().unwrap();
    assert_eq!(recovered.input, first_input);
    assert!(!active(&mut db, &original_claim).await.unwrap());
    assert!(!finish(&mut db, &original_claim, Ok(&aligned()))
        .await
        .unwrap());
    assert!(finish(&mut db, &recovered, Ok(&aligned())).await.unwrap());
    assert!(claim(&mut db, new_worker).await.unwrap().is_none());
    control(&mut db, second.id, Action::Resume).await.unwrap();
    assert_eq!(
        claim(&mut db, new_worker).await.unwrap().unwrap().id,
        second.id
    );
    assert_eq!(
        candidate(&mut db, &first_input).await.unwrap().unwrap(),
        aligned()
    );
}

#[tokio::test]
async fn exact_provenance_and_profile_isolation_without_serializing_hashes_in_status() {
    let mut db = memory().await;
    let mut other_profile = memory().await;
    let mut source = input();
    let job = enqueue(&mut db, &source).await.unwrap();
    assert_eq!(enqueue(&mut db, &source).await.unwrap().id, job.id);
    assert_eq!(status(&mut db, &source).await.unwrap().unwrap().id, job.id);
    let running = claim(&mut db, Uuid::new_v4()).await.unwrap().unwrap();
    finish(&mut db, &running, Ok(&aligned())).await.unwrap();
    let json = serde_json::to_string(&list(&mut db).await.unwrap()).unwrap();
    assert!(!json.contains(&source.source_hash) && !json.contains(&source.audio_hash));
    assert!(candidate(&mut other_profile, &source)
        .await
        .unwrap()
        .is_none());
    assert_eq!(
        control(&mut other_profile, job.id, Action::Cancel)
            .await
            .unwrap_err(),
        QueueError::NotFound
    );
    let unchanged = source.clone();
    source.query.version_kind = Some("acoustic".into());
    assert!(status(&mut db, &source).await.unwrap().is_none());
    assert!(candidate(&mut db, &source).await.unwrap().is_none());
    source = unchanged.clone();
    source.audio_hash = "c".repeat(64);
    assert!(candidate(&mut db, &source).await.unwrap().is_none());
    source = unchanged;
    source.source_hash = "d".repeat(64);
    assert!(candidate(&mut db, &source).await.unwrap().is_none());
}

#[tokio::test]
async fn pause_cancel_and_retry_are_cas_safe_and_reject_low_confidence() {
    let mut db = memory().await;
    let entry = input();
    let job = enqueue(&mut db, &entry).await.unwrap();
    let first = claim(&mut db, Uuid::new_v4()).await.unwrap().unwrap();
    control(&mut db, job.id, Action::Pause).await.unwrap();
    assert!(!active(&mut db, &first).await.unwrap());
    control(&mut db, job.id, Action::Resume).await.unwrap();
    let second = claim(&mut db, Uuid::new_v4()).await.unwrap().unwrap();
    control(&mut db, job.id, Action::Cancel).await.unwrap();
    assert!(!finish(&mut db, &second, Ok(&aligned())).await.unwrap());
    control(&mut db, job.id, Action::Retry).await.unwrap();
    let third = claim(&mut db, Uuid::new_v4()).await.unwrap().unwrap();
    let mut low = aligned();
    low.confidence = 0.1;
    assert!(finish(&mut db, &third, Ok(&low)).await.unwrap());
    let items = list(&mut db).await.unwrap();
    assert_eq!(items[0].state, State::Failed);
    assert_eq!(items[0].error, Some(Failure::LowConfidence));
    assert!(candidate(&mut db, &entry).await.unwrap().is_none());
}

#[tokio::test]
async fn enforces_active_history_limits_and_stops_repeated_interruptions() {
    let mut db = memory().await;
    let entry = input();
    let job = enqueue(&mut db, &entry).await.unwrap();
    for _ in 0..3 {
        assert!(claim(&mut db, Uuid::new_v4()).await.unwrap().is_some());
    }
    assert!(claim(&mut db, Uuid::new_v4()).await.unwrap().is_none());
    assert_eq!(
        get(&mut db, job.id).await.unwrap().error,
        Some(Failure::Interrupted)
    );
    for _ in 0..MAX_HISTORY + 4 {
        let job = enqueue(&mut db, &input()).await.unwrap();
        control(&mut db, job.id, Action::Cancel).await.unwrap();
    }
    let history = list(&mut db).await.unwrap();
    assert_eq!(history.len() as i64, MAX_HISTORY);
    let actual: i64 = sqlx::query_scalar("SELECT count(*) FROM local_lyrics_alignment")
        .fetch_one(&mut db)
        .await
        .unwrap();
    assert_eq!(actual, MAX_HISTORY);
    for _ in 0..MAX_ACTIVE {
        enqueue(&mut db, &input()).await.unwrap();
    }
    assert_eq!(
        enqueue(&mut db, &input()).await.unwrap_err(),
        QueueError::Full
    );
}
