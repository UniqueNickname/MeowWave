use super::*;
use axum::{extract::Path, routing::get, Json, Router};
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
        "record_type":"single","nb_tracks":1,"tracks":data.unwrap_or_default()})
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
            Json(json!({"artists":[mono_artist(20,"aikko"),mono_artist(88,"aiko")]}))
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
        .route("/album/{id}", get({
            let counter = Arc::clone(&counter);
            move |Path(id): Path<u64>| {
                let counter = Arc::clone(&counter);
                async move {
                    counter.fetch_add(1, Ordering::SeqCst);
                    let title = track_title(id);
                    Json(deezer_release(id,title,Some(json!({
                        "data":[{"id":id*10,"artist":deezer_artist(10,"Aikko"),"title":title,"duration":180}]
                    }))))
                }
            }
        }))
        .route("/releases/{id}", get(move |Path(id): Path<u64>| {
            let counter = Arc::clone(&counter);
            async move {
                counter.fetch_add(1, Ordering::SeqCst);
                let title = track_title(id);
                let mut item = mono_release(id,title);
                item["tracks"] = json!([{
                    "trackId":(id*10).to_string(),"title":title,"artists":[mono_artist(20,"aikko")],
                    "discNumber":1,"trackNumber":1,"duration":180_300
                }]);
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
    assert_eq!(first.canonical_artists.get("mc-b-20"), Some(&canonical));
    assert_eq!(first.artists.len(), 3);
    let after = proofs.load(Ordering::SeqCst);
    assert_eq!(after, 4);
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
fn ken_case_variants_are_candidates_but_conflicting_provider_ids_refuse_inference() {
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
    assert_eq!(pairs(&valid).len(), 1);
    let conflicting = [
        valid[0].clone(),
        valid[1].clone(),
        artist("44", "Ken Ashcorp"),
    ];
    assert!(pairs(&conflicting).is_empty());
}
