//! One aspect of a read, with the cases that pin it.

use super::super::*;
use super::shared::*;

#[tokio::test]
async fn a_pattern_selects_the_lines_it_matches() {
    let directory = scratch("pattern");
    let path = seed(&directory, "log.txt", "alpha 1\nbeta 2\nalpha 3\n");

    let output = read(ReadTool::new(), matching(&path, r"alpha (\d+)")).await;

    assert_eq!(numbers(&output), vec![1, 3]);
    assert_eq!(output.selected, 2);
    assert!(output.lines.iter().all(|line| line.matched));
    assert_eq!(output.lines[0].groups, vec![Some("1".to_owned())]);
    assert_eq!(output.lines[0].column, Some(1));
    assert_eq!(
        output.lines[1].column,
        Some(1),
        "the second match starts at the line's first character too"
    );
    assert_eq!(output.lines[1].groups, vec![Some("3".to_owned())]);
}

#[tokio::test]
async fn a_capture_that_did_not_participate_is_absent() {
    let directory = scratch("groups");
    let path = seed(&directory, "log.txt", "value=42\nvalue=\n");

    let output = read(ReadTool::new(), matching(&path, r"value=(\d+)?")).await;

    assert_eq!(numbers(&output), vec![1, 2]);
    assert_eq!(output.lines[0].groups, vec![Some("42".to_owned())]);
    assert_eq!(output.lines[1].groups, vec![None]);
}

#[tokio::test]
async fn a_column_counts_characters_not_bytes() {
    let directory = scratch("column");
    let path = seed(&directory, "wide.txt", "→→needle\n");

    let output = read(ReadTool::new(), matching(&path, "needle")).await;

    assert_eq!(
        output.lines[0].column,
        Some(3),
        "two characters before the match, whatever they cost in bytes"
    );
}

#[tokio::test]
async fn ignore_case_matches_whatever_the_case_is() {
    let directory = scratch("case");
    let path = seed(&directory, "log.txt", "Alpha\nalpha\nALPHA\nbeta\n");

    let mut request = matching(&path, "alpha");
    request.ignore_case = true;
    let output = read(ReadTool::new(), request).await;

    assert_eq!(numbers(&output), vec![1, 2, 3]);
    assert_eq!(output.selected, 3);
}

#[tokio::test]
async fn invert_selects_what_the_pattern_leaves_alone() {
    let directory = scratch("invert");
    let path = seed(&directory, "log.txt", "alpha\nbeta\nalpha\n");

    let mut request = matching(&path, "alpha");
    request.invert = true;
    let output = read(ReadTool::new(), request).await;

    assert_eq!(numbers(&output), vec![2]);
    assert_eq!(output.selected, 1);
    assert!(
        output.lines[0].matched,
        "an inverted line is what was asked for"
    );
}

#[tokio::test]
async fn context_widens_the_result_without_marking_it() {
    let directory = scratch("context");
    let path = seed(&directory, "log.txt", "1\nneedle\n3\n4\n");

    let mut request = matching(&path, "needle");
    request.context = Some(1);
    let output = read(ReadTool::new(), request).await;

    assert_eq!(numbers(&output), vec![1, 2, 3]);
    assert_eq!(
        output.selected, 1,
        "one line matched; the neighbours are context"
    );
    assert_eq!(output.shown, 3);
    let matched: Vec<usize> = output
        .lines
        .iter()
        .filter(|line| line.matched)
        .map(|line| line.number)
        .collect();
    assert_eq!(matched, vec![2]);
}

#[tokio::test]
async fn a_narrow_range_narrows_the_search() {
    let directory = scratch("within");
    let path = seed(&directory, "log.txt", "needle\nx\nneedle\ny\nneedle\n");

    let mut request = matching(&path, "needle");
    request.lines = Some(LineRange {
        start: 2,
        end: Some(4),
    });
    let output = read(ReadTool::new(), request).await;

    assert_eq!(numbers(&output), vec![3], "only the match inside the range");
    assert_eq!(output.selected, 1);
}

