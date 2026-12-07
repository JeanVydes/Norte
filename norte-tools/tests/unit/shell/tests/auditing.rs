//! One aspect of the shell tool, with the cases that pin it.

use super::super::*;
use super::shared::*;

#[tokio::test]
async fn the_audit_record_carries_the_digests_and_timestamps() {
    let tool = ShellTool::new();
    let output = tool.call(request("echo audited")).await.expect("execute");
    let structured = structured(&output);
    assert!(structured["request_digest"].is_string());
    assert!(structured["output_hash"].is_string());
    assert!(structured["started_at"].is_string());
    assert!(structured["ended_at"].is_string());
    assert_eq!(
        structured["output_hash"],
        Digest::of(b"audited\n").to_string(),
        "the output hash is taken over the text the result carries (FR-TOOL-BASH-8)"
    );
}

#[tokio::test]
async fn the_output_hash_covers_both_streams() {
    let tool = ShellTool::new();
    let output = tool
        .call(request("echo out; echo err 1>&2"))
        .await
        .expect("execute");
    assert_eq!(
        structured(&output)["output_hash"],
        Digest::of(b"out\nerr\n").to_string()
    );
}
