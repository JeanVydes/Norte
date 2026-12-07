//! One aspect of the shell tool, with the cases that pin it.

use super::super::*;
use super::shared::*;

#[tokio::test]
async fn captures_stdout_and_reports_success() {
    let tool = ShellTool::new();
    let output = tool.call(request("echo hello")).await.expect("execute");
    assert!(!output.is_error);
    let structured = structured(&output);
    assert_eq!(structured["code"], "success");
    assert_eq!(structured["stdout"], "hello\n");
    assert_eq!(structured["bytes_read"], 6);
    assert!(structured["reason"].is_null());
}

#[tokio::test]
async fn a_non_zero_exit_is_reported_not_raised() {
    let tool = ShellTool::new();
    let output = tool.call(request("exit 7")).await.expect("execute");
    assert!(output.is_error);
    let structured = structured(&output);
    assert_eq!(structured["code"], "non_zero_exit");
    assert_eq!(structured["exit_code"], 7);
}

#[tokio::test]
async fn a_signal_death_is_its_own_code() {
    let tool = ShellTool::new();
    let output = tool.call(request("kill -KILL $$")).await.expect("execute");
    assert!(output.is_error);
    let structured = structured(&output);
    assert_eq!(structured["code"], "signaled");
    #[cfg(unix)]
    assert_eq!(structured["signal"], 9);
}

#[tokio::test]
async fn a_missing_program_is_reported_by_the_shell() {
    // With a shell in front, a missing binary is the shell's own error:
    // it starts, reports `command not found`, exits 127. That is a
    // non-zero exit and not a spawn failure, and the model still learns
    // which name was wrong from stderr.
    let tool = ShellTool::new();
    let output = tool
        .call(request("definitely-not-a-real-binary-xyz"))
        .await
        .expect("execute");
    assert!(output.is_error);
    let structured = structured(&output);
    assert_eq!(structured["code"], "non_zero_exit");
    assert_eq!(structured["exit_code"], 127);
    let stderr = structured["stderr"].as_str().expect("stderr");
    assert!(
        stderr.contains("definitely-not-a-real-binary-xyz"),
        "the shell names what it could not find: {stderr}"
    );
}

#[tokio::test]
async fn an_interpreter_that_does_not_exist_is_a_spawn_failure() {
    // This is the remaining spawn failure: the shell itself cannot start.
    let tool = ShellTool::new();
    let mut request = request("true");
    request.shell = "definitely-not-a-real-shell-xyz".to_owned();
    let output = tool.call(request).await.expect("execute");
    assert!(output.is_error);
    let structured = structured(&output);
    assert_eq!(structured["code"], "spawn_failed");
    let reason = structured["reason"].as_str().expect("reason");
    assert!(
        reason.contains("definitely-not-a-real-shell-xyz"),
        "the reason names what could not start: {reason}"
    );
}

#[tokio::test]
async fn output_is_streamed_back_as_progress() {
    let tool = ShellTool::new();
    let sink = Arc::new(Sink::default());
    let context = ToolContext::new().with_progress(sink.clone());
    let output = tool
        .call_with_context(&context, request("echo streamed"))
        .await
        .expect("execute");
    assert!(!output.is_error);

    let progress = sink.0.lock().expect("lock");
    let stdout: Vec<u8> = progress
        .iter()
        .filter(|entry| entry.stream == ToolStream::Stdout)
        .flat_map(|entry| entry.bytes.clone())
        .collect();
    assert_eq!(String::from_utf8_lossy(&stdout), "streamed\n");
    assert!(
        progress
            .iter()
            .any(|entry| entry.stream == ToolStream::Stdout && entry.last),
        "the stream is closed with a last marker"
    );
}

#[tokio::test]
async fn a_grandchild_holding_the_pipes_does_not_hang_the_call() {
    let limits = ShellLimits {
        drain: Duration::from_millis(100),
        ..ShellLimits::default()
    };
    let tool = ShellTool::new().with_limits(limits);
    let output = tool
        .call(request("sleep 30 & echo done"))
        .await
        .expect("execute");
    let structured = structured(&output);
    assert_eq!(
        structured["stdout"], "done\n",
        "the output the group produced before the pipes stalled is kept"
    );
    assert_eq!(structured["code"], "success");
    let reason = structured["reason"].as_str().unwrap_or_default();
    assert!(
        reason.contains("pipes"),
        "the result says the pipes outlived the drain: {reason}"
    );
}

#[tokio::test]
async fn stdin_can_be_inline_text() {
    let tool = ShellTool::new();
    let request = request("read -r line; printf %s \"$line\"").with_stdin("hello\n");
    let output = tool.call(request).await.expect("execute");
    assert_eq!(structured(&output)["stdout"], "hello");
}

#[tokio::test]
async fn stdin_can_come_from_a_blob() {
    let blobs = Arc::new(Blobs::default());
    let id = blobs.put(b"hello from a blob").await.expect("put");
    let tool = ShellTool::new().with_blobs(blobs);
    let request = request("read -r line; printf %s \"$line\"").with_stdin_blob(id);
    let output = tool.call(request).await.expect("execute");
    assert_eq!(structured(&output)["stdout"], "hello from a blob");
}

#[tokio::test]
async fn a_stdin_blob_without_a_store_is_invalid_input() {
    let tool = ShellTool::new();
    let request = request("cat").with_stdin_blob(BlobId::of(b"x"));
    let output = tool.call(request).await.expect("execute");
    let structured = structured(&output);
    assert_eq!(structured["code"], "invalid_input");
    assert!(
        structured["reason"]
            .as_str()
            .unwrap_or_default()
            .contains("blob store")
    );
}

#[tokio::test]
async fn a_blob_that_is_not_there_is_invalid_input() {
    let tool = ShellTool::new().with_blobs(Arc::new(Blobs::default()));
    let request = request("cat").with_stdin_blob(BlobId::of(b"absent"));
    let output = tool.call(request).await.expect("execute");
    assert_eq!(structured(&output)["code"], "invalid_input");
}

#[tokio::test]
async fn stderr_can_be_merged_into_stdout() {
    let tool = ShellTool::new();
    let request = request("echo out; echo err 1>&2").merging_stderr();
    let output = tool.call(request).await.expect("execute");
    let structured = structured(&output);
    let stdout = structured["stdout"].as_str().expect("stdout");
    assert!(stdout.contains("out"));
    assert!(stdout.contains("err"));
    assert_eq!(structured["stderr"], "");
}

#[tokio::test]
async fn the_cwd_is_honoured() {
    let dir = temp_dir("cwd");
    let tool = ShellTool::new();
    let output = tool
        .call(request("pwd").with_cwd(&dir))
        .await
        .expect("execute");
    let structured = structured(&output);
    assert!(
        structured["stdout"]
            .as_str()
            .unwrap_or_default()
            .contains(&file_name(&dir)),
        "the process ran in the directory the request named"
    );
    assert_eq!(structured["cwd"], dir.to_string_lossy().as_ref());
    let _ = std::fs::remove_dir_all(&dir);
}
