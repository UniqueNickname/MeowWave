//! Public Spotify playlist snapshots. Never request or retain audio or credentials.
use std::time::Duration;

use reqwest::{redirect::Policy, Client, Url};
use serde::Serialize;
use serde_json::Value;
use tauri::State;

use super::{AuthClient, AuthError, Status};

const MAX_BYTES: usize = 8 * 1024 * 1024;
const MAX_TRACKS: usize = 1000;

#[derive(Debug, Serialize)]
pub(crate) struct SpotifySnapshot {
    id: String,
    title: String,
    tracks: Vec<SpotifyTrack>,
    omitted: usize,
}

#[derive(Debug, Serialize)]
struct SpotifyTrack {
    provider_ref: String,
    title: String,
    artists: Vec<String>,
    duration_ms: Option<u64>,
    album: Option<String>,
}

fn valid_id(id: &str) -> bool {
    id.len() == 22 && id.bytes().all(|byte| byte.is_ascii_alphanumeric())
}

fn playlist_id(input: &str) -> Option<String> {
    if input.len() > 4096 {
        return None;
    }
    let url = Url::parse(input.trim()).ok()?;
    if url.scheme() != "https"
        || url.host_str() != Some("open.spotify.com")
        || url.port().is_some()
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return None;
    }
    let segments: Vec<_> = url.path_segments()?.collect();
    let id = match segments.as_slice() {
        ["playlist", id] | ["embed", "playlist", id] => *id,
        [locale, "playlist", id]
            if locale.starts_with("intl-")
                && locale[5..]
                    .bytes()
                    .all(|byte| byte.is_ascii_alphabetic() || byte == b'-') =>
        {
            *id
        }
        _ => return None,
    };
    valid_id(id).then(|| id.to_owned())
}

fn label(value: &Value, max: usize) -> Option<String> {
    let value = value.as_str()?.trim();
    (!value.is_empty() && value.chars().count() <= max && !value.chars().any(char::is_control))
        .then(|| value.to_owned())
}

fn track(value: &Value) -> Option<SpotifyTrack> {
    let uri = value["uri"].as_str()?;
    if !valid_id(uri.strip_prefix("spotify:track:")?) {
        return None;
    }
    let artists: Vec<String> = if let Some(artists) = value["artists"].as_array() {
        artists
            .iter()
            .map(|artist| label(artist.get("name").unwrap_or(artist), 128))
            .collect::<Option<_>>()?
    } else {
        value["subtitle"]
            .as_str()?
            .split(", ")
            .map(|name| label(&Value::String(name.to_owned()), 128))
            .collect::<Option<_>>()?
    };
    if artists.is_empty() || artists.len() > 20 {
        return None;
    }
    Some(SpotifyTrack {
        provider_ref: uri.to_owned(),
        title: label(&value["title"], 300)?,
        artists,
        duration_ms: value["duration"]
            .as_u64()
            .filter(|duration| (1..=86_400_000).contains(duration)),
        album: label(&value["album"]["name"], 300),
    })
}

fn embedded_data(html: &str) -> Option<Value> {
    for script in html.split("<script").skip(1) {
        let Some((tag, body)) = script.split_once('>') else {
            continue;
        };
        if tag
            .split_ascii_whitespace()
            .any(|attr| matches!(attr, "id=\"__NEXT_DATA__\"" | "id='__NEXT_DATA__'"))
        {
            return serde_json::from_str(body.split_once("</script>")?.0).ok();
        }
    }
    None
}

fn snapshot(html: &str, id: &str) -> Result<SpotifySnapshot, AuthError> {
    let data = embedded_data(html).ok_or(AuthError::UnexpectedResponse)?;
    let entity = &data["props"]["pageProps"]["state"]["data"]["entity"];
    let expected_uri = format!("spotify:playlist:{id}");
    if entity["type"].as_str() != Some("playlist")
        || entity["uri"].as_str() != Some(expected_uri.as_str())
    {
        return Err(AuthError::UnexpectedResponse);
    }
    let title = label(&entity["name"], 200)
        .or_else(|| label(&entity["title"], 200))
        .ok_or(AuthError::UnexpectedResponse)?;
    let rows = entity["trackList"]
        .as_array()
        .ok_or(AuthError::UnexpectedResponse)?;
    if rows.len() > MAX_TRACKS {
        return Err(AuthError::SnapshotTooLarge);
    }
    let tracks: Vec<_> = rows.iter().filter_map(track).collect();
    if tracks.is_empty() {
        return Err(AuthError::UnexpectedResponse);
    }
    Ok(SpotifySnapshot {
        id: id.to_owned(),
        title,
        omitted: rows.len() - tracks.len(),
        tracks,
    })
}

