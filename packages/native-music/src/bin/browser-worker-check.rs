#[cfg(any(target_os = "windows", target_os = "linux", target_os = "macos"))]
#[tokio::main(flavor = "current_thread")]
async fn main() -> std::process::ExitCode {
    use meowwave_native_music::browser_worker::BrowserWorker;
    use std::{future::pending, path::PathBuf, time::Duration};

    let mut args = std::env::args_os().skip(1);
    let install = args.next().map(PathBuf::from);
    let node = args.next().map(PathBuf::from).or_else(|| {
        let executable = if cfg!(windows) { "node.exe" } else { "node" };
        std::env::split_paths(&std::env::var_os("PATH")?)
            .filter(|path| path.is_absolute())
            .map(|path| path.join(executable))
            .find(|path| path.is_file())
    });
    let (Some(install), Some(node)) = (install, node) else {
        eprintln!("Browser worker unsupported: pass the installed package directory and optionally the Node executable.");
        return std::process::ExitCode::FAILURE;
    };
    let worker = BrowserWorker::new(node, install);
    for label in ["cold", "warm"] {
        match worker.probe(Duration::from_secs(20), pending()).await {
            Ok(probe) if probe.browser_reused == (label == "warm") => println!(
                "{label}: {} ms; Node RSS {} bytes; browser reused: {}",
                probe.elapsed_ms, probe.worker_rss_bytes, probe.browser_reused
            ),
            Ok(_) => {
                eprintln!("Browser worker check: unexpected browser lifecycle");
                worker.shutdown().await;
                return std::process::ExitCode::FAILURE;
            }
            Err(error) => {
                eprintln!("Browser worker check: {error}");
                return std::process::ExitCode::FAILURE;
            }
        }
    }
    worker.shutdown().await;
    std::process::ExitCode::SUCCESS
}
#[cfg(not(any(target_os = "windows", target_os = "linux", target_os = "macos")))]
fn main() {
    eprintln!("Browser worker unsupported on this platform");
    std::process::exit(1)
}
