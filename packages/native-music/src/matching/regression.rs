//! Regression fixtures from the supplied search traces.
use super::{matches_identity, matches_track};
use crate::{ExternalTrack, MusicProvider};

fn video(title: &str, channel: &str, duration: u64) -> ExternalTrack {
    ExternalTrack {
        provider: MusicProvider::Youtube,
        external_id: "abcdefghijk".into(),
        title: title.into(),
        channel: Some(channel.into()),
        artists: Vec::new(),
        duration_ms: Some(duration),
    }
}

#[test]
fn remix_in_title_first_artist_credit_is_never_an_original() {
    let mut track = video(
        "Recollect - Konomi Suzuki feat. Ashnikko  [Chronomesis Remix]",
        "Chronomesis",
        191_663,
    );
    track.provider = MusicProvider::Soundcloud;
    track.external_id = "2338262213".into();
    track.artists = vec!["Chronomesis".into()];
    assert!(!matches_identity("Konomi Suzuki", "Recollect", &track));
    assert!(!matches_track(
        "Konomi Suzuki",
        "Recollect",
        190_000,
        &track
    ));
}

#[test]
fn official_japanese_video_and_presentation_credits() {
    for (artist, title, raw, channel, expected, actual) in [
        ("YOASOBI", "祝福", "YOASOBI「祝福」Official Music Video (『機動戦士ガンダム 水星の魔女』オープニングテーマ)", "YOASOBI and Echoes", 196_000, 198_000),
        ("SennaRin", "KONTINUUM", "SennaRin「KONTINUUM」Music Video（アニメ『TO BE HERO X』エンディングテーマ）", "SennaRin official YouTube channel", 190_000, 191_000),
        ("Vaundy", "CHAINSAW BLOOD", "CHAINSAW BLOOD / Vaundy：MUSIC VIDEO", "Vaundy", 200_000, 228_000),
        ("LiSA", "QUEEN", "LiSA『QUEEN』MUSiC CLiP", "LiSA Official YouTube", 187_000, 194_000),
        ("Chanmina", "TEST ME", "ちゃんみな [CHANMINA] - TEST ME (Official Music Video)", "ちゃんみな [CHANMINA]", 171_000, 213_000),
        ("Kenshi Yonezu", "KICK BACK", "米津玄師 Kenshi Yonezu - KICKBACK (Official Music Video)", "Kenshi Yonezu (Music)", 193_000, 230_000),
        ("jo0ji", "I-BULL", "jo0ji「I-BULL」Music Video | TVアニメ最終クール『BLEACH 千年血戦篇-禍進譚-』 オープニングテーマ", "jo0ji", 242_000, 248_000),
        ("CVLTE", "realitYhurts.", "CVLTE - realitYhurts. (TVアニメ シャングリラ・フロンティア　Season 2 第2クールEDテーマ)", "C V L T E / カ る ト", 151_000, 152_000),
        ("LiSA", "QUEEN", "LiSA \"QUEEN\" × TV anime \"Shangri-La Frontier\" 2nd season 1st part Collaboration Movie", "LiSA Official YouTube", 187_000, 189_000),
        ("羊文学", "more than words", "羊文学 - more than words (Official Music Video) [TVアニメ『呪術廻戦』「渋谷事変」エンディングテーマ]", "Hitsujibungaku", 289_000, 299_000),
        ("Awich", "Frontiers", "Awich - Frontiers (Prod. Chaki Zulu) / Shangri-La Frontier シャングリラ・フロンティア OP", "Awich", 156_000, 156_000),
    ] {
        let candidate = video(raw, channel, actual);
        assert!(matches_identity(artist, title, &candidate), "{raw}");
        assert_eq!(matches_track(artist, title, expected, &candidate), expected.abs_diff(actual) <= 5_000, "{raw}");
    }
}

#[test]
fn bilingual_and_letter_spaced_channel_credits_do_not_allow_substrings() {
    assert!(matches_track(
        "CVLTE",
        "realitYhurts.",
        151_000,
        &video("realitYhurts.", "C V L T E / カ る ト", 152_000)
    ));
    assert!(!matches_track(
        "Artist",
        "Song",
        180_000,
        &video("Song", "Different Artist", 180_000)
    ));
}

#[test]
fn previous_successful_sources_remain_eligible() {
    for (artist, title, raw, channel, expected, actual) in [
        (
            "KANARIA",
            "Rendezvous",
            "Rendezvous - Kanaria",
            "CatLess",
            132_000,
            133_363,
        ),
        (
            "Aimer",
            "残響散歌",
            "残響散歌 - Aimer",
            "綾恵梨＊",
            184_893,
            185_309,
        ),
        (
            "Konomi Suzuki",
            "Recollect",
            "Recollect - Konomi Suzuki feat. Ashnikko Re:zero Season 4 FULL OP/OPENING",
            "willow",
            190_000,
            187_360,
        ),
    ] {
        let mut candidate = video(raw, channel, actual);
        candidate.provider = MusicProvider::Soundcloud;
        candidate.external_id = "123".into();
        assert!(matches_track(artist, title, expected, &candidate), "{raw}");
    }
    assert!(matches_track(
        "YOASOBI",
        "Watch me!",
        186_000,
        &video(
            "YOASOBI「Watch me!」Official Music Video",
            "YOASOBI",
            186_000
        )
    ));
    let candidate = video(
        "King Gnu - SPECIALZ",
        "King Gnu official YouTube channel",
        241_000,
    );
    assert!(matches_identity("King Gnu", "SPECIALZ", &candidate));
    assert!(!matches_track("King Gnu", "SPECIALZ", 233_000, &candidate));
}

#[test]
fn exact_identity_cannot_rank_missing_or_out_of_tolerance_duration() {
    let mut candidate = video("Track", "Artist - Topic", 180_000);
    candidate.artists = vec!["Artist".into()];
    assert!(matches_identity("Artist", "Track", &candidate));
    for duration in [None, Some(0), Some(174_999), Some(185_001)] {
        candidate.duration_ms = duration;
        assert!(!matches_track("Artist", "Track", 180_000, &candidate));
        assert_eq!(
            super::source_rank("Artist", "Track", 180_000, &candidate),
            0
        );
    }
    for duration in [175_000, 185_000] {
        candidate.duration_ms = Some(duration);
        assert!(matches_track("Artist", "Track", 180_000, &candidate));
        assert!(super::source_rank("Artist", "Track", 180_000, &candidate) > 0);
    }
}