#[tauri::command]
pub(crate) async fn spotify_playlist(
    state: State<'_, AuthClient>,
    url: String,
) -> Result<SpotifySnapshot, AuthError> {
    let id = playlist_id(&url).ok_or(AuthError::ValidationFailed)?;
    {
        let current = state.session.lock().await;
        current
            .as_ref()
            .filter(|session| {
                matches!(session.user.status, Status::Active) && !session.access.is_empty()
            })
            .ok_or(AuthError::AuthSessionExpired)?;
    }
    // Construct the destination from the validated ID, not user-provided URL parameters.
    let mut response = Client::builder()
        .redirect(Policy::none())
        .timeout(Duration::from_secs(20))
        .build()
        .map_err(|_| AuthError::ServiceUnavailable)?
        .get(format!("https://open.spotify.com/embed/playlist/{id}"))
        .send()
        .await
        .map_err(|_| AuthError::ServerUnreachable)?;
    if !response.status().is_success() {
        return Err(AuthError::ServiceUnavailable);
    }
    if response
        .content_length()
        .is_some_and(|size| size > MAX_BYTES as u64)
    {
        return Err(AuthError::SnapshotTooLarge);
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|_| AuthError::ServerUnreachable)?
    {
        if chunk.len() > MAX_BYTES - bytes.len() {
            return Err(AuthError::SnapshotTooLarge);
        }
        bytes.extend_from_slice(&chunk);
    }
    let html = std::str::from_utf8(&bytes).map_err(|_| AuthError::UnexpectedResponse)?;
    snapshot(html, &id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const ID: &str = "37i9dQZEVXcW4CJTImHADC";
    const TRACK: &str = "spotify:track:0123456789ABCDEFGHIJKL";

    fn html(entity: Value) -> String {
        let data = json!({"props":{"pageProps":{"state":{"data":{"entity":entity}}}}});
        format!(r#"<script id="__NEXT_DATA__" type="application/json">{data}</script>"#)
    }

    #[test]
    fn only_spotify_playlist_links_are_accepted() {
        for path in ["playlist", "embed/playlist", "intl-ja/playlist"] {
            assert_eq!(
                playlist_id(&format!("https://open.spotify.com/{path}/{ID}?si=share#x")),
                Some(ID.to_owned())
            );
        }
        for url in [
            format!("https://open.spotify.com.evil.test/playlist/{ID}"),
            format!("https://open.spotify.com@evil.test/playlist/{ID}"),
            format!("https://user@open.spotify.com/playlist/{ID}"),
            format!("http://open.spotify.com/playlist/{ID}"),
            format!("https://open.spotify.com:444/playlist/{ID}"),
            format!("https://open.spotify.com/track/{ID}"),
            "https://open.spotify.com/playlist/short".to_owned(),
        ] {
            assert_eq!(playlist_id(&url), None);
        }
    }

    #[test]
    fn reads_ordered_metadata_and_omits_non_tracks() {
        let page = html(json!({
            "type":"playlist", "name":"Discover Weekly", "uri":format!("spotify:playlist:{ID}"),
            "trackList":[
                {"uri":TRACK,"title":"街の記憶","subtitle":"A, B","duration":123000,"audioPreview":{"url":"ignored"}},
                {"uri":"spotify:episode:0123456789ABCDEFGHIJKL","title":"Podcast"},
                {"uri":TRACK,"title":"Second","artists":[{"name":"C, D"}],"album":{"name":"Album"}}
            ]
        }));
        let result = snapshot(&page, ID).unwrap();
        assert_eq!(result.title, "Discover Weekly");
        assert_eq!(result.omitted, 1);
        assert_eq!(result.tracks[0].title, "街の記憶");
        assert_eq!(result.tracks[0].artists, ["A", "B"]);
        assert_eq!(result.tracks[0].duration_ms, Some(123000));
        assert_eq!(result.tracks[1].artists, ["C, D"]);
        assert_eq!(result.tracks[1].album.as_deref(), Some("Album"));
        assert!(!serde_json::to_string(&result)
            .unwrap()
            .contains("audioPreview"));
    }

    #[test]
    fn rejects_missing_or_mismatched_playlist_data() {
        assert!(snapshot("<html>login required</html>", ID).is_err());
        assert!(snapshot(&html(json!({"type":"playlist","uri":"other"})), ID).is_err());
    }

    #[test]
    fn rejects_oversized_snapshot() {
        let page = html(json!({
            "type":"playlist","uri":format!("spotify:playlist:{ID}"),"name":"Large",
            "trackList":vec![json!({"uri":TRACK,"title":"Song","subtitle":"Artist"}); MAX_TRACKS + 1]
        }));
        assert_eq!(
            snapshot(&page, ID).unwrap_err(),
            AuthError::SnapshotTooLarge
        );
    }
}
