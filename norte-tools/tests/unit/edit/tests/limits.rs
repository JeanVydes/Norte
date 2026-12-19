//! One behaviour of the edit executor, with the cases that pin it.

use super::super::*;
use super::shared::*;

#[tokio::test]
async fn a_file_over_the_size_limit_is_refused() {
    let (_, request) = seeded("big", SOURCE, vec![("a", "b")]);
    let limits = EditLimits {
        max_file_bytes: 4,
        ..EditLimits::default()
    };
    let error = EditTool::new()
        .with_limits(limits)
        .call(request)
        .await
        .expect_err("over the limit");
    assert!(matches!(error, Error::LimitExceeded { limit: 4, .. }));
}

#[tokio::test]
async fn an_ordinal_edit_may_reach_the_exact_file_byte_limit() {
    let (path, mut request) = seeded("ordinal-cap", "n+n\r\n", vec![("n", "µ\nx")]);
    request.edits.first_mut().expect("the edit").occurrence = Some(2);
    let expected = "n+µ\r\nx\r\n";
    let tool = EditTool::new().with_limits(EditLimits {
        max_file_bytes: expected.len(),
        ..EditLimits::default()
    });
    assert!(!tool.call(request).await.expect("edit").is_error);
    assert_eq!(read(&path), expected);
}

#[tokio::test]
async fn a_later_over_budget_edit_discards_the_whole_batch() {
    let before = "let a = 1;\nlet b = 2;\n";
    // The last edit could shrink the file again; crossing the bound at an
    // intermediate edit is already a hard refusal, not an ordinary Partial.
    let (path, request) = seeded(
        "batch-cap",
        before,
        vec![("a", "x"), ("2", "20"), ("x", "")],
    );
    let tool = EditTool::new().with_limits(EditLimits {
        max_file_bytes: before.len(),
        ..EditLimits::default()
    });
    assert!(
        matches!(tool.call(request).await, Err(Error::LimitExceeded { limit, .. }) if limit == before.len())
    );
    assert_eq!(read(&path), before);
}

#[tokio::test]
async fn a_line_edit_charges_indentation_and_the_retained_crlf() {
    let before = "    first\r\n    second\r\n";
    let after = "    go\r\n    on\r\n    up\r\n";
    let (path, request) = seeded(
        "reindent-cap",
        before,
        vec![("first\nsecond", "go\non\nup")],
    );
    let tool = |cap| {
        EditTool::new().with_limits(EditLimits {
            max_file_bytes: cap,
            ..EditLimits::default()
        })
    };
    assert!(matches!(tool(before.len()).call(request.clone()).await,
        Err(Error::LimitExceeded { limit, .. }) if limit == before.len()));
    assert_eq!(read(&path), before);
    assert!(
        !tool(after.len())
            .call(request)
            .await
            .expect("at limit")
            .is_error
    );
    assert_eq!(read(&path), after);
}

#[tokio::test]
async fn a_missing_file_names_the_path() {
    let request = EditRequest {
        path: scratch("missing").join("absent.rs"),
        edits: vec![EditSpec {
            old: "a".to_owned(),
            new: "b".to_owned(),
            occurrence: None,
        }],
    };
    let error = EditTool::new().call(request).await.expect_err("missing");
    assert!(error.to_string().contains("absent.rs"));
}

#[tokio::test]
async fn an_empty_search_is_invalid_input() {
    let (_, request) = seeded("blank", SOURCE, vec![("", "replacement")]);
    let error = EditTool::new().call(request).await.expect_err("blank");
    assert!(matches!(error, Error::InvalidInput(reason) if reason.contains("empty search")));
}

#[tokio::test]
async fn a_blank_search_collapses_a_blank_line_when_it_is_unique() {
    // A search of nothing but whitespace is not an empty search: it is a
    // real block, and uniqueness is what decides whether it may apply.
    let (path, request) = seeded("collapse", "alpha\n\nbeta\n", vec![("\n\n", "\n")]);
    let output = run(&request).await;
    assert!(!output.is_error);
    assert_eq!(structured(&output)["matches"][0]["kind"], "exact");
    assert_eq!(read(&path), "alpha\nbeta\n");
}

#[tokio::test]
async fn a_blank_search_that_is_everywhere_is_ambiguous() {
    let (path, request) = seeded("collapse-ambiguous", SOURCE, vec![("\n\n", "\n")]);
    let output = run(&request).await;
    assert!(output.is_error);
    assert_eq!(structured(&output)["code"], "ambiguous");
    assert_eq!(read(&path), SOURCE);
}

#[tokio::test]
async fn a_request_without_edits_is_invalid_input() {
    let request = EditRequest {
        path: scratch("noedits").join("main.rs"),
        edits: Vec::new(),
    };
    let error = EditTool::new().call(request).await.expect_err("no edits");
    assert!(matches!(error, Error::InvalidInput(reason) if reason.contains("at least one")));
}

#[tokio::test]
async fn unknown_arguments_are_rejected_before_the_body_runs() {
    let mut registry = norte_core::ToolRegistry::new();
    registry.register_tool(&EditTool::new()).expect("register");
    let name = norte_core::ToolName::new("edit").expect("name");
    let error = registry
        .execute(
            &norte_core::ToolContext::new(),
            &name,
            serde_json::json!({
                "path": "ignored.rs",
                "edits": [{ "old": "a", "new": "b" }],
                "whole_file": true
            }),
        )
        .await
        .expect_err("unknown field (FR-TOOL-2)");
    assert!(matches!(error, Error::InvalidToolArguments { .. }));
}

#[tokio::test]
async fn a_block_over_the_limit_is_refused_before_the_file_is_read() {
    let search = "x".repeat(EditLimits::default().max_block_bytes + 1);
    let (_, request) = seeded("bigblock", SOURCE, vec![(&search, "y")]);
    let error = EditTool::new().call(request).await.expect_err("big block");
    assert!(
        matches!(&error, Error::InvalidInput(reason) if reason.contains("over the limit")),
        "{error}"
    );
}

#[tokio::test]
async fn more_edits_than_the_limit_are_refused_before_the_file_is_read() {
    let limits = EditLimits {
        max_edits: 1,
        ..EditLimits::default()
    };
    let (path, request) = seeded(
        "manyedits",
        SOURCE,
        vec![
            ("pub port: u16,", "pub port: u32,"),
            ("use std::fmt;", "use std::io;"),
        ],
    );
    let error = EditTool::new()
        .with_limits(limits)
        .call(request)
        .await
        .expect_err("too many edits");
    assert!(
        matches!(&error, Error::InvalidInput(reason) if reason.contains("over the limit")),
        "{error}"
    );
    assert_eq!(read(&path), SOURCE);
}

#[tokio::test]
async fn a_block_that_belongs_nowhere_cannot_hold_the_executor() {
    use std::fmt::Write as _;

    // A block of a size a model could send, against a file of the largest
    // size accepted, with nothing in common: the comparison budget has to
    // end it long before the runtime is held for minutes (FR-TOOL-EDIT-3).
    let mut content = String::new();
    for number in 0..20_000 {
        let _ = writeln!(content, "let value_{number} = {number};");
    }
    let mut search = String::new();
    for number in 0..500 {
        let _ = writeln!(search, "call_the_function(number_{number});");
    }
    let (_, request) = seeded("budget", &content, vec![(&search, "replacement")]);
    let started = std::time::Instant::now();
    let output = run(&request).await;
    let elapsed = started.elapsed();
    assert!(output.is_error);
    assert!(
        elapsed < std::time::Duration::from_secs(30),
        "the fallback held the runtime for {elapsed:?}"
    );
}
