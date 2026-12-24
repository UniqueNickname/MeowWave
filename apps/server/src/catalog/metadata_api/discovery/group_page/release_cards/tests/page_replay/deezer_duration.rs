use axum::http::StatusCode;
use std::sync::{
    atomic::{AtomicU8, Ordering},
    Arc,
};

use super::*;

const ALBUM: &str = "288645872";
const DEEZER_ARTIST: &str = "121146382";

// Metadata-only replay of the live, normalized album roster; the original
// storefront payloads, images and audio URLs are deliberately not stored.
const TITLES: [&str; 14] = [
    "Readymade",
    "Odo",
    "Domestic De Violence",
    "Freedom",
    "Fireworks",
    "Aitakute",
    "Lucky Bruto",
    "Gira Gira",
    "Ashura-chan",
    "KokoroToIuNaNoFukakai",
    "Usseewa",
    "Motherland",
    "Kagakushu",
    "Yoru No Pierrot",
];
const DEEZER_SECONDS: [u16; 14] = [
    244, 208, 158, 186, 212, 294, 209, 276, 196, 269, 204, 260, 215, 200,
];
const MONO_MS: [u64; 14] = [
    243186, 210346, 158480, 186106, 212373, 295146, 209613, 276080, 195080, 269893, 206893, 260066,
    215853, 200733,
];

fn deezer_track(index: u16) -> Value {
    json!({
        "id": if index == 11 { 1626100712_u64 } else { 1626100000 + u64::from(index) },
        "title": TITLES[usize::from(index)-1],
        "artist":{"id":121146382,"name":"Ado"},
        "duration": DEEZER_SECONDS[usize::from(index)-1]
    })
}

fn mono_album() -> Value {
    let artist = json!({"artistId":"153555933190950912","name":"Ado","displayName":"Ado"});
    let tracks: Vec<_> = (1..=14_u16)
        .map(|index| {
            json!({
                "trackId": (282168326804000000_u64+u64::from(index)).to_string(),
                "title": deezer_track(index)["title"],
                "releaseId":"282168064454320128",
                "duration": MONO_MS[usize::from(index)-1],
                "discNumber":1,"trackNumber":index,"artists":[artist],
                "isrc": if index == 11 { Some("JPPO02002791") } else { None }
            })
        })
        .collect();
    json!({"title":"Kyougen","releaseId":"282168064454320128","releaseDate":"2022-01-26T00:00:00.000Z",
        "releaseType":"ALBUM","trackCount":14,"discCount":1,"artists":[artist],"tracks":tracks})
}

