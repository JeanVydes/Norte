//! One aspect of the shell tool, with the cases that pin it.

use super::super::*;
use super::shared::*;
use crate::shell::capture::reader::Redactor;

#[tokio::test]
async fn secrets_are_redacted_out_of_the_model_text() {
    let tool = ShellTool::new().with_secrets(["hunter2hunter2"]);
    let output = tool
        .call(request("printf 'token=%s\\n' hunter2hunter2"))
        .await
        .expect("execute");
    let structured = structured(&output);
    assert_eq!(structured["stdout"], "token=[redacted]\n");
    assert!(structured["reason"].is_null());
}

#[tokio::test]
async fn a_secret_is_redacted_before_the_cap_can_split_it() {
    let tool = ShellTool::new().with_secrets(["SECRETVALUE"]);
    let request = request("printf 'xxxxxxxxxxSECRETVALUEyyyy'").with_output_cap(12);
    let output = tool.call(request).await.expect("execute");
    let stdout = structured(&output)["stdout"]
        .as_str()
        .expect("stdout")
        .to_owned();
    assert!(
        !stdout.contains("SECRET"),
        "the cap cuts the redacted stream, never the raw one: {stdout}"
    );
    assert!(stdout.starts_with("xxxxxxxxxx[r"), "{stdout}");
}

#[tokio::test]
async fn a_secret_never_reaches_the_progress_stream() {
    let tool = ShellTool::new().with_secrets(["hunter2hunter2"]);
    let sink = Arc::new(Sink::default());
    let context = ToolContext::new().with_progress(sink.clone());
    tool.call_with_context(&context, request("echo hunter2hunter2"))
        .await
        .expect("execute");
    let progress = sink.0.lock().expect("lock");
    let bytes: Vec<u8> = progress
        .iter()
        .flat_map(|entry| entry.bytes.clone())
        .collect();
    let text = String::from_utf8_lossy(&bytes).into_owned();
    assert!(!text.contains("hunter2hunter2"), "{text}");
    assert!(text.contains("[redacted]"), "{text}");
}

#[tokio::test]
async fn the_request_digest_does_not_carry_a_secret() {
    let tool = ShellTool::new().with_secrets(["s3cr3t"]);
    let with_secret = tool.call(request("echo s3cr3t")).await.expect("execute");
    let redacted = tool
        .call(request("echo [redacted]"))
        .await
        .expect("execute");
    assert_eq!(
        structured(&with_secret)["request_digest"],
        structured(&redacted)["request_digest"],
        "the digest identifies the request as the executor saw it, secret redacted"
    );
}

#[test]
fn a_secret_split_across_chunks_is_never_emitted() {
    let mut redactor = Redactor::new(Arc::from(vec!["hunter2".to_owned()]));
    let mut emitted = Vec::new();
    for byte in b"say hunter2 now".chunks(1) {
        emitted.extend_from_slice(&redactor.feed(byte));
    }
    emitted.extend_from_slice(&redactor.finish());
    assert_eq!(String::from_utf8_lossy(&emitted), "say [redacted] now");
}

#[tokio::test]
async fn an_overlapping_shorter_secret_does_not_leave_the_tail_of_a_longer_one() {
    let tool = ShellTool::new().with_secrets(["abc", "abcdef"]);
    let output = tool.call(request("echo abcdef")).await.expect("execute");
    assert_eq!(
        structured(&output)["stdout"],
        "[redacted]\n",
        "the tool redacts the longest secret first, whatever order it was given them in"
    );
}
