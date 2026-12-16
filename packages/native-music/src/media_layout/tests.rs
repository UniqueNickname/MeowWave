use super::*;

const POLICIES: [LayoutPolicy; 2] = [LayoutPolicy::Client, LayoutPolicy::Storage];
const UUID: &str = "12345678-1234-1234-1234-123456789abc";
const DIGEST: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

#[test]
fn shared_component_fixtures_preserve_unicode_and_sanitize_unsafe_names() {
    for policy in POLICIES {
        for (input, expected) in [
            ("  うろん  ", "うろん"),
            ("e\u{301}", "e\u{301}"),
            ("A/B:C", "A_B_C"),
            ("a\\b\n", "a_b"),
            ("CON.txt", "_CON.txt"),
            ("lpt².mp3", "_lpt².mp3"),
            ("conout$", "_conout$"),
            ("..", "fallback"),
            (" . ", "fallback"),
            ("", "fallback"),
        ] {
            assert_eq!(policy.component(input, "fallback"), expected);
        }
        assert_eq!(
            policy.component(&"猫".repeat(100), "fallback"),
            "猫".repeat(64)
        );
        assert_eq!(
            policy.component(&"🎵".repeat(40), "fallback"),
            "🎵".repeat(32)
        );
        assert_eq!(
            policy.component("same/name", "fallback"),
            policy.component("same:name", "fallback")
        );
        for value in [
            "", ".", "..", "../x", "x/y", "x\\y", "C:foo", "CON.mp3", "LPT¹", "x.", "x ",
        ] {
            assert!(!policy.valid_component(value), "{policy:?}: {value}");
        }
    }
}

#[test]
fn storage_internal_names_and_legacy_read_limits_remain_distinct() {
    let client = LayoutPolicy::Client;
    let storage = LayoutPolicy::Storage;
    for value in [
        "Audio",
        "artwork",
        "temporary",
        "quarantine",
        "incoming",
        "storage.sqlite",
        "storage.lock",
        "storage.sqlite-wal",
        "storage.sqlite-shm",
        "node-credential.json",
    ] {
        assert_eq!(client.component(value, "fallback"), value);
        assert_eq!(storage.component(value, "fallback"), format!("_{value}"));
        assert!(!client.is_internal_name(value));
        assert!(storage.is_internal_name(value));
        assert!(storage.valid_component(value));
    }
    assert!(client.valid_component(&"x".repeat(160)));
    assert!(!client.valid_component(&"x".repeat(161)));
    assert!(storage.valid_component(&"x".repeat(200)));
    assert!(!storage.valid_component(&"x".repeat(201)));
}

#[test]
fn track_artwork_and_collision_fixtures_keep_existing_relative_paths() {
    for policy in POLICIES {
        let placement = Placement {
            policy,
            artist: "AHUB",
            album: "うろん",
            year: Some("2025"),
            disc: Some(1),
            track: Some(1),
        };
        let path = placement.track_path("うろん", "Untitled", "m4a", None);
        assert_eq!(path, "AHUB/2025 - うろん/1-01 - うろん.m4a");
        for part in path.split('/') {
            assert!(policy.valid_component(part));
        }
        assert_eq!(
            placement.track_path("うろん", "Untitled", "m4a", Some(UUID)),
            format!("AHUB/2025 - うろん/1-01 - うろん [{UUID}].m4a")
        );
        assert_eq!(
            collision_path(&path, DIGEST).unwrap(),
            format!("AHUB/2025 - うろん/1-01 - うろん [{DIGEST}].m4a")
        );
        assert_eq!(
            placement.cover_path("webp"),
            "AHUB/2025 - うろん/cover.webp"
        );
        assert_eq!(placement.cover_path("png"), "AHUB/2025 - うろん/cover.png");
        assert_eq!(placement.artist_path("jpg"), "AHUB/artist.jpg");
        assert_eq!(
            collision_path(&placement.cover_path("png"), DIGEST).unwrap(),
            format!("AHUB/2025 - うろん/cover [{DIGEST}].png")
        );
        let unknown = Placement {
            artist: "",
            album: "",
            year: None,
            disc: None,
            track: None,
            ..placement
        };
        assert_eq!(
            unknown.track_path("", "Untitled", "mp3", None),
            "Unknown artist/Unknown album/Untitled.mp3"
        );
        assert_eq!(
            unknown.track_path("", &DIGEST[..12], "mp3", None),
            "Unknown artist/Unknown album/aaaaaaaaaaaa.mp3"
        );
    }
}
