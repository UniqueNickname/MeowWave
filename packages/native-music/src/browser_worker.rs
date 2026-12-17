//! Optional desktop browser transport. There is no provider or network URL API.
use std::{
    future::Future,
    path::{Path, PathBuf},
    process::Stdio,
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, Instant},
};

use serde::{Deserialize, Serialize};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    process::{Child, ChildStdin, ChildStdout, Command},
    sync::Mutex,
};

mod process_tree;
use process_tree::Tree;

const FRAME_LIMIT: usize = 4_096;
const STOP_GRACE: Duration = Duration::from_secs(2);
const VERSION: u8 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BrowserWorkerError {
    Unsupported,
    Busy,
    Timeout,
    Cancelled,
    BrowserFailed,
    InvalidRequest,
    Crashed,
    Protocol,
}

impl std::fmt::Display for BrowserWorkerError {
    fn fmt(&self, output: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(output, "{self:?}")
    }
}
impl std::error::Error for BrowserWorkerError {}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BrowserProbe {
    pub marker: String,
    pub browser_reused: bool,
    pub elapsed_ms: u64,
    pub worker_rss_bytes: u64,
}

#[derive(Serialize)]
struct Request<'a> {
    version: u8,
    id: &'a str,
    op: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    timeout_ms: Option<u64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Reply {
    version: u8,
    id: Option<String>,
    ok: bool,
    result: Option<BrowserProbe>,
    error: Option<BrowserWorkerError>,
}

pub struct BrowserWorker {
    node: PathBuf,
    install: PathBuf,
    idle: Duration,
    next: AtomicU64,
    process: Mutex<Option<Process>>,
}

impl BrowserWorker {
    /// Use only the application-managed install path and executable. This
    /// does not start a process and is never read from UI or API input.
    pub fn new(node: PathBuf, install: PathBuf) -> Self {
        Self {
            node,
            install,
            idle: Duration::from_secs(60),
            next: AtomicU64::new(1),
            process: Mutex::new(None),
        }
    }

    pub fn idle_timeout(mut self, idle: Duration) -> Self {
        self.idle = idle.clamp(Duration::from_millis(50), Duration::from_secs(300));
        self
    }

    pub async fn probe(
        &self,
        timeout: Duration,
        cancel: impl Future<Output = ()>,
    ) -> Result<BrowserProbe, BrowserWorkerError> {
        tokio::pin!(cancel);
        tokio::select! {
            biased;
            _ = &mut cancel => return Err(BrowserWorkerError::Cancelled),
            _ = std::future::ready(()) => {}
        }
        let mut slot = self
            .process
            .try_lock()
            .map_err(|_| BrowserWorkerError::Busy)?;
        let timeout = timeout.clamp(Duration::from_millis(1), Duration::from_secs(30));
        let timeout_ms = timeout.as_millis() as u64;
        let id = self.next.fetch_add(1, Ordering::Relaxed).to_string();
        let mut process = match slot.take() {
            Some(mut current) => {
                if current.running(self.idle) {
                    current
                } else {
                    drop(current);
                    Process::spawn(&self.node, &self.install, self.idle)?
                }
            }
            None => Process::spawn(&self.node, &self.install, self.idle)?,
        };
        let query = Request {
            version: VERSION,
            id: &id,
            op: "probe",
            timeout_ms: Some(timeout_ms),
        };
        let result = tokio::select! {
            biased;
            _ = &mut cancel => Err(BrowserWorkerError::Cancelled),
            result = tokio::time::timeout(timeout, process.exchange(&query)) => {
                result.unwrap_or(Err(BrowserWorkerError::Timeout))
            },
        };
        if matches!(
            result,
            Err(BrowserWorkerError::Timeout | BrowserWorkerError::Cancelled)
        ) {
            let cancel = Request {
                version: VERSION,
                id: &id,
                op: "cancel",
                timeout_ms: None,
            };
            let _ = tokio::time::timeout(Duration::from_millis(200), process.send(&cancel)).await;
        }
        if result.is_ok() {
            process.used = Instant::now();
            *slot = Some(process);
        } else {
            process.shutdown().await;
        }
        result
    }

    pub async fn shutdown(&self) {
        let mut slot = self.process.lock().await;
        if let Some(mut process) = slot.take() {
            process.shutdown().await;
        }
    }
}

struct Process {
    child: Child,
    tree: Tree,
    input: Option<ChildStdin>,
    output: BufReader<ChildStdout>,
    used: Instant,
    _temp: tempfile::TempDir,
}

