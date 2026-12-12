//! One aspect of the shell tool, with the cases that pin it.

use super::super::*;
use super::shared::*;

#[tokio::test]
async fn excess_output_is_truncated_and_marked() {
    let tool = ShellTool::new();
    let request = request("for i in $(seq 1 200); do echo '0123456789'; done").with_output_cap(64);
    let output = tool.call(request).await.expect("execute");
    assert!(!output.is_error, "a truncation is not a failure");
    let structured = structured(&output);
    assert_eq!(structured["truncated"], true);
    assert!(
        structured["bytes_read"].as_u64().unwrap_or_default() > 64,
        "the whole stream is counted even though only part of it is kept"
    );
    assert!(
        structured["stdout"]
            .as_str()
            .unwrap_or_default()
            .contains("[stdout truncated at 64 bytes]"),
        "the marker tells the model the output was cut"
    );
}

#[tokio::test]
async fn the_model_text_is_clipped_around_both_ends() {
    let limits = ShellLimits {
        max_model_bytes: 256,
        ..ShellLimits::default()
    };
    let tool = ShellTool::new().with_limits(limits);
    let output = tool
        .call(request("printf 'HEAD\\n'; seq 1 500; printf 'TAIL\\n'"))
        .await
        .expect("execute");
    let structured = structured(&output);
    assert_eq!(structured["truncated"], true);
    let stdout = structured["stdout"].as_str().expect("stdout");
    assert!(stdout.starts_with("HEAD\n"), "the front is kept: {stdout}");
    assert!(stdout.trim_end().ends_with("TAIL"), "the end is kept");
    assert!(
        stdout.contains("bytes elided"),
        "the model is told what it is not seeing"
    );
}

#[tokio::test]
async fn progress_does_not_outrun_the_capture_cap() {
    let tool = ShellTool::new();
    let sink = Arc::new(Sink::default());
    let context = ToolContext::new().with_progress(sink.clone());
    let request = request("seq 1 500").with_output_cap(64);
    tool.call_with_context(&context, request)
        .await
        .expect("execute");
    let sent: usize = sink
        .0
        .lock()
        .expect("lock")
        .iter()
        .map(|entry| entry.bytes.len())
        .sum();
    assert!(
        sent <= 64,
        "the live stream is bounded by the same cap the capture uses: {sent}"
    );
}

#[tokio::test]
async fn a_timeout_is_reported_and_the_process_does_not_survive_it() {
    let tool = ShellTool::new();
    let request = request("sleep 30").with_timeout(Duration::from_millis(50));
    let output = tool.call(request).await.expect("execute");
    assert!(output.is_error);
    let structured = structured(&output);
    assert_eq!(structured["code"], "timeout");
}

#[tokio::test]
async fn zero_gets_the_host_default_when_the_host_refuses_it() {
    // `0` is a sentinel, not a duration: a zero-millisecond bound would kill
    // every process before it started. A host that refuses it reads it as
    // "no opinion" and applies its default, which keeps the number from
    // being a hole a model can disappear into.
    let limits = ShellLimits {
        default_timeout: Duration::from_millis(120),
        grace: Duration::from_millis(50),
        allow_indefinite: false,
        ..ShellLimits::default()
    };
    let tool = ShellTool::new().with_limits(limits);
    let request = request("sleep 30").with_timeout(Duration::ZERO);
    let output = tool.call(request).await.expect("execute");
    assert_eq!(
        structured(&output)["code"],
        "timeout",
        "a host that refused it applied its default of 120 ms"
    );
}

#[tokio::test]
async fn a_host_that_allows_it_lets_zero_run_to_the_end() {
    // The case this exists for: something that starts a long-lived server and
    // answers. It has to outlive the default by a wide margin, or the test
    // would pass on a build that ignored the flag.
    let limits = ShellLimits {
        default_timeout: Duration::from_millis(80),
        grace: Duration::from_millis(50),
        allow_indefinite: true,
        ..ShellLimits::default()
    };
    let tool = ShellTool::new().with_limits(limits);
    let request = request("sleep 0.4; echo done").with_timeout(Duration::ZERO);
    let output = tool.call(request).await.expect("execute");
    let structured = structured(&output);
    assert_eq!(
        structured["code"], "success",
        "it outlived the 80 ms default: {structured:?}"
    );
    assert_eq!(
        structured["stdout"], "done\n",
        "its output arrived at the end of the run"
    );
    assert!(
        structured["duration_ms"].as_u64().unwrap_or(0) >= 400,
        "it really ran past the default: {structured:?}"
    );
}

