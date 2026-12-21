//! Public Bandcamp raster thumbnails. Only the dedicated image host is admissible.
use reqwest::Url;

pub fn cover_url(raw: &str) -> Option<Url> {
    if raw.len() > 256
        || raw
            .bytes()
            .any(|b| b.is_ascii_whitespace() || b.is_ascii_control())
    {
        return None;
    }
    let mut url = Url::parse(raw).ok()?;
    if url.scheme() != "https"
        || url.host_str() != Some("f4.bcbits.com")
        || url.port().is_some()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return None;
    }
    let (image, variant) = url.path().strip_prefix("/img/")?.split_once('_')?;
    let number = image.strip_prefix('a').unwrap_or(image);
    let (size, suffix) = variant.split_once('.')?;
    if !(1..=20).contains(&number.len())
        || !number.bytes().all(|b| b.is_ascii_digit())
        || number.parse::<u64>().ok()? == 0
        || !(1..=3).contains(&size.len())
        || !size.bytes().all(|b| b.is_ascii_digit())
        || !matches!(suffix, "jpg" | "jpeg" | "png" | "webp")
    {
        return None;
    }
    url.set_path(&format!("/img/{image}_9.jpg"));
    Some(url)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_public_raster_variants_without_admitting_other_routes() {
        for input in ["a3390257927_5.jpg", "0025187517_23.jpg", "1911559443_3.png"] {
            let original = format!("https://f4.bcbits.com/img/{input}");
            let expected = format!(
                "https://f4.bcbits.com/img/{}_9.jpg",
                input.split_once('_').unwrap().0
            );
            assert_eq!(cover_url(&original).unwrap().as_str(), expected);
        }
        for invalid in [
            "http://f4.bcbits.com/img/a123_9.jpg",
            "https://f4.bcbits.com.evil.example/img/a123_9.jpg",
            "https://t4.bcbits.com/img/a123_9.jpg",
            "https://user@f4.bcbits.com/img/a123_9.jpg",
            "https://f4.bcbits.com:8443/img/a123_9.jpg",
            "https://f4.bcbits.com/img/a123_9.jpg?url=https://localhost",
            "https://f4.bcbits.com/img/a123_9.jpg#x",
            "https://f4.bcbits.com/img/1/2_9.jpg",
            "https://f4.bcbits.com/img/a123_9.svg",
        ] {
            assert!(cover_url(invalid).is_none(), "{invalid}");
        }
    }
}