impl Process {
    fn spawn(node: &Path, install: &Path, idle: Duration) -> Result<Self, BrowserWorkerError> {
        let unsupported = |_| BrowserWorkerError::Unsupported;
        let node = node.canonicalize().map_err(unsupported)?;
        let install = install.canonicalize().map_err(unsupported)?;
        let entry = install.join("src").join("main.ts");
        let cache = install.join("browser-cache");
        if !entry.is_file() || !cache.is_dir() {
            return Err(BrowserWorkerError::Unsupported);
        }
        let temp = tempfile::Builder::new()
            .prefix("meowwave-worker-")
            .tempdir()
            .map_err(unsupported)?;
        let mut command = Command::new(node);
        command
            .arg("--max-old-space-size=96")
            .arg(entry)
            .current_dir(temp.path())
            .env_clear()
            .env("PLAYWRIGHT_BROWSERS_PATH", cache)
            .env("MEOWWAVE_BROWSER_IDLE_MS", idle.as_millis().to_string())
            .env("TEMP", temp.path())
            .env("TMP", temp.path())
            .env("TMPDIR", temp.path())
            .env("HOME", temp.path())
            .env("USERPROFILE", temp.path())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        #[cfg(windows)]
        for name in ["SystemRoot", "WINDIR"] {
            if let Some(value) = std::env::var_os(name) {
                command.env(name, value);
            }
        }
        #[cfg(unix)]
        command.env("PATH", "/usr/bin:/bin");
        Tree::configure(&mut command);
        let mut child = command.spawn().map_err(unsupported)?;
        let tree = Tree::attach(&child).map_err(unsupported)?;
        let input = child.stdin.take();
        let output = child.stdout.take().ok_or(BrowserWorkerError::Crashed)?;
        Ok(Self {
            child,
            tree,
            input,
            output: BufReader::with_capacity(FRAME_LIMIT, output),
            used: Instant::now(),
            _temp: temp,
        })
    }

    fn running(&mut self, idle: Duration) -> bool {
        self.used.elapsed() < idle && matches!(self.child.try_wait(), Ok(None))
    }

    async fn send(&mut self, message: &Request<'_>) -> Result<(), BrowserWorkerError> {
        let mut line = serde_json::to_vec(message).map_err(|_| BrowserWorkerError::Protocol)?;
        line.push(b'\n');
        if line.len() > FRAME_LIMIT {
            return Err(BrowserWorkerError::Protocol);
        }
        self.input
            .as_mut()
            .ok_or(BrowserWorkerError::Crashed)?
            .write_all(&line)
            .await
            .map_err(|_| BrowserWorkerError::Crashed)
    }

    async fn exchange(
        &mut self,
        request: &Request<'_>,
    ) -> Result<BrowserProbe, BrowserWorkerError> {
        self.send(request).await?;
        let mut frame = Vec::with_capacity(FRAME_LIMIT);
        loop {
            let bytes = self
                .output
                .fill_buf()
                .await
                .map_err(|_| BrowserWorkerError::Crashed)?;
            if bytes.is_empty() {
                return Err(BrowserWorkerError::Crashed);
            }
            let newline = bytes.iter().position(|byte| *byte == b'\n');
            let count = newline.map_or(bytes.len(), |pos| pos + 1);
            if frame.len() + count > FRAME_LIMIT {
                return Err(BrowserWorkerError::Protocol);
            }
            frame.extend_from_slice(&bytes[..count]);
            self.output.consume(count);
            if newline.is_some() {
                break;
            }
        }
        checked_reply(&frame, request.id)
    }

    async fn shutdown(&mut self) {
        self.input.take();
        if !matches!(
            tokio::time::timeout(STOP_GRACE, self.child.wait()).await,
            Ok(Ok(_))
        ) {
            self.tree.stop(&mut self.child);
            let _ = self.child.start_kill();
        }
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        self.tree.stop(&mut self.child);
    }
}

fn checked_reply(frame: &[u8], id: &str) -> Result<BrowserProbe, BrowserWorkerError> {
    let reply: Reply = serde_json::from_slice(frame).map_err(|_| BrowserWorkerError::Protocol)?;
    if reply.version != VERSION || reply.id.as_deref() != Some(id) {
        return Err(BrowserWorkerError::Protocol);
    }
    match (reply.ok, reply.result, reply.error) {
        (true, Some(result), None) if result.marker == "meowwave-browser-worker" => Ok(result),
        (false, None, Some(error)) => Err(error),
        _ => Err(BrowserWorkerError::Protocol),
    }
}

#[cfg(test)]
mod tests;
