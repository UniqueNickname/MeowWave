use super::*;
use axum::{
    extract::{Path, Query},
    routing::get,
    Json, Router,
};
use chacha20poly1305::{KeyInit, XChaCha20Poly1305};
use serde_json::{json, Value};
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc,
};

fn deezer_artist(id: u64, name: &str) -> Value {
    json!({"id":id,"name":name})
}

fn mono_artist(id: u64, name: &str) -> Value {
    json!({"artistId":id.to_string(),"name":name})
}

fn deezer_release(id: u64, title: &str, data: Option<Value>) -> Value {
    json!({"id":id,"title":title,"artist":deezer_artist(10,"Aikko"),"release_date":"2021-02-04",
        "record_type":"single","nb_tracks":2,"tracks":data.unwrap_or_default()})
}

fn mono_release(id: u64, title: &str) -> Value {
    json!({"releaseId":id.to_string(),"title":title,"artists":[mono_artist(20,"aikko")],
        "releaseDate":"2021-02-04","releaseType":"single"})
}

fn track_title(id: u64) -> &'static str {
    match id % 10 {
        1 => "X",
        2 => "Y",
        3 => "W",
        _ => "Z",
    }
}

fn fixture_server(counter: Arc<AtomicUsize>) -> Router {
    Router::new()
        .route("/search/artist", get(|| async {
            Json(json!({"data":[deezer_artist(10,"Aikko"),deezer_artist(77,"Jhené Aiko")]}))
        }))
        .route("/search/artists", get(|| async {
            Json(json!({"artists":[mono_artist(20,"aikko"),mono_artist(21,"Aikko"),mono_artist(22,"Aikko"),mono_artist(88,"aiko")]}))
        }))
        .route("/artist/10", get(|| async { Json(deezer_artist(10,"Aikko")) }))
        .route("/artist/10/top", get(|| async { Json(json!({"data":[]})) }))
        .route("/artist/10/albums", get(|| async {
            Json(json!({"data":[deezer_release(101,"X",None),deezer_release(102,"Y",None),deezer_release(103,"W",None)]}))
        }))
        .route("/artists/20", get(|| async {
            Json(json!({"artistId":"20","name":"aikko",
                "singles":[mono_release(201,"X"),mono_release(202,"Y"),mono_release(204,"Z")]}))
        }))
        .route("/artists/21", get(|| async {
            Json(json!({"artistId":"21","name":"Aikko","singles":[mono_release(211,"X")]}))
        }))
        .route("/artists/22", get(|| async {
            Json(json!({"artistId":"22","name":"Aikko","singles":[mono_release(224,"Z")]}))
        }))
        .route("/album/{id}", get({
            let counter = Arc::clone(&counter);
            move |Path(id): Path<u64>, Query(params): Query<BTreeMap<String, String>>| {
                let counter = Arc::clone(&counter);
                async move {
                    counter.fetch_add(1, Ordering::SeqCst);
                    let title = track_title(id);
                    let limit = params.get("limit").and_then(|raw| raw.parse::<usize>().ok()).unwrap_or(1);
                    let rows: Vec<_> = [title.to_owned(), format!("{title} outro")].iter().take(limit).enumerate()
                        .map(|(index, name)| json!({"id":id*10+index as u64,"artist":deezer_artist(10,"Aikko"),"title":name,"duration":180})).collect();
                    Json(deezer_release(id,title,Some(json!({ "data": rows }))))
                }
            }
        }))
        .route("/releases/{id}", get(move |Path(id): Path<u64>| {
            let counter = Arc::clone(&counter);
            async move {
                counter.fetch_add(1, Ordering::SeqCst);
                let title = track_title(id);
                let mut item = mono_release(id,title);
                let owner = 20 + (id - 200) / 10;
                item["artists"] = json!([mono_artist(owner, "aikko")]);
                item["tracks"] = json!([
                    {"trackId":(id*10).to_string(),"title":title,"artists":[mono_artist(owner,"aikko")],
                    "discNumber":1,"trackNumber":1,"duration":180_300},
                    {"trackId":(id*10+1).to_string(),"title":format!("{title} outro"),"artists":[mono_artist(owner,"aikko")],
                    "discNumber":1,"trackNumber":2,"duration":180_300}
                ]);
                Json(item)
            }
        }))
}

