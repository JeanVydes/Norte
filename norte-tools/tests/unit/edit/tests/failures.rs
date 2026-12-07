//! One behaviour of the edit executor, with the cases that pin it.

use super::super::*;
use super::shared::*;

#[tokio::test]
async fn a_block_below_the_threshold_reports_the_current_lines() {
    let (path, request) = seeded(
        "nomatch",
        SOURCE,
        vec![(
            "pub struct Settings {\n    pub port: u16,\n    pub retries: u8,\n}",
            "pub struct Settings;",
        )],
    );
    let before = read(&path);
    let output = run(&request).await;
    assert!(
        output.is_error,
        "a miss is a failed result (FR-TOOL-EDIT-5)"
    );
    let structured = structured(&output);
    assert_eq!(structured["code"], "no_match");
    assert_eq!(structured["written"], false);
    assert_eq!(
        read(&path),
        before,
        "a failed request never touches the file"
    );
    assert_eq!(structured["failures"][0]["edit"], 0);
    assert_eq!(structured["failures"][0]["search_lines"], 4);
    let confidence = structured["failures"][0]["confidence"]
        .as_f64()
        .expect("confidence");
    assert!(confidence < 0.95, "got {confidence}");

    let text = output.parts.first().and_then(Part::as_text).expect("text");
    assert!(
        text.contains("pub struct Config {") && text.contains("    pub port: u16,"),
        "the report shows what the file has: {text}"
    );
    assert!(text.contains("    3 |"), "with line numbers: {text}");
    assert!(
        text.contains("no exact match for its 4 line(s)"),
        "the report says how big the search was: {text}"
    );
}

#[tokio::test]
async fn a_failure_shows_a_region_once() {
    // Two lines: every candidate window lands on the same region, and the
    // model is shown that region once instead of once per window.
    let (path, request) = seeded(
        "short",
        "alpha\nbeta\n",
        vec![("a line that is not there", "anything")],
    );
    let output = run(&request).await;
    assert!(output.is_error);
    let structured = structured(&output);
    assert_eq!(structured["code"], "no_match");
    assert_eq!(
        structured["failures"][0]["candidates"]
            .as_array()
            .map(Vec::len),
        Some(1)
    );
    let text = output.parts.first().and_then(Part::as_text).expect("text");
    assert_eq!(text.matches("lines 1-2:").count(), 1, "{text}");
    assert_eq!(read(&path), "alpha\nbeta\n");
}

#[tokio::test]
async fn a_literal_escape_is_called_out_when_the_file_has_a_line_break() {
    let (path, request) = seeded(
        "escape-literal",
        "alpha\nbeta\n",
        vec![(r"alpha\nbeta", "gamma")],
    );
    let output = run(&request).await;
    assert!(output.is_error);
    assert_eq!(structured(&output)["code"], "no_match");
    let text = describe_failure(&output);
    assert!(text.contains("hint:"), "{text}");
    assert!(text.contains("two characters `\\n`"), "{text}");
    assert!(text.contains("send it directly"), "{text}");
    assert_eq!(read(&path), "alpha\nbeta\n");
}

#[tokio::test]
async fn a_real_line_break_is_called_out_when_the_file_has_a_literal_escape() {
    let (path, request) = seeded(
        "escape-real",
        "alpha\\nbeta\n",
        vec![("alpha\nbeta", "gamma")],
    );
    let output = run(&request).await;
    assert!(output.is_error);
    assert_eq!(structured(&output)["code"], "no_match");
    let text = describe_failure(&output);
    assert!(text.contains("hint:"), "{text}");
    assert!(text.contains("two characters `\\n` on one line"), "{text}");
    assert_eq!(read(&path), "alpha\\nbeta\n");
}

#[tokio::test]
async fn a_literal_escape_that_matches_applies_without_a_hint() {
    let (path, request) = seeded(
        "escape-exact",
        "alpha\\nbeta\n",
        vec![(r"alpha\nbeta", "gamma")],
    );
    let output = run(&request).await;
    assert!(!output.is_error);
    assert_eq!(read(&path), "gamma\n");
}

#[tokio::test]
async fn a_long_line_is_clipped_in_the_report() {
    let long = "x".repeat(400);
    let content = format!("fn a() {{}}\nlet line = \"{long}\";\n");
    let (_, request) = seeded("clip", &content, vec![("nowhere near this", "replacement")]);
    let output = run(&request).await;
    assert!(output.is_error);
    let text = output.parts.first().and_then(Part::as_text).expect("text");
    assert!(text.contains('…'), "the report clips: {text}");
    assert!(
        text.lines().all(|line| line.chars().count() < 260),
        "no reported line runs away"
    );
}

#[tokio::test]
async fn control_characters_in_the_file_are_escaped_in_the_report() {
    let content = "let a = 1;\rlet b = 2;\u{202e}hidden\n";
    let (_, request) = seeded("escape", content, vec![("nothing like this", "x")]);
    let output = run(&request).await;
    assert!(output.is_error);
    let text = output.parts.first().and_then(Part::as_text).expect("text");
    assert!(
        text.contains("\\r"),
        "a lone carriage return is shown: {text}"
    );
    assert!(
        text.contains("\\u{202e}"),
        "a bidi override is shown: {text}"
    );
    assert!(
        !text.contains('\u{202e}') && !text.contains('\r'),
        "no control character travels raw: {text:?}"
    );
}
