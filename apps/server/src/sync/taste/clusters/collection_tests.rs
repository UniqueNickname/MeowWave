use crate::auth::ActiveAccount;
use crate::recommendations::{ensure_scheduled_runs, read_collection_metadata, CollectionKind};
use crate::sync::taste::{read_inputs, read_sources, save_snapshot};
use sqlx::SqliteConnection;

async fn persist(conn: &mut SqliteConnection, now: i64) {
    let mut profile = read_inputs(conn, "listener", now).await.unwrap().build(now);
    super::super::refresh(conn, "listener", &mut profile)
        .await
        .unwrap();
    let sources = read_sources(conn, "listener").await.unwrap();
    save_snapshot(conn, "listener", &sources, now, now + 60_000, profile)
        .await
        .unwrap();
}

async fn create(conn: &mut SqliteConnection, account: &ActiveAccount, now: i64, revision: i64) {
    ensure_scheduled_runs(conn, account, CollectionKind::Acoustic, now, revision)
        .await
        .unwrap();
}

#[tokio::test]
async fn separate_tagless_mixes_keep_labels_and_retire_without_deleting_snapshots() {
    let dir = tempfile::tempdir().unwrap();
    let pool = crate::open_database(&dir.path().join("sound.sqlite"))
        .await
        .unwrap();
    let mut conn = pool.acquire().await.unwrap();
    let account = ActiveAccount {
        user_id: "listener".into(),
        device_id: uuid::Uuid::nil().to_string(),
        role: "user".into(),
        desktop_authorized: false,
    };
    let now = 1_767_268_800_000;
    sqlx::raw_sql(
        "INSERT INTO users VALUES ('listener','Listener','listener','fixture','user','active',1,0,0);
         INSERT INTO embedding_models (id,name,version,dim,manifest,artifact_digest,status,license,created_at,updated_at)
           VALUES ('fixture','Fixture','v1',3,'{}',printf('%064d',1),'allowed','fixture',0,0);
         WITH RECURSIVE tracks(n) AS (VALUES(0) UNION ALL SELECT n+1 FROM tracks WHERE n<24)
         INSERT INTO recordings (id,title,sort_key,version_kind,added_at,revision)
           SELECT printf('%02d',n),printf('Title %02d',n),printf('%02d',n),'master',0,1 FROM tracks;
         INSERT INTO recording_sources(id,recording_id,provider,external_key)
           SELECT id,id,'youtube','fixture00'||id FROM recordings;
         INSERT INTO embeddings (recording_id,model_id,version,dim,vector,checksum,provenance,created_at,trust)
           SELECT id,'fixture','v1',3,CASE WHEN id<'12' THEN x'0000803f0000000000000000'
             WHEN id<'24' THEN x'000000000000803f00000000' ELSE x'00000000000000000000803f' END,
             printf('%064d',1),'fixture',0,1 FROM recordings;
         INSERT INTO likes SELECT 'listener',id,1,1,1 FROM recordings WHERE id IN ('00','01','12','13','24');",
    ).execute(&mut *conn).await.unwrap();
    create(&mut conn, &account, now, 1).await;
    let count: i64 =
        sqlx::query_scalar("SELECT count(*) FROM recommendation_runs WHERE kind='acoustic'")
            .fetch_one(&mut *conn)
            .await
            .unwrap();
    assert_eq!(count, 0, "cold-start without a verified taste snapshot");

    persist(&mut conn, now).await;
    create(&mut conn, &account, now, 1).await;
    let rows: Vec<(String, String, i64, String, i64)> = sqlx::query_as(
        "SELECT r.id,r.series_id,a.label_number,min(i.recording_id),count(DISTINCT i.recording_id)
         FROM recommendation_runs r JOIN recommendation_run_items i ON i.run_id=r.id
         JOIN recommendation_acoustic_series a ON a.user_id=r.user_id AND a.id=r.series_id
         GROUP BY r.id ORDER BY a.label_number",
    )
    .fetch_all(&mut *conn)
    .await
    .unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows.iter().map(|r| r.2).collect::<Vec<_>>(), [1, 2]);
    for (run, _, _, first, count) in &rows {
        assert_eq!(*count, 12);
        let tracks: Vec<String> =
            sqlx::query_scalar("SELECT recording_id FROM recommendation_run_items WHERE run_id=?")
                .bind(run)
                .fetch_all(&mut *conn)
                .await
                .unwrap();
        assert!(tracks
            .iter()
            .all(|track| (track.as_str() < "12") == (first.as_str() < "12")));
    }
    sqlx::raw_sql(
        "INSERT INTO artists (id,name,sort_key,created_at)
             SELECT id,'Artist '||id,id,0 FROM recordings;
         INSERT INTO recording_credits SELECT id,1,id,'credited' FROM recordings;
         INSERT INTO recording_tags(recording_id,tag,weight)
             SELECT id, CASE WHEN id<'12' THEN 'rock' ELSE 'calm' END,1 FROM recordings WHERE id<'24';",
    ).execute(&mut *conn).await.unwrap();
    persist(&mut conn, now + 1).await;
    create(&mut conn, &account, now + 1, 2).await;
    let latest: Vec<(String, i64)> = sqlx::query_as(
        "SELECT r.series_id,a.label_number FROM recommendation_current_runs r
         JOIN recommendation_acoustic_series a ON a.user_id=r.user_id AND a.id=r.series_id
         WHERE r.generation_revision=2 ORDER BY a.label_number",
    )
    .fetch_all(&mut *conn)
    .await
    .unwrap();
    assert_eq!(
        latest,
        rows.iter().map(|r| (r.1.clone(), r.2)).collect::<Vec<_>>()
    );

    let labels: Vec<(String, String, i64, bool)> = sqlx::query_as(
        "SELECT min(i.recording_id),json_extract(r.title_vars,'$.title_key'),
                json_array_length(json_extract(r.title_vars,'$.preview_artists')),
                json_extract(r.title_vars,'$.more_artists')
         FROM recommendation_current_runs r JOIN recommendation_run_items i ON i.run_id=r.id
         WHERE r.kind='acoustic' GROUP BY r.id ORDER BY min(i.recording_id)",
    )
    .fetch_all(&mut *conn)
    .await
    .unwrap();
    assert_eq!(
        labels,
        [
            ("00".into(), "thematic.rock".into(), 3, true),
            ("12".into(), "thematic.calm".into(), 3, true),
        ]
    );
    let old_title: Option<String> = sqlx::query_scalar(
        "SELECT json_extract(title_vars,'$.title_key') FROM recommendation_runs WHERE id=?",
    )
    .bind(&rows[0].0)
    .fetch_one(&mut *conn)
    .await
    .unwrap();
    assert_eq!(old_title, None, "old snapshots remain immutable");

    // Each discovered track must have real identity and credited novelty; a
    // familiar recording, a rejected alias and an isolated cluster cannot fill it.
    sqlx::raw_sql(
        "INSERT INTO disliked_artists (user_id,artist_id) VALUES ('listener','02');
         INSERT INTO taste_recording_feedback VALUES ('listener','03');",
    )
    .execute(&mut *conn)
    .await
    .unwrap();
    persist(&mut conn, now + 1).await;
    ensure_scheduled_runs(&mut conn, &account, CollectionKind::Discovery, now + 1, 1)
        .await
        .unwrap();
    let discovered: Vec<String> = sqlx::query_scalar(
        "SELECT i.recording_id FROM recommendation_runs r JOIN recommendation_run_items i ON i.run_id=r.id
         WHERE r.kind='discovery' ORDER BY i.recording_id",
    )
    .fetch_all(&mut *conn)
    .await
    .unwrap();
    assert_eq!(discovered.len(), 18);
    assert!(discovered
        .iter()
        .all(|id| !["00", "01", "02", "03", "12", "13", "24"].contains(&id.as_str())));

    sqlx::query("UPDATE embedding_models SET status='disabled' WHERE id='fixture'")
        .execute(&mut *conn)
        .await
        .unwrap();
    create(&mut conn, &account, now + 2, 3).await;
    let active: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM recommendation_acoustic_series WHERE active_slot IS NOT NULL",
    )
    .fetch_one(&mut *conn)
    .await
    .unwrap();
    assert_eq!(active, 0);
    for (old, _, _, _, _) in rows {
        assert!(read_collection_metadata(&mut conn, "listener", &old)
            .await
            .unwrap()
            .is_some());
    }
}
