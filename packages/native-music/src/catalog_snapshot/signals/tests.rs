use super::*;

const A: &str = "AAAAAAAAAAAAAAAAAAAAAA";
const B: &str = "BBBBBBBBBBBBBBBBBBBBBB";
const C: &str = "CCCCCCCCCCCCCCCCCCCCCC";

async fn fixture() -> Snapshot {
    use sqlx::{Connection, SqliteConnection};

    let mut db = SqliteConnection::connect("sqlite::memory:").await.unwrap();
    sqlx::raw_sql(include_str!(
        "../../../../../scripts/catalog_import/schema.sql"
    ))
    .execute(&mut db)
    .await
    .unwrap();
    sqlx::query("CREATE INDEX track_artist ON track(artist_id, id)")
        .execute(&mut db)
        .await
        .unwrap();
    sqlx::query("INSERT INTO artist(id,external_id) VALUES (1,?), (2,?)")
        .bind(A)
        .bind(B)
        .execute(&mut db)
        .await
        .unwrap();
    for (id, external_id, artist_id) in [(1, A, 1), (2, B, 1), (3, C, 2)] {
        sqlx::query(
            "INSERT INTO track(id,external_id,title,search_title,artist_id,unknown)
             VALUES (?,?,'synth','synth',?,0)",
        )
        .bind(id)
        .bind(external_id)
        .bind(artist_id)
        .execute(&mut db)
        .await
        .unwrap();
    }
    sqlx::query(
        "INSERT INTO audio_features(track_id,tempo,key,mode,energy,danceability,loudness)
         VALUES (1,120,-1,0,0.0,1.3,-8.5), (2,NULL,NULL,NULL,NULL,NULL,NULL)",
    )
    .execute(&mut db)
    .await
    .unwrap();
    Snapshot {
        db,
        id: "a".repeat(64),
        bytes: 0,
    }
}

#[tokio::test]
async fn exact_reference_lookup_preserves_order_and_unknowns() {
    let mut snapshot = fixture().await;
    let ids = [
        RecordingRef::catalog("spotify", A),
        RecordingRef::canonical("known"),
        RecordingRef::canonical("unverified"),
        RecordingRef::catalog("another-provider", A),
        RecordingRef::catalog("spotify", B),
        RecordingRef::catalog("spotify", C),
        RecordingRef::catalog("spotify", "unknown"),
    ];
    let links = |id: &str| (id == "known").then_some(A);
    let mut provider = SnapshotSignals::new(&mut snapshot, links);
    let observations = provider.features(&ids).await.unwrap();
    assert_eq!(observations.len(), ids.len());
    let observation = observations[0].as_ref().unwrap();
    assert_eq!(observation.value.tempo_bpm, Some(120));
    assert_eq!(observation.value.key, None);
    assert_eq!(observation.value.mode, Some(0));
    assert_eq!(observation.value.energy, Some(0.0));
    assert_eq!(observation.value.danceability, None);
    assert_eq!(observation.value.loudness_db, Some(-8.5));
    assert_eq!(
        observation.provenance.confidence,
        Confidence::ExactCatalogRef
    );
    assert_eq!(
        observations[1].as_ref().unwrap().provenance.confidence,
        Confidence::VerifiedCanonicalLink
    );
    assert!(observations[2..].iter().all(Option::is_none));
}

#[tokio::test]
async fn retrieval_is_bounded_and_stays_within_the_seed_artist() {
    let mut snapshot = fixture().await;
    let mut provider = SnapshotSignals::new(&mut snapshot, |_: &str| Some(A));
    let seed = RecordingRef::canonical("known");
    let items = provider
        .candidates(seed, CandidateLimit::new(2).unwrap())
        .await
        .unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].value.external_id, B);
    assert_eq!(items[0].value.namespace, "spotify");
    assert_eq!(items[0].provenance.dataset_revision, "a".repeat(64));
    assert_eq!(items[0].provenance.space.kind, SignalKind::ArtistContext);
    assert_eq!(
        provider.features(&[seed; MAX_FEATURE_BATCH + 1]).await,
        Err(SignalError::Limit)
    );
    assert_eq!(
        CandidateLimit::new(MAX_CANDIDATES + 1),
        Err(SignalError::Limit)
    );
    assert!(provider
        .candidates(
            RecordingRef::catalog("spotify", "none"),
            CandidateLimit::new(1).unwrap()
        )
        .await
        .unwrap()
        .is_empty());
}

