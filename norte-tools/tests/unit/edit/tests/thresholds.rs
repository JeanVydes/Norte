//! One behaviour of the edit executor, with the cases that pin it.

use super::super::*;
use super::shared::*;

#[tokio::test]
async fn a_threshold_outside_the_unit_interval_is_read_as_the_strict_end() {
    // 2.5 is a host asking for "stricter than strict"; -0.5 is not a
    // threshold at all. Neither may make an edit looser than the default.
    let strict = EditLimits {
        fuzzy_threshold: Some(2.5),
        ..EditLimits::default()
    };
    let (path, request) = seeded(
        "above",
        SOURCE,
        vec![("pub struct Config {\n    pub port: u16;\n}", "replaced")],
    );
    let output = EditTool::new()
        .with_limits(strict)
        .call(request)
        .await
        .expect("edit");
    assert!(output.is_error, "a content difference stays refused");
    assert_eq!(read(&path), SOURCE);

    let (_, request) = seeded(
        "above-whitespace",
        SOURCE,
        vec![("pub struct Config {\npub port: u16,\n}", "replaced")],
    );
    let output = EditTool::new()
        .with_limits(strict)
        .call(request)
        .await
        .expect("edit");
    assert!(
        !output.is_error,
        "and a whitespace difference still applies: {}",
        describe_failure(&output)
    );

    let nonsense = EditLimits {
        fuzzy_threshold: Some(-0.5),
        ..EditLimits::default()
    };
    let (path, request) = seeded(
        "below",
        SOURCE,
        vec![("pub struct Config {\n    pub port: u16;\n}", "replaced")],
    );
    let output = EditTool::new()
        .with_limits(nonsense)
        .call(request)
        .await
        .expect("edit");
    assert!(
        output.is_error,
        "a nonsense threshold cannot accept a wrong block"
    );
    assert_eq!(read(&path), SOURCE);
}

#[tokio::test]
async fn a_threshold_of_nan_leaves_only_exact_matches() {
    let limits = EditLimits {
        fuzzy_threshold: Some(f64::NAN),
        ..EditLimits::default()
    };
    let (path, request) = seeded(
        "nan",
        SOURCE,
        vec![("pub struct Config {\npub port: u16,\n}", "replaced")],
    );
    let output = EditTool::new()
        .with_limits(limits)
        .call(request)
        .await
        .expect("edit");
    assert!(output.is_error);
    assert_eq!(structured(&output)["code"], "no_match");
    assert_eq!(read(&path), SOURCE);
}

#[tokio::test]
async fn two_equally_close_blocks_are_ambiguous() {
    let content = "fn one() {\n    let a = 1;\n}\n\nfn one() {\n  let a = 1;\n}\n";
    let (path, request) = seeded(
        "tie",
        content,
        vec![(
            "fn one() {\n   let a = 1;\n}",
            "fn two() {\n    let a = 2;\n}",
        )],
    );
    let output = run(&request).await;
    let structured = structured(&output);
    assert_eq!(structured["code"], "ambiguous");
    assert_eq!(structured["failures"][0]["occurrences"], 2);
    let text = describe_failure(&output);
    assert!(text.contains("plausible region(s)"), "{text}");
    assert_eq!(read(&path), content, "neither block was rewritten");
}

#[tokio::test]
async fn the_fallback_can_be_disabled() {
    let (path, request) = seeded(
        "disabled",
        SOURCE,
        vec![("pub struct Config {\npub port: u16,\n}", "replaced")],
    );
    let limits = EditLimits {
        fuzzy_threshold: None,
        ..EditLimits::default()
    };
    let output = EditTool::new()
        .with_limits(limits)
        .call(request)
        .await
        .expect("edit");
    assert!(output.is_error);
    assert_eq!(structured(&output)["code"], "no_match");
    assert_eq!(read(&path), SOURCE);
}

#[tokio::test]
async fn the_threshold_can_be_raised_to_exact_whitespace_only() {
    let (path, request) = seeded(
        "strict",
        SOURCE,
        vec![("pub struct Config {\n    pub port: u16;\n}", "replaced")],
    );
    let limits = EditLimits {
        fuzzy_threshold: Some(1.0),
        ..EditLimits::default()
    };
    let output = EditTool::new()
        .with_limits(limits)
        .call(request)
        .await
        .expect("edit");
    assert!(
        output.is_error,
        "a one-character difference is no longer enough"
    );
    assert_eq!(read(&path), SOURCE);
}

#[tokio::test]
async fn a_fallback_that_is_not_clearly_best_is_ambiguous() {
    // Two blocks within the margin of each other, and the host has allowed
    // a content match: picking one of them would be a coin toss.
    let content = "fn one() {\n    let value = 100;\n}\n\nfn one() {\n    let value = 102;\n}\n";
    let (path, request) = seeded(
        "margin",
        content,
        vec![(
            "fn one() {\n    let value = 101;\n}",
            "fn one() {\n    let value = 103;\n}",
        )],
    );
    let limits = EditLimits {
        fuzzy_threshold: Some(0.8),
        ..EditLimits::default()
    };
    let output = EditTool::new()
        .with_limits(limits)
        .call(request)
        .await
        .expect("edit");
    assert!(output.is_error);
    assert_eq!(structured(&output)["code"], "ambiguous");
    assert_eq!(read(&path), content);
}
