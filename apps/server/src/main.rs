use std::{
    env,
    error::Error,
    net::SocketAddr,
    path::{Path, PathBuf},
};

use meowwave_server::{
    auth::{auth_router_with_scheduler, bootstrap_admin, issue_desktop_enrollment},
    config::{ConfigError, ServerConfig},
    health_router, open_database,
    restore::apply_pending_restore,
};
use tokio::net::TcpListener;
use zeroize::Zeroizing;

mod embedding_setup;
mod local_env;

const USAGE: &str = "Usage: meowwave-server [bootstrap-admin <username> | desktop-enroll <username> | embedding-devices | embedding-setup <model.json> <device-id> | deploy-check <snapshot.sqlite>]";
const WINDOWS_DEBUG_WORKER_STACK: usize = 8 * 1024 * 1024;

fn main() -> Result<(), Box<dyn Error>> {
    local_env::load()?;
    let mut runtime = tokio::runtime::Builder::new_multi_thread();
    runtime.enable_all();
    // Debug builds can materialize extra temporaries while polling requests.
    // Reserve more stack on the affected platform without overriding an
    // explicit operator setting or changing release/other-platform defaults.
    if cfg!(all(windows, debug_assertions)) && env::var_os("RUST_MIN_STACK").is_none() {
        runtime.thread_stack_size(WINDOWS_DEBUG_WORKER_STACK);
    }
    runtime.build()?.block_on(run())
}

async fn run() -> Result<(), Box<dyn Error>> {
    let database_path = env::var_os("MEOWWAVE_DB_PATH")
        .filter(|path| !path.is_empty())
        .map(PathBuf::from)
        .ok_or("MEOWWAVE_DB_PATH is required")?;
    let arguments: Vec<_> = env::args_os().skip(1).collect();
    match arguments.as_slice() {
        [] => serve(&database_path).await,
        [command, snapshot] if command == "deploy-check" => {
            // The deployment manager supplies a private disposable snapshot,
            // never the active database. No listener or scheduler is started.
            ServerConfig::from_env().map_err(|error: ConfigError| error.to_string())?;
            let database = open_database(Path::new(snapshot)).await?;
            database.close().await;
            println!("Deployment SQLite migration check passed.");
            Ok(())
        }
        [command, username] if command == "bootstrap-admin" => {
            let username = username.to_str().ok_or("Username must be valid Unicode")?;
            create_initial_admin(&database_path, username).await
        }
        [command, username] if command == "desktop-enroll" => {
            let username = username.to_str().ok_or("Username must be valid Unicode")?;
            let database = open_database(&database_path)
                .await
                .map_err(|_| "Could not open database")?;
            let code = issue_desktop_enrollment(&database, username).await?;
            println!("One-time desktop enrollment code (10 minutes): {}", *code);
            database.close().await;
            Ok(())
        }
        [command] if command == "embedding-devices" => {
            embedding_setup::devices(&database_path).await
        }
        [command, definition, device] if command == "embedding-setup" => {
            let device = device.to_str().ok_or("Device ID must be Unicode")?;
            embedding_setup::setup(&database_path, Path::new(definition), device).await
        }
        _ => Err(USAGE.into()),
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

    // Подтверждённое восстановление БД исполняется до занимания порта: до
    // запуска транспорта нет слушателя и соединений к базе — это и есть окно
    // maintenance (ADMIN.md). Ошибка не отменяет запуск: откат уже выполнен,
    // задача db_restore останется в очереди с новой попыткой.
    if database_path.exists() {
        match apply_pending_restore(database_path).await {
            Ok(true) => println!("Applied the committed database restore before start."),
            Ok(false) => {}
            Err(error) => eprintln!("Startup restore check failed: {error}"),
        }
    }

    let database = open_database(database_path)
        .await
        .map_err(|_| "Could not open or migrate SQLite database")?;
    let config = ServerConfig::from_env().map_err(|error: ConfigError| error.to_string())?;
    let mut signing_key = database_path.as_os_str().to_os_string();
    signing_key.push(".offline-key");
    let listener = TcpListener::bind(bind).await?;
    let (auth, snapshot_jobs) =
        auth_router_with_scheduler(database.clone(), Path::new(&signing_key), config)
            .await
            .map_err(|_| "Could not initialize authentication")?;
    let app = health_router(database.clone()).merge(auth);
    println!(
        "Storage shared lyrics: {}",
        if meowwave_server::shared_lyrics_enabled() {
            "enabled"
        } else {
            "disabled"
        }
    );
    println!("MeowWave listening on {}", listener.local_addr()?);
    let result = axum::serve(
        listener,
        app.into_make_service_with_connect_info::<SocketAddr>(),
    )
    .with_graceful_shutdown(shutdown_signal())
    .await;
    snapshot_jobs.shutdown().await;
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
