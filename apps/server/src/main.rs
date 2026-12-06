use std::{
    env,
    error::Error,
    net::SocketAddr,
    path::{Path, PathBuf},
};

use meowwave_server::{
    auth::{auth_router, bootstrap_admin},
    health_router, open_database, run_snapshot_jobs, run_taste_refresh,
};
use tokio::net::TcpListener;
use zeroize::Zeroizing;

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error>> {
    let database_path = env::var_os("MEOWWAVE_DB_PATH")
        .filter(|path| !path.is_empty())
        .map(PathBuf::from)
        .ok_or("MEOWWAVE_DB_PATH is required")?;
    let arguments: Vec<_> = env::args_os().skip(1).collect();
    match arguments.as_slice() {
        [] => serve(&database_path).await,
        [command, username] if command == "bootstrap-admin" => {
            let username = username.to_str().ok_or("Username must be valid Unicode")?;
            create_initial_admin(&database_path, username).await
        }
        _ => Err("Usage: meowwave-server [bootstrap-admin <username>]".into()),
    }
}

async fn create_initial_admin(database_path: &Path, username: &str) -> Result<(), Box<dyn Error>> {
    let password = Zeroizing::new(rpassword::prompt_password("Administrator password: ")?);
    let confirmation = Zeroizing::new(rpassword::prompt_password("Repeat password: ")?);
    if *password != *confirmation {
        return Err("Passwords do not match".into());
    }
    drop(confirmation);

    let database = open_database(database_path)
        .await
        .map_err(|_| "Could not open or migrate SQLite database")?;
    let result = bootstrap_admin(&database, username, &password).await;
    database.close().await;
    result.map_err(|error| error.to_string())?;
    println!("Initial administrator created.");
    Ok(())
}

async fn serve(database_path: &Path) -> Result<(), Box<dyn Error>> {
    let bind: SocketAddr = match env::var("MEOWWAVE_BIND") {
        Ok(bind) => bind.parse().map_err(|_| "Invalid MEOWWAVE_BIND address")?,
        Err(env::VarError::NotPresent) => SocketAddr::from(([127, 0, 0, 1], 8787)),
        Err(_) => return Err("Invalid MEOWWAVE_BIND address".into()),
    };

    let database = open_database(database_path)
        .await
        .map_err(|_| "Could not open or migrate SQLite database")?;
    let mut signing_key = database_path.as_os_str().to_os_string();
    signing_key.push(".offline-key");
    let auth = auth_router(database.clone(), Path::new(&signing_key))
        .await
        .map_err(|_| "Could not initialize authentication")?;
    let app = health_router(database.clone()).merge(auth);
    let listener = TcpListener::bind(bind).await?;
    let taste_refresh = tokio::spawn(run_taste_refresh(database.clone()));
    let snapshot_jobs = tokio::spawn(run_snapshot_jobs(database.clone()));
    println!("MeowWave listening on {}", listener.local_addr()?);
    let result = axum::serve(
        listener,
        app.into_make_service_with_connect_info::<SocketAddr>(),
    )
    .with_graceful_shutdown(shutdown_signal())
    .await;
    taste_refresh.abort();
    snapshot_jobs.abort();
    let _ = taste_refresh.await;
    let _ = snapshot_jobs.await;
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
