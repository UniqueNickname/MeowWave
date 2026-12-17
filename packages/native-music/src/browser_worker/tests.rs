use std::future::pending;

use super::*;

fn node() -> PathBuf {
    let executable = if cfg!(windows) { "node.exe" } else { "node" };
    std::env::split_paths(&std::env::var_os("PATH").expect("Node setup"))
        .filter(|p| p.is_absolute())
        .map(|p| p.join(executable))
        .find(|p| p.is_file())
        .expect("Node 24 installed for desktop worker tests")
}

fn fixture(code: &str) -> (tempfile::TempDir, BrowserWorker) {
    let root = tempfile::tempdir().unwrap();
    for folder in ["src", "browser-cache"] {
        std::fs::create_dir(root.path().join(folder)).unwrap();
    }
    let program = format!(
        r#"
      const r = require('node:readline').createInterface({{input:process.stdin}});
      let seen = 0;
      r.on('line', async line => {{
        const request = JSON.parse(line);
        if (request.op !== 'probe') return;
        const ok = () => console.log(JSON.stringify({{version:1,id:request.id,ok:true,result:{{
          marker:'meowwave-browser-worker',browser_reused:seen++>0,elapsed_ms:1,worker_rss_bytes:1
        }}}}));
        {code}
      }});
    "#
    );
    std::fs::write(root.path().join("src").join("main.ts"), program).unwrap();
    let worker = BrowserWorker::new(node(), root.path().to_owned());
    (root, worker)
}

#[test]
fn refuses_wrong_version_correlation_and_extra_fields() {
    for bad in [
        r#"{"version":2,"id":"1","ok":false,"error":"unsupported"}"#,
        r#"{"version":1,"id":"2","ok":false,"error":"unsupported"}"#,
        r#"{"version":1,"id":"1","ok":false,"error":"unsupported","extra":true}"#,
        r#"{"version":1,"id":"1","ok":true,"error":"unsupported"}"#,
    ] {
        assert_eq!(
            checked_reply(bad.as_bytes(), "1").unwrap_err(),
            BrowserWorkerError::Protocol
        );
    }
}

#[tokio::test]
async fn lazy_reuses_one_process_and_restarts_after_application_idle() {
    let (root, worker) = fixture("ok()");
    let worker = worker.idle_timeout(Duration::from_millis(350));
    assert!(worker.process.lock().await.is_none());
    assert!(
        !worker
            .probe(Duration::from_secs(3), pending())
            .await
            .unwrap()
            .browser_reused
    );
    assert!(
        worker
            .probe(Duration::from_secs(3), pending())
            .await
            .unwrap()
            .browser_reused
    );
    tokio::time::sleep(Duration::from_millis(410)).await;
    assert!(
        !worker
            .probe(Duration::from_secs(3), pending())
            .await
            .unwrap()
            .browser_reused
    );
    worker.shutdown().await;
    assert!(worker.process.lock().await.is_none());
    assert!(root.path().exists());
}

#[tokio::test]
async fn cancellation_busy_and_deadline_discard_the_process() {
    let (_root, worker) = fixture("setTimeout(ok, 5000)");
    let (aborted, busy) = tokio::join!(
        worker.probe(
            Duration::from_secs(4),
            tokio::time::sleep(Duration::from_millis(100))
        ),
        async {
            tokio::time::sleep(Duration::from_millis(30)).await;
            worker.probe(Duration::from_secs(4), pending()).await
        },
    );
    assert_eq!(aborted.unwrap_err(), BrowserWorkerError::Cancelled);
    assert_eq!(busy.unwrap_err(), BrowserWorkerError::Busy);
    assert!(worker.process.lock().await.is_none());
    assert_eq!(
        worker
            .probe(Duration::from_millis(100), pending())
            .await
            .unwrap_err(),
        BrowserWorkerError::Timeout
    );
    assert!(worker.process.lock().await.is_none());
}

#[tokio::test]
async fn absent_crashed_malformed_and_oversized_runtime_are_explicit() {
    let empty = tempfile::tempdir().unwrap();
    let worker = BrowserWorker::new(node(), empty.path().to_owned());
    assert_eq!(
        worker
            .probe(Duration::from_secs(3), pending())
            .await
            .unwrap_err(),
        BrowserWorkerError::Unsupported
    );
    for (js, expected) in [
        ("process.exit(11)", BrowserWorkerError::Crashed),
        ("console.log('not JSON')", BrowserWorkerError::Protocol),
        (
            "console.log('x'.repeat(6000))",
            BrowserWorkerError::Protocol,
        ),
    ] {
        let (_fixture, worker) = fixture(js);
        assert_eq!(
            worker
                .probe(Duration::from_secs(3), pending())
                .await
                .unwrap_err(),
            expected
        );
        assert!(worker.process.lock().await.is_none());
    }
}

#[tokio::test]
async fn cleanup_removes_the_private_directory_and_precancel_never_spawns() {
    let (_root, worker) = fixture("ok()");
    let abandoned = worker
        .probe(Duration::from_secs(3), std::future::ready(()))
        .await;
    assert_eq!(abandoned.unwrap_err(), BrowserWorkerError::Cancelled);
    assert!(worker.process.lock().await.is_none());
    let result = worker
        .probe(Duration::from_secs(3), pending())
        .await
        .unwrap();
    assert!(!result.browser_reused);
    let temp = worker
        .process
        .lock()
        .await
        .as_ref()
        .unwrap()
        ._temp
        .path()
        .to_path_buf();
    assert!(temp.is_dir());
    worker.shutdown().await;
    assert!(!temp.exists());
}
