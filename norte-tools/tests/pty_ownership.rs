//! Deterministic PTY identity, close/cancel during active I/O, and
//! interactive lifecycle regressions for C8.1-R01.
#![cfg(all(not(target_arch = "wasm32"), unix))]

use std::time::Duration;

use norte_core::{Cancellation, ToolContext};
use norte_tools::{
    PtyLimits, PtyOptions, PtySize, ShellCode, ShellControlKey, ShellLimits, ShellMode,
    ShellProjection, ShellRequest, ShellStart, ShellTool, TerminalView,
};

fn pty_tool(grace_ms: u64, drain_ms: u64) -> ShellTool {
    ShellTool::new().with_limits(ShellLimits {
        default_timeout: Duration::from_secs(30),
        grace: Duration::from_millis(grace_ms),
        drain: Duration::from_millis(drain_ms),
        pty: PtyLimits {
            enabled: true,
            ..PtyLimits::default()
        },
        ..ShellLimits::default()
    })
}

fn pty_request(script: impl Into<String>) -> ShellRequest {
    let mut req = ShellRequest::shell(script);
    req.mode = ShellMode::Pty;
    req.pty = Some(PtyOptions::default());
    req
}

async fn start(tool: &ShellTool, req: &ShellRequest) -> Result<norte_tools::ShellHandle, String> {
    match tool
        .start(req, &ToolContext::new(), Cancellation::new())
        .await
        .map_err(|err| format!("start failed: {err}"))?
    {
        ShellStart::Started(handle) => Ok(handle),
        ShellStart::Failed(out) => Err(format!("expected started PTY handle, got {out:?}")),
    }
}

#[tokio::test]
async fn pty_interactive_write_read_resize_ctrl_c_and_terminate() {
    let tool = pty_tool(400, 400);
    let handle = start(&tool, &pty_request("stty -echo; sh"))
        .await
        .expect("start pty");
    let reader = handle.terminal_reader().expect("terminal reader");
    let control = handle.terminal_control().expect("terminal control");

    control
        .resize(PtySize { rows: 30, cols: 90 })
        .expect("resize");
    control
        .write_input(b"echo PTY_READY\n".to_vec())
        .expect("write");

    let mut cursor = 0u64;
    let mut seen = String::new();
    for _ in 0..80 {
        match reader.read(cursor, Some(4096), TerminalView::Text) {
            ShellProjection::Text {
                text, next_cursor, ..
            } => {
                cursor = next_cursor;
                seen.push_str(&text);
            }
            ShellProjection::Raw { .. } | ShellProjection::Screen { .. } => {}
        }
        if seen.contains("PTY_READY") {
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert!(seen.contains("PTY_READY"), "missing PTY output: {seen:?}");

    // Start a blocking foreground command, interrupt with Ctrl-C, confirm shell stays alive.
    control
        .write_input(b"sleep 30; echo SHOULD_NOT_RUN\n".to_vec())
        .expect("start sleep");
    tokio::time::sleep(Duration::from_millis(120)).await;
    control.send_key(ShellControlKey::CtrlC).expect("ctrl-c");
    tokio::time::sleep(Duration::from_millis(120)).await;
    control
        .write_input(b"echo STILL_ALIVE\n".to_vec())
        .expect("echo alive");

    for _ in 0..80 {
        match reader.read(cursor, Some(4096), TerminalView::Text) {
            ShellProjection::Text {
                text, next_cursor, ..
            } => {
                cursor = next_cursor;
                seen.push_str(&text);
            }
            ShellProjection::Raw { .. } | ShellProjection::Screen { .. } => {}
        }
        if seen.contains("STILL_ALIVE") {
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert!(
        seen.contains("STILL_ALIVE"),
        "shell died on Ctrl-C: {seen:?}"
    );
    assert!(!seen.contains("SHOULD_NOT_RUN"));

    handle.cancel();
    let out = tokio::time::timeout(Duration::from_secs(5), handle.wait())
        .await
        .expect("wait settled");
    assert_eq!(out.code, ShellCode::Cancelled);
}

#[tokio::test]
async fn pty_cancel_and_drop_during_active_io_never_hangs_or_signals_unrelated() {
    // Spawn an unrelated process to ensure cancellation/drop never signals outside our group.
    let mut unrelated = tokio::process::Command::new("sleep");
    unrelated.arg("30").kill_on_drop(true);
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        unrelated.as_std_mut().process_group(0);
    }
    let mut victim = unrelated.spawn().expect("spawn unrelated");

    let tool = pty_tool(300, 300);
    let handle = start(&tool, &pty_request("while :; do echo STREAM_TICK; done"))
        .await
        .expect("start pty");
    let reader = handle.terminal_reader().expect("terminal reader");
    let control = handle.terminal_control().expect("terminal control");
    let _ = control.write_input(b"ignored-input\n".to_vec());

    // Start waiting for output in parallel, then cancel and drop the handle future.
    let waiter_reader = reader.clone();
    let waiter = tokio::spawn(async move {
        waiter_reader
            .wait_output(u64::MAX, Duration::from_secs(5), &Cancellation::new())
            .await
    });
    tokio::time::sleep(Duration::from_millis(80)).await;
    handle.cancel();
    let out = tokio::time::timeout(Duration::from_secs(5), handle.wait())
        .await
        .expect("PTY cancel must settle quickly");
    assert_eq!(out.code, ShellCode::Cancelled);

    // Waiting reader must wake up promptly on EOF/freeze (no lost wakeup).
    let woke = tokio::time::timeout(Duration::from_secs(2), waiter)
        .await
        .expect("reader waiter must wake on close")
        .expect("join waiter");
    assert!(woke, "reader must wake on EOF after close");
    let proj = reader.read(reader.cursor(), Some(16), TerminalView::Text);
    assert!(
        matches!(proj, ShellProjection::Text { eof: true, .. }),
        "reader must observe EOF after close, got {proj:?}"
    );

    assert!(
        victim.try_wait().expect("try_wait victim").is_none(),
        "unrelated process must never be signalled"
    );
    let _ = victim.kill().await;
    let _ = victim.wait().await;
}
