use super::*;
use serde_json::json;

fn edition(kind: &str, date: &str, durations: &[u64]) -> Release {
    Release {
        title: "Fixture release".into(),
        kind: kind.into(),
        date: Some(date.into()),
        standard_id: None,
        tracks: durations
            .iter()
            .enumerate()
            .map(|(i, duration)| Track {
                title: format!("Track {}", i + 1),
                position: (1, i as u16 + 1),
                duration_ms: *duration,
                credits: vec!["Fixture artist".into()],
                isrc: None,
            })
            .collect(),
    }
}

#[test]
fn actual_uta_date_type_and_duration_conflicts_are_not_labeled_duration_only() {
    // Public metadata fact replay: Monochrome 158559922421121024 and
    // Bandcamp 78863568. No storefront bodies, URLs or audio are required.
    let titles = [
        "New Genesis",
        "I’m invincible",
        "Backlight",
        "Fleeting Lullaby",
        "Tot Musica",
        "The World's Continuation",
        "Where the Wind Blows",
        "BINKUSUNO SAKE",
    ];
    let mut official = edition(
        "album",
        "2022-08-10",
        &[
            226813, 257079, 237666, 173373, 195226, 287986, 272466, 206053,
        ],
    );
    let mut storefront = edition(
        "unknown",
        "2022-10-08",
        &[
            226813, 257080, 237667, 193051, 195227, 287987, 272467, 206064,
        ],
    );
    official.title = "UTA'S SONGS ONE PIECE FILM RED".into();
    storefront.title = "Uta's Songs: One Piece Film Red".into();
    for (index, title) in titles.into_iter().enumerate() {
        official.tracks[index].title = title.into();
        storefront.tracks[index].title = title.into();
    }
    storefront.tracks[1].title = "I'm Invicible".into();
    storefront.tracks[5].title = "The World’s Continuation".into();
    assert_eq!(
        serde_json::to_value(MergeBlocker::compared_editions(&storefront, &official)).unwrap(),
        json!({"kind":"edition","duration_differences":[
            {"disc":1,"position":4,"title":"Fleeting Lullaby","durations_ms":[193051,173373]},
        ]})
    );
}

#[test]
fn reports_only_comparable_positions_in_option_order_and_bounds_display() {
    let left = edition("album", "2025-01-23", &[200_000; 26]);
    let mut right = edition("album", "2025-01-23", &[180_000; 26]);
    right.tracks[0].title = "Different recording".into();
    right.tracks[1].position = (1, 1);
    let value = serde_json::to_value(MergeBlocker::compared_editions(&left, &right)).unwrap();
    assert_eq!(value["kind"], "edition");
    let rows = value["duration_differences"].as_array().unwrap();
    assert_eq!(rows.len(), 20);
    assert_eq!(
        rows[0],
        json!({"disc":1,"position":3,"title":"Track 3","durations_ms":[200000,180000]})
    );

    let mut other = left.clone();
    other.tracks[1].duration_ms -= 4_000;
    assert_eq!(
        serde_json::to_value(MergeBlocker::compared_editions(&left, &other)).unwrap(),
        json!({"kind":"duration","duration_differences":[
            {"disc":1,"position":2,"title":"Track 2","durations_ms":[200000,196000]},
        ]})
    );
}
