use super::harness::*;
use futures_util::FutureExt;
use futures_util::StreamExt;
use norte_core::ProviderErrorKind;
use tokio::io::AsyncWriteExt;

#[tokio::test]
async fn oversized_body_is_a_terminal_decode_error_including_at_eof() {
    for at_eof in [false, true] {
        let (client, profile, listener) = loopback(policy()).await;
        let opening = open(client, profile);
        let mut socket = accept_request(&listener).await;
        socket.write_all(HEADERS).await.expect("headers");
        let mut stream = opening.await.expect("task").expect("stream");
        let writer = tokio::spawn(async move {
            let mut frame = b"data: preserved\n\n".to_vec();
            frame.resize(frame.len() + 8 * 1024 * 1024, b'x');
            // At EOF this trailing CR is no longer a possible delimiter; without
            // EOF an ordinary byte already proves the frame is oversized.
            frame.push(if at_eof { b'\r' } else { b'x' });
            socket.write_all(&frame).await.expect("oversized frame");
            if at_eof {
                socket.shutdown().await.expect("EOF");
            }
            disconnected(&mut socket).await;
        });
        assert_eq!(
            stream
                .next()
                .await
                .expect("prior item")
                .expect("valid event")
                .data,
            "preserved"
        );
        let error = stream
            .next()
            .await
            .expect("item")
            .expect_err("oversized frame");
        assert_eq!(error.provider_kind(), Some(ProviderErrorKind::Decode));
        assert!(stream.next().await.is_none(), "decode failure ends stream");
        writer.await.expect("writer");
    }
}

#[tokio::test]
async fn provider_status_and_broken_body_are_not_retried() {
    for response in [
        b"HTTP/1.1 503 Unavailable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".as_slice(),
        b"HTTP/1.1 200 OK\r\nContent-Length: 100\r\nConnection: close\r\n\r\ndata: partial"
            .as_slice(),
    ] {
        let (client, profile, listener) = loopback(policy()).await;
        let opening = open(client, profile);
        let mut socket = accept_request(&listener).await;
        socket.write_all(response).await.expect("response");
        socket.shutdown().await.expect("close response");
        match opening.await.expect("task") {
            Ok(mut stream) => match stream.next().await.expect("item") {
                // A non-success status is an answer now: its metadata reaches
                // the caller on the first event, and check_status explains it
                // as the provider error it is.
                Ok(event) if event.response_status == Some(503) => {
                    assert_eq!(event.transport_retries, Some(0));
                }
                Ok(_) => panic!("the body was broken, so it is not a valid event"),
                // A truncated body is a transport failure of the read, not a
                // malformed frame: the connection ended before the bytes did.
                Err(error) => {
                    assert_eq!(error.provider_kind(), Some(ProviderErrorKind::Transport));
                }
            },
            Err(error) => assert_eq!(error.provider_kind(), Some(ProviderErrorKind::ServerError)),
        }
        assert!(
            listener.accept().now_or_never().is_none(),
            "provider may have done billable work"
        );
    }
}
