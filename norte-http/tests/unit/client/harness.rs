//! The harness the client cases share: a loopback server and the helpers that drive it.

use crate::client::*;

pub(super) use crate::client::failure::never_reached_provider;
pub(super) use crate::transport::TransportPolicy;
pub(super) use crate::transports::native::wire::request_id;
use norte_core::Error;
use norte_core::ProviderErrorKind;
pub(super) use std::time::Duration;

use norte_core::{ProviderId, WireFamily};
use tokio::io::AsyncReadExt;
use tokio::net::{TcpListener, TcpStream};
use tokio::task::JoinHandle;

pub(super) const HEADERS: &[u8] =
    b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n";

pub(super) async fn loopback(policy: TransportPolicy) -> (HttpClient, VendorProfile, TcpListener) {
    let listener = TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))
        .await
        .expect("bind loopback");
    let profile = VendorProfile::builder()
        .provider(ProviderId::new("local").expect("provider"))
        .wire(WireFamily::new("test").expect("wire"))
        .base_url(format!(
            "http://{}",
            listener.local_addr().expect("address")
        ))
        .build()
        .expect("profile");
    let client = HttpClient {
        inner: reqwest::Client::builder()
            .no_proxy()
            .build()
            .expect("client"),
        policy,
    };
    (client, profile, listener)
}

pub(super) fn policy() -> TransportPolicy {
    TransportPolicy {
        request_timeout: Some(Duration::from_secs(10)),
        stream_idle_timeout: Some(Duration::from_secs(30)),
        ..TransportPolicy::default()
    }
}

pub(super) fn open(client: HttpClient, profile: VendorProfile) -> JoinHandle<Result<SseStream>> {
    tokio::spawn(async move { client.send_sse(&profile, "events", &Value::Null).await })
}

pub(super) async fn accept_request(listener: &TcpListener) -> TcpStream {
    let (mut socket, _) = listener.accept().await.expect("accept");
    let mut request = Vec::new();
    loop {
        let mut byte = [0];
        socket.read_exact(&mut byte).await.expect("request headers");
        request.push(byte[0]);
        if request.ends_with(b"\r\n\r\n") {
            break;
        }
        assert!(request.len() < 16 * 1024, "bounded test headers");
    }
    let headers = String::from_utf8(request).expect("headers");
    let length = headers.lines().find_map(|line| {
        let (name, value) = line.split_once(':')?;
        name.eq_ignore_ascii_case("content-length")
            .then(|| value.trim().parse::<usize>().expect("content length"))
    });
    if let Some(length) = length {
        socket
            .read_exact(&mut vec![0; length])
            .await
            .expect("request body");
    }
    socket
}

pub(super) async fn disconnected(socket: &mut TcpStream) {
    let mut byte = [0];
    let read = tokio::time::timeout(Duration::from_secs(5), socket.read(&mut byte))
        .await
        .expect("client must release socket");
    assert!(matches!(read, Ok(0) | Err(_)), "expected EOF or reset");
}

pub(super) fn assert_timeout(error: &Error) {
    assert_eq!(error.provider_kind(), Some(ProviderErrorKind::Transport));
    assert!(!never_reached_provider(error), "timeouts must not retry");
}
