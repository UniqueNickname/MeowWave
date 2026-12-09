use meowwave_server::{open_database, sqlite_options};
use sqlx::{Connection, SqliteConnection};

#[path = "migrations/sync_and_listening.rs"]
mod sync_and_listening;

#[path = "migrations/catalog_and_accounts.rs"]
mod catalog_and_accounts;

#[path = "migrations/embeddings.rs"]
mod embeddings;
