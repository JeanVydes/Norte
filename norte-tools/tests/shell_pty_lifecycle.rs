//! Lifecycle, ownership, backpressure, redaction, and detached-control tests
//! for interactive PTY execution.
#![cfg(all(unix, not(target_arch = "wasm32")))]

use std::time::Duration;

use nix::errno::Errno;
use nix::sys::signal::kill;
use nix::unistd::Pid;
use norte_core::{Cancellation, ToolContext};
use norte_tools::{
    PtyLimits, PtyOptions, ShellCode, ShellControlKey, ShellHandle, ShellLimits, ShellProjection,
    ShellRequest, ShellStart, ShellTool, TerminalControlError, TerminalView,
};

fn pty_tool(pty: PtyLimits) -> ShellTool {
    ShellTool::new().with_limits(ShellLimits {
        default_timeout: Duration::from_secs(30),
        grace: Duration::from_millis(250),
        drain: Duration::from_millis(250),
        pty,
        ..ShellLimits::default()
    })
}

fn enabled_pty() -> PtyLimits {
    PtyLimits {
        enabled: true,
        ..PtyLimits::default()
    }
}

fn alive(pid: i32) -> bool {
    matches!(kill(Pid::from_raw(pid), None), Ok(()) | Err(Errno::EPERM))
}

