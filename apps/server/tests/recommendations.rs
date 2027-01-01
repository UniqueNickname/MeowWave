// Integration test target: cargo test -p meowwave-server --test recommendations
// Tests are grouped by feature in recommendations/; shared helpers live in support.rs.

#[path = "recommendations/availability.rs"]
mod availability;
#[path = "recommendations/collections.rs"]
mod collections;
#[path = "recommendations/embeddings.rs"]
mod embeddings;
#[path = "support/empty_database.rs"]
mod empty_database;
#[path = "recommendations/fixtures.rs"]
mod fixtures;
#[path = "recommendations/helpers.rs"]
mod helpers;
#[path = "recommendations/isolation.rs"]
mod isolation;
#[path = "recommendations/radio.rs"]
mod radio;
#[path = "recommendations/streams.rs"]
mod streams;
#[path = "recommendations/support.rs"]
mod support;
#[path = "recommendations/taste.rs"]
mod taste;
#[path = "recommendations/thematic.rs"]
mod thematic;
#[path = "recommendations/wave.rs"]
mod wave;

#[path = "recommendations/relevance.rs"]
mod relevance;

#[path = "recommendations/fixed_radio.rs"]
mod fixed_radio;

#[path = "recommendations/specialized.rs"]
mod specialized;

#[path = "recommendations/backup_restore.rs"]
mod backup_restore;
