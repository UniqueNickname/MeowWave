use super::*;

fn profile() -> DiscoveryArtist {
    DiscoveryArtist {
        id: Entity::Artist.monochrome(100),
        name: "Fixture Ensemble".into(),
        artwork: None,
        release_count: None,
    }
}

fn compact() -> Value {
    let artist = serde_json::json!({"artistId":"100","name":"Fixture Ensemble"});
    let tracks: Vec<_> = [
        ("301", 1, "One"),
        ("302", 1, "Two"),
        ("303", 2, "Three"),
        ("304", 2, "Four"),
    ]
    .into_iter()
    .map(|(id, disk, title)| {
        serde_json::json!({
            "trackId":id,"releaseId":"200","discNumber":disk,"trackNumber":1,
            "title":title,"duration":170_000,"artists":[artist]
        })
    })
    .collect();
    serde_json::json!({
        "releaseId":"200","title":"Fixture Set","trackCount":4,"discCount":2,
        "releaseDate":"2025-08-15","releaseType":"ALBUM","artists":[artist],"tracks":tracks
    })
}

#[test]
fn complete_placeholder_numbered_discs_keep_the_verified_array_order() {
    let result = edition(&compact(), &profile(), false, false, 100).unwrap();
    let titles: Vec<_> = result
        .tracks
        .iter()
        .map(|track| track.title.as_str())
        .collect();
    assert_eq!(titles, ["One", "Two", "Three", "Four"]);
    assert_eq!(result.tracks[3].position, (1, 4));
}

#[test]
fn ambiguous_malformed_positions_never_get_repaired_by_guessing() {
    let raw = compact();
    for changed in [
        {
            let mut x = raw.clone();
            x["trackCount"] = 5.into();
            x
        },
        {
            let mut x = raw.clone();
            x["discCount"] = 3.into();
            x
        },
        {
            let mut x = raw.clone();
            x["tracks"][2]["trackId"] = "301".into();
            x
        },
        {
            let mut x = raw.clone();
            x["tracks"][2]["releaseId"] = "201".into();
            x
        },
        {
            let mut x = raw.clone();
            x["tracks"][2].as_object_mut().unwrap().remove("releaseId");
            x
        },
        {
            let mut x = raw.clone();
            x["tracks"].as_array_mut().unwrap().swap(0, 2);
            x
        },
        {
            let mut x = raw.clone();
            x["tracks"][2]["trackNumber"] = 2.into();
            x
        },
    ] {
        assert!(edition(&changed, &profile(), false, false, 100).is_none());
    }
}