async fn wait_dead(pid: i32) -> bool {
    for _ in 0..80 {
        if !alive(pid) {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    false
}

async fn start(tool: &ShellTool, request: &ShellRequest) -> Result<ShellHandle, String> {
    match tool
        .start(request, &ToolContext::new(), Cancellation::new())
        .await
        .map_err(|err| format!("start failed: {err}"))?
    {
        ShellStart::Started(handle) => Ok(handle),
        ShellStart::Failed(output) => Err(format!("expected started handle, got {output:?}")),
    }
}

async fn wait_for_text(
    reader: &norte_tools::TerminalReader,
    needle: &str,
) -> Result<String, String> {
    let mut cursor = 0_u64;
    let mut acc = String::new();
    let cancel = Cancellation::new();
    for _ in 0..80 {
        if let ShellProjection::Text {
            text, next_cursor, ..
        } = reader.read(cursor, None, TerminalView::Text)
        {
            acc.push_str(&text);
            cursor = next_cursor;
            if acc.contains(needle) {
                return Ok(acc);
            }
        }
        let _ = reader
            .wait_output(cursor, Duration::from_millis(100), &cancel)
            .await;
    }
    Err(format!("timed out waiting for `{needle}`; saw `{acc}`"))
}

fn parse_marker_pid(text: &str, prefix: &str) -> Option<i32> {
    text.lines().find_map(|line| {
        line.trim()
            .strip_prefix(prefix)
            .and_then(|rest| rest.trim().parse::<i32>().ok())
    })
}

#[tokio::test]
async fn pty08_cancel_kills_pty_group_and_descendant() {
    let tool = pty_tool(enabled_pty());
    let request =
        ShellRequest::shell("sleep 60 & echo GPID:$!; wait").with_pty(PtyOptions::default());
    let handle = start(&tool, &request).await.expect("start");
    let reader = handle.terminal_reader().expect("reader");
    let text = wait_for_text(&reader, "GPID:").await.expect("child pid");
    let gpid = parse_marker_pid(&text, "GPID:").expect("parse gpid");
    assert!(alive(gpid), "grandchild should be alive before cancel");

    handle.cancel();
    let out = handle.wait().await;
    assert_eq!(out.code, ShellCode::Cancelled);
    assert!(wait_dead(gpid).await, "grandchild {gpid} survived cancel");
}

#[tokio::test]
async fn pty11_dropping_pty_handle_and_wait_future_kills_descendant() {
    let tool = pty_tool(enabled_pty());
    let request =
        ShellRequest::shell("sleep 60 & echo GPID:$!; wait").with_pty(PtyOptions::default());

    let handle = start(&tool, &request).await.expect("start");
    let reader = handle.terminal_reader().expect("reader");
    let text = wait_for_text(&reader, "GPID:").await.expect("child pid");
    let gpid1 = parse_marker_pid(&text, "GPID:").expect("parse gpid1");
    drop(handle);
    assert!(
        wait_dead(gpid1).await,
        "grandchild {gpid1} survived handle drop"
    );

    let handle = start(&tool, &request).await.expect("start second");
    let reader = handle.terminal_reader().expect("reader second");
    let text = wait_for_text(&reader, "GPID:")
        .await
        .expect("child pid second");
    let gpid2 = parse_marker_pid(&text, "GPID:").expect("parse gpid2");
    {
        let mut fut = Box::pin(handle.wait());
        let _ = tokio::time::timeout(Duration::from_millis(60), &mut fut).await;
    }
    assert!(
        wait_dead(gpid2).await,
        "grandchild {gpid2} survived wait drop"
    );
}

#[tokio::test]
async fn pty04_backpressure_closed_and_pipe_not_pty() {
    let pipe_handle = start(&ShellTool::new(), &ShellRequest::shell("echo ok"))
        .await
        .expect("pipe start");
    assert_eq!(
        pipe_handle.write_input(b"x".to_vec()),
        Err(TerminalControlError::NotPty)
    );
    assert!(pipe_handle.terminal_control().is_none());
    let _ = pipe_handle.wait().await;

    let pty = PtyLimits {
        max_write_bytes: 32,
        max_pending_write_bytes: 32,
        ..enabled_pty()
    };
    let tool = pty_tool(pty);
    let request = ShellRequest::shell("sleep 5").with_pty(PtyOptions::default());
    let handle = start(&tool, &request).await.expect("start");
    let control = handle.terminal_control().expect("control");
    let mut saw_backpressure = false;
    for _ in 0..20 {
        if control.write_input(vec![b'x'; 24]) == Err(TerminalControlError::Backpressure) {
            saw_backpressure = true;
            break;
        }
    }
    assert!(
        saw_backpressure,
        "expected Backpressure with 32-byte budget"
    );
    handle.cancel();
    let _ = handle.wait().await;
    assert_eq!(
        control.write_input(b"after".to_vec()),
        Err(TerminalControlError::Closed)
    );
}

#[tokio::test]
async fn pty15_split_chunk_secret_is_redacted_across_views() {
    let secret = "SPLIT_PTY_SECRET_1234567890";
    let first = &secret[..12];
    let second = &secret[12..];
    let tool = pty_tool(enabled_pty()).with_secrets([secret]);
    let script = format!("printf 'a-{first}'; sleep 0.08; printf '{second}-b\\n'");
    let handle = start(
        &tool,
        &ShellRequest::shell(script).with_pty(PtyOptions::default()),
    )
    .await
    .expect("start");
    let reader = handle.terminal_reader().expect("reader");
    let out = handle.wait().await;
    assert!(!out.stdout.contains(secret));
    assert!(out.stdout.contains("[redacted]"));
    assert!(reader.retained_bytes() > 0);

    let ShellProjection::Raw { bytes, .. } = reader.read(0, None, TerminalView::Raw) else {
        panic!("expected raw");
    };
    let raw = String::from_utf8_lossy(&bytes);
    assert!(!raw.contains(secret));
    assert!(raw.contains("[redacted]"));

    let ShellProjection::Text { text, .. } = reader.read(0, None, TerminalView::Text) else {
        panic!("expected text");
    };
    assert!(!text.contains(secret));
    assert!(text.contains("[redacted]"));

    let ShellProjection::Screen { contents, .. } = reader.read(0, None, TerminalView::Screen)
    else {
        panic!("expected screen");
    };
    assert!(!contents.contains(secret));
    assert!(contents.contains("[redacted]"));
}

#[tokio::test]
async fn pty_initial_stdin_limit_fails_explicitly() {
    let pty = PtyLimits {
        max_write_bytes: 8,
        ..enabled_pty()
    };
    let tool = pty_tool(pty);
    let mut request = ShellRequest::shell("cat").with_pty(PtyOptions::default());
    request.stdin = Some("0123456789abcdef".to_owned());
    let start = tool
        .start(&request, &ToolContext::new(), Cancellation::new())
        .await
        .expect("start");
    let ShellStart::Failed(output) = start else {
        panic!("expected explicit failure for oversized initial PTY stdin");
    };
    assert_eq!(output.code, ShellCode::InvalidInput);
}

#[tokio::test]
async fn pty_terminal_control_works_while_wait_runs_elsewhere() {
    let tool = pty_tool(enabled_pty());
    let request = ShellRequest::shell("exec sh -i").with_pty(PtyOptions::default());
    let handle = start(&tool, &request).await.expect("start");
    let control = handle.terminal_control().expect("control");
    let reader = handle.terminal_reader().expect("reader");
    let waiter = tokio::spawn(async move { handle.wait().await });

    control
        .write_input(b"echo CONTROL_OK\n".to_vec())
        .expect("write");
    wait_for_text(&reader, "CONTROL_OK")
        .await
        .expect("control output");
    control.send_key(ShellControlKey::CtrlD).expect("ctrl-d");
    let out = waiter.await.expect("join");
    assert_eq!(out.code, ShellCode::Success);
    assert_eq!(
        control.write_input(b"late".to_vec()),
        Err(TerminalControlError::Closed)
    );
}