#[tokio::test]
async fn count_only_reports_the_number_without_the_lines() {
    let directory = scratch("count");
    let path = seed(&directory, "log.txt", "alpha\nbeta\nalpha\n");

    let mut request = matching(&path, "alpha");
    request.count_only = true;
    let text = rendered(ReadTool::new(), request.clone()).await;
    let output = read(ReadTool::new(), request).await;

    assert!(output.count_only);
    assert_eq!(output.selected, 2);
    assert!(output.lines.is_empty(), "count_only returns no lines");
    assert_eq!(output.shown, 0);
    assert_eq!(output.next_start, None);
    assert!(
        text.contains("2 of 3 line(s) selected"),
        "the count is what the model reads: {text}"
    );
}

#[tokio::test]
async fn max_matches_caps_the_result_and_points_at_the_rest() {
    let directory = scratch("cap");
    let path = seed(&directory, "log.txt", "hit\nhit\nhit\nhit\nhit\n");

    let mut request = matching(&path, "hit");
    request.max_matches = Some(2);
    let output = read(ReadTool::new(), request).await;

    assert_eq!(numbers(&output), vec![1, 2]);
    assert_eq!(
        output.selected, 5,
        "how many there are is still reported in full"
    );
    assert!(output.truncated);
    assert_eq!(output.next_start, Some(3));

    let mut rest = matching(&path, "hit");
    rest.max_matches = Some(2);
    rest.lines = Some(LineRange {
        start: 3,
        end: None,
    });
    let rest = read(ReadTool::new(), rest).await;
    assert_eq!(numbers(&rest), vec![3, 4]);
    assert_eq!(rest.next_start, Some(5));
}

#[tokio::test]
async fn a_matching_line_past_the_match_cap_is_still_marked() {
    let directory = scratch("beyond-cap");
    let path = seed(
        &directory,
        "log.txt",
        "match one\nplain\nmatch two\nplain\nmatch three\n",
    );

    let mut request = matching(&path, "match");
    request.context = Some(2);
    request.max_matches = Some(1);
    let output = read(ReadTool::new(), request).await;

    assert_eq!(output.selected, 3, "every match is counted, cap or not");
    assert!(output.truncated, "the cap left context out");
    assert_eq!(output.next_start, Some(4));
    assert_eq!(numbers(&output), vec![1, 2, 3]);
    assert!(output.lines[0].matched);
    assert!(
        !output.lines[1].matched,
        "an unmatched neighbour is context"
    );
    assert!(
        output.lines[2].matched,
        "line 3 matches the pattern even though the cap kept it out of the selection"
    );
}

#[tokio::test]
async fn a_context_wider_than_the_result_terminates() {
    let directory = scratch("huge-context");
    let mut content = String::from("1\n");
    content.push_str(&"x\n".repeat(2999));
    let path = seed(&directory, "long.txt", &content);
    let limits = ReadLimits::default();

    let mut request = matching(&path, "1");
    request.context = Some(usize::MAX);
    assert!(matches!(
        failure(ReadTool::new(), request).await,
        Error::LimitExceeded { limit, .. } if limit == limits.max_lines
    ));
}

#[tokio::test]
async fn a_pattern_with_no_match_says_nothing_was_selected() {
    let directory = scratch("no-match");
    let path = seed(&directory, "log.txt", "alpha\nbeta\n");

    let text = rendered(ReadTool::new(), matching(&path, "gamma")).await;

    assert!(text.contains("no line was selected"), "{text}");
    assert!(
        text.contains("2 line(s)"),
        "the file's size is named: {text}"
    );
}

#[tokio::test]
async fn invert_with_count_only_counts_the_other_lines() {
    let directory = scratch("invert-count");
    let path = seed(&directory, "log.txt", "alpha\nbeta\nalpha\ngamma\n");

    let mut request = matching(&path, "alpha");
    request.invert = true;
    request.count_only = true;
    let output = read(ReadTool::new(), request).await;

    assert_eq!(output.selected, 2);
    assert!(output.lines.is_empty(), "count_only returns no lines");
    assert!(output.count_only);
}

#[tokio::test]
async fn ignore_case_matches_across_scripts() {
    let directory = scratch("case-unicode");
    let path = seed(&directory, "log.txt", "café\nCAFÉ\n");

    let mut request = matching(&path, "café");
    request.ignore_case = true;
    let output = read(ReadTool::new(), request).await;

    assert_eq!(
        numbers(&output),
        vec![1, 2],
        "case folding is not ASCII-only"
    );
}
