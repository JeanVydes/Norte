//! One behaviour of the edit executor, with the cases that pin it.

use super::shared::*;

#[tokio::test]
async fn edits_apply_in_order_and_see_each_other() {
    let (path, request) = seeded(
        "order",
        "alpha\nomega\n",
        vec![
            ("alpha\n", "alpha\nmiddle\n"),
            ("middle\nomega", "middle\nTWO\nomega"),
        ],
    );
    let output = run(&request).await;
    assert!(!output.is_error);
    assert_eq!(read(&path), "alpha\nmiddle\nTWO\nomega\n");
    let structured = structured(&output);
    assert_eq!(structured["matches"].as_array().map(Vec::len), Some(2));
}

#[tokio::test]
async fn a_later_failure_does_not_undo_the_partial_write() {
    let (path, request) = seeded(
        "partial",
        SOURCE,
        vec![
            ("pub port: u16,", "pub port: u32,"),
            ("this text is nowhere in the file", "replacement"),
        ],
    );
    let before = read(&path);
    let output = run(&request).await;
    assert!(output.is_error);
    let structured = structured(&output);
    assert_eq!(structured["code"], "partial");
    assert_eq!(structured["written"], true);
    assert_eq!(structured["failures"][0]["edit"], 1);
    assert_eq!(
        structured["matches"].as_array().map(Vec::len),
        Some(1),
        "the first edit applied"
    );
    assert_eq!(
        read(&path),
        SOURCE.replace("pub port: u16,", "pub port: u32,"),
        "and was written, while the failed edit changed nothing"
    );
    assert_ne!(read(&path), before);
}

#[tokio::test]
async fn a_no_op_in_a_batch_is_reported_and_the_rest_applies() {
    // The case a model hits most: one real edit and one whose new text it
    // forgot to change. Reporting both as applied hides the forgotten one;
    // discarding the real one punishes it.
    let (path, request) = seeded(
        "noop-batch",
        SOURCE,
        vec![
            ("pub port: u16,", "pub port: u32,"),
            ("println!(\"{config:?}\");", "println!(\"{config:?}\");"),
        ],
    );
    let output = run(&request).await;
    assert!(output.is_error, "the no-op is reported");
    let structured = structured(&output);
    assert_eq!(structured["code"], "partial");
    assert_eq!(structured["failures"][0]["edit"], 1);
    assert!(
        read(&path).contains("pub port: u32,"),
        "the real edit was written"
    );
}

#[tokio::test]
async fn edits_that_cancel_each_other_out_are_unchanged() {
    let (path, request) = seeded(
        "noop-cancel",
        SOURCE,
        vec![
            ("pub port: u16,", "pub port: u32,"),
            ("pub port: u32,", "pub port: u16,"),
        ],
    );
    let output = run(&request).await;
    assert!(output.is_error, "a no-op is a failure");
    let structured = structured(&output);
    assert_eq!(structured["code"], "unchanged");
    assert_eq!(structured["written"], false);
    let text = output.parts.first().and_then(Part::as_text).expect("text");
    assert!(text.contains("edit failed"), "{text}");
    assert!(text.contains("exactly as it was"), "{text}");
    assert_eq!(read(&path), SOURCE);
}

#[tokio::test]
async fn a_failure_after_some_edits_reports_what_applied() {
    let (path, request) = seeded(
        "partial",
        SOURCE,
        vec![
            ("use std::fmt;", "use std::io;"),
            ("pub port: u16,", "pub port: u32,"),
            ("this line is not there", "replacement"),
        ],
    );
    let output = run(&request).await;
    assert!(output.is_error);
    let structured = structured(&output);
    assert_eq!(structured["code"], "partial");
    assert_eq!(structured["failures"][0]["edit"], 2);
    assert_eq!(
        structured["matches"].as_array().map(Vec::len),
        Some(2),
        "the edits before it applied"
    );
    let text = output.parts.first().and_then(Part::as_text).expect("text");
    assert!(text.contains("2 of 3 edit(s) applied"), "{text}");
    assert!(text.contains("edit 2 has no exact match"), "{text}");
    let written = read(&path);
    assert!(written.contains("use std::io;") && written.contains("pub port: u32,"));
    assert!(!written.contains("this line is not there"));
}

#[tokio::test]
async fn one_bad_pair_does_not_stop_the_rest() {
    // The failure that motivated this: a batch with one wrong `old` used to
    // throw away the pairs around it. Now each pair is tried and the report
    // says which applied and which did not.
    let (path, request) = seeded(
        "mixed",
        SOURCE,
        vec![
            ("pub port: u16,", "pub port: u32,"),
            ("this text is nowhere in the file", "replacement"),
            ("use std::fmt;", "use std::io;"),
        ],
    );
    let output = run(&request).await;
    assert!(
        output.is_error,
        "a failed pair is still reported as a failure"
    );
    let structured = structured(&output);
    assert_eq!(structured["code"], "partial");
    assert_eq!(structured["written"], true);
    assert_eq!(structured["matches"].as_array().map(Vec::len), Some(2));
    assert_eq!(structured["failures"].as_array().map(Vec::len), Some(1));
    assert_eq!(structured["failures"][0]["edit"], 1);
    assert_eq!(structured["failures"][0]["reason"], "no_match");
    let written = read(&path);
    assert!(written.contains("pub port: u32,"), "the first applied");
    assert!(written.contains("use std::io;"), "and so did the third");
    let text = describe_failure(&output);
    assert!(text.contains("2 of 3 edit(s) applied"), "{text}");
    assert!(text.contains("edit 1 has no exact match"), "{text}");
}

#[tokio::test]
async fn a_pair_that_changes_nothing_is_reported_without_stopping() {
    let (path, request) = seeded(
        "noop-mixed",
        SOURCE,
        vec![
            ("pub port: u16,", "pub port: u16,"),
            ("use std::fmt;", "use std::io;"),
        ],
    );
    let output = run(&request).await;
    assert!(output.is_error);
    let structured = structured(&output);
    assert_eq!(structured["code"], "partial");
    assert_eq!(structured["failures"][0]["edit"], 0);
    assert_eq!(structured["failures"][0]["reason"], "unchanged");
    assert!(read(&path).contains("use std::io;"));
}
