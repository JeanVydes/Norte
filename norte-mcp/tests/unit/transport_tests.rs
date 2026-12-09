use super::*;
use crate::jsonrpc::{Notification, Request, RequestId, Response};
use serde_json::json;
use tokio::io::{AsyncWriteExt, BufReader};

#[tokio::test]
async fn framing_round_trips_over_a_byte_stream() {
    let (left, right) = tokio::io::duplex(512);
    let (left_read, mut left_write) = tokio::io::split(left);
    let (right_read, mut right_write) = tokio::io::split(right);
    let mut left_read = BufReader::new(left_read);
    let mut right_read = BufReader::new(right_read);

    let request = Message::Request(Request::new(
        RequestId::Number(1),
        "tools/list",
        Some(json!({ "cursor": "c" })),
    ));
    write_framed(&mut left_write, &request)
        .await
        .expect("write");
    assert_eq!(
        read_framed(&mut right_read).await.expect("read"),
        Some(request)
    );

    let response = Message::Response(Response::success(RequestId::Number(1), json!({})));
    write_framed(&mut right_write, &response)
        .await
        .expect("write");
    assert_eq!(
        read_framed(&mut left_read).await.expect("read"),
        Some(response)
    );
}

#[tokio::test]
async fn framing_skips_blank_lines_and_sees_end_of_stream() {
    let (mut writer, reader) = tokio::io::duplex(64);
    let (reader, _keep_open) = tokio::io::split(reader);
    let mut reader = BufReader::new(reader);
    writer
        .write_all(b"\n\n{\"jsonrpc\":\"2.0\",\"method\":\"ping\"}\n")
        .await
        .expect("write");
    let message = read_framed(&mut reader).await.expect("read");
    assert!(matches!(message, Some(Message::Notification(_))));

    drop(writer);
    assert_eq!(read_framed(&mut reader).await.expect("eof"), None);
}

/// A frame with no newline is refused at the bound instead of growing.
#[tokio::test]
async fn an_endless_frame_is_refused_at_the_bound() {
    let endless = vec![b'a'; MAX_FRAME_BYTES + 1];
    let mut reader = std::io::Cursor::new(endless);
    let error = read_framed(&mut reader)
        .await
        .expect_err("a frame with no newline is refused");
    assert!(error.to_string().contains("frame"), "{error}");
}

#[tokio::test]
async fn channel_pair_is_bidirectional() {
    let (left, right) = ChannelTransport::pair();
    let ping = Message::Notification(Notification::new("ping", None));
    left.send(ping.clone()).await.expect("send");
    assert_eq!(right.recv().await.expect("recv"), Some(ping.clone()));

    right.send(ping.clone()).await.expect("send");
    assert_eq!(left.recv().await.expect("recv"), Some(ping));
}

#[tokio::test]
async fn a_dropped_channel_end_reports_closed() {
    let (left, right) = ChannelTransport::pair();
    drop(right);
    let error = left
        .send(Message::Notification(Notification::new("ping", None)))
        .await
        .expect_err("closed");
    assert!(matches!(error, McpError::Closed));
}

/// A frame cut short by a cancellation is not followed by another one: the
/// writer is left broken instead of appending to the partial frame.
#[tokio::test]
async fn a_cancelled_write_breaks_the_writer() {
    // A pipe that accepts nothing: the write is still pending when it is
    // dropped, which is what a cancelled caller leaves behind.
    let (mut write, _read) = tokio::io::duplex(1);
    let mut writer = FrameWriter::new();
    let message = Message::Notification(Notification::new("ping", None));
    let pending = writer.write(&mut write, &message);
    let cut = tokio::time::timeout(std::time::Duration::from_millis(10), pending).await;
    assert!(
        cut.is_err(),
        "the write is still pending, so it was cut short"
    );

    let error = writer
        .write(&mut write, &message)
        .await
        .expect_err("the writer is broken");
    assert!(error.to_string().contains("cancelled"), "{error}");
}

#[cfg(unix)]
#[tokio::test]
async fn stdio_round_trips_through_a_child_process() {
    let transport = StdioTransport::spawn("cat", &[]).expect("spawn cat");
    let request = Message::Request(Request::new(RequestId::Number(1), "ping", None));
    transport.send(request.clone()).await.expect("send");
    let echoed = transport.recv().await.expect("recv");
    assert_eq!(echoed, Some(request));
    transport.close().await.expect("close");
}
