use std::{path::Path, time::Duration};

use sqlx::sqlite::SqliteConnectOptions;

use super::*;

const MIGRATION: &str = include_str!("../../../../migrations/0079_local_lyrics_edit_revisions.sql");

fn scope(letter: char) -> Scope {
    Scope {
        key: letter.to_string().repeat(64),
        recording_id: Uuid::from_u128(1),
        audio_hash: "a".repeat(64),
        variant_hash: "b".repeat(64),
        source: Source::Lrclib,
        line_count: 2,
    }
}

async fn connect(path: &Path) -> SqliteConnection {
    SqliteConnection::connect_with(
        &SqliteConnectOptions::new()
            .filename(path)
            .create_if_missing(true)
            .busy_timeout(Duration::from_secs(5)),
    )
    .await
    .unwrap()
}

async fn db() -> SqliteConnection {
    let mut db = SqliteConnection::connect("sqlite::memory:").await.unwrap();
    sqlx::raw_sql(MIGRATION).execute(&mut db).await.unwrap();
    db
}

#[tokio::test]
async fn persisted_signed_steps_and_reset_do_not_erase_locked_text() {
    let directory = tempfile::tempdir().unwrap();
    let file = directory.path().join("profile.sqlite");
    let mut db = connect(&file).await;
    sqlx::raw_sql(MIGRATION).execute(&mut db).await.unwrap();
    let scope = scope('c');
    let edit = vec!["Edited & corrected".into(), "ひらがな".into()];
    assert_eq!(read(&mut db, &scope).await.unwrap(), EditState::default());

    let positive = commit(&mut db, &scope, 0, Action::Shift(100))
        .await
        .unwrap();
    assert_eq!((positive.revision, positive.offset_ms), (1, 100));
    assert_eq!(
        commit(&mut db, &scope, 1, Action::Shift(100))
            .await
            .unwrap()
            .offset_ms,
        200
    );
    let negated = commit(&mut db, &scope, 2, Action::Shift(-100))
        .await
        .unwrap();
    assert_eq!(negated.offset_ms, 100);
    assert_eq!(
        commit(&mut db, &scope, 3, Action::Reset)
            .await
            .unwrap()
            .offset_ms,
        0
    );
    assert_eq!(
        commit(&mut db, &scope, 4, Action::Shift(-100))
            .await
            .unwrap()
            .offset_ms,
        -100
    );
    assert_eq!(
        commit(&mut db, &scope, 5, Action::Shift(-100))
            .await
            .unwrap()
            .offset_ms,
        -200
    );
    let edited = commit(&mut db, &scope, 6, Action::Save(edit.clone()))
        .await
        .unwrap();
    assert_eq!(
        (edited.revision, edited.offset_ms, edited.locked),
        (7, -200, true)
    );
    db.close().await.unwrap();

    let mut db = connect(&file).await;
    assert_eq!(read(&mut db, &scope).await.unwrap(), edited);
    let reset = commit(&mut db, &scope, 7, Action::Reset).await.unwrap();
    assert_eq!(
        (reset.revision, reset.offset_ms, reset.locked, reset.lines),
        (8, 0, true, Some(edit))
    );
    let rollback = commit(&mut db, &scope, 8, Action::Rollback).await.unwrap();
    assert_eq!(
        rollback,
        EditState {
            revision: 9,
            ..EditState::default()
        }
    );
    let old: Option<String> = sqlx::query_scalar(
        "SELECT lines_json FROM local_lyrics_edit_revisions WHERE scope_key = ? AND revision = 7",
    )
    .bind(&scope.key)
    .fetch_one(&mut db)
    .await
    .unwrap();
    assert!(old.unwrap().contains("Edited & corrected"));
}

