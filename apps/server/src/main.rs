use std::{env, error::Error, net::SocketAddr, path::PathBuf};

use meowwave_server::{health_router, sqlite_options};
use sqlx::sqlite::SqlitePoolOptions;
use tokio::net::TcpListener;

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error>> {
    let database_path = env::var_os("MEOWWAVE_DB_PATH")
        .filter(|path| !path.is_empty())
        .map(PathBuf::from)
        .ok_or("MEOWWAVE_DB_PATH is required")?;
    let bind: SocketAddr = match env::var("MEOWWAVE_BIND") {
        Ok(bind) => bind.parse().map_err(|_| "Invalid MEOWWAVE_BIND address")?,
        Err(env::VarError::NotPresent) => SocketAddr::from(([127, 0, 0, 1], 8787)),
        Err(_) => return Err("Invalid MEOWWAVE_BIND address".into()),
    };

    let database = SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(sqlite_options(&database_path))
        .await
        .map_err(|_| "Could not open SQLite database")?;
    let listener = TcpListener::bind(bind).await?;
    println!("MeowWave listening on {}", listener.local_addr()?);
    let result = axum::serve(listener, health_router(database.clone()))
        .with_graceful_shutdown(shutdown_signal())
        .await;
    database.close().await;
    result?;
    Ok(())
}

async fn shutdown_signal() {
    #[cfg(unix)]
    if let Ok(mut terminate) =
        tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
    {
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {},
            _ = terminate.recv() => {},
        }
        return;
    }

    let _ = tokio::signal::ctrl_c().await;
}
