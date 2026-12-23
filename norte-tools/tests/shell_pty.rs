//! Integration tests for interactive PTY execution, virtual screens, cursors,
//! resize, Ctrl+C interrupt, secrets redaction, and explicit unsupported mode.
#![cfg(all(unix, not(target_arch = "wasm32")))]

use std::time::Duration;

use norte_core::{Cancellation, ToolContext};
use norte_tools::{
    PtyLimits, PtyOptions, PtySize, ShellCode, ShellControlKey, ShellHandle, ShellLimits,
    ShellProjection, ShellRequest, ShellStart, ShellTool, TerminalControlError, TerminalView,
};

fn pty_tool(pty: PtyLimits) -> ShellTool {
    ShellTool::new().with_limits(ShellLimits {
        default_timeout: Duration::from_secs(30),
        grace: Duration::from_millis(400),
        drain: Duration::from_millis(400),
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
) -> Result<(String, u64), String> {
    let mut cursor = 0_u64;
    let mut acc = String::new();
    let cancel = Cancellation::new();
    for _ in 0..80 {
        let proj = reader.read(cursor, None, TerminalView::Text);
        if let ShellProjection::Text {
            text, next_cursor, ..
        } = proj
        {
            acc.push_str(&text);
            cursor = next_cursor;
            if acc.contains(needle) {
                return Ok((acc, cursor));
            }
        }
        let _ = reader
            .wait_output(cursor, Duration::from_millis(100), &cancel)
            .await;
    }
    Err(format!("timed out waiting for `{needle}`; saw `{acc}`"))
}

#[tokio::test]
async fn pty_disabled_by_default_fails_explicitly() {
    let tool = ShellTool::new();
    let request = ShellRequest::shell("echo no").with_pty(PtyOptions::default());
    let start = tool
        .start(&request, &ToolContext::new(), Cancellation::new())
        .await
        .expect("start");
    let ShellStart::Failed(output) = start else {
        panic!("expected explicit failure when PTY is disabled");
    };
    assert_eq!(output.code, ShellCode::Unsupported);
}

#[tokio::test]
async fn pty01_isatty_and_pty02_persistent_state() {
    let tool = pty_tool(enabled_pty());
    let request = ShellRequest::shell("exec sh -i").with_pty(PtyOptions::default());
    let handle = start(&tool, &request).await.expect("start pty");
    let reader = handle.terminal_reader().expect("terminal reader");

    handle
        .write_input(b"test -t 0 && test -t 1 && echo IS_TTY_YES\n".to_vec())
        .expect("write");
    let (_, _) = wait_for_text(&reader, "IS_TTY_YES").await.expect("isatty");

    handle
        .write_input(b"MY_VAR=north-pty-42\n".to_vec())
        .expect("write");
    handle
        .write_input(b"echo VAL:$MY_VAR\n".to_vec())
        .expect("write");
    wait_for_text(&reader, "VAL:north-pty-42")
        .await
        .expect("state");

    handle.send_key(ShellControlKey::CtrlD).expect("ctrl-d");
    let out = handle.wait().await;
    assert_eq!(out.code, ShellCode::Success);
    assert_eq!(out.stderr, "");
}

#[tokio::test]
async fn pty03_cursor_incremental_and_gap_detection() {
    let limits = ShellLimits {
        max_output_bytes: 64,
        pty: enabled_pty(),
        ..ShellLimits::default()
    };
    let tool = ShellTool::new().with_limits(limits);
    let request = ShellRequest::shell("printf '%0120d' 1").with_pty(PtyOptions::default());
    let handle = start(&tool, &request).await.expect("start");
    let reader = handle.terminal_reader().expect("reader");
    let out = handle.wait().await;
    assert_eq!(out.code, ShellCode::Success);

    let proj = reader.read(0, None, TerminalView::Raw);
    assert!(matches!(
        proj,
        ShellProjection::Raw {
            gap: true,
            eof: true,
            ..
        }
    ));
}

#[tokio::test]
async fn pty04_write_limit_and_pty05_resize_and_pty06_screen() {
    let pty = PtyLimits {
        max_write_bytes: 64,
        ..enabled_pty()
    };
    let tool = pty_tool(pty);
    let request = ShellRequest::shell("exec sh -i").with_pty(PtyOptions {
        size: Some(PtySize { rows: 24, cols: 80 }),
        term: Some("xterm-256color".to_owned()),
    });
    let handle = start(&tool, &request).await.expect("start");
    let reader = handle.terminal_reader().expect("reader");

    assert_eq!(
        handle.write_input(vec![b'a'; 65]),
        Err(TerminalControlError::WriteTooLarge { limit: 64 })
    );

    handle
        .resize(PtySize {
            rows: 40,
            cols: 120,
        })
        .expect("resize");
    handle.write_input(b"stty size\n".to_vec()).expect("write");
    wait_for_text(&reader, "40 120").await.expect("resized");

    handle
        .write_input(b"printf '\\033[2J\\033[1;1HSCREEN-OK\\033[2;3HROW2'\n".to_vec())
        .expect("write");
    wait_for_text(&reader, "ROW2").await.expect("ansi");
    let screen = reader.read(0, None, TerminalView::Screen);
    let ShellProjection::Screen {
        contents,
        rows,
        cols,
        ..
    } = screen
    else {
        panic!("expected screen projection");
    };
    assert_eq!((rows, cols), (40, 120));
    assert!(contents.contains("SCREEN-OK"), "screen: {contents}");
    assert!(contents.contains("ROW2"), "screen: {contents}");

    handle.cancel();
    let out = handle.wait().await;
    assert_eq!(out.code, ShellCode::Cancelled);
}

#[tokio::test]
async fn pty07_interrupt_stops_command_without_killing_shell() {
    let tool = pty_tool(enabled_pty());
    let request = ShellRequest::shell("exec sh -i").with_pty(PtyOptions::default());
    let handle = start(&tool, &request).await.expect("start");
    let reader = handle.terminal_reader().expect("reader");

    handle
        .write_input(b"sleep 30; echo AFTER_SLEEP\n".to_vec())
        .expect("write");
    tokio::time::sleep(Duration::from_millis(120)).await;
    handle.interrupt().expect("ctrl-c");
    tokio::time::sleep(Duration::from_millis(120)).await;
    handle
        .write_input(b"echo STILL_ALIVE\n".to_vec())
        .expect("write");
    wait_for_text(&reader, "STILL_ALIVE")
        .await
        .expect("shell survived interrupt");

    handle.cancel();
    let out = handle.wait().await;
    assert_eq!(out.code, ShellCode::Cancelled);
}

#[tokio::test]
async fn pty15_secrets_are_redacted_across_raw_text_and_screen() {
    let secret = "SUPER_SECRET_PTY_TOKEN_987654";
    let tool = pty_tool(enabled_pty()).with_secrets([secret]);
    let request = ShellRequest::shell(format!("printf 'pre-{secret}-post\\n'"))
        .with_pty(PtyOptions::default());
    let handle = start(&tool, &request).await.expect("start");
    let reader = handle.terminal_reader().expect("reader");
    let out = handle.wait().await;
    assert!(!out.stdout.contains(secret));
    assert!(out.stdout.contains("[redacted]"));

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