#[tokio::test]
async fn atomic_conflicts_do_not_reapply_a_retry_or_overwrite_the_winner() {
    let directory = tempfile::tempdir().unwrap();
    let file = directory.path().join("shared-profile.sqlite");
    let mut first = connect(&file).await;
    let mut second = connect(&file).await;
    sqlx::raw_sql(MIGRATION).execute(&mut first).await.unwrap();
    let scope = scope('c');

    let (a, b) = tokio::join!(
        commit(&mut first, &scope, 0, Action::Shift(100)),
        commit(&mut second, &scope, 0, Action::Shift(100)),
    );
    assert_eq!(a.is_ok() as u8 + b.is_ok() as u8, 1);
    assert!(a == Err(EditError::Conflict) || b == Err(EditError::Conflict));
    let winner = read(&mut second, &scope).await.unwrap();
    assert_eq!((winner.revision, winner.offset_ms), (1, 100));
    assert_eq!(
        commit(
            &mut second,
            &scope,
            0,
            Action::Save(vec!["A".into(), "B".into()])
        )
        .await,
        Err(EditError::Conflict)
    );
    assert_eq!(read(&mut first, &scope).await.unwrap(), winner);
}

#[tokio::test]
async fn variant_audio_and_profile_isolation_and_corruption_fail_closed() {
    let mut first = db().await;
    let mut second = db().await;
    let original = scope('c');
    commit(&mut first, &original, 0, Action::Shift(100))
        .await
        .unwrap();
    assert_eq!(
        read(&mut second, &original).await.unwrap(),
        EditState::default()
    );
    let changed_audio = Scope {
        audio_hash: "d".repeat(64),
        ..scope('d')
    };
    let changed_variant = Scope {
        variant_hash: "e".repeat(64),
        source: Source::LocalAlignment,
        ..scope('e')
    };
    assert_eq!(
        read(&mut first, &changed_audio).await.unwrap(),
        EditState::default()
    );
    assert_eq!(
        read(&mut first, &changed_variant).await.unwrap(),
        EditState::default()
    );
    // Accidental reuse of a scope key with mismatched evidence fails closed.
    let collision = Scope {
        audio_hash: changed_audio.audio_hash,
        ..original.clone()
    };
    assert_eq!(read(&mut first, &collision).await, Err(EditError::Corrupt));

    // An in-range but changed value still violates the sealed revision.
    sqlx::query("UPDATE local_lyrics_edit_revisions SET offset_ms = 200")
        .execute(&mut first)
        .await
        .unwrap();
    assert_eq!(read(&mut first, &original).await, Err(EditError::Corrupt));
    assert_eq!(
        commit(&mut first, &original, 1, Action::Reset).await,
        Err(EditError::Corrupt)
    );
}

#[tokio::test]
async fn bounded_history_keeps_newest_and_validates_manual_input() {
    let mut db = db().await;
    let scope = scope('f');
    for action in [
        Action::Shift(200),
        Action::Save(vec!["Wrong count".into()]),
        Action::Save(vec!["Line\nwith newline".into(), "Second".into()]),
        Action::Save(vec!["    ".into(), "".into()]),
        Action::Save(vec!["z".repeat(4097), "Second".into()]),
    ] {
        assert_eq!(
            commit(&mut db, &scope, 0, action).await,
            Err(EditError::InvalidInput)
        );
    }
    for i in 0..50 {
        assert_eq!(
            commit(&mut db, &scope, i, Action::Shift(100))
                .await
                .unwrap()
                .revision,
            i + 1
        );
    }
    assert_eq!(
        commit(&mut db, &scope, 50, Action::Shift(100)).await,
        Err(EditError::InvalidInput)
    );
    assert_eq!(read(&mut db, &scope).await.unwrap().offset_ms, 5000);
    let (oldest, newest, count): (i64, i64, i64) = sqlx::query_as(
        "SELECT min(revision), max(revision), count(*) FROM local_lyrics_edit_revisions",
    )
    .fetch_one(&mut db)
    .await
    .unwrap();
    assert_eq!((oldest, newest, count), (35, 50, HISTORY as i64));
    assert_eq!(
        commit(&mut db, &scope, 50, Action::Rollback)
            .await
            .unwrap()
            .revision,
        51
    );
}
