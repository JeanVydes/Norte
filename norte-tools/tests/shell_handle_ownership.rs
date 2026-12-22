//! Deterministic ownership, drop, group-exit, and merged-snapshot tests for [`norte_tools::ShellHandle`].
#![cfg(not(target_arch = "wasm32"))]

#[cfg(unix)]
use std::path::{Path, PathBuf};
use std::time::Duration;
#[cfg(unix)]
use std::time::{SystemTime, UNIX_EPOCH};

use norte_core::{Cancellation, ToolContext};
use norte_tools::{ShellCode, ShellLimits, ShellRequest, ShellStart, ShellTool};

#[cfg(unix)]
struct TempDir(PathBuf);

#[cfg(unix)]
impl TempDir {
    fn new(tag: &str) -> std::io::Result<Self> {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let path =
            std::env::temp_dir().join(format!("norte-shell-{tag}-{}-{nanos}", std::process::id()));
        std::fs::create_dir_all(&path)?;
        Ok(Self(path))
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

#[cfg(unix)]
impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn tool(grace_ms: u64, drain_ms: u64) -> ShellTool {
    ShellTool::new().with_limits(ShellLimits {
        default_timeout: Duration::from_secs(30),
        grace: Duration::from_millis(grace_ms),
        drain: Duration::from_millis(drain_ms),
        ..ShellLimits::default()
    })
}

#[cfg(unix)]
async fn wait_for(path: &Path) -> bool {
    for _ in 0..200 {
        if path.exists() {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    false
}

async fn start(
    tool: &ShellTool,
    request: &ShellRequest,
) -> Result<norte_tools::ShellHandle, String> {
    match tool
        .start(request, &ToolContext::new(), Cancellation::new())
        .await
        .map_err(|err| format!("start failed: {err}"))?
    {
        ShellStart::Started(handle) => Ok(handle),
        ShellStart::Failed(output) => Err(format!("expected started handle, got {output:?}")),
    }
}

#[cfg(unix)]
#[tokio::test]
async fn dropping_handle_before_wait_kills_descendant() {
    let dir = TempDir::new("drop-before-wait").expect("tempdir");
    let ready = dir.path().join("ready");
    let late = dir.path().join("late");
    let script = format!(
        "(trap '' TERM; touch '{}'; sleep 1; touch '{}') >/dev/null 2>&1 & sleep 30",
        ready.display(),
        late.display()
    );
    let handle = start(&tool(400, 400), &ShellRequest::shell(script))
        .await
        .expect("start");
    assert!(wait_for(&ready).await, "descendant did not start");
    drop(handle);

    tokio::time::sleep(Duration::from_millis(1200)).await;
    assert!(!late.exists(), "descendant survived handle drop");
}

#[cfg(unix)]
#[tokio::test]
async fn dropping_polled_wait_future_kills_descendant() {
    let dir = TempDir::new("drop-polled-wait").expect("tempdir");
    let ready = dir.path().join("ready");
    let late = dir.path().join("late");
    let script = format!(
        "(trap '' TERM; touch '{}'; sleep 1; touch '{}') >/dev/null 2>&1 & sleep 30",
        ready.display(),
        late.display()
    );
    let handle = start(&tool(400, 400), &ShellRequest::shell(script))
        .await
        .expect("start");
    assert!(wait_for(&ready).await, "descendant did not start");

    let mut fut = Box::pin(handle.wait());
    let _ = tokio::time::timeout(Duration::from_millis(80), &mut fut).await;
    drop(fut);

    tokio::time::sleep(Duration::from_millis(1200)).await;
    assert!(!late.exists(), "descendant survived dropped wait future");
}

#[cfg(unix)]
#[tokio::test]
async fn dropping_wait_future_during_grace_period_kills_descendant() {
    let dir = TempDir::new("drop-during-grace").expect("tempdir");
    let ready = dir.path().join("ready");
    let term_seen = dir.path().join("term-seen");
    let late = dir.path().join("late");
    let script = format!(
        "(trap '' TERM; touch '{}'; sleep 1; touch '{}') >/dev/null 2>&1 & \
         trap 'touch \"{}\"; sleep 5' TERM; sleep 30",
        ready.display(),
        late.display(),
        term_seen.display()
    );
    let handle = start(&tool(5000, 400), &ShellRequest::shell(script))
        .await
        .expect("start");
    assert!(wait_for(&ready).await, "descendant did not start");
    handle.cancel();

    let mut fut = Box::pin(handle.wait());
    let poll = tokio::time::timeout(Duration::from_millis(150), &mut fut).await;
    assert!(poll.is_err(), "wait should still be inside grace period");
    assert!(wait_for(&term_seen).await, "leader did not observe SIGTERM");
    drop(fut);

    tokio::time::sleep(Duration::from_millis(1200)).await;
    assert!(
        !late.exists(),
        "descendant survived drop during grace period"
    );
}

#[cfg(unix)]
#[tokio::test]
async fn c8_1_r01_stdout_finishes_while_stderr_times_out_never_panics() {
    // Stdout closes immediately while a grandchild keeps stderr open past drain.
    // Re-polling an already-consumed stdout JoinHandle would panic.
    let script = "echo out-done; (exec >/dev/null; sleep 5) & exec 1>&-; exit 0";
    let handle = start(&tool(400, 120), &ShellRequest::shell(script))
        .await
        .expect("start");
    let output = tokio::time::timeout(Duration::from_secs(5), handle.wait())
        .await
        .expect("wait must settle without panic or hang");
    assert!(
        output.stdout.contains("out-done"),
        "stdout: {:?}",
        output.stdout
    );
}

#[cfg(unix)]
#[tokio::test]
async fn dropping_wait_future_during_stream_drain_kills_pipe_holder() {
    let dir = TempDir::new("drop-during-drain").expect("tempdir");
    let ready = dir.path().join("ready");
    let late = dir.path().join("late");
    let script = format!(
        "(trap '' TERM; touch '{}'; sleep 1; touch '{}') & exit 0",
        ready.display(),
        late.display()
    );
    let handle = start(&tool(400, 5000), &ShellRequest::shell(script))
        .await
        .expect("start");
    assert!(wait_for(&ready).await, "pipe holder did not start");

    let mut fut = Box::pin(handle.wait());
    let poll = tokio::time::timeout(Duration::from_millis(150), &mut fut).await;
    assert!(poll.is_err(), "wait should still be draining open pipes");
    drop(fut);

    tokio::time::sleep(Duration::from_millis(1200)).await;
    assert!(!late.exists(), "pipe holder survived drop during drain");
}

#[cfg(unix)]
#[tokio::test]
async fn normal_exit_kills_redirected_descendant_in_group() {
    let dir = TempDir::new("normal-exit-group").expect("tempdir");
    let ready = dir.path().join("ready");
    let late = dir.path().join("late");
    let script = format!(
        "(trap '' TERM; touch '{}'; sleep 1; touch '{}') >/dev/null 2>&1 & exit 0",
        ready.display(),
        late.display()
    );
    let handle = start(&tool(400, 400), &ShellRequest::shell(script))
        .await
        .expect("start");
    assert!(wait_for(&ready).await, "descendant did not start");
    let output = handle.wait().await;
    assert_eq!(output.code, ShellCode::Success);

    tokio::time::sleep(Duration::from_millis(1200)).await;
    assert!(
        !late.exists(),
        "redirected descendant survived normal leader exit"
    );
}

#[tokio::test]
async fn snapshot_and_detached_output_respect_merge_stderr() {
    let mut request = ShellRequest::shell("echo out-line; echo err-line >&2; sleep 30");
    request.merge_stderr = true;
    let handle = start(&tool(400, 400), &request).await.expect("start");

    let mut snap = handle.snapshot();
    for _ in 0..100 {
        if snap.stdout.contains("out-line") && snap.stdout.contains("err-line") {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
        snap = handle.snapshot();
    }
    assert!(
        snap.stdout.contains("out-line"),
        "missing stdout in merged snapshot"
    );
    assert!(
        snap.stdout.contains("err-line"),
        "missing stderr in merged snapshot"
    );
    assert_eq!(snap.stderr, "", "merged snapshot stderr must be empty");

    let detached = handle.detached_output();
    assert!(detached.stdout.contains("out-line"));
    assert!(detached.stdout.contains("err-line"));
    assert_eq!(detached.stderr, "");

    handle.cancel();
    let final_out = handle.wait().await;
    assert_eq!(final_out.code, ShellCode::Cancelled);
    assert_eq!(final_out.stderr, "");
}