#[tokio::test]
async fn first_search_confirms_pair_once_and_the_two_routes_share_a_discography() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("artist-discovery.sqlite");
    let database = crate::open_database(&path).await.unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let proofs = Arc::new(AtomicUsize::new(0));
    let api = fixture_server(Arc::clone(&proofs));
    let task = tokio::spawn(async move { axum::serve(listener, api).await.unwrap() });
    let mut catalog = Catalog {
        artist_evidence_flight: Default::default(),
        smart_search_cache: Default::default(),
        cursor_cipher: XChaCha20Poly1305::new(&[0; 32].into()),
        discovery: Some(crate::metadata::deezer::Deezer::for_local_test(address)),
        monochrome: Some(crate::metadata::monochrome::Monochrome::for_local_test(
            database.clone(),
            address,
        )),
        database,
        bandcamp: None,
        netease: None,
        khinsider: None,
        embedding_attempts: Default::default(),
        embedding_claim_attempts: Default::default(),
        metadata_import_attempts: Default::default(),
        discovery_recording_attempts: Default::default(),
        discovery_artwork_attempts: Default::default(),
        metadata: None,
        artwork: None,
        local_identity: Default::default(),
    };
    // Old installs already contain a Deezer artist and a subscription.
    // Discovery may confirm more providers, but must not replace their page.
    let saved = {
        let mut tx = catalog.database.begin().await.unwrap();
        let artist = crate::catalog::artist_identity::import(
            &mut tx,
            DiscoveryArtist {
                id: "10".into(),
                name: "Aikko".into(),
                artwork: None,
                release_count: None,
            },
        )
        .await
        .unwrap();
        sqlx::query("INSERT INTO users VALUES('fixture','fixture','fixture','fake fixture hash','user','active',1,1,1)")
            .execute(&mut *tx).await.unwrap();
        sqlx::query("INSERT INTO followed_artists VALUES('fixture',?,1,8,100)")
            .bind(&artist.id)
            .execute(&mut *tx)
            .await
            .unwrap();
        tx.commit().await.unwrap();
        artist.id
    };
    // Even with just one saved exact provider ID, the artist's old external
    // link and saved UUID must resolve to one page before any name search.
    for key in ["10", saved.as_str()] {
        let page = super::super::resolve(
            &catalog,
            DiscoveryQuery {
                q: None,
                scope: Scope::Artist,
                id: Some(key.into()),
                offset: 0,
            },
        )
        .await
        .unwrap();
        assert_eq!(page.artists[0].id, saved);
        assert_eq!(page.canonical_artists.get("10"), Some(&saved));
        assert_eq!(page.albums.len(), 3);
    }

    let search = DiscoveryQuery {
        q: Some("aikko".into()),
        scope: Scope::Artist,
        id: None,
        offset: 0,
    };
    let first = super::super::resolve(&catalog, search.clone())
        .await
        .unwrap();
    let canonical = first
        .canonical_artists
        .get("10")
        .expect("proof confirmed")
        .clone();
    assert_eq!(canonical, saved);
    assert_eq!(first.canonical_artists.get("mc-b-20"), Some(&canonical));
    let follow: (String, bool, i64) = sqlx::query_as(
        "SELECT entity_id,active,version FROM canonical_followed_artists WHERE user_id='fixture'",
    )
    .fetch_one(&catalog.database)
    .await
    .unwrap();
    assert_eq!(follow, (saved, true, 8));
    assert!(first.artists.iter().any(|item| item.id == "mc-b-21"));
    assert!(first.artists.iter().any(|item| item.id == "mc-b-22"));
    assert!(!first.canonical_artists.contains_key("mc-b-21"));
    assert!(!first.canonical_artists.contains_key("mc-b-22"));
    assert_eq!(first.artists.len(), 5);
    let after = proofs.load(Ordering::SeqCst);
    assert_eq!(after, 5, "shared evidence is fetched only once per request");
    // An already confirmed artist may have no edition proof for a particular
    // card. Exercise a full page without relying on the search's sample rows.
    sqlx::query("DELETE FROM artist_identity_release_equivalences")
        .execute(&catalog.database)
        .await
        .unwrap();
    let reopened = crate::open_database(&path).await.unwrap();
    catalog.database = reopened.clone();
    catalog.monochrome = Some(crate::metadata::monochrome::Monochrome::for_local_test(
        reopened, address,
    ));
    for id in ["10", "mc-b-20", &canonical] {
        let query = DiscoveryQuery {
            scope: Scope::Artist,
            id: Some(id.into()),
            q: None,
            offset: 0,
        };
        let page = super::super::resolve(&catalog, query).await.unwrap();
        assert_eq!(page.artists[0].id, canonical);
        assert_eq!(
            page.albums
                .iter()
                .map(|item| item.title.as_str())
                .collect::<HashSet<_>>(),
            HashSet::from(["W", "X", "Y", "Z"])
        );
        assert_eq!(page.albums.len(), 4);
        assert_eq!(page.release_card_aliases.len(), 2);
    }
    let again = super::super::resolve(&catalog, search).await.unwrap();
    assert_eq!(again.canonical_artists, first.canonical_artists);
    assert_eq!(proofs.load(Ordering::SeqCst), after);
    for disabled in ["deezer", "monochrome"] {
        sqlx::query("UPDATE central_source_policy SET overrides=? WHERE id=1")
            .bind(
                json!([{"operation":"metadata","source":disabled,"enabled":false,"priority":0}])
                    .to_string(),
            )
            .execute(&catalog.database)
            .await
            .unwrap();
        let current = super::super::resolve(
            &catalog,
            DiscoveryQuery {
                q: Some("aikko".into()),
                scope: Scope::Artist,
                id: None,
                offset: 0,
            },
        )
        .await
        .unwrap();
        assert_eq!(current.canonical_artists.values().next(), Some(&canonical));
        let page = super::super::resolve(
            &catalog,
            DiscoveryQuery {
                scope: Scope::Artist,
                id: Some(canonical.clone()),
                q: None,
                offset: 0,
            },
        )
        .await
        .unwrap();
        assert_eq!(
            page.albums.len(),
            4,
            "the disabled provider's saved release does not vanish"
        );
    }
    assert_eq!(proofs.load(Ordering::SeqCst), after);
    task.abort();
}