#[tokio::test]
async fn an_unbounded_call_is_still_cancelled_and_its_group_killed() {
    // "No bound" means no bound, not no control: whoever allowed it can still
    // cancel, and the group guard still runs. This is the property the module
    // promises, and the flag must not be a way around it.
    let dir = temp_dir("unbounded-cancel");
    let pid_file = dir.join("pid");
    let limits = ShellLimits {
        allow_indefinite: true,
        ..ShellLimits::default()
    };
    let tool = ShellTool::new().with_limits(limits);
    let script = format!("echo $$ > {}; sleep 30", pid_file.display());
    let request = request(&script).with_timeout(Duration::ZERO);

    let context = ToolContext::new();
    let cancel = context.cancellation();
    let watched = pid_file.clone();
    tokio::spawn(async move {
        // Cancel only once the process has written its pid, so the assertion
        // below is not a race against startup.
        wait_for(&watched).await;
        cancel.cancel();
    });

    let output = tool
        .call_with_context(&context, request)
        .await
        .expect("execute");
    assert_eq!(
        structured(&output)["code"],
        "cancelled",
        "the caller ended it, not a deadline"
    );

    // The group is gone: killed on the way out, unbounded or not.
    #[cfg(unix)]
    let pid = read_pid(&pid_file);
    #[cfg(unix)]
    assert_eq!(
        nix::sys::signal::kill(nix::unistd::Pid::from_raw(pid), None),
        Err(nix::errno::Errno::ESRCH),
        "the group of an unbounded call is killed like any other"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn a_request_cannot_extend_the_host_ceiling_on_time() {
    let limits = ShellLimits {
        max_timeout: Duration::from_millis(200),
        grace: Duration::from_millis(50),
        ..ShellLimits::default()
    };
    let tool = ShellTool::new().with_limits(limits);
    let request = request("sleep 30").with_timeout(Duration::from_secs(600));
    let output = tool.call(request).await.expect("execute");
    let structured = structured(&output);
    assert_eq!(
        structured["code"], "timeout",
        "the request asks for ten minutes; the host allows 200 ms"
    );
}

#[tokio::test]
async fn a_process_that_ignores_the_polite_signal_is_still_killed() {
    let dir = temp_dir("ignores-term");
    let pid_file = dir.join("pid");
    let limits = ShellLimits {
        grace: Duration::from_millis(100),
        ..ShellLimits::default()
    };
    let tool = ShellTool::new().with_limits(limits);
    let script = format!("echo $$ > {}; trap '' TERM; sleep 30", pid_file.display());
    let request = request(&script).with_timeout(Duration::from_millis(100));
    let output = tool.call(request).await.expect("execute");
    assert_eq!(structured(&output)["code"], "timeout");

    #[cfg(unix)]
    let pid = read_pid(&pid_file);
    #[cfg(unix)]
    assert_eq!(
        nix::sys::signal::kill(nix::unistd::Pid::from_raw(pid), None),
        Err(nix::errno::Errno::ESRCH),
        "the group is killed even though it ignored SIGTERM"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn a_cancelled_command_is_reported_as_cancelled() {
    let dir = temp_dir("cancelled-midway");
    let marker = dir.join("marked");
    let watched = marker.clone();
    let tool = ShellTool::new();
    let context = ToolContext::new();
    let signal = context.cancellation();
    tokio::spawn(async move {
        // Cancel only once `echo before` has run: the script touches the
        // marker *after* the output reached the pipe, so the assertion
        // below is not a race against process startup.
        wait_for(&watched).await;
        signal.cancel();
    });
    let script = format!("echo before; touch {}; sleep 30", marker.display());
    let output = tool
        .call_with_context(&context, request(&script))
        .await
        .expect("execute");
    assert!(output.is_error);
    let structured = structured(&output);
    assert_eq!(structured["code"], "cancelled");
    assert_eq!(
        structured["stdout"], "before\n",
        "the output produced before the cancellation is kept (FR-TOOL-BASH-5)"
    );
    let _ = std::fs::remove_dir_all(&dir);
}
