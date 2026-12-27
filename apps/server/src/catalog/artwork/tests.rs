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

use super::candidates::{Candidate, ReleaseEvidence};
use meowwave_native_music::provider_registry::central::{
    SourceId, SourceOperation, SourceRule, SourceSnapshot,
};

fn artwork_policy(deezer: Option<u8>, caa: Option<u8>) -> SourceSnapshot {
    SourceSnapshot {
        hitmos_mirrors: None,
        version: 1,
        rules: [(SourceId::Deezer, deezer), (SourceId::CoverArtArchive, caa)]
            .into_iter()
            .map(|(source, priority)| SourceRule {
                source,
                operation: SourceOperation::Artwork,
                enabled: priority.is_some(),
                priority: priority.unwrap_or(100),
            })
            .collect(),
    }
}

fn edition() -> ReleaseEvidence {
    ReleaseEvidence {
        release_mbid: Some(Uuid::from_u128(1).to_string()),
        group_mbid: Some(Uuid::from_u128(2).to_string()),
        deezer_id: Some("123".into()),
        deezer_url: Some("https://cdn-images.dzcdn.net/images/cover/test/250x250.jpg".into()),
    }
}

#[test]
fn exact_editions_precede_group_and_artwork_order_is_independent() {
    let mut policy = artwork_policy(Some(1), Some(20));
    policy.rules.push(SourceRule {
        source: SourceId::Deezer,
        operation: SourceOperation::Metadata,
        enabled: false,
        priority: 100,
    });
    let choices = edition().ordered(&policy);
    assert!(matches!(
        choices.as_slice(),
        [
            Candidate::DeezerEdition { .. },
            Candidate::CaaEdition(_),
            Candidate::CaaGroup(_)
        ]
    ));
    assert!(matches!(
        edition()
            .ordered(&artwork_policy(Some(80), Some(1)))
            .as_slice(),
        [
            Candidate::CaaEdition(_),
            Candidate::DeezerEdition { .. },
            Candidate::CaaGroup(_)
        ]
    ));
}

#[test]
fn disabled_sources_and_unverified_editions_are_not_candidates() {
    assert!(matches!(
        edition().ordered(&artwork_policy(None, Some(1))).as_slice(),
        [Candidate::CaaEdition(_), Candidate::CaaGroup(_)]
    ));
    assert!(edition().ordered(&SourceSnapshot::unavailable()).is_empty());
    for (id, path) in [
        ("123", "artist/test/250x250.jpg"),
        ("not-an-album-id", "cover/test/250x250.jpg"),
    ] {
        let mut evidence = edition();
        evidence.deezer_id = Some(id.into());
        evidence.deezer_url = Some(format!("https://cdn-images.dzcdn.net/images/{path}"));
        assert!(evidence.ordered(&artwork_policy(Some(1), None)).is_empty());
    }
}

#[tokio::test]
async fn bad_or_missing_provider_does_not_hide_the_next_valid_cover() {
    let tried = std::cell::RefCell::new(Vec::new());
    let result = candidates::first_available(0..4, |id| {
        tried.borrow_mut().push(id);
        std::future::ready(match id {
            0 => Err(AuthFailure::Unavailable),
            1 => Ok(None),
            _ => Ok(Some("valid")),
        })
    })
    .await
    .unwrap();
    assert_eq!(result, Some("valid"));
    assert_eq!(*tried.borrow(), [0, 1, 2]);
    assert!(matches!(
        candidates::first_available([0], |_| std::future::ready(Err::<Option<()>, _>(
            AuthFailure::RateLimited(60)
        )))
        .await,
        Err(AuthFailure::RateLimited(60))
    ));
}

