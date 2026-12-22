//! Owned [`ShellHandle`] lifecycle tests: detach snapshots, cancellation,
//! deadlines, and SIGTERM-ignoring process groups.

use super::super::*;
use super::shared::*;

async fn start_handle(tool: &ShellTool, context: &ToolContext, req: &ShellRequest) -> ShellHandle {
    match tool
        .start(req, context, context.cancellation())
        .await
        .expect("start")
    {
        ShellStart::Started(handle) => handle,
        ShellStart::Failed(output) => panic!("expected Started handle, got {:?}", output.code),
    }
}

#[tokio::test]
async fn a_detached_handle_reports_snapshot_and_runs_to_completion() {
    let dir = temp_dir("detached-handle");
    let later = dir.join("later");
    let tool = ShellTool::new();
    let sink = Arc::new(Echo::default());
    let context = ToolContext::new().with_progress(sink.clone());
    let script = format!("echo before; sleep 0.25; touch {}", later.display());
    let handle = start_handle(&tool, &context, &request(&script)).await;

    wait_for_progress(&sink, "before").await;
    let output = handle.detached_output();
    assert_eq!(output.code, ShellCode::Detached);
    assert_eq!(output.stdout, "before\n");
    assert!(!later.exists());

    let final_output = handle.wait().await;
    assert_eq!(final_output.code, ShellCode::Success);
    assert!(later.exists(), "the owned process kept running to exit");
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn direct_executor_rejects_detach_without_spawning() {
    let dir = temp_dir("detached-rejected");
    let marker = dir.join("marker");
    let tool = ShellTool::new();
    let script = format!("touch {}", marker.display());
    let output = tool
        .call(request(&script).with_detach())
        .await
        .expect("execute");
    assert_eq!(structured(&output)["code"], "invalid_input");
    assert!(!marker.exists(), "nothing was spawned");
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn a_started_handle_returns_immediately_and_survives_until_wait() {
    let dir = temp_dir("detached-start");
    let later = dir.join("later");
    let tool = ShellTool::new();
    let script = format!("sleep 0.3; touch {}", later.display());

    let started = Instant::now();
    let handle = start_handle(&tool, &ToolContext::new(), &request(&script).with_detach()).await;
    assert!(started.elapsed() < Duration::from_millis(200));

    let output = handle.detached_output();
    assert_eq!(output.code, ShellCode::Detached);
    assert_eq!(output.stdout, "");

    let final_output = handle.wait().await;
    assert_eq!(final_output.code, ShellCode::Success);
    assert!(later.exists());
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn a_detached_handle_is_still_ended_by_cancellation() {
    let dir = temp_dir("detached-cancel");
    let pid_file = dir.join("pid");
    let marker = dir.join("survived");
    let tool = ShellTool::new();
    let context = ToolContext::new();
    let cancel = context.cancellation();
    let script = format!(
        "echo $$ > {}; sleep 1; touch {}",
        pid_file.display(),
        marker.display()
    );

    let handle = start_handle(&tool, &context, &request(&script).with_detach()).await;
    assert_eq!(handle.detached_output().code, ShellCode::Detached);
    wait_for(&pid_file).await;
    cancel.cancel();

    let output = handle.wait().await;
    assert_eq!(output.code, ShellCode::Cancelled);
    assert!(!marker.exists());
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn a_detached_handle_still_reaches_its_time_bound() {
    let dir = temp_dir("detached-deadline");
    let marker = dir.join("survived");
    let limits = ShellLimits {
        default_timeout: Duration::from_millis(200),
        grace: Duration::from_millis(100),
        ..ShellLimits::default()
    };
    let tool = ShellTool::new().with_limits(limits);
    let script = format!("sleep 1; touch {}", marker.display());

    let handle = start_handle(&tool, &ToolContext::new(), &request(&script).with_detach()).await;
    assert_eq!(handle.detached_output().code, ShellCode::Detached);

    let output = handle.wait().await;
    assert_eq!(output.code, ShellCode::Timeout);
    assert!(!marker.exists());
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn a_detached_handle_that_ignores_term_is_still_killed() {
    let dir = temp_dir("detached-ignores-term");
    let pid_file = dir.join("pid");
    let marker = dir.join("survived");
    let limits = ShellLimits {
        grace: Duration::from_millis(100),
        ..ShellLimits::default()
    };
    let tool = ShellTool::new().with_limits(limits);
    let context = ToolContext::new();
    let cancel = context.cancellation();
    let script = format!(
        "echo $$ > {}; trap '' TERM; sleep 1; touch {}",
        pid_file.display(),
        marker.display()
    );

    let handle = start_handle(&tool, &context, &request(&script).with_detach()).await;
    assert_eq!(handle.detached_output().code, ShellCode::Detached);
    wait_for(&pid_file).await;
    cancel.cancel();

    let output = handle.wait().await;
    assert_eq!(output.code, ShellCode::Cancelled);
    assert!(!marker.exists());
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn a_cancelled_context_never_spawns_the_process() {
    let dir = temp_dir("cancelled-first");
    let marker = dir.join("marker");
    let tool = ShellTool::new();
    let context = ToolContext::new();
    context.cancellation().cancel();
    let script = format!("touch {}", marker.display());
    let output = tool
        .call_with_context(&context, request(&script))
        .await
        .expect("execute");
    assert_eq!(structured(&output)["code"], "cancelled");
    assert!(!marker.exists(), "nothing was spawned");
    let _ = std::fs::remove_dir_all(&dir);
}
