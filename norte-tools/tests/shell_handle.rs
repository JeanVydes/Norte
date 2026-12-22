//! Integration tests for owned [`norte_tools::ShellHandle`] lifecycle and group cleanup.
#![cfg(not(target_arch = "wasm32"))]

use std::time::Duration;

use norte_core::{Cancellation, ToolContext};
use norte_tools::{ShellCode, ShellLimits, ShellRequest, ShellStart, ShellTool};

#[tokio::test]
async fn handle_survives_caller_token_and_cancels_explicitly() {
    let tool = ShellTool::new().with_limits(ShellLimits {
        default_timeout: Duration::from_secs(30),
        grace: Duration::from_millis(200),
        drain: Duration::from_millis(500),
        ..ShellLimits::default()
    });
    let caller_token = Cancellation::new();
    let process_token = Cancellation::new();
    let context = ToolContext::new().with_cancellation(caller_token.clone());
    let request = ShellRequest::shell("echo ready; sleep 30").with_detach();

    let ShellStart::Started(handle) = tool
        .start(&request, &context, process_token.clone())
        .await
        .expect("start failed")
    else {
        panic!("expected started handle");
    };

    caller_token.cancel();
    tokio::time::sleep(Duration::from_millis(120)).await;
    assert!(!handle.is_cancelled());

    let snap = handle.snapshot();
    assert!(snap.stdout.contains("ready"));

    handle.cancel();
    let output = handle.wait().await;
    assert_eq!(output.code, ShellCode::Cancelled);
}

#[tokio::test]
async fn handle_captures_separate_stdout_stderr_and_stdin() {
    let tool = ShellTool::new();
    let request = ShellRequest::shell("cat; echo err-line >&2").with_stdin("in-line\n");
    let context = ToolContext::new();
    let ShellStart::Started(handle) = tool
        .start(&request, &context, Cancellation::new())
        .await
        .expect("start failed")
    else {
        panic!("expected started handle");
    };
    let output = handle.wait().await;
    assert_eq!(output.code, ShellCode::Success);
    assert_eq!(output.exit_code, Some(0));
    assert!(output.stdout.contains("in-line"));
    assert!(output.stderr.contains("err-line"));
}

#[cfg(unix)]
#[tokio::test]
async fn handle_sigterm_leader_still_kills_ignoring_descendant() {
    let dir = std::env::temp_dir().join(format!(
        "norte-shell-handle-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("clock")
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).expect("create tempdir");
    let ready = dir.join("ready");
    let late = dir.join("late");
    let script = format!(
        "(trap '' TERM; touch '{}'; sleep 1; touch '{}') >/dev/null 2>&1 & \
         trap 'exit 0' TERM; sleep 30",
        ready.display(),
        late.display()
    );
    let tool = ShellTool::new().with_limits(ShellLimits {
        default_timeout: Duration::from_secs(30),
        grace: Duration::from_millis(400),
        drain: Duration::from_millis(400),
        ..ShellLimits::default()
    });
    let request = ShellRequest::shell(script);
    let ShellStart::Started(handle) = tool
        .start(&request, &ToolContext::new(), Cancellation::new())
        .await
        .expect("start failed")
    else {
        panic!("expected started handle");
    };

    for _ in 0..100 {
        if ready.exists() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(ready.exists(), "descendant did not start");

    handle.cancel();
    let output = handle.wait().await;
    assert_eq!(output.code, ShellCode::Cancelled);

    tokio::time::sleep(Duration::from_millis(1200)).await;
    let late_exists = late.exists();
    let _ = std::fs::remove_dir_all(&dir);
    assert!(
        !late_exists,
        "descendant ignoring SIGTERM survived leader exit"
    );
}
