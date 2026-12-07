//! One aspect of the shell tool, with the cases that pin it.

use super::super::*;
use super::shared::*;

#[tokio::test]
async fn a_detached_call_reports_and_leaves_the_process_running() {
    // The difference from cancelling, and the whole point: the call ends,
    // the process does not. It keeps writing after the call returned.
    let dir = temp_dir("detached");
    let later = dir.join("later");
    let tool = ShellTool::new();
    let sink = Arc::new(Echo::default());
    let context = ToolContext::new().with_progress(sink.clone());
    let signal = context.detach();
    let watched = Arc::clone(&sink);
    tokio::spawn(async move {
        // Detach once the first line has reached the capture, not once the
        // process has written it: the reader fills the capture and only then
        // emits the progress, so the progress is the first moment the bytes
        // the detached answer reads are known to be there. Waiting on the
        // process instead raced that reader, and the assertion below failed
        // one run in six.
        wait_for_progress(&watched, "before").await;
        signal.cancel();
    });

    let script = format!("echo before; sleep 1; touch {}", later.display());
    let output = tool
        .call_with_context(&context, request(&script))
        .await
        .expect("execute");

    assert!(output.is_error, "a detached call is not a success");
    let structured = structured(&output);
    assert_eq!(structured["code"], "detached");
    assert_eq!(
        structured["stdout"], "before\n",
        "what arrived before the detach is kept"
    );
    // The process outlived the call: it writes its second marker a second
    // after the call returned.
    wait_for(&later).await;
    assert!(later.exists(), "the process kept running after the detach");
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn a_request_that_asks_to_be_left_alone_does_not_wait() {
    // The flag is the whole of the difference between the two calls: the
    // same executor hands the process on instead of waiting for it. Nothing
    // is reported as output because nothing has been written yet.
    let dir = temp_dir("detached-request");
    let later = dir.join("later");
    let tool = ShellTool::new();
    let script = format!("sleep 1; touch {}", later.display());

    let started = Instant::now();
    let output = tool
        .call(request(&script).with_detach())
        .await
        .expect("execute");
    assert!(
        started.elapsed() < Duration::from_millis(500),
        "it returned without waiting for the second the script takes"
    );

    let structured = structured(&output);
    assert_eq!(structured["code"], "detached");
    assert_eq!(
        structured["stdout"], "",
        "the process had not written anything when the call let go"
    );
    // And the process really outlives the call.
    wait_for(&later).await;
    assert!(later.exists(), "the process kept running after the call");
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn a_detached_process_is_still_ended_by_cancellation() {
    // What is handed on is not out of reach. The token the host holds still
    // ends the group, which is what `manage_jobs stop` signals; without it a
    // host would report a process as stopped while it kept running.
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

    let output = tool
        .call_with_context(&context, request(&script).with_detach())
        .await
        .expect("execute");
    assert_eq!(structured(&output)["code"], "detached");
    wait_for(&pid_file).await;
    cancel.cancel();
    // Longer than the script's own second: a process that ignored the
    // cancellation would have written its marker by now.
    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert!(
        !marker.exists(),
        "the cancelled process did not finish, so it was never signalled"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn a_detached_process_still_reaches_its_time_bound() {
    // The bound is the request's, and it does not stop applying because the
    // call stopped waiting: a detached process that ran forever would be the
    // "no bound" a host has to opt into, reached by accident.
    let dir = temp_dir("detached-deadline");
    let marker = dir.join("survived");
    let limits = ShellLimits {
        default_timeout: Duration::from_millis(200),
        grace: Duration::from_millis(100),
        ..ShellLimits::default()
    };
    let tool = ShellTool::new().with_limits(limits);
    let script = format!("sleep 1; touch {}", marker.display());

    let output = tool
        .call(request(&script).with_detach())
        .await
        .expect("execute");
    assert_eq!(structured(&output)["code"], "detached");
    tokio::time::sleep(Duration::from_millis(800)).await;
    assert!(
        !marker.exists(),
        "the 200 ms bound ended the process it was left with"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn a_detached_process_that_ignores_the_polite_signal_is_still_killed() {
    // Handing a process on does not make it unkillable. The grace after the
    // polite signal is the same one a waited call gets, and what follows it
    // is the same SIGKILL: without it, a process that traps TERM would be
    // one nothing the host holds can end.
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

    let output = tool
        .call_with_context(&context, request(&script).with_detach())
        .await
        .expect("execute");
    assert_eq!(structured(&output)["code"], "detached");
    wait_for(&pid_file).await;
    cancel.cancel();
    // Past the script's own second plus the grace: a process that survived
    // the SIGKILL would have written its marker by now.
    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert!(
        !marker.exists(),
        "the process ignored SIGTERM and was killed anyway"
    );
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
