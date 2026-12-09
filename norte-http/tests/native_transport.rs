//! The native transport against a real socket.
//!
//! The server is a [`TcpListener`] in this process: the test speaks `HTTP` to
//! the transport over a real connection, so nothing is mocked and nothing
//! outside the machine is needed. What the scripted server sends is the only
//! thing the test controls.

#![cfg(not(target_family = "wasm"))]

use futures_util::StreamExt;
use norte_core::{ProviderId, WireFamily};
use norte_http::port::{HttpRequest, HttpResponse, HttpTransport};
use norte_http::transports::native::NativeTransport;
use norte_http::{Endpoint, VendorProfile};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

/// One canned answer: the head, and the body chunks, sent one at a time.
struct Answer {
    status: &'static str,
    body: Vec<&'static str>,
}

/// Serves one connection with `answer`, and returns the base URL.
async fn serve(answer: Answer) -> std::io::Result<String> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let address = listener.local_addr()?;
    tokio::spawn(async move {
        let Ok((mut socket, _)) = listener.accept().await else {
            return;
        };
        let mut request = [0_u8; 4096];
        let _ = socket.read(&mut request).await;
        let head = format!(
            "HTTP/1.1 {}\r\ncontent-type: text/event-stream\r\nx-request-id: req-42\r\nconnection: close\r\n\r\n",
            answer.status
        );
        if socket.write_all(head.as_bytes()).await.is_err() {
            return;
        }
        for chunk in answer.body {
            if socket.write_all(chunk.as_bytes()).await.is_err() {
                return;
            }
            let _ = socket.flush().await;
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        let _ = socket.shutdown().await;
    });
    Ok(format!("http://{address}/v1"))
}

fn profile(base: &str) -> norte_core::Result<VendorProfile> {
    Ok(VendorProfile::new(
        ProviderId::new("acme")?,
        WireFamily::new("acme.wire")?,
        base,
    )?
    .with_endpoint(Endpoint::Inference, "events"))
}

fn request(base: &str) -> norte_core::Result<HttpRequest> {
    Ok(HttpRequest::post_json(
        &profile(base)?,
        "events",
        &serde_json::json!({ "a": 1 }),
    ))
}

#[tokio::test]
async fn a_streamed_body_arrives_in_chunks() {
    let base = serve(Answer {
        status: "200 OK",
        body: vec!["data: one\n\n", "data: two\n\n"],
    })
    .await
    .expect("server");
    let transport = NativeTransport::new().expect("transport");

    let HttpResponse { head, body } = transport
        .send(request(&base).expect("request"))
        .await
        .expect("send");

    assert_eq!(head.status, 200);
    assert_eq!(head.request_id.as_deref(), Some("req-42"));
    // The head carries every response header, so a transfer can read a
    // location, a range or a disposition without a second call.
    assert_eq!(head.header("Content-Type"), Some("text/event-stream"));
    assert_eq!(head.header("X-Request-Id"), Some("req-42"));
    let chunks: Vec<_> = body.map(|chunk| chunk.expect("chunk")).collect().await;
    assert!(
        chunks.len() > 1,
        "the body is not one buffered chunk: {chunks:?}"
    );
    let whole: Vec<u8> = chunks.concat();
    assert_eq!(whole, b"data: one\n\ndata: two\n\n");
}

#[tokio::test]
async fn an_error_status_is_a_provider_error_with_its_message() {
    let base = serve(Answer {
        status: "429 Too Many Requests",
        body: vec!["{\"error\":", "\"slow down\"}"],
    })
    .await
    .expect("server");
    let transport = NativeTransport::new().expect("transport");

    let error = transport
        .send(request(&base).expect("request"))
        .await
        .expect_err("status");

    assert_eq!(
        error.provider_kind(),
        Some(norte_core::ProviderErrorKind::RateLimited)
    );
    assert!(error.to_string().contains("slow down"), "{error}");
}

#[tokio::test]
async fn a_sigv4_profile_is_signed_over_what_is_sent() -> norte_core::Result<()> {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let address = listener.local_addr().expect("address");
    let server = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.expect("accept");
        let mut request = vec![0_u8; 8192];
        let read = socket.read(&mut request).await.expect("read");
        let text = String::from_utf8_lossy(request.get(..read).unwrap_or_default()).into_owned();
        let _ = socket
            .write_all(b"HTTP/1.1 200 OK\r\ncontent-length: 2\r\nconnection: close\r\n\r\n{}")
            .await;
        let _ = socket.shutdown().await;
        text
    });
    let base = format!("http://{address}");
    let profile = VendorProfile::new(
        ProviderId::new("aws")?,
        WireFamily::new("bedrock.converse")?,
        &base,
    )?
    .with_endpoint(Endpoint::Inference, "model/x/converse")
    .with_auth(norte_http::AuthScheme::AwsSigV4(norte_http::AwsSigV4::new(
        norte_http::AwsCredentials::new("AKIDEXAMPLE", "secret"),
        norte_http::AwsSigningConfig::new("us-east-1", "bedrock"),
    )));
    let transport = NativeTransport::new()?;
    let request = HttpRequest::post_json(&profile, "model/x/converse", &serde_json::json!({}));
    transport.send(request).await?;
    let sent = server.await.expect("server");
    assert!(
        sent.contains("authorization: AWS4-HMAC-SHA256 Credential=AKIDEXAMPLE/"),
        "{sent}"
    );
    assert!(sent.contains("x-amz-date: "), "{sent}");
    // Every header that was sent, host included, is what the signature covers.
    assert!(
        sent.contains("SignedHeaders=accept;content-type;host;x-amz-date, "),
        "{sent}"
    );
    assert!(!sent.contains("secret"), "{sent}");
    Ok(())
}
