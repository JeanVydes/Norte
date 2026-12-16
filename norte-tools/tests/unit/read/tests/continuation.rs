//! Reissuing a filtered read cannot lose trailing context at a page boundary.

use super::super::*;
use super::shared::*;

fn resumed(mut request: ReadRequest, first: &ReadOutput) -> ReadRequest {
    let end = request.lines.and_then(|range| range.end);
    request.tail = None;
    request.with_lines(LineRange {
        start: first.next_start.expect("resumable boundary"),
        end,
    })
}

fn limited(max_lines: usize, max_output_bytes: usize) -> ReadTool {
    ReadTool::new().with_limits(ReadLimits {
        max_output_bytes,
        max_lines,
        ..ReadLimits::default()
    })
}

#[tokio::test]
async fn a_lone_hit_cannot_page_past_unrecoverable_trailing_context() {
    let directory = scratch("lone-hit");
    let path = seed(
        &directory,
        "log.txt",
        &format!("hit\n{}\n", "x".repeat(300)),
    );
    let request = matching(&path, "hit").with_context(1);
    let full = rendered(ReadTool::new(), request.clone()).await;
    assert!(matches!(
        failure(limited(1, usize::MAX), request.clone()).await,
        Error::LimitExceeded { limit: 1, .. }
    ));
    let bytes = full.len() - 1;
    assert!(matches!(
        failure(limited(2, bytes), request).await,
        Error::LimitExceeded { limit, .. } if limit == bytes
    ));
}

#[tokio::test]
async fn a_page_rewinds_to_resume_within_the_original_end() {
    let directory = scratch("rewind-context");
    let path = seed(
        &directory,
        "log.txt",
        "lead\nhit\ntrail\n\n\nlead\nhit\ntrail\nhit\n",
    );
    let request = matching(&path, "hit")
        .with_context(1)
        .with_lines(LineRange {
            start: 1,
            end: Some(8),
        });
    let full = read(ReadTool::new(), request.clone()).await;
    let first = read(limited(5, usize::MAX), request.clone()).await;
    assert_eq!(numbers(&first), vec![1, 2, 3, 6]);
    assert_eq!(first.next_start, Some(7));
    let tail = read(limited(5, usize::MAX), resumed(request, &first)).await;
    assert_eq!(numbers(&tail), vec![7, 8]);
    assert_eq!(tail.next_start, None);
    assert!(first.lines.into_iter().chain(tail.lines).eq(full.lines));
}

#[tokio::test]
async fn a_later_hit_recovers_overlapping_context_after_a_suppressed_hit() {
    let directory = scratch("overlap-context");
    let path = seed(
        &directory,
        "log.txt",
        "ignored\nlead\nhit\nhit\ncontext\ncontext\nhit\ntrail\n",
    );
    let request = matching(&path, "hit")
        .with_context(3)
        .with_lines(LineRange {
            start: 2,
            end: None,
        });
    let full = read(ReadTool::new(), request.clone()).await;
    let request = request.with_max_matches(1);
    let first = read(limited(4, usize::MAX), request.clone()).await;
    assert_eq!(numbers(&first), vec![2, 3, 4, 5]);
    assert_eq!(first.next_start, Some(6));
    let tail = read(limited(4, usize::MAX), resumed(request, &first)).await;
    assert_eq!(numbers(&tail), vec![6, 7, 8]);
    assert_eq!(tail.next_start, None);
    assert!(first.lines.into_iter().chain(tail.lines).eq(full.lines));
}

#[tokio::test]
async fn a_plain_tail_resumes_using_the_existing_line_range() {
    let directory = scratch("tail-page");
    let path = seed(&directory, "log.txt", "a\nb\nc\nd\ne\n");
    let request = plain(&path).with_tail(3);
    let full = read(ReadTool::new(), request.clone()).await;
    let first = read(limited(2, usize::MAX), request.clone()).await;
    assert_eq!(first.next_start, Some(5));
    let tail = read(limited(2, usize::MAX), resumed(request, &first)).await;
    assert_eq!(numbers(&tail), vec![5]);
    assert_eq!(tail.next_start, None);
    assert!(first.lines.into_iter().chain(tail.lines).eq(full.lines));
}
