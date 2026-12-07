//! One aspect of the shell tool, with the cases that pin it.

use super::super::*;
use super::shared::*;

#[tokio::test]
async fn the_summary_can_report_matched_patterns() {
    let tool = ShellTool::new();
    let request = request("printf 'alpha\\nbeta\\ngamma\\n'").with_summary_pattern("beta");
    let output = tool.call(request).await.expect("execute");
    let summary = structured(&output)["summary"]
        .as_str()
        .expect("summary")
        .to_owned();
    assert!(summary.contains("beta"));
    assert!(!summary.contains("alpha"));
}

#[tokio::test]
async fn the_summary_sees_both_streams() {
    let tool = ShellTool::new();
    let request = request("echo out; echo 'error: bad' 1>&2").with_summary_pattern("error");
    let output = tool.call(request).await.expect("execute");
    let summary = structured(&output)["summary"]
        .as_str()
        .expect("summary")
        .to_owned();
    assert!(
        summary.contains("error: bad"),
        "a pattern is matched against stderr too: {summary}"
    );
}

#[tokio::test]
async fn the_summary_tails_the_real_end_of_a_truncated_stream() {
    let tool = ShellTool::new();
    let request = request("for i in $(seq 1 200); do echo line-$i; done")
        .with_output_cap(64)
        .with_summary_lines(2);
    let output = tool.call(request).await.expect("execute");
    let structured = structured(&output);
    assert_eq!(structured["truncated"], true);
    let summary = structured["summary"].as_str().expect("summary");
    assert!(
        summary.contains("line-200") && summary.contains("line-199"),
        "the tail is the end of what the process wrote, not the end of the capped head: {summary}"
    );
}
