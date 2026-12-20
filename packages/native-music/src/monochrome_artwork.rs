//! Raster image paths openly exposed by the Monochrome catalogue.
use reqwest::Url;

pub const HOST: &str = "apiv2.monochrome.st";

pub fn cover_url(raw: &str) -> Option<Url> {
    if raw.len() > 512
        || raw
            .bytes()
            .any(|b| b.is_ascii_whitespace() || b.is_ascii_control())
    {
        return None;
    }
    let url = Url::parse(raw).ok()?;
    if url.scheme() != "https"
        || url.host_str() != Some(HOST)
        || url.port().is_some()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return None;
    }
    let path = url.path();
    let rest = path
        .strip_prefix("/default/proxy/mi/")
        .or_else(|| path.strip_prefix("/default/proxy/c/media/"))?;
    let (image, ext) = rest.rsplit_once('.')?;
    let (id, variant) = image.split_once('-')?;
    if !(1..=20).contains(&id.len())
        || !id.bytes().all(|b| b.is_ascii_digit())
        || !(1..=16).contains(&variant.len())
        || !variant.bytes().all(|b| b.is_ascii_alphanumeric())
        || !matches!(ext, "jpg" | "jpeg" | "png" | "webp")
    {
        return None;
    }
    Some(url)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn admits_only_public_image_routes_and_not_audio_or_arbitrary_proxies() {
        for url in [
            "https://apiv2.monochrome.st/default/proxy/mi/42-1A01.jpg",
            "https://apiv2.monochrome.st/default/proxy/c/media/55-5A04.jpg",
        ] {
            assert!(cover_url(url).is_some());
        }
        for url in [
            "https://apiv2.monochrome.st/default/track/42",
            "https://apiv2.monochrome.st/default/proxy/https://localhost/42.jpg",
            "https://apiv2.monochrome.st.evil.example/default/proxy/mi/42-1A01.jpg",
            "https://apiv2.monochrome.st/default/proxy/mi/42-1A01.svg",
            "https://apiv2.monochrome.st/default/proxy/mi/42-1A01.jpg?next=https://localhost",
        ] {
            assert!(cover_url(url).is_none(), "{url}");
        }
    }
}
