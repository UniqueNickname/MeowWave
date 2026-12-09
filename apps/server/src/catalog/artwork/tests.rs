use super::*;

#[test]
fn validates_image_and_deduplicates_by_digest() {
    let source = image::DynamicImage::new_rgb8(500, 500);
    let mut bytes = Cursor::new(Vec::new());
    source.write_to(&mut bytes, ImageFormat::Png).unwrap();
    let image = thumbnail(bytes.into_inner()).unwrap();
    assert_eq!(image::load_from_memory(&image.bytes).unwrap().width(), 256);
    assert!(thumbnail(b"<html>bad</html>".to_vec()).is_err());
    let dir = tempfile::tempdir().unwrap();
    write_image(dir.path(), &image).unwrap();
    write_image(dir.path(), &image).unwrap();
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    assert!(read_image(dir.path(), &image.digest).is_some());
    assert!(read_image(dir.path(), "../bad").is_none());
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
