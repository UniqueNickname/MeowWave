// Integration test target: cargo test -p meowwave-server --test login
// Tests are grouped by feature in login/; shared request helpers live in support.rs.

#[path = "login/availability.rs"]
mod availability;
#[path = "login/catalog_identity.rs"]
mod catalog_identity;
#[path = "login/catalog_proposals.rs"]
mod catalog_proposals;
#[path = "login/catalog_read.rs"]
mod catalog_read;
#[path = "login/desktop_trust.rs"]
mod desktop_trust;
#[path = "login/devices.rs"]
mod devices;
#[path = "support/empty_database.rs"]
mod empty_database;
#[path = "login/likes.rs"]
mod likes;
#[path = "login/listening_events.rs"]
mod listening_events;
#[path = "login/listening_history.rs"]
mod listening_history;
#[path = "login/listening_stats.rs"]
mod listening_stats;
#[path = "login/login_security.rs"]
mod login_security;
#[path = "login/offline_grant.rs"]
mod offline_grant;
#[path = "login/pairing.rs"]
mod pairing;
#[path = "login/playlist_cover.rs"]
mod playlist_cover;
#[path = "login/playlist_sync_items.rs"]
mod playlist_sync_items;
#[path = "login/playlist_sync_lifecycle.rs"]
mod playlist_sync_lifecycle;
#[path = "login/playlists.rs"]
mod playlists;
#[path = "login/preferences.rs"]
mod preferences;
#[path = "login/refresh.rs"]
mod refresh;
#[path = "login/server_identity.rs"]
mod server_identity;
#[path = "login/sessions.rs"]
mod sessions;
#[path = "login/snapshots.rs"]
mod snapshots;
#[path = "login/storage_protection.rs"]
mod storage_protection;
#[path = "login/support.rs"]
mod support;
#[path = "login/sync_pull.rs"]
mod sync_pull;
#[path = "login/taste_profile.rs"]
mod taste_profile;
