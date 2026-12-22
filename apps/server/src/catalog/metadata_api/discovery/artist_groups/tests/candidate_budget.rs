use super::*;

#[test]
fn compatible_complete_albums_keep_a_slot_through_a_storefront_day_offset() {
    let release = |id: &str, title: &str, kind: &str, date: &str| DiscoveryAlbum {
        import_track_count: None,
        id: id.into(),
        title: title.into(),
        artist: None,
        artwork: None,
        release_date: Some(date.into()),
        release_type: Some(kind.into()),
    };
    let left = [
        release("x1", "Other category", "album", "2025-06-10"),
        release("x2", "Studio album", "album", "2025-06-10"),
        release("x3", "Soundtrack", "album", "2024-01-06"),
    ];
    let right = [
        release("y1", "Other category", "single", "2025-06-10"),
        release("y2", "Studio album", "album", "2025-06-10"),
        release("y3", "Soundtrack", "album", "2024-01-07"),
    ];
    assert_eq!(candidates(&left, &right, 2), [("x2", "y2"), ("x3", "y3")]);
    assert_eq!(candidates(&right, &left, 2), [("y2", "x2"), ("y3", "x3")]);
}
