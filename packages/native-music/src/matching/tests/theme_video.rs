use super::*;

#[test]
fn official_anime_theme_video_matches_without_dropping_version_evidence() {
    let title =
        "Creepy Nuts - Mirage (Official Music Video) [OP Theme to Call of the Night Season 2]";
    assert!(matches_track(
        "Creepy Nuts",
        "Mirage",
        140_000,
        &video(title, "Creepy Nuts", 141_000)
    ));
    for title in [
        "Creepy Nuts - Mirage (Cover) (Official Music Video) [OP Theme to Call of the Night Season 2]",
        "Creepy Nuts - Mirage (Official Music Video) [OP Theme to Call of the Night Season 2 TV Size]",
        "Other - Mirage (Official Music Video) [OP Theme to Call of the Night Season 2]",
        "Creepy Nuts - Mirage [OP Theme to Call of the Night Season 2]",
    ] {
        assert!(!matches_track(
            "Creepy Nuts",
            "Mirage",
            140_000,
            &video(title, "Creepy Nuts", 141_000)
        ));
    }
    assert!(!matches_track(
        "Creepy Nuts",
        "Mirage",
        140_000,
        &video(title, "Creepy Nuts", 150_000)
    ));
}