#[test]
fn ken_case_variants_are_candidates_and_over_budget_names_are_not_truncated() {
    let artist = |id: &str, name: &str| DiscoveryArtist {
        id: id.into(),
        name: name.into(),
        artwork: None,
        release_count: None,
    };
    let valid = [
        artist("33", "Ken Ashcorp"),
        artist("mc-b-22", "KEN ASHCORP"),
        artist("mc-b-23", "Ken Ash"),
    ];
    let enabled = [SourceId::Deezer, SourceId::Monochrome];
    assert_eq!(
        cohorts(&valid, &enabled, &Aliases::new())[0].profiles.len(),
        2
    );
    let mut crowded = vec![valid[0].clone(), valid[1].clone()];
    for id in 31..(31 + PROFILES_PER_COHORT - 1) {
        crowded.push(artist(&format!("mc-b-{id}"), "Ken Ashcorp"));
    }
    assert!(cohorts(&crowded, &enabled, &Aliases::new()).is_empty());
}

#[tokio::test]
async fn confirms_one_full_matching_barcode_using_exact_deezer_recording_pages() {
    let track_rows: Vec<_> = (1..=6)
        .map(|i| {
            json!({"id":500+i,"title":format!("Recording {i}"),"duration":180,
            "artist":deezer_artist(10,"Fixture Artist")})
        })
        .collect();
    let mono_tracks: Vec<_> = (1..=6)
        .map(|i| {
            json!({"trackId":(600+i).to_string(),"title":format!("Recording {i}"),
            "artists":[mono_artist(20,"Fixture Artist")],"duration":180_400,
            "discNumber":1,"trackNumber":i,"isrc":format!("JPPO0220{i:04}")})
        })
        .collect();
    let album = json!({"id":101,"title":"Full Album","artist":deezer_artist(10,"Fixture Artist"),
        "release_date":"2022-12-15","record_type":"album","nb_tracks":6,"upc":"602448881823",
        "tracks":{"data":track_rows}});
    let mono_album = json!({"releaseId":"201","title":"Full Album",
        "artists":[mono_artist(20,"Fixture Artist")],"releaseDate":"2022-12-15",
        "releaseType":"ALBUM","trackCount":6,"upc":"602448881823","tracks":mono_tracks});
    let details = Arc::new(AtomicUsize::new(0));
    let server = Router::new()
        .route(
            "/search/artist",
            get(|| async { Json(json!({"data":[deezer_artist(10,"Fixture Artist")]})) }),
        )
        .route(
            "/search/artists",
            get(|| async { Json(json!({"artists":[mono_artist(20,"Fixture Artist")]})) }),
        )
        .route(
            "/artist/10/albums",
            get({
                let album = album.clone();
                move || async move { Json(json!({"data":[album]})) }
            }),
        )
        .route(
            "/artists/20",
            get(move || async move {
                Json(json!({"artistId":"20","name":"Fixture Artist","albums":[mono_album]}))
            }),
        )
        .route("/album/101", get(move || async move { Json(album) }))
        .route(
            "/track/{id}",
            get({
                let details = Arc::clone(&details);
                move |Path(id): Path<u64>| {
                    let details = Arc::clone(&details);
                    async move {
                        details.fetch_add(1, Ordering::SeqCst);
                        let i = id - 500;
                        Json(
                            json!({"id":id,"title":format!("Recording {i}"),"duration":180,
                    "album":{"id":101},"isrc":format!("JPPO0220{i:04}")}),
                        )
                    }
                }
            }),
        );
    let root = tempfile::tempdir().unwrap();
    let database = crate::open_database(&root.path().join("standard-artist.sqlite"))
        .await
        .unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let task = tokio::spawn(async move { axum::serve(listener, server).await.unwrap() });
    let catalog = Catalog {
        artist_evidence_flight: Default::default(),
        smart_search_cache: Default::default(),
        cursor_cipher: XChaCha20Poly1305::new(&[0; 32].into()),
        discovery: Some(crate::metadata::deezer::Deezer::for_local_test(address)),
        monochrome: Some(crate::metadata::monochrome::Monochrome::for_local_test(
            database.clone(),
            address,
        )),
        database,
        bandcamp: None,
        netease: None,
        khinsider: None,
        metadata: None,
        artwork: None,
        embedding_attempts: Default::default(),
        embedding_claim_attempts: Default::default(),
        metadata_import_attempts: Default::default(),
        discovery_recording_attempts: Default::default(),
        discovery_artwork_attempts: Default::default(),
        local_identity: Default::default(),
    };
    let result = super::super::resolve(
        &catalog,
        DiscoveryQuery {
            q: Some("Fixture Artist".into()),
            scope: Scope::Artist,
            id: None,
            offset: 0,
        },
    )
    .await
    .unwrap();
    let root = result
        .canonical_artists
        .get("10")
        .expect("barcode and recording details confirm the artist");
    assert_eq!(result.canonical_artists.get("mc-b-20"), Some(root));
    assert_eq!(result.artists.len(), 1);
    assert_eq!(details.load(Ordering::SeqCst), 4);
    let mut db = catalog.database.acquire().await.unwrap();
    assert_eq!(
        &crate::catalog::artist_identity::get(&mut db, root)
            .await
            .unwrap()
            .id,
        root
    );
    task.abort();
}