#[tokio::test]
async fn absent_provider_and_broken_snapshot_have_distinct_fallbacks() {
    let mut none = NoSignals;
    let seed = RecordingRef::catalog("spotify", A);
    assert_eq!(none.features(&[seed]).await.unwrap(), vec![None]);
    assert!(none
        .candidates(seed, CandidateLimit::new(1).unwrap())
        .await
        .unwrap()
        .is_empty());
    let mut snapshot = fixture().await;
    sqlx::query("DROP TABLE audio_features")
        .execute(&mut snapshot.db)
        .await
        .unwrap();
    let mut provider = SnapshotSignals::new(&mut snapshot, |_: &str| None);
    assert_eq!(
        provider.features(&[seed]).await,
        Err(SignalError::Unavailable)
    );
}

#[test]
fn spaces_and_revisions_must_match() {
    let base = Provenance {
        space: SignalSpace {
            kind: SignalKind::AcousticEmbedding,
            provider: "local-provider".into(),
            model: "a".into(),
            version: "1".into(),
        },
        dataset_revision: "one".into(),
        confidence: Confidence::ExactCatalogRef,
    };
    let mut other = base.clone();
    other.confidence = Confidence::VerifiedCanonicalLink;
    assert!(base.is_comparable_to(&other));
    other.space.kind = SignalKind::CollaborativeEmbedding;
    assert!(!base.is_comparable_to(&other));
    other = base.clone();
    other.space.version = "2".into();
    assert!(!base.is_comparable_to(&other));
    other = base.clone();
    other.dataset_revision = "two".into();
    assert!(!base.is_comparable_to(&other));
}

#[tokio::test]
#[ignore = "opt-in synthetic sizing benchmark"]
async fn benchmark_catalog_signals() {
    use std::time::Instant;

    let mut snapshot = fixture().await;
    sqlx::raw_sql(
        "WITH RECURSIVE seq(n) AS (
            VALUES(4) UNION ALL SELECT n+1 FROM seq WHERE n<100000
         )
         INSERT INTO track(id,external_id,title,search_title,artist_id,unknown)
         SELECT n,printf('%022d',n),'synth','synth',1,0 FROM seq;
         INSERT INTO audio_features(track_id,tempo,key,energy)
         SELECT id,120,0,0.5 FROM track WHERE id>3;",
    )
    .execute(&mut snapshot.db)
    .await
    .unwrap();
    let mut provider = SnapshotSignals::new(&mut snapshot, |_: &str| None);
    let refs: Vec<_> = (0..MAX_FEATURE_BATCH)
        .map(|i| format!("{:022}", 80000 + i * 101))
        .collect();
    let refs: Vec<_> = refs
        .iter()
        .map(|id| RecordingRef::catalog("spotify", id))
        .collect();
    let limit = CandidateLimit::new(MAX_CANDIDATES).unwrap();
    let mut samples = Vec::new();
    for _ in 0..201 {
        let start = Instant::now();
        assert_eq!(
            provider
                .features(&refs)
                .await
                .unwrap()
                .iter()
                .flatten()
                .count(),
            MAX_FEATURE_BATCH
        );
        assert_eq!(
            provider.candidates(refs[0], limit).await.unwrap().len(),
            MAX_CANDIDATES
        );
        samples.push(start.elapsed().as_micros());
    }
    let cold = samples.remove(0);
    samples.sort_unstable();
    println!(
        "100k synthetic, 32 features + 64 candidates: first={cold}us warm-p50={}us warm-p95={}us",
        samples[99], samples[189]
    );
}
