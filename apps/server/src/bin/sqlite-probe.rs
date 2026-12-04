use std::{env, error::Error, path::Path};

use meowwave_server::sqlite_options;
use sqlx::{Connection, SqliteConnection};

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error>> {
    let mut args = env::args_os().skip(1);
    let path = args.next().ok_or("Usage: sqlite-probe <database-path>")?;
    if path.is_empty() || args.next().is_some() {
        return Err("Usage: sqlite-probe <database-path>".into());
    }

    let mut database = SqliteConnection::connect_with(&sqlite_options(Path::new(&path))).await?;
    let journal_mode: String = sqlx::query_scalar("PRAGMA journal_mode")
        .fetch_one(&mut database)
        .await?;
    if journal_mode != "wal" {
        return Err("SQLite did not enable WAL".into());
    }
    let foreign_keys: i64 = sqlx::query_scalar("PRAGMA foreign_keys")
        .fetch_one(&mut database)
        .await?;
    if foreign_keys != 1 {
        return Err("SQLite did not enable foreign keys".into());
    }

    sqlx::query("CREATE VIRTUAL TABLE temp.probe USING fts5(title)")
        .execute(&mut database)
        .await?;
    sqlx::query("INSERT INTO temp.probe (title) VALUES (?)")
        .bind("Лунная волна")
        .execute(&mut database)
        .await?;
    let matches: i64 = sqlx::query_scalar("SELECT count(*) FROM temp.probe WHERE probe MATCH ?")
        .bind("ВОЛНА")
        .fetch_one(&mut database)
        .await?;
    if matches != 1 {
        return Err("SQLite FTS5 did not find the sample title".into());
    }

    let version: String = sqlx::query_scalar("SELECT sqlite_version()")
        .fetch_one(&mut database)
        .await?;
    database.close().await?;
    println!(
        "SQLite {version} ({} {})",
        env::consts::OS,
        env::consts::ARCH
    );
    println!("WAL, foreign keys, FTS5: OK");
    Ok(())
}
