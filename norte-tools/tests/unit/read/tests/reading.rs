//! One aspect of a read, with the cases that pin it.

use super::super::*;
use super::shared::*;

#[tokio::test]
async fn a_plain_read_shows_the_file_from_its_first_line() {
    let directory = scratch("plain");
    let path = seed(&directory, "notes.txt", "one\ntwo\nthree\n");

    let output = read(ReadTool::new(), plain(&path)).await;

    assert_eq!(output.text_kind, TextKind::Utf8);
    assert_eq!(output.total_lines, 3);
    assert_eq!(output.bytes, 14);
    assert_eq!(output.selected, 3);
    assert_eq!(output.shown, 3);
    assert!(!output.truncated);
    assert_eq!(output.next_start, None);
    assert_eq!(numbers(&output), vec![1, 2, 3]);
    assert_eq!(output.lines[1].text, "two");
    assert!(output.lines.iter().all(|line| line.matched));
    assert_eq!(output.content_digest, Digest::of(b"one\ntwo\nthree\n"));
}

#[tokio::test]
async fn a_long_file_is_paged_instead_of_refused() {
    let directory = scratch("paged");
    let path = seed(&directory, "long.txt", "1\n2\n3\n4\n");
    let tool = ReadTool::new().with_limits(ReadLimits {
        max_lines: 2,
        ..ReadLimits::default()
    });

    let first = read(tool.clone(), plain(&path)).await;
    assert!(first.truncated);
    assert_eq!(first.selected, 4, "the whole window is counted");
    assert_eq!(numbers(&first), vec![1, 2]);
    assert_eq!(first.next_start, Some(3));

    let mut second = plain(&path);
    second.lines = Some(LineRange {
        start: first.next_start.expect("a continuation"),
        end: None,
    });
    let second = read(tool, second).await;
    assert_eq!(numbers(&second), vec![3, 4]);
    assert!(!second.truncated);
    assert_eq!(second.next_start, None);
}

#[tokio::test]
async fn a_line_range_selects_only_those_lines() {
    let directory = scratch("range");
    let path = seed(&directory, "five.txt", "1\n2\n3\n4\n5\n");

    let mut request = plain(&path);
    request.lines = Some(LineRange {
        start: 2,
        end: Some(3),
    });
    let output = read(ReadTool::new(), request).await;
    assert_eq!(numbers(&output), vec![2, 3]);
    assert_eq!(output.selected, 2);
    assert!(!output.truncated, "the range is exactly what was asked for");

    let mut open_ended = plain(&path);
    open_ended.lines = Some(LineRange {
        start: 3,
        end: None,
    });
    let output = read(ReadTool::new(), open_ended).await;
    assert_eq!(numbers(&output), vec![3, 4, 5]);
}

#[tokio::test]
async fn a_range_past_the_end_of_the_file_selects_nothing() {
    let directory = scratch("past");
    let path = seed(&directory, "short.txt", "only\n");

    let mut request = plain(&path);
    request.lines = Some(LineRange {
        start: 9,
        end: None,
    });
    let output = read(ReadTool::new(), request).await;
    assert_eq!(output.selected, 0, "the file is shorter than that");
    assert!(
        output.lines.is_empty(),
        "a range past the end selects no lines"
    );
    assert_eq!(output.next_start, None);
    assert_eq!(
        output.total_lines, 1,
        "how long the file is still comes back"
    );
}

#[tokio::test]
async fn a_tail_read_shows_the_end_of_the_file() {
    let directory = scratch("tail");
    let path = seed(&directory, "five.txt", "1\n2\n3\n4\n5\n");

    let mut request = plain(&path);
    request.tail = Some(2);
    let output = read(ReadTool::new(), request).await;
    assert_eq!(numbers(&output), vec![4, 5]);
    assert_eq!(output.selected, 2);
    assert_eq!(output.next_start, None, "there is nothing after the tail");

    let mut too_many = plain(&path);
    too_many.tail = Some(99);
    let output = read(ReadTool::new(), too_many).await;
    assert_eq!(numbers(&output), vec![1, 2, 3, 4, 5]);
}

#[tokio::test]
async fn an_empty_file_reads_as_no_lines() {
    let directory = scratch("empty");
    let path = seed(&directory, "empty.txt", "");

    let output = read(ReadTool::new(), plain(&path)).await;

    assert_eq!(output.total_lines, 0);
    assert_eq!(output.bytes, 0);
    assert!(output.lines.is_empty(), "an empty file has no lines");
    assert!(!output.truncated);
    assert_eq!(output.next_start, None);
    assert!(
        rendered(ReadTool::new(), plain(&path))
            .await
            .contains("the file is empty")
    );
}

#[tokio::test]
async fn crlf_lines_are_split_on_the_newline() {
    let directory = scratch("crlf");
    let path = seed(&directory, "windows.txt", "alpha\r\nbeta\r\n");

    let output = read(ReadTool::new(), plain(&path)).await;

    assert_eq!(numbers(&output), vec![1, 2]);
    assert_eq!(output.lines[0].text, "alpha", "no carriage return is kept");
    assert_eq!(output.lines[1].text, "beta");
}

#[tokio::test]
async fn a_file_without_a_trailing_newline_reads_its_last_line() {
    let directory = scratch("no-newline");
    let path = seed(&directory, "short.txt", "alpha\nbeta");

    let output = read(ReadTool::new(), plain(&path)).await;

    assert_eq!(output.total_lines, 2);
    assert_eq!(numbers(&output), vec![1, 2]);
    assert_eq!(output.lines[1].text, "beta");
}
