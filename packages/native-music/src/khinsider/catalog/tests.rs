use super::*;
use crate::khinsider::{album_page, search_page};

#[test]
fn preserves_titles_platforms_and_release_variants() {
    let query = search_page("Soundtrack & 編曲").unwrap();
    let html = r#"<table class="albumList"><tr><th>Album</th></tr>
    <tr><td><img src="https://art.vgmsite.com/soundtracks/a/cover.png"></td>
    <td><a href="/game-soundtracks/album/console-2016">Song &amp; 编曲</a></td>
    <td>Console</td><td>Arrangement</td><td>2016</td></tr>
    <tr><td></td><td><a href="/game-soundtracks/album/console-2024">Song &amp; 编曲</a></td>
    <td>Console</td><td>Remaster</td><td>2024</td></tr></table>"#;
    let result = parse_search(html, &query).unwrap();
    assert_eq!(result.len(), 2);
    assert_eq!(result[0].title, "Song & 编曲");
    assert_ne!(result[0].slug, result[1].slug);
    assert_eq!(result[0].platform.as_deref(), Some("Console"));
    assert_eq!(result[0].version.as_deref(), Some("Arrangement"));
    assert_eq!(result[1].year, Some(2024));
    assert!(result[0].artwork.is_some());
    assert_eq!(
        parse_search("<html>Challenge</html>", &query),
        Err(ParseError::UnexpectedMarkup)
    );
}

#[test]
fn exact_track_pages_do_not_guess_artist_or_cross_release_boundaries() {
    let html = r#"<div id="pageContent"><h2>Test score</h2><p>Year: 2024
    Platforms: Console Album type: Arrangement Published by: Label</p>
    <table id="songlist"><tr id="songlist_header"><th>CD</th><th>#</th><th>Song Name</th></tr>
    <tr><td>2</td><td>3</td><td class="songName">
    <a href="/game-soundtracks/album/score/A%20B.mp3">Same title</a></td><td>2:09</td></tr>
    <tr><td>2</td><td>4</td><td><a href="/game-soundtracks/album/another/version.mp3">Wrong</a></td></tr>
    </table></div>"#;
    let album = parse_album(html, &album_page("score").unwrap()).unwrap();
    assert_eq!(album.summary.year, Some(2024));
    assert_eq!(album.tracks.len(), 1);
    let song = &album.tracks[0];
    assert_eq!(song.disc, Some(2));
    assert_eq!(song.position, Some(3));
    assert_eq!(song.duration_ms, Some(129_000));
    assert_eq!(song.artist, None);
    assert_eq!(song.page.key(), "score/A%20B.mp3");
}

#[test]
fn media_offers_are_limited_to_checked_raster_or_audio_namespaces() {
    let song = SongPage::from_key("score/track.mp3").unwrap();
    assert!(SongPage::from_key("score/01.%2520Once%2520Upon%2520a%2520Time.mp3").is_some());
    assert!(SongPage::from_key("score/%252fescape.mp3").is_none());
    let html = r#"<div id="pageContent">
    <a href="/game-soundtracks/album/score">Score</a>
    <audio src="https://cdn.vgmsite.com/soundtracks/score/track.mp3"></audio>
    <a href="https://nu.vgmtreasurechest.com/soundtracks/score/track.flac">FLAC</a>
    <a href="https://cdn.vgmsite.com.evil.example/soundtracks/score/track.mp3">External</a>
    <a href="https://cdn.vgmsite.com/soundtracks/score/%2ftrack.mp3">Escaped route</a>
    <a href="https://cdn.vgmsite.com/soundtracks/score/other.mp3">Other song</a>
    <a href="https://cdn.vgmsite.com/soundtracks/score/track.zip">Archive</a></div>"#;
    let tracks = parse_offers(html, &song).unwrap();
    assert_eq!(tracks.len(), 2);
    assert_eq!(tracks[0].format, Format::Flac);
    assert_eq!(tracks[1].format, Format::Mp3);
    assert!(parse_offers(&html.replace("/album/score", "/album/other"), &song).is_err());
    for key in [
        "score/../track.mp3",
        "score/a%2fb.mp3",
        "score/track.mp3?url=other",
        "score/%25ab.mp3",
    ] {
        assert!(SongPage::from_key(key).is_none());
    }
}
