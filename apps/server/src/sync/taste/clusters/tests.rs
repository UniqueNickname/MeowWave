use super::*;
use crate::sync::taste::WeightedEntity;

fn example(id: &str, vector: [f32; 3], mass: f64) -> Observation {
    Observation {
        member: Member {
            recording: id.into(),
            checksum: id.into(),
        },
        work: id.into(),
        direction: crate::vector_math::normalize(vector.to_vec()).unwrap(),
        mass,
    }
}

fn mixed() -> Vec<Observation> {
    vec![
        example("a", [1., 0., 0.], 1.2),
        example("b", [1., 0.1, 0.], 0.9),
        example("c", [0., 1., 0.], 0.8),
        example("d", [0.1, 1., 0.], 0.7),
        example("one-random-track", [0., 0., 1.], 6.0),
    ]
}

#[test]
fn distinct_directions_require_independent_positive_evidence() {
    let tracks = mixed();
    assert!(fit(&tracks[..1], &[], "fixture/1").is_empty());
    let result = fit(&tracks, &[], "fixture/1");
    assert_eq!(result.len(), 2);
    assert!(cosine(&result[0].centroid, &result[1].centroid).unwrap() < 0.2);
    assert!(result.iter().all(|c| c.members.len() == 2));
    let mut duplicate = tracks[..2].to_vec();
    duplicate[1].work = duplicate[0].work.clone();
    assert!(fit(&duplicate, &[], "fixture/1").is_empty());
    let mut weak = tracks[..2].to_vec();
    weak[1].mass = 0.01;
    assert!(fit(&weak, &[], "fixture/1").is_empty());
}

#[test]
fn stable_ids_under_reordering_drift_and_anchor_removal() {
    let mut data = mixed();
    data.push(example("a3", [1., 0.08, 0.], 0.5));
    let first = fit(&data, &[], "fixture/1");
    data.reverse();
    assert_eq!(fit(&data, &[], "fixture/1"), first);
    data.retain(|o| o.member.recording != "a");
    data.push(example("a4", [1., 0.12, 0.], 0.9));
    let next = fit(&data, &first, "fixture/1");
    assert_eq!(next.len(), first.len());
    for old in &first {
        let current = next.iter().find(|c| c.id == old.id).unwrap();
        assert!(cosine(&old.centroid, &current.centroid).unwrap() > 0.99);
    }
}

#[test]
fn shortlist_uses_both_horizons_and_soft_negative_evidence() {
    fn track(id: &str, mass: f64, negative: f64) -> WeightedEntity {
        WeightedEntity {
            id: id.into(),
            weight: 0.25,
            negative,
            mass,
        }
    }
    let short = Horizon {
        recordings: vec![
            track("skipped", 1.0, 0.9),
            track("recent", 1.0, 0.0),
            track("explicit", 1.0, 1.0),
        ],
        artists: vec![],
    };
    let long = Horizon {
        recordings: vec![track("older", 1.0, 0.0)],
        artists: vec![],
    };
    let ids = shortlist(&short, &long);
    assert_eq!(
        ids.iter().map(|i| i.0.as_str()).collect::<Vec<_>>(),
        ["recent", "older"]
    );
}

