#![cfg(feature = "catalog-snapshot")]

use meowwave_native_music::catalog_snapshot::{
    browse::{read_page, search, EntityKind, ExactSeed},
    Snapshot,
};
use std::{
    path::{Path, PathBuf},
    time::Instant,
};

const RECORDING: &str = "x000000000000000000000";
const ARTIST: &str = "a000000000000000000000";
const RELEASE: &str = "b000000000000000000000";
const ITERATIONS: usize = 100;
const CASES: [(&str, EntityKind, &str); 4] = [
    ("tracks", EntityKind::Recording, "\"etoile\"*"),
    ("artists", EntityKind::Artist, "\"исполнитель\"*"),
    ("releases", EntityKind::Release, "\"синтетический\"*"),
    ("exact_isrc", EntityKind::Recording, "\"xxzzz0000000\"*"),
];

async fn opened(root: &Path) -> Snapshot {
    let mut snapshot = Snapshot::open(root)
        .await
        .expect("published synthetic snapshot");
    assert_eq!(
        snapshot.track(RECORDING).await.unwrap().unwrap().title,
        "Étoile Тест 青い星 0"
    );
    snapshot
}

async fn one(snapshot: &mut Snapshot, kind: EntityKind, term: &str, exact: Option<ExactSeed<'_>>) {
    let hits = search(&mut snapshot.db, Some(kind), term, exact)
        .await
        .unwrap();
    assert!(!hits.is_empty() && hits.len() <= 64);
}

fn report(name: &str, first: u128, mut warm: Vec<u128>) {
    warm.sort_unstable();
    println!(
        "{name}: first_us={first} p50_us={} p95_us={}",
        warm[49], warm[94]
    );
}

async fn browse_pages(snapshot: &mut Snapshot) {
    for (kind, id, limit) in [
        (EntityKind::Artist, ARTIST, 10_u16),
        (EntityKind::Release, RELEASE, 5),
    ] {
        let (_, rows) = read_page(&mut snapshot.db, kind, id, None, limit)
            .await
            .unwrap();
        assert_eq!(rows.len(), usize::from(limit) + 1);
        let after = rows[usize::from(limit) - 1].id;
        let (_, next) = read_page(&mut snapshot.db, kind, id, Some(after), limit)
            .await
            .unwrap();
        assert!(next.iter().all(|row| row.id > after) && !next.is_empty());
    }
}

async fn observe_fts_plan(snapshot: &mut Snapshot) {
    for table in ["track", "artist", "album"] {
        let sql = sqlx::AssertSqlSafe(format!(
            "EXPLAIN QUERY PLAN WITH bounded AS MATERIALIZED (
               SELECT rowid FROM {table}_fts WHERE {table}_fts MATCH ? ORDER BY rowid LIMIT 64
             ) SELECT t.title FROM {table} t JOIN bounded b ON t.id=b.rowid"
        ));
        let plan: Vec<(i64, i64, i64, String)> = sqlx::query_as(sql)
            .bind("\"fixture\"*")
            .fetch_all(&mut snapshot.db)
            .await
            .unwrap();
        assert!(plan.iter().any(|row| row.3.contains("VIRTUAL TABLE INDEX")));
        assert!(plan
            .iter()
            .any(|row| row.3.contains("USING INTEGER PRIMARY KEY")));
        assert!(!plan.iter().any(|row| row.3 == "SCAN t"));
    }
    for (column, index) in [("artist_id", "track_artist"), ("album_id", "track_album")] {
        let sql = sqlx::AssertSqlSafe(format!(
            "EXPLAIN QUERY PLAN SELECT external_id FROM track
             WHERE {column}=? AND id>? ORDER BY id LIMIT 65"
        ));
        let plan: Vec<(i64, i64, i64, String)> = sqlx::query_as(sql)
            .bind(1)
            .bind(0)
            .fetch_all(&mut snapshot.db)
            .await
            .unwrap();
        assert!(plan.iter().any(|row| row.3.contains(index)));
    }
}

// Optional sizing, not a timing assertion in CI. Opens only a read-only snapshot.
#[tokio::test]
#[ignore = "build a synthetic fixture and set MEOWWAVE_CATALOG_BENCH_ROOT"]
async fn catalog_read_benchmark() {
    let root =
        PathBuf::from(std::env::var_os("MEOWWAVE_CATALOG_BENCH_ROOT").expect("fixture root"));
    let mut initial = opened(&root).await;
    observe_fts_plan(&mut initial).await;
    for (name, kind, term) in CASES.into_iter().chain([(
        "selective_tracks",
        EntityKind::Recording,
        "\"etoile\"* AND \"9999\"*",
    )]) {
        let timer = Instant::now();
        let mut snapshot = opened(&root).await;
        let exact = (name == "exact_isrc").then_some(ExactSeed::Isrc("XXZZZ0000000"));
        one(&mut snapshot, kind, term, exact).await;
        let first = timer.elapsed().as_micros();
        let mut warm = Vec::with_capacity(ITERATIONS);
        for _ in 0..ITERATIONS {
            let start = Instant::now();
            one(&mut snapshot, kind, term, exact).await;
            warm.push(start.elapsed().as_micros());
        }
        report(name, first, warm);
    }
    let timer = Instant::now();
    let mut snapshot = opened(&root).await;
    browse_pages(&mut snapshot).await;
    let first = timer.elapsed().as_micros();
    let mut warm = Vec::with_capacity(ITERATIONS);
    for _ in 0..ITERATIONS {
        let start = Instant::now();
        browse_pages(&mut snapshot).await;
        warm.push(start.elapsed().as_micros());
    }
    report("artist_release_two_pages_each", first, warm);

    let timer = Instant::now();
    let mut tasks = tokio::task::JoinSet::new();
    for (name, kind, term) in CASES {
        let root = root.clone();
        tasks.spawn(async move {
            let mut snapshot = opened(&root).await;
            let exact = (name == "exact_isrc").then_some(ExactSeed::Isrc("XXZZZ0000000"));
            for _ in 0..ITERATIONS {
                one(&mut snapshot, kind, term, exact).await;
            }
        });
    }
    while let Some(result) = tasks.join_next().await {
        result.unwrap();
    }
    println!(
        "four_readers_400_queries_wall_ms={}",
        timer.elapsed().as_millis()
    );
}
