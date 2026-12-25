use std::{
    env,
    error::Error,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

use meowwave_storage::{Kind, Storage};
use zeroize::Zeroizing;

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error + Send + Sync>> {
    let args: Vec<String> = env::args().skip(1).collect();
    if args.first().map(String::as_str) == Some("doctor") {
        doctor();
        return Ok(());
    }
    let [command, root, budget, reserve, rest @ ..] = args.as_slice() else {
        return Err("Usage: meowwave-storage doctor; check|repair-layout|run ROOT BUDGET_BYTES RESERVE_BYTES; serve ROOT BUDGET_BYTES RESERVE_BYTES LOOPBACK_ADDRESS; pair ROOT BUDGET_BYTES RESERVE_BYTES SERVER_ORIGIN; stage ROOT BUDGET_BYTES RESERVE_BYTES KIND FILE SHA256".into());
    };
    let (budget, reserve) = (budget.parse()?, reserve.parse()?);
    let mut storage = if matches!(command.as_str(), "run" | "serve") {
        Storage::open_runtime(Path::new(root), budget, reserve).await?
    } else {
        Storage::open(Path::new(root), budget, reserve).await?
    };
    match (command.as_str(), rest) {
        ("repair-layout", []) => {
            let summary = storage.repair_unknown_albums().await?;
            println!(
                "Storage layout repaired: moved={}, skipped={}, errors={}",
                summary.moved, summary.skipped, summary.errors
            );
            if summary.errors > 0 {
                storage.close().await;
                return Err("Storage layout repair has unfinished entries; run again after resolving the issue".into());
            }
        }
        ("check", []) => {
            println!(
                "Storage node {}: local inventory checked",
                storage.node_id()
            );
        }
        ("pair", [server]) => {
            let token = Zeroizing::new(rpassword::prompt_password("Pairing token: ")?);
            storage.pair(server, &token).await?;
            println!("Storage node paired");
        }
        ("run", []) => return storage.run_heartbeat().await,
        ("serve", [address]) => return storage.serve(address.parse()?).await,
        ("stage", [kind, source, digest]) => {
            let kind = match kind.as_str() {
                "audio" => Kind::Audio,
                "artwork" => Kind::Artwork,
                _ => return Err("invalid object kind".into()),
            };
            storage.stage(kind, Path::new(source), digest).await?;
        }
        _ => return Err("invalid storage command".into()),
    }
    storage.close().await;
    Ok(())
}

/// Report external downloader dependencies; a missing one never stops Storage.
fn doctor() {
    let ffmpeg =
        PathBuf::from(env::var_os("MEOWWAVE_FFMPEG_PATH").unwrap_or_else(|| "ffmpeg".into()));
    let sibling = ffmpeg.with_file_name("ffprobe");
    let ffprobe = if sibling.exists() {
        sibling
    } else {
        PathBuf::from("ffprobe")
    };
    let ytdlp =
        PathBuf::from(env::var_os("MEOWWAVE_YTDLP_PATH").unwrap_or_else(|| "yt-dlp".into()));
    for (name, program) in [
        ("ffmpeg", &ffmpeg),
        ("ffprobe", &ffprobe),
        ("yt-dlp", &ytdlp),
    ] {
        let status = Command::new(program)
            .arg("--version")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
        match status {
            Ok(status) if status.success() => println!("{name}: ok ({})", program.display()),
            _ => println!("{name}: missing"),
        }
    }
    println!(
        "flacora: {}",
        if meowwave_native_music::flacora_configured() {
            "ok"
        } else {
            "missing (MEOWWAVE_FLACORA_HOME/MEOWWAVE_FLACORA_EXTENSIONS)"
        }
    );
}
