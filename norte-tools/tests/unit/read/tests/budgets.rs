//! One aspect of a read, with the cases that pin it.

use super::super::*;
use super::shared::*;

#[tokio::test]
async fn the_byte_budget_pages_through_a_file_without_skipping_a_line() {
    let directory = scratch("budget");
    let path = seed(
        &directory,
        "lines.txt",
        "line 1\nline 2\nline 3\nline 4\nline 5\nline 6\n",
    );
    let tool = ReadTool::new().with_limits(ReadLimits {
        max_output_bytes: 20,
        ..ReadLimits::default()
    });

    let mut start = 1usize;
    let mut seen: Vec<usize> = Vec::new();
    loop {
        let mut request = plain(&path);
        request.lines = Some(LineRange { start, end: None });
        let output = read(tool.clone(), request).await;
        assert!(
            output.lines.len() <= 1,
            "one line costs more than the whole budget"
        );
        for line in &output.lines {
            assert!(
                !seen.contains(&line.number),
                "line {} came back twice",
                line.number
            );
            seen.push(line.number);
        }
        let Some(next) = output.next_start else {
            break;
        };
        assert!(next > start, "each result moves the window forward");
        start = next;
    }
    assert_eq!(seen, vec![1, 2, 3, 4, 5, 6]);
}

#[tokio::test]
async fn a_wide_line_is_clipped_and_says_so() {
    let directory = scratch("wide");
    let path = seed(&directory, "wide.txt", &format!("{}\n", "x".repeat(50)));
    let tool = ReadTool::new().with_limits(ReadLimits {
        max_line_width: 10,
        ..ReadLimits::default()
    });

    let output = read(tool.clone(), plain(&path)).await;

    assert!(output.lines[0].truncated);
    assert_eq!(output.lines[0].text, format!("{}…", "x".repeat(10)));
    assert!(rendered(tool, plain(&path)).await.contains('…'));
}

#[tokio::test]
async fn a_file_over_the_limit_is_refused() {
    let directory = scratch("limit");
    let path = seed(&directory, "big.txt", "0123456789");
    let tool = ReadTool::new().with_limits(ReadLimits {
        max_file_bytes: 4,
        ..ReadLimits::default()
    });

    let error = failure(tool, plain(&path)).await;
    assert!(matches!(error, Error::LimitExceeded { limit: 4, .. }));
}

#[tokio::test]
async fn a_capture_group_is_clipped_like_the_line() {
    let directory = scratch("group-clipped");
    let path = seed(&directory, "log.txt", &format!("{}\n", "x".repeat(4096)));

    let output = read(ReadTool::new(), matching(&path, "(x+)")).await;

    let group = output.lines[0].groups[0].as_deref().expect("a group");
    assert!(
        group.chars().count() <= ReadLimits::default().max_line_width + 1,
        "the group is clipped: {} characters",
        group.chars().count()
    );
    assert!(group.ends_with('…'), "and says so: {group:?}");
}

#[tokio::test]
async fn a_wide_matched_line_shows_the_match() {
    let directory = scratch("wide-match");
    let path = seed(
        &directory,
        "wide.txt",
        &format!("{}needle{}\n", "a".repeat(1000), "b".repeat(1000)),
    );

    let output = read(ReadTool::new(), matching(&path, "needle")).await;

    let line = &output.lines[0];
    assert!(line.truncated, "the line is wider than the result");
    assert!(
        line.text.contains("needle"),
        "the match is why the line was selected: {:?}",
        line.text
    );
    assert_eq!(
        line.column,
        Some(1001),
        "the column still points at the match in the whole line"
    );
    assert!(
        line.text.chars().count() <= ReadLimits::default().max_line_width,
        "the answer stays inside the width"
    );
}

#[tokio::test]
async fn request_and_context_cannot_raise_the_operator_match_ceiling() {
    let directory = scratch("operator-cap");
    let path = seed(&directory, "log.txt", "hit\nhit\nhit\nhit\n");
    for (ceiling, requested, context, expected) in [
        (2, None, None, 2),
        (2, Some(1), None, 1),
        (2, Some(usize::MAX), None, 2),
        (2, Some(1), Some(usize::MAX), 2),
        (0, Some(usize::MAX), Some(usize::MAX), 1),
    ] {
        let tool = ReadTool::new().with_limits(ReadLimits {
            max_matches: ceiling,
            ..ReadLimits::default()
        });
        let mut request = matching(&path, "hit");
        request.max_matches = requested;
        request.context = context;
        let output = read(tool, request).await;
        assert_eq!(output.selected, 4);
        assert_eq!(output.lines.len(), expected);
        assert!(output.truncated);
        assert_eq!(output.next_start, Some(expected + 1));
    }
}
