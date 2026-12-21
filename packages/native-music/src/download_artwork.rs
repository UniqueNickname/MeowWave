//! Narrow wire policy for artwork in a registered download observation.
use reqwest::Url;

pub fn admissible(raw: &str) -> bool {
    raw.len() <= 1024
        && Url::parse(raw).is_ok_and(|url| {
            url.scheme() == "https"
                && url.host_str() == Some("cdn-images.dzcdn.net")
                && url.port_or_known_default() == Some(443)
                && url.username().is_empty()
                && url.password().is_none()
                && url.path().starts_with("/images/")
                && url.query().is_none()
                && url.fragment().is_none()
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn download_observation_keeps_only_existing_artwork_admission() {
        assert!(admissible(
            "https://cdn-images.dzcdn.net/images/cover/a/250x250.jpg"
        ));
        for rejected in [
            "https://p1.music.126.net/a/123.jpg",
            "https://apiv2.monochrome.st/default/proxy/c/media/a.jpg",
            "http://cdn-images.dzcdn.net/images/a.jpg",
            "https://cdn-images.dzcdn.net.evil.invalid/images/a.jpg",
            "https://cdn-images.dzcdn.net:8443/images/a.jpg",
            "https://u:p@cdn-images.dzcdn.net/images/a.jpg",
            "https://cdn-images.dzcdn.net/api/a",
            "https://cdn-images.dzcdn.net/images/a.jpg?x=1",
            "https://cdn-images.dzcdn.net/images/a.jpg#x",
        ] {
            assert!(!admissible(rejected), "{rejected}");
        }
    }
}