#[tokio::test]
async fn manual_preview_hydrates_only_the_exact_deezer_duration_outlier_and_stores_a_safe_edge() {
    let (folder, mut catalog, root, unused_provider) = fixture().await;
    unused_provider.abort();
    let mut tx = catalog.database.begin().await.unwrap();
    let keys =
        crate::catalog::artist_identity_groups::manual::snapshot(&mut tx, &root, DEEZER_ARTIST)
            .await
            .unwrap();
    crate::catalog::artist_identity_groups::manual::confirm(
        &mut tx,
        &root,
        &keys,
        artist(DEEZER_ARTIST),
        2,
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();
    let valid = Arc::new(AtomicU8::new(0));
    let flag = valid.clone();
    let album_mode = valid.clone();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let provider = Router::new()
        .route(
            "/album/288645872",
            get(move || {
                let count = if album_mode.load(Ordering::SeqCst) == 3 {
                    15
                } else {
                    14
                };
                async move {
                    Json(
                        json!({"id":288645872,"title":"Kyougen","record_type":"album",
                        "release_date":"2022-01-26","nb_tracks":count,"upc":"602445359967",
                        "artist":{"id":121146382,"name":"Ado"},
                        "tracks":{"data":(1..=14).map(deezer_track).collect::<Vec<_>>()}}),
                    )
                }
            }),
        )
        .route(
            "/track/1626100712",
            get(move || {
                let valid = flag.load(Ordering::SeqCst);
                async move {
                    let mut row = deezer_track(11);
                    row["album"] = json!({"id":288645872,"title":"Kyougen"});
                    row["isrc"] = if valid > 0 {
                        "JPPO02002791"
                    } else {
                        "JPPO02009999"
                    }
                    .into();
                    if valid == 1 {
                        row["artist"]["id"] = 98387334.into();
                    }
                    Json(row)
                }
            }),
        )
        .route(
            "/releases/282168064454320128",
            get(|| async { Json(mono_album()) }),
        );
    let serving = tokio::spawn(async move { axum::serve(listener, provider).await.unwrap() });
    catalog.discovery = Some(crate::metadata::deezer::Deezer::for_local_test(addr));
    catalog.monochrome = Some(crate::metadata::monochrome::Monochrome::for_local_test(
        catalog.database.clone(),
        addr,
    ));
    let db = catalog.database.clone();
    let password = "local synthetic edition proof passphrase";
    crate::auth::bootstrap_admin(&db, "Owner", password)
        .await
        .unwrap();
    let auth = crate::auth::auth_router(db.clone(), &folder.path().join("key"))
        .await
        .unwrap();
    let auth = crate::desktop_fixture::with_operator(auth, db.clone());
    let (status,login) = request(&auth,"/v1/auth/login",None,json!({
        "username":"Owner","password":password,"device":{"id":Uuid::new_v4(),"name":"Track code fixture","platform":"windows"}
    }),None).await;
    assert_eq!(status, StatusCode::OK);
    let token = login["access_token"].as_str().unwrap();
    let app = crate::catalog::metadata_api::recording_routes().with_state(Arc::new(catalog));
    let route = format!("/v1/admin/artist-release-equivalences/{root}");
    let preview_route = format!("{route}/preview");
    let payload = json!({"release_ids":[MONO_ID,ALBUM]});
    let rejected_confirm = |preview: &Value| {
        json!({
            "release_ids":[MONO_ID,ALBUM],"retained_title_release_id":ALBUM,
            "expected_revision":preview["revision"],"preview_fingerprint":preview["preview_fingerprint"],
        })
    };
    let (status, different_code) =
        request(&app, &preview_route, Some(token), payload.clone(), None).await;
    assert_eq!(status, StatusCode::OK, "{different_code}");
    assert_eq!(different_code["merge_blocker"]["kind"], "edition");
    assert_eq!(
        different_code["merge_blocker"]["duration_differences"],
        json!([{"disc":1,"position":11,"title":"Usseewa","durations_ms":[204000,206893]}])
    );
    assert_eq!(different_code["options"][0]["release_id"], ALBUM);
    assert_eq!(different_code["options"][1]["release_id"], MONO_ID);
    assert_eq!(
        request(
            &app,
            &route,
            Some(token),
            rejected_confirm(&different_code),
            Some(Uuid::new_v4())
        )
        .await
        .0,
        StatusCode::CONFLICT
    );
    valid.store(1, Ordering::SeqCst);
    let (status, missing_proof) =
        request(&app, &preview_route, Some(token), payload.clone(), None).await;
    assert_eq!(status, StatusCode::OK, "{missing_proof}");
    assert_eq!(
        missing_proof["merge_blocker"],
        json!({
            "kind":"duration", "duration_differences":[
                {"disc":1,"position":11,"title":"Usseewa","durations_ms":[204000,206893]},
            ]
        })
    );
    valid.store(3, Ordering::SeqCst);
    assert_eq!(
        request(&app, &preview_route, Some(token), payload.clone(), None)
            .await
            .0,
        StatusCode::SERVICE_UNAVAILABLE
    );

    valid.store(2, Ordering::SeqCst);
    let (status, preview) = request(&app, &preview_route, Some(token), payload, None).await;
    assert_eq!(status, StatusCode::OK, "{preview}");
    assert!(!preview.as_object().unwrap().contains_key("merge_blocker"));
    // A blocked preview cannot be replayed as a valid confirmation even if
    // the exact provider evidence later becomes available.
    assert_eq!(
        request(
            &app,
            &route,
            Some(token),
            rejected_confirm(&missing_proof),
            Some(Uuid::new_v4())
        )
        .await
        .0,
        StatusCode::CONFLICT
    );
    let (status, confirmed) = request(
        &app,
        &route,
        Some(token),
        rejected_confirm(&preview),
        Some(Uuid::new_v4()),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{confirmed}");
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM artist_release_decisions")
            .fetch_one(&db)
            .await
            .unwrap(),
        1
    );
    serving.abort();
}