#[tokio::test]
async fn snapshot_directions_are_private_and_fail_closed_on_evidence_changes() {
    use crate::sync::taste::{read_inputs, read_sources, save_snapshot, Horizons};

    let directory = tempfile::tempdir().unwrap();
    let pool = crate::open_database(&directory.path().join("profiles.sqlite"))
        .await
        .unwrap();
    let mut db = pool.acquire().await.unwrap();
    sqlx::raw_sql(
        "INSERT INTO users VALUES
            ('one', 'One', 'one', 'fixture', 'user', 'active', 1, 0, 0),
            ('two', 'Two', 'two', 'fixture', 'user', 'active', 1, 0, 0);
         INSERT INTO recordings (id,title,sort_key,version_kind,added_at,revision) VALUES
            ('a','A','a','master',0,1), ('b','B','b','master',0,1),
            ('c','C','c','master',0,1), ('d','D','d','master',0,1);
         INSERT INTO likes VALUES ('one','a',1,1,1), ('one','b',1,1,1),
                                  ('two','c',1,1,1), ('two','d',1,1,1);
         INSERT INTO embedding_models (id,name,version,dim,manifest,artifact_digest,status,license,created_at,updated_at) VALUES
            ('m1','fixture','one',3,'{}',printf('%064d',1),'allowed','fixture',0,0),
            ('m2','fixture','two',3,'{}',printf('%064d',2),'allowed','fixture',0,1),
            ('m3','fixture','unapproved',3,'{}',printf('%064d',3),'disabled','fixture',0,2);
         INSERT INTO embeddings (recording_id,model_id,version,dim,vector,checksum,provenance,created_at,trust)
         SELECT r.id,m.id,m.version,3,
            CASE WHEN r.id IN ('a','b') THEN x'0000803f0000000000000000' ELSE x'000000000000803f00000000' END,
            printf('%064d',1),'fixture',0,1
         FROM recordings r CROSS JOIN embedding_models m WHERE m.id IN ('m1','m3') OR r.id='a';",
    ).execute(&mut *db).await.unwrap();

    let now = 1_767_268_800_000;
    async fn persist(db: &mut sqlx::SqliteConnection, owner: &str, now: i64) -> Horizons {
        let mut profile = read_inputs(db, owner, now).await.unwrap().build(now);
        refresh(db, owner, &mut profile).await.unwrap();
        let sources = read_sources(db, owner).await.unwrap();
        // Serialize/deserialize before write, as with a previously stored profile on restart.
        let payload = serde_json::to_string(&profile).unwrap();
        let copy = serde_json::from_str(&payload).unwrap();
        let snapshot = save_snapshot(db, owner, &sources, now, now + 1000, copy)
            .await
            .unwrap();
        let public = serde_json::to_value(snapshot.response().unwrap()).unwrap();
        assert!(public.get("models").is_none());
        assert!(public["short"]["recordings"][0].get("mass").is_none());
        profile
    }
    let first = persist(&mut db, "one", now).await;
    let second = persist(&mut db, "two", now).await;
    assert_eq!(first.models.len(), 1); // Neither lone reference nor disabled model qualifies.
    assert_eq!(first.models[0].version, "one");
    assert_eq!(second.models.len(), 1);
    assert!(
        cosine(
            &current_models(&mut db, "one", now)
                .await
                .unwrap()
                .remove(0)
                .centroids()[0],
            &current_models(&mut db, "two", now)
                .await
                .unwrap()
                .remove(0)
                .centroids()[0],
        )
        .unwrap()
        .abs()
            < 1e-6
    );
    assert!(current_models(&mut db, "one", now + 1000)
        .await
        .unwrap()
        .is_empty());

    // A new catalog snapshot or unavailable provider metadata is not vector evidence.
    // This fixture has no snapshot, release/artist metadata or network setup.
    sqlx::query("UPDATE embeddings SET trust=0 WHERE recording_id='a' AND model_id='m1'")
        .execute(&mut *db)
        .await
        .unwrap();
    assert!(current_models(&mut db, "one", now)
        .await
        .unwrap()
        .is_empty());
    assert_eq!(current_models(&mut db, "two", now).await.unwrap().len(), 1);
    sqlx::query("UPDATE embedding_models SET artifact_digest=printf('%064d',9) WHERE id='m1'")
        .execute(&mut *db)
        .await
        .unwrap();
    assert!(current_models(&mut db, "two", now)
        .await
        .unwrap()
        .is_empty());
}

#[test]
fn bounded_high_dimensional_fixture() {
    let start = std::time::Instant::now();
    let observations = (0..INPUT_LIMIT)
        .map(|i| {
            let mut direction = vec![0.0; 2048];
            direction[i / 4] = 1.0;
            direction[100 + i] = 0.05;
            let id = format!("{i:03}");
            Observation {
                member: Member {
                    recording: id.clone(),
                    checksum: String::new(),
                },
                work: id,
                direction: normalize(direction).unwrap(),
                mass: 1.0,
            }
        })
        .collect::<Vec<_>>();
    let fitted = fit(&observations, &[], "fixture/1");
    assert_eq!(fitted.len(), CLUSTER_LIMIT);
    assert!(fitted.iter().all(|d| d.members.len() == 4));
    eprintln!(
        "taste cluster fixture: 96 x 2048, 24 eligible directions, five kept, {:?}",
        start.elapsed()
    );
}

#[test]
fn split_retains_larger_overlap_and_merge_does_not_duplicate_id() {
    let vectors = mixed();
    let first = fit(&vectors, &[], "fixture/1");
    let mut split = first.clone();
    split[0].members.truncate(1);
    split.push(Direction {
        id: "new direction".into(),
        centroid: first[0].centroid.clone(),
        mass: 0.8,
        members: vec![first[0].members[1].clone()],
    });
    split[0].members.push(Member {
        recording: "a3".into(),
        checksum: "".into(),
    });
    let mut previous = first.clone();
    previous[0].members.push(Member {
        recording: "a3".into(),
        checksum: "".into(),
    });
    let new_id = split[2].id.clone();
    retain_identities(&mut split, &previous);
    assert_eq!(split[0].id, first[0].id);
    assert_eq!(split[2].id, new_id);
    let mut joined = first.clone();
    joined[0].members.clone_from(&previous[0].members);
    retain_identities(&mut joined, &split);
    assert_eq!(joined[0].id, first[0].id);
    assert_ne!(joined[0].id, joined[1].id);
    assert_ne!(fit(&vectors, &[], "fixture/2")[0].id, first[0].id);
}

#[test]
fn rejected_predecessor_does_not_lend_its_id_to_a_different_sound() {
    let old = fit(
        &[
            example("a", [1., 0., 0.], 1.2),
            example("b", [1., 0., 0.], 0.9),
        ],
        &[],
        "fixture/1",
    );
    let new = [
        example("a", [0., 1., 0.], 1.2),
        example("c", [0., 1., 0.], 0.9),
    ];
    let fresh = fit(&new, &old, "fixture/1");
    assert_eq!(fresh.len(), 1);
    assert_ne!(fresh[0].id, old[0].id);
    assert_eq!(fit(&new, &fresh, "fixture/1")[0].id, fresh[0].id);
}

#[path = "collection_tests.rs"]
mod collection_tests;