#[test]
fn exact_short_name_gets_the_budget_before_fuzzy_name_groups() {
    let mut candidates = vec![];
    for (i, name) in ["Example Fuzzy One", "Example Fuzzy Two", "EX"]
        .into_iter()
        .enumerate()
    {
        for id in [format!("10{i}"), format!("mc-b-20{i}")] {
            candidates.push(DiscoveryArtist {
                id,
                name: name.into(),
                artwork: None,
                release_count: None,
            });
        }
    }
    let plan = planned_cohorts(
        &candidates,
        &[SourceId::Deezer, SourceId::Monochrome],
        Some(" ex "),
        &Aliases::new(),
    );
    assert_eq!(plan.len(), 1);
    assert_eq!(plan[0].key, "ex");
    assert_eq!(plan[0].profiles.len(), 2);
}

mod aliases;

#[test]
fn picks_the_dated_ep_over_its_namesake_single_without_resolving_same_day_ties() {
    let album = |id: &str, date: &str, kind: &str| DiscoveryAlbum {
        id: id.into(),
        title: "Shared release name".into(),
        artist: None,
        artwork: None,
        release_date: Some(date.into()),
        release_type: Some(kind.into()),
    };
    let left = [
        album("a-single", "2025-07-02", "single"),
        album("a-ep", "2025-09-10", "ep"),
    ];
    let right = [
        album("b-single", "2025-07-02", "single"),
        album("b-ep", "2025-09-10", "ep"),
    ];
    assert_eq!(candidates(&left, &right, 6), [("a-ep", "b-ep")]);
    let right = [right[1].clone(), album("b-rival", "2025-09-10", "ep")];
    assert!(candidates(&left, &right, 6).is_empty());
}

#[test]
fn candidate_only_folding_preserves_distinct_non_latin_marks() {
    assert_eq!(candidate_key("Sān‑Z"), candidate_key("san-z"));
    assert_ne!(candidate_key("が"), candidate_key("か"));
    assert_ne!(candidate_key("Hoyo"), candidate_key("Hoyo-Mix"));
}

mod sparse_profiles;

mod bilingual_sources;

mod candidate_budget;
