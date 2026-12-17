//! One aspect of a read, with the cases that pin it.

use super::super::*;
use super::shared::*;

#[tokio::test]
async fn the_byte_budget_pages_through_a_file_without_skipping_a_line() {
    let directory = scratch("budget");
    let body = "é".repeat(80);
    let text = format!("line {body}\n").repeat(6);
    let path = seed(&directory, "lines.txt", &text);
    let one_row = ReadTool::new().with_limits(ReadLimits {
        max_lines: 1,
        ..ReadLimits::default()
    });
    let limit = rendered(one_row, plain(&path)).await.len();

    let mut start = 1usize;
    let mut seen: Vec<usize> = Vec::new();
    loop {
        let mut request = plain(&path);
        request.lines = Some(LineRange { start, end: None });
        let (text, output) = page(limit, request).await;
        assert!(text.len() <= limit);
        assert_eq!(output.lines.len(), 1);
        assert_eq!(output.shown, output.lines.len());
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

fn bounded(limit: usize) -> ReadTool {
    ReadTool::new().with_limits(ReadLimits {
        max_output_bytes: limit,
        ..ReadLimits::default()
    })
}

async fn page(limit: usize, request: ReadRequest) -> (String, ReadOutput) {
    let result = bounded(limit).call(request).await.expect("page fits");
    let [part] = result.parts.as_slice() else {
        panic!("expected exactly one text part");
    };
    let report =
        serde_json::from_value(result.structured.expect("structured report")).expect("read output");
    (part.as_text().expect("text").to_owned(), report)
}

async fn rejects_at(limit: usize, request: ReadRequest) {
    assert!(matches!(
        failure(bounded(limit), request).await,
        Error::LimitExceeded { limit: actual, .. } if actual == limit
    ));
}

#[tokio::test]
async fn terminal_reports_respect_the_exact_utf8_byte_limit() {
    let directory = scratch("reports");
    let empty = seed(&directory, "empty.txt", "");
    let two = seed(&directory, "two.txt", "a\nb\n");
    let text = seed(&directory, "é notes.txt", "hit café\n");
    let lossy = directory.join("lossy.txt");
    std::fs::write(&lossy, b"bad \xff byte\n").expect("lossy fixture");
    let binary = directory.join("binary.txt");
    std::fs::write(&binary, b"bad \0 byte").expect("binary fixture");
    let cases = [
        (plain(&empty), "the file is empty"),
        (plain(&two), "    2: b"),
        (plain(&lossy), "bad � byte"),
        (plain(&binary), "binary content is not shown"),
        (matching(&text, "missing"), "no line was selected"),
        (
            matching(&text, "hit").counting_only(),
            "1 of 1 line(s) selected",
        ),
        (plain(&text), "hit café"),
    ];
    for (request, fragment) in cases {
        let expected = rendered(ReadTool::new(), request.clone()).await;
        assert!(expected.contains(fragment));
        let exact = expected.len();
        for limit in [exact, exact + 1] {
            let (text, report) = page(limit, request.clone()).await;
            assert_eq!(text, expected);
            assert_eq!(report.shown, report.lines.len());
            assert!(!report.truncated);
            assert_eq!(report.next_start, None);
        }
        rejects_at(exact - 1, request).await;
    }
}

#[tokio::test]
async fn a_sparse_page_accounts_for_capture_groups_gaps_and_the_actual_cursor() {
    let label = "café\u{2028}au lait";
    let directory = scratch("group-page");
    let body = "🧪".repeat(55);
    let path = seed(
        &directory,
        "é\u{2028}file.txt",
        &format!("hit {label}\nother\nhit {body}!\n"),
    );
    let request = matching(&path, r"hit ([^!]+)(!)?");
    let full = rendered(ReadTool::new(), request.clone()).await;
    assert!(full.contains("é\\u{2028}file.txt ("));
    assert!(full.contains("hit café\\u{2028}au lait\n"));
    assert!(full.contains("groups: 1=café\\u{2028}au lait 2=-\n--\n"));
    assert!(full.contains("2=!\n"));
    for limit in [full.len(), full.len() + 1] {
        let (text, report) = page(limit, request.clone()).await;
        assert_eq!(text, full);
        assert_eq!(numbers(&report), vec![1, 3]);
    }
    let one_row = ReadTool::new().with_limits(ReadLimits {
        max_lines: 1,
        ..ReadLimits::default()
    });
    let prefix_bytes = rendered(one_row, request.clone()).await.len();
    for limit in [prefix_bytes, prefix_bytes + 1, full.len() - 1] {
        let (text, report) = page(limit, request.clone()).await;
        assert_eq!(text.len(), prefix_bytes);
        assert!(text.ends_with("lines.start = 3\n"));
        assert_eq!(numbers(&report), vec![1]);
        assert_eq!(report.path, path);
        assert_eq!(report.lines[0].groups, vec![Some(label.to_owned()), None]);
        assert_eq!(report.shown, 1);
        assert_eq!(report.selected, 2);
        assert!(report.truncated);
        assert_eq!(report.next_start, Some(3));
    }
    rejects_at(prefix_bytes - 1, request).await;
}

#[tokio::test]
async fn a_preview_near_the_end_keeps_its_configured_width_when_it_fits() {
    let directory = scratch("tail-match-preview");
    let path = seed(&directory, "log.txt", &format!("{}end\n", "x".repeat(2048)));
    let request = matching(&path, "end$");
    let with_width = |max_output_bytes| {
        ReadTool::new().with_limits(ReadLimits {
            max_line_width: 1024,
            max_output_bytes,
            ..ReadLimits::default()
        })
    };
    let expected = rendered(with_width(usize::MAX), request.clone()).await;
    assert!(expected.len() + 2 < 1024);
    assert!(expected.ends_with("end\n"));
    assert_eq!(
        rendered(with_width(expected.len()), request.clone()).await,
        expected
    );
    assert!(matches!(
        failure(with_width(expected.len() - 1), request).await,
        Error::LimitExceeded { .. }
    ));
}

#[tokio::test]
async fn a_match_cap_points_to_the_start_of_the_first_omitted_context() {
    let directory = scratch("context-page");
    let path = seed(&directory, "log.txt", "hit\na\nb\nc\nd\nhit\ne\n");
    let request = matching(&path, "hit").with_context(1).with_max_matches(1);
    let (text, output) = page(usize::MAX, request.clone()).await;
    assert_eq!(numbers(&output), vec![1, 2]);
    assert_eq!(output.next_start, Some(5));
    assert!(text.ends_with("lines.start = 5\n"));

    std::fs::write(&path, "hit\na\nhit\n").expect("covered context");
    let (_, final_page) = page(usize::MAX, request.with_context(2)).await;
    assert_eq!(numbers(&final_page), vec![1, 2, 3]);
    assert!(!final_page.truncated);
    assert_eq!(final_page.next_start, None);
}
