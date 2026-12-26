use std::{env, error::Error, path::Path};

use meowwave_storage::dependencies::probe_dependencies;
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
        return Err("Usage: meowwave-storage doctor; check|deploy-check|repair-layout|run|worker ROOT BUDGET_BYTES RESERVE_BYTES; serve ROOT BUDGET_BYTES RESERVE_BYTES LOOPBACK_ADDRESS; pair ROOT BUDGET_BYTES RESERVE_BYTES SERVER_ORIGIN; stage ROOT BUDGET_BYTES RESERVE_BYTES KIND FILE SHA256".into());
    };
    let (budget, reserve) = (budget.parse()?, reserve.parse()?);
    let mut storage = if matches!(
        command.as_str(),
        "run" | "serve" | "worker" | "deploy-check"
    ) {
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
        ("deploy-check", []) => {
            // Open a disposable registry snapshot without scanning media,
            // loading credentials, accepting requests or starting workers.
            println!("Deployment Storage registry check passed.");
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
        ("worker", []) => return storage.run_download_worker().await,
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
    let report = probe_dependencies();
    for (name, check) in [
        ("ffmpeg", &report.ffmpeg),
        ("ffprobe", &report.ffprobe),
        ("yt-dlp", &report.ytdlp),
    ] {
        if check.available {
            println!("{name}: ok ({})", check.program.display());
        } else {
            println!("{name}: missing");
        }
    }
    println!(
        "flacora: {}",
        if report.flacora {
            "ok"
        } else {
            "missing (MEOWWAVE_FLACORA_HOME/MEOWWAVE_FLACORA_EXTENSIONS)"
        }
    );
}
