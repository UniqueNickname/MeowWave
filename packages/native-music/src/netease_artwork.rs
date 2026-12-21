//! Only public raster paths from the NetEase image CDN are eligible for fetches.
use reqwest::Url;

pub fn cover_url(value: &str) -> Option<Url> {
    if value.len() > 1024 || value.bytes().any(|byte| byte.is_ascii_control()) {
        return None;
    }
    let mut url = Url::parse(value).ok()?;
    let shard = url
        .host_str()?
        .strip_suffix(".music.126.net")?
        .strip_prefix('p')?;
    if !matches!(url.scheme(), "http" | "https")
        || !(1..=2).contains(&shard.len())
        || !shard.bytes().all(|byte| byte.is_ascii_digit())
        || url.port().is_some()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return None;
    }
    let (token, file) = url.path().strip_prefix('/')?.split_once('/')?;
    let (id, extension) = file.split_once('.')?;
    if token.is_empty()
        || !token
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"-_=".contains(&byte))
        || id.is_empty()
        || !id.bytes().all(|byte| byte.is_ascii_digit())
        || !matches!(extension, "jpg" | "jpeg" | "png" | "webp")
    {
        return None;
    }
    url.set_scheme("https").ok()?;
    Some(url)
}

/// Request the existing CDN's bounded thumbnail rendition. Persist only the
/// validated, query-free identity and never accept query parameters from users.
pub fn thumbnail_url(mut url: Url) -> Url {
    url.set_query(Some("param=256y256"));
    url
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_allows_raster_paths_and_upgrades_net_ease_http_links() {
        let url = cover_url("http://p2.music.126.net/abc-X==/123.jpg").unwrap();
        assert_eq!(url.scheme(), "https");
        assert_eq!(thumbnail_url(url).query(), Some("param=256y256"));
        for malformed in [
            "https://p2.music.126.net.evil.test/abc/123.jpg",
            "https://m2.music.126.net/abc/123.jpg",
            "https://p2.music.126.net:4430/abc/123.jpg",
            "https://name@p2.music.126.net/abc/123.jpg",
            "https://p2.music.126.net/abc/123.svg",
            "https://p2.music.126.net/abc/123.jpg?next=http://localhost",
            "https://p2.music.126.net/abc/dir/123.jpg",
        ] {
            assert!(cover_url(malformed).is_none(), "{malformed}");
        }
    }
}
