use super::harness::*;
use crate::port::MultipartField;
use crate::transport::TransportPolicy;
use futures_util::FutureExt;
use futures_util::StreamExt;
use serde_json::Value;
use tokio::io::AsyncWriteExt;

#[tokio::test]
async fn opening_deadline_cancels_a_request_without_headers() {
    let (client, profile, listener) = loopback(policy()).await;
    let opening = open(client, profile);
    let mut socket = accept_request(&listener).await;
    tokio::time::pause();
    tokio::time::advance(Duration::from_secs(11)).await;
    let error = opening
        .await
        .expect("task")
        .err()
        .expect("opening times out");
    assert_timeout(&error);
    disconnected(&mut socket).await;
    assert!(
        listener.accept().now_or_never().is_none(),
        "no duplicate request"
    );
}

#[tokio::test]
async fn active_body_outlives_opening_deadline_then_idle_closes_socket() {
    let (client, profile, listener) = loopback(policy()).await;
    let opening = open(client, profile);
    let mut socket = accept_request(&listener).await;
    socket.write_all(HEADERS).await.expect("headers");
    let mut stream = opening.await.expect("task").expect("stream");
    tokio::time::pause();
    for _ in 0..4 {
        tokio::time::advance(Duration::from_secs(6)).await;
        tokio::time::resume();
        socket.write_all(b"data: active\n\n").await.expect("event");
        assert_eq!(
            stream.next().await.expect("item").expect("event").data,
            "active"
        );
        tokio::time::pause();
    }
    // Poll once to start the idle wait before advancing the clock.
    let waiting = tokio::spawn(async move {
        let item = stream.next().await.expect("idle error");
        assert!(stream.next().await.is_none(), "terminal error");
        item
    });
    tokio::task::yield_now().await;
    tokio::time::advance(Duration::from_secs(31)).await;
    assert_timeout(&waiting.await.expect("task").expect_err("idle timeout"));
    disconnected(&mut socket).await;
    assert!(
        listener.accept().now_or_never().is_none(),
        "no retry after headers/body"
    );
}

#[tokio::test]
async fn dropping_stream_or_cancelling_open_releases_socket() {
    for before_headers in [true, false] {
        let (client, profile, listener) = loopback(policy()).await;
        let opening = open(client, profile);
        let mut socket = accept_request(&listener).await;
        if before_headers {
            opening.abort();
            assert!(opening.await.err().expect("cancelled").is_cancelled());
        } else {
            socket.write_all(HEADERS).await.expect("headers");
            let mut stream = opening.await.expect("task").expect("stream");
            socket.write_all(b"data: first\n\n").await.expect("event");
            stream.next().await.expect("item").expect("event");
            drop(stream);
        }
        disconnected(&mut socket).await;
    }
}

#[tokio::test]
async fn explicit_none_disables_opening_deadline() {
    let (client, profile, listener) = loopback(TransportPolicy {
        request_timeout: None,
        ..policy()
    })
    .await;
    let opening = open(client, profile);
    let mut socket = accept_request(&listener).await;
    tokio::time::pause();
    tokio::time::advance(Duration::from_secs(600)).await;
    assert!(
        !opening.is_finished(),
        "None must not inherit a default deadline"
    );
    tokio::time::resume();
    socket.write_all(HEADERS).await.expect("headers");
    socket.write_all(b"data: late\n\n").await.expect("event");
    let mut stream = opening.await.expect("task").expect("stream");
    assert_eq!(
        stream.next().await.expect("item").expect("event").data,
        "late"
    );
    drop(stream);
    disconnected(&mut socket).await;
}

#[tokio::test]
async fn non_streaming_deadlines_include_response_body_and_none_disables_them() {
    for mode in 0..3 {
        for timeout in [Some(Duration::from_secs(10)), None] {
            let (client, profile, listener) = loopback(TransportPolicy {
                request_timeout: timeout,
                ..policy()
            })
            .await;
            let request = tokio::spawn(async move {
                match mode {
                    0 => client
                        .send_post_json(&profile, "json", &Value::Null)
                        .await
                        .map(|_| ()),
                    1 => client
                        .send_post_multipart(
                            &profile,
                            "upload",
                            vec![MultipartField::Text {
                                name: "field".to_owned(),
                                value: "value".to_owned(),
                            }],
                        )
                        .await
                        .map(|_| ()),
                    _ => client.send_get_bytes(&profile, "bytes").await.map(|_| ()),
                }
            });
            let mut socket = accept_request(&listener).await;
            socket
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\n")
                .await
                .expect("headers");
            tokio::time::pause();
            tokio::time::advance(Duration::from_secs(600)).await;
            if timeout.is_some() {
                assert_timeout(&request.await.expect("task").expect_err("body deadline"));
            } else {
                assert!(!request.is_finished(), "None has no body deadline");
                tokio::time::resume();
                socket.write_all(b"{}").await.expect("body");
                request.await.expect("task").expect("response");
            }
            disconnected(&mut socket).await;
            if timeout.is_some() {
                tokio::time::resume();
            }
        }
    }
}