#[tokio::test]
async fn edition_rows_use_ids_even_for_two_same_name_artists_and_albums() {
    use crate::metadata::deezer::{DiscoveryAlbum, DiscoveryArtist};

    let root = tempfile::tempdir().unwrap();
    let db = crate::open_database(&root.path().join("artwork.sqlite"))
        .await
        .unwrap();
    let mut tx = db.begin_with("BEGIN IMMEDIATE").await.unwrap();
    let mut releases = Vec::new();
    for (artist, album, cover) in [("1", "101", "first"), ("2", "102", "second")] {
        let input = DiscoveryAlbum {
            import_track_count: None,
            id: album.into(),
            title: "Same title".into(),
            artist: Some(DiscoveryArtist {
                id: artist.into(),
                name: "Same name".into(),
                artwork: None,
                release_count: None,
            }),
            artwork: Some(format!(
                "https://cdn-images.dzcdn.net/images/cover/{cover}/250x250.jpg"
            )),
            release_date: None,
            release_type: Some("album".into()),
        };
        let release = super::super::album_identity::import(&mut tx, input)
            .await
            .unwrap();
        releases.push(release["id"].as_str().unwrap().to_owned());
    }
    tx.commit().await.unwrap();
    assert_ne!(releases[0], releases[1]);
    let policy = artwork_policy(Some(1), None);
    for (id, album, cover) in [
        (&releases[0], "101", "first"),
        (&releases[1], "102", "second"),
    ] {
        let current = ReleaseEvidence::load(&db, id)
            .await
            .unwrap()
            .ordered(&policy);
        let [Candidate::DeezerEdition { album: bound, url }] = current.as_slice() else {
            panic!("expected one exact Deezer edition");
        };
        assert_eq!(bound.id(), album);
        assert!(url.path().starts_with(&format!("/images/cover/{cover}/")));
    }
}

#[test]
fn rejects_oversize_dimensions_even_with_a_small_png() {
    let source = image::DynamicImage::new_rgb8(4097, 1);
    let mut bytes = Cursor::new(Vec::new());
    source.write_to(&mut bytes, ImageFormat::Png).unwrap();
    assert!(bytes.get_ref().len() < MAX_RESPONSE);
    assert!(thumbnail(bytes.into_inner()).is_err());
}

#[test]
fn netease_album_is_available_by_exact_id_before_group_fallback_even_without_saved_cover() {
    let mut evidence = edition();
    evidence.deezer_id = Some("ne-a-73".into());
    evidence.deezer_url = Some("https://not-the-netease-cdn.example/cover.jpg".into());
    let mut policy = artwork_policy(Some(1), Some(20));
    policy.rules.push(SourceRule {
        source: SourceId::Netease,
        operation: SourceOperation::Artwork,
        enabled: true,
        priority: 5,
    });
    assert!(matches!(
        evidence.ordered(&policy).as_slice(),
        [
            Candidate::NeteaseEdition {
                album: 73,
                url: None
            },
            Candidate::CaaEdition(_),
            Candidate::CaaGroup(_)
        ]
    ));
    policy.rules.last_mut().unwrap().enabled = false;
    assert!(matches!(
        evidence.ordered(&policy).as_slice(),
        [Candidate::CaaEdition(_), Candidate::CaaGroup(_)]
    ));
}

#[test]
fn bandcamp_release_cover_respects_artwork_policy_and_exact_album_identity() {
    let mut evidence = edition();
    evidence.deezer_id = Some("bc-a-73".into());
    evidence.deezer_url = Some("https://f4.bcbits.com/img/a123_3.jpg".into());
    let mut policy = artwork_policy(Some(1), Some(20));
    policy.rules.push(SourceRule {
        source: SourceId::Bandcamp,
        operation: SourceOperation::Artwork,
        enabled: true,
        priority: 5,
    });
    assert!(matches!(
        evidence.ordered(&policy).first(),
        Some(Candidate::BandcampEdition { album, url: Some(url) })
            if album == "bc-a-73" && url.path() == "/img/a123_9.jpg"
    ));
    evidence.deezer_id = Some("ne-a-73".into());
    assert!(!evidence
        .ordered(&policy)
        .iter()
        .any(|entry| matches!(entry, Candidate::BandcampEdition { .. })));
    evidence.deezer_id = Some("bc-a-73".into());
    policy.rules.last_mut().unwrap().enabled = false;
    assert!(!evidence
        .ordered(&policy)
        .iter()
        .any(|entry| matches!(entry, Candidate::BandcampEdition { .. })));
}
