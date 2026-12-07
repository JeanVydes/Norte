//! One aspect of a read, with the cases that pin it.

use super::super::*;
use super::shared::*;

#[tokio::test]
async fn an_empty_path_is_invalid_input() {
    let error = failure(ReadTool::new(), plain(std::path::Path::new(""))).await;
    assert!(matches!(error, Error::InvalidInput(reason) if reason.contains("path")));
}

#[tokio::test]
async fn a_zero_based_start_is_rejected() {
    let mut request = plain(std::path::Path::new("ignored.txt"));
    request.lines = Some(LineRange {
        start: 0,
        end: None,
    });
    let error = failure(ReadTool::new(), request).await;
    assert!(matches!(error, Error::InvalidInput(reason) if reason.contains("1-based")));
}

#[tokio::test]
async fn a_range_that_ends_before_it_starts_is_rejected() {
    let mut request = plain(std::path::Path::new("ignored.txt"));
    request.lines = Some(LineRange {
        start: 5,
        end: Some(2),
    });
    let error = failure(ReadTool::new(), request).await;
    assert!(matches!(error, Error::InvalidInput(reason) if reason.contains("lines.end")));
}

#[tokio::test]
async fn a_tail_of_zero_is_rejected() {
    let mut request = plain(std::path::Path::new("ignored.txt"));
    request.tail = Some(0);
    let error = failure(ReadTool::new(), request).await;
    assert!(matches!(error, Error::InvalidInput(reason) if reason.contains("tail")));
}

#[tokio::test]
async fn a_tail_conflicts_with_a_range_and_with_a_pattern() {
    let mut with_range = plain(std::path::Path::new("ignored.txt"));
    with_range.tail = Some(2);
    with_range.lines = Some(LineRange {
        start: 1,
        end: None,
    });
    let error = failure(ReadTool::new(), with_range).await;
    assert!(matches!(error, Error::InvalidInput(reason) if reason.contains("not both")));

    let mut with_pattern = matching(std::path::Path::new("ignored.txt"), "x");
    with_pattern.tail = Some(2);
    let error = failure(ReadTool::new(), with_pattern).await;
    assert!(matches!(error, Error::InvalidInput(reason) if reason.contains("not both")));
}

#[tokio::test]
async fn arguments_that_need_a_pattern_say_so() {
    let path = std::path::Path::new("ignored.txt");
    let alone = [
        ReadRequest {
            invert: true,
            ..plain(path)
        },
        ReadRequest {
            ignore_case: true,
            ..plain(path)
        },
        ReadRequest {
            count_only: true,
            ..plain(path)
        },
        ReadRequest {
            context: Some(1),
            ..plain(path)
        },
        ReadRequest {
            max_matches: Some(1),
            ..plain(path)
        },
    ];
    for request in alone {
        let error = failure(ReadTool::new(), request).await;
        assert!(
            matches!(error, Error::InvalidInput(ref reason) if reason.contains("needs a pattern")),
            "every pattern-only argument is refused: {error}"
        );
    }
}

#[tokio::test]
async fn an_empty_pattern_is_rejected() {
    let path = std::path::Path::new("ignored.txt");
    let error = failure(ReadTool::new(), matching(path, "")).await;
    assert!(matches!(error, Error::InvalidInput(reason) if reason.contains("empty")));
}

#[tokio::test]
async fn an_invalid_pattern_names_the_pattern() {
    let path = std::path::Path::new("ignored.txt");
    let error = failure(ReadTool::new(), matching(path, "(unclosed")).await;
    assert!(
        matches!(error, Error::InvalidInput(ref reason) if reason.contains("invalid pattern")),
        "{error}"
    );
}

#[tokio::test]
async fn a_missing_file_names_the_path() {
    let directory = scratch("missing");
    let path = directory.join("absent.txt");
    let error = failure(ReadTool::new(), plain(&path)).await;
    assert!(error.to_string().contains("absent.txt"), "{error}");
}

#[tokio::test]
async fn reading_a_directory_names_the_path() {
    let directory = scratch("isdir");
    let error = failure(ReadTool::new(), plain(&directory)).await;
    assert!(
        error
            .to_string()
            .contains(directory.to_string_lossy().as_ref()),
        "{error}"
    );
}

#[tokio::test]
async fn a_pattern_that_cannot_match_a_line_is_rejected() {
    let directory = scratch("pattern-newline");
    let path = seed(&directory, "log.txt", "alpha\nbeta\n");

    let error = failure(ReadTool::new(), matching(&path, "alpha\nbeta")).await;

    assert!(
        matches!(error, Error::InvalidInput(ref message) if message.contains("line break")),
        "{error:?}"
    );
}

#[tokio::test]
async fn a_pattern_over_the_length_limit_is_rejected() {
    let directory = scratch("pattern-long");
    let path = seed(&directory, "log.txt", "alpha\n");
    let pattern = "a".repeat(MAX_PATTERN_BYTES + 1);

    let error = failure(ReadTool::new(), matching(&path, &pattern)).await;

    assert!(
        matches!(error, Error::InvalidInput(ref message) if message.contains("longer than")),
        "{error:?}"
    );
}

#[tokio::test]
async fn a_pattern_with_too_many_groups_is_rejected() {
    let directory = scratch("pattern-groups");
    let path = seed(&directory, "log.txt", "alpha\n");
    let pattern = "()".repeat(MAX_GROUPS + 1);

    let error = failure(ReadTool::new(), matching(&path, &pattern)).await;

    assert!(
        matches!(error, Error::InvalidInput(ref message) if message.contains("capture groups")),
        "{error:?}"
    );
}
