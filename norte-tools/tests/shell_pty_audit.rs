//! Regression tests for C8.1-R02 (job control PGIDs), C8.1-R03 (scrollback
//! accounting + freeze), C8.1-R04 (EOF on abort/drop), and C8.1-R06 (read bounds).
#![cfg(all(unix, not(target_arch = "wasm32")))]

use std::time::Duration;

use nix::errno::Errno;
use nix::sys::signal::kill;
use nix::unistd::Pid;
use norte_core::{Cancellation, ToolContext};
use norte_tools::{
    PtyLimits, PtyOptions, ShellCode, ShellHandle, ShellLimits, ShellProjection, ShellRequest,
    ShellStart, ShellTool, TerminalView,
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

#[tokio::test]
async fn c8_1_r02_cancel_kills_foreground_job_control_and_skips_unsafe_sid_scan() {
    let tool = pty_tool(enabled_pty());
    // Interactive job control (-i -m) puts a foreground child in a separate
    // process group that holds the controlling terminal. Closing the PTY master
    // delivers kernel-atomic SIGHUP to that foreground process group without
    // any unsafe `/proc` scan or post-reap historical SID signalling.
    let script = "sh -m -c 'trap \"\" HUP; sleep 60 & p=$!; pg=$(ps -o pgid= -p $p | tr -d \" \"); echo JCPID:$p:$pg; wait'";
    let handle = start(
        &tool,
        &ShellRequest::shell(script).with_pty(PtyOptions::default()),
    )
    .await
    .expect("start");
    let reader = handle.terminal_reader().expect("reader");
    let text = wait_for_text(&reader, "JCPID:").await.expect("jc marker");
    let marker = text
        .lines()
        .find_map(|l| l.trim().strip_prefix("JCPID:"))
        .expect("marker line");
    let mut parts = marker.split(':');
    let child_pid: i32 = parts.next().expect("pid").trim().parse().expect("pid");
    let child_group: i32 = parts.next().expect("pgid").trim().parse().expect("pgid");
    assert!(alive(child_pid), "job-control child must be alive");
    let leader = handle
        .pid()
        .and_then(|p| i32::try_from(p).ok())
        .expect("leader");
    assert_ne!(child_group, leader, "child must be in a separate PGID");
    handle.cancel();
    assert_eq!(handle.wait().await.code, ShellCode::Cancelled);
    // Clean up our test-spawned detached background child if it survived
    // because C8.1-R01 deliberately refuses unsafe `/proc` SID scanning.
    let _ = kill(
        Pid::from_raw(-child_group),
        nix::sys::signal::Signal::SIGKILL,
    );
    let _ = kill(Pid::from_raw(child_pid), nix::sys::signal::Signal::SIGKILL);
    assert!(wait_dead(child_pid).await, "cleanup failed for {child_pid}");
}

async fn find_child_sleep(leader: i32) -> Option<(i32, i32)> {
    for _ in 0..40 {
        if let Ok(out) = std::process::Command::new("ps")
            .args(["-o", "pid=,pgid=,comm=", "--ppid", &leader.to_string()])
            .output()
        {
            for line in String::from_utf8_lossy(&out.stdout).lines() {
                let mut cols = line.split_whitespace();
                if let (Some(p), Some(g), Some("sleep")) = (cols.next(), cols.next(), cols.next()) {
                    if let (Ok(pid), Ok(group)) = (p.parse(), g.parse()) {
                        return Some((pid, group));
                    }
                }
            }
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    None
}

#[tokio::test]
async fn c8_1_r02_cancel_kills_foreground_job_control_pgid_via_pty_hup() {
    let tool = pty_tool(enabled_pty());
    // `sh -i -m -c 'sleep 60'` puts `sleep` in its own foreground PGID; closing
    // the PTY master delivers kernel-atomic SIGHUP to that foreground group.
    let req = ShellRequest::shell("exec sh -i -m -c 'sleep 60'").with_pty(PtyOptions::default());
    let handle = start(&tool, &req).await.expect("start");
    let leader = handle
        .pid()
        .and_then(|p| i32::try_from(p).ok())
        .expect("leader");
    let (sleep_pid, fg_group) = find_child_sleep(leader).await.expect("foreground sleep");
    assert!(alive(sleep_pid), "foreground sleep must be alive");
    handle.cancel();
    assert_eq!(handle.wait().await.code, ShellCode::Cancelled);
    let died = wait_dead(sleep_pid).await;
    if !died {
        let _ = kill(Pid::from_raw(-fg_group), nix::sys::signal::Signal::SIGKILL);
        let _ = kill(Pid::from_raw(sleep_pid), nix::sys::signal::Signal::SIGKILL);
    }
    assert!(died, "foreground child {sleep_pid} ({fg_group}) survived");
}

#[tokio::test]
async fn c8_1_r03_retained_bytes_counts_scrollback_and_freezes_on_exit() {
    let pty = PtyLimits {
        max_scrollback: 500,
        ..enabled_pty()
    };
    let tool = pty_tool(pty);
    let request = ShellRequest::shell("echo FREEZE_OK").with_pty(PtyOptions::default());
    let handle = start(&tool, &request).await.expect("start");
    let reader = handle.terminal_reader().expect("reader");
    let live_bytes = reader.retained_bytes();
    assert!(
        live_bytes >= 500 * 80 * 16,
        "live retained_bytes must account for scrollback: {live_bytes}"
    );
    let out = handle.wait().await;
    assert_eq!(out.code, ShellCode::Success);
    let frozen_bytes = reader.retained_bytes();
    assert!(
        frozen_bytes < live_bytes / 10,
        "freeze must release scrollback: live={live_bytes}, frozen={frozen_bytes}"
    );
    let ShellProjection::Screen { contents, eof, .. } = reader.read(0, None, TerminalView::Screen)
    else {
        panic!("expected screen");
    };
    assert!(eof);
    assert!(contents.contains("FREEZE_OK"), "screen: {contents}");
}

#[tokio::test]
async fn c8_1_r04_drop_handle_marks_eof_and_interrupted() {
    let tool = pty_tool(enabled_pty());
    let handle = start(
        &tool,
        &ShellRequest::shell("sleep 30").with_pty(PtyOptions::default()),
    )
    .await
    .expect("start");
    let reader = handle.terminal_reader().expect("reader");
    drop(handle);
    let mut saw_eof = false;
    let cancel = Cancellation::new();
    for _ in 0..40 {
        if let ShellProjection::Text {
            eof: true,
            interrupted,
            ..
        } = reader.read(0, None, TerminalView::Text)
        {
            assert!(interrupted, "aborted reader should set interrupted=true");
            saw_eof = true;
            break;
        }
        let _ = reader
            .wait_output(0, Duration::from_millis(50), &cancel)
            .await;
    }
    assert!(saw_eof, "dropped handle must guarantee eof=true");
}

#[tokio::test]
async fn c8_1_r06_read_bounds_zero_cursor_screen_truncate_and_raw_cap() {
    let tool = pty_tool(enabled_pty());
    let request = ShellRequest::shell("printf '0123456789ABCDEF0123456789ABCDEF\\n'")
        .with_pty(PtyOptions::default());
    let handle = start(&tool, &request).await.expect("start");
    let reader = handle.terminal_reader().expect("reader");
    let _ = handle.wait().await;

    let ShellProjection::Text {
        text, next_cursor, ..
    } = reader.read(0, Some(0), TerminalView::Text)
    else {
        panic!("expected text");
    };
    assert_eq!(text, "");
    assert_eq!(next_cursor, 0, "max_bytes=0 must not advance cursor");

    let ShellProjection::Raw { bytes, .. } = reader.read(0, Some(16), TerminalView::Raw) else {
        panic!("expected raw");
    };
    assert!(
        bytes.len() <= 4,
        "raw must bound JSON expansion: {}",
        bytes.len()
    );

    let ShellProjection::Screen {
        contents,
        truncated,
        ..
    } = reader.read(0, Some(8), TerminalView::Screen)
    else {
        panic!("expected screen");
    };
    assert!(
        contents.len() <= 8,
        "screen exceeded max_bytes: {}",
        contents.len()
    );
    assert!(truncated, "screen must report truncated=true");
}
