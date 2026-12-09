//! The native port returns redirect responses without silently sending another request.
#![cfg(not(target_family = "wasm"))]
use norte_http::transports::native::NativeTransport;
use norte_http::{HttpMethod, HttpRequest, HttpTransport};

#[tokio::test]
async fn a_redirect_is_returned_for_the_calling_protocol_to_decide() {
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
    use tokio::net::TcpListener;
    let first = TcpListener::bind(("127.0.0.1", 0)).await.expect("first");
    let second = TcpListener::bind(("127.0.0.1", 0)).await.expect("second");
    let url = url::Url::parse(&format!(
        "http://{}",
        first.local_addr().expect("first URL")
    ))
    .expect("URL");
    let redirect = format!(
        "HTTP/1.1 302 Found\r\nLocation: http://{}/next\r\nContent-Length: 0\r\n\r\n",
        second.local_addr().expect("other URL")
    );
    let server = tokio::spawn(async move {
        let (mut peer, _) = first.accept().await.expect("request");
        let mut first_byte = [0; 1];
        peer.read_exact(&mut first_byte).await.expect("request");
        peer.write_all(redirect.as_bytes()).await.expect("redirect");
    });
    let response = tokio::time::timeout(
        std::time::Duration::from_secs(2),
        NativeTransport::new()
            .expect("transport")
            .send(HttpRequest::to(url, HttpMethod::Get)),
    )
    .await
    .expect("no follow")
    .expect("response");
    assert_eq!(response.head.status, 302);
    server.await.expect("server");
}
