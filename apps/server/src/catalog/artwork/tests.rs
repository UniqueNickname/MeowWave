use super::*;

#[test]
fn validates_image_and_computes_stable_digest() {
    let source = image::DynamicImage::new_rgb8(500, 500);
    let mut bytes = Cursor::new(Vec::new());
    source.write_to(&mut bytes, ImageFormat::Png).unwrap();
    let image = thumbnail(bytes.into_inner()).unwrap();
    assert_eq!(image::load_from_memory(&image.bytes).unwrap().width(), 256);
    assert!(thumbnail(b"<html>bad</html>".to_vec()).is_err());
    assert_eq!(image.digest, digest_hex(&image.bytes));
    let headers = HeaderMap::new();
    let result = response(Some(image), &headers);
    assert_eq!(result.status(), StatusCode::OK);
    let mut conditional = HeaderMap::new();
    conditional.insert(
        header::IF_NONE_MATCH,
        result.headers()[header::ETAG].clone(),
    );
    let mut bytes = Cursor::new(Vec::new());
    source.write_to(&mut bytes, ImageFormat::Png).unwrap();
    let image = thumbnail(bytes.into_inner()).unwrap();
    assert_eq!(
        response(Some(image), &conditional).status(),
        StatusCode::NOT_MODIFIED
    );
}

#[test]
fn rejects_untrusted_redirects() {
    assert!(trusted_redirect(
        &reqwest::Url::parse("https://ia123.us.archive.org/test").unwrap()
    ));
    for url in [
        "http://archive.org/a",
        "https://archive.org.evil.invalid/a",
        "https://127.0.0.1/a",
        "https://user@archive.org/a",
    ] {
        assert!(!trusted_redirect(&reqwest::Url::parse(url).unwrap()));
    }
}
