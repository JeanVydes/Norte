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
    VendorProfile::builder()
        .provider(ProviderId::new("acme")?)
        .wire(WireFamily::new("acme.wire")?)
        .base_url(base)
        .endpoint(Endpoint::Inference, "events")
        .build()
}

fn request(base: &str) -> norte_core::Result<HttpRequest> {
    HttpRequest::post_json(&profile(base)?, "events", &serde_json::json!({ "a": 1 }))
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
async fn an_error_status_is_an_answer_with_its_body() {
    let base = serve(Answer {
        status: "429 Too Many Requests",
        body: vec!["{\"error\":", "\"slow down\"}"],
    })
    .await
    .expect("server");
    let transport = NativeTransport::new().expect("transport");

    // The transport reports what the server said, status included; what it
    // means is the protocol's decision.
    let response = transport
        .send(request(&base).expect("request"))
        .await
        .expect("an error status is still an answer");
    assert_eq!(response.head.status, 429);
    let body = norte_http::ported::read_bounded(response)
        .await
        .expect("body");
    assert!(String::from_utf8_lossy(&body).contains("slow down"));
}

#[tokio::test]
async fn a_provider_error_is_explained_before_it_is_decoded() {
    let base = serve(Answer {
        status: "429 Too Many Requests",
        body: vec!["{\"error\":", "\"slow down\"}"],
    })
    .await
    .expect("server");
    let transport = NativeTransport::new().expect("transport");
    let response = transport
        .send(request(&base).expect("request"))
        .await
        .expect("answer");

    let error = norte_http::ported::check_status(response)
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
    let profile = VendorProfile::builder()
        .provider(ProviderId::new("aws")?)
        .wire(WireFamily::new("bedrock.converse")?)
        .base_url(&base)
        .endpoint(Endpoint::Inference, "model/x/converse")
        .auth(norte_http::AuthScheme::AwsSigV4(norte_http::AwsSigV4::new(
            norte_http::AwsCredentials::new("AKIDEXAMPLE", "secret"),
            norte_http::AwsSigningConfig::new("us-east-1", "bedrock"),
        )))
        .build()?;
    let transport = NativeTransport::new()?;
    let request = HttpRequest::post_json(&profile, "model/x/converse", &serde_json::json!({}))?;
    transport.send(request).await?;
    let sent = server.await.expect("server");
    assert!(
        sent.contains("authorization: AWS4-HMAC-SHA256 Credential=AKIDEXAMPLE/"),
        "{sent}"
    );
    assert!(sent.contains("x-amz-date: "), "{sent}");
    // Every header that was sent, host included, is what the signature covers,
    // except the signature itself, which cannot cover its own value.
    let sent_headers: Vec<String> = sent
        .lines()
        .skip(1)
        .take_while(|line| !line.is_empty())
        .filter_map(|line| line.split_once(':'))
        .map(|(name, _)| name.trim().to_ascii_lowercase())
        .filter(|name| name != "authorization")
        .collect();
    let signed_headers = sent
        .split("SignedHeaders=")
        .nth(1)
        .and_then(|rest| rest.split(',').next())
        .unwrap_or_default()
        .to_owned();
    for sent_header in &sent_headers {
        assert!(
            signed_headers.contains(sent_header.as_str()),
            "{sent_header} is sent, so it is signed: {signed_headers}"
        );
    }
    assert!(!sent.contains("secret"), "{sent}");
    Ok(())
}

/// A connection that never reached the server is retried, and the retry really
/// happens: the server only starts listening after the first attempt failed.
#[tokio::test]
async fn a_connection_that_never_reached_the_server_is_retried() -> norte_core::Result<()> {
    // Reserve a port, learn it, and release it: the first attempt has nothing
    // to connect to.
    let reserved = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let address = reserved.local_addr().expect("address");
    drop(reserved);

    // The server appears after a pause longer than the policy's first backoff,
    // so the retry is the attempt that succeeds.
    let server = tokio::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_millis(700)).await;
        let listener = TcpListener::bind(address).await.expect("rebind");
        let (mut socket, _) = listener.accept().await.expect("accept");
        let mut request = vec![0_u8; 4096];
        let _ = socket.read(&mut request).await;
        let _ = socket
            .write_all(b"HTTP/1.1 200 OK\r\ncontent-length: 2\r\nconnection: close\r\n\r\n{}")
            .await;
    });

    let base = format!("http://{address}");
    let profile = VendorProfile::builder()
        .provider(ProviderId::new("acme")?)
        .wire(WireFamily::new("acme.wire")?)
        .base_url(format!("{base}/v1"))
        .build()?;
    let transport = NativeTransport::new()?;
    let request = HttpRequest::on(&profile, norte_http::HttpMethod::Get, "models")?;
    let response = transport
        .send_with_retry(request, &norte_http::TransportPolicy::default())
        .await?;
    assert_eq!(response.head.status, 200);
    assert!(
        response.head.retry_count >= 1,
        "the retries that made it succeed are counted, got {}",
        response.head.retry_count
    );
    server.await.expect("server");
    Ok(())
}

#[tokio::test]
async fn success_only_native_helpers_reject_provider_documents() {
    for case in ["json", "bytes", "sse"] {
        let base = serve(Answer {
            status: "401 Unauthorized",
            body: vec![r#"{"error":{"message":"denied"}}"#],
        })
        .await
        .expect("local fixture");
        let profile = profile(&base).expect("profile");
        let client = norte_http::HttpClient::new().expect("client");
        let result = match case {
            "json" => client
                .send_post_json(&profile, "events", &serde_json::Value::Null)
                .await
                .map(|_| ()),
            "bytes" => client.send_get_bytes(&profile, "events").await.map(|_| ()),
            _ => client
                .send_sse(&profile, "events", &serde_json::Value::Null)
                .await
                .map(|_| ()),
        };
        let norte_core::Error::Provider(error) = result.expect_err("401 is a provider failure")
        else {
            panic!("expected provider error")
        };
        assert_eq!(error.status, Some(401));
        assert_eq!(
            error.extensions.get("request_id"),
            Some(&serde_json::json!("req-42"))
        );
    }
}
