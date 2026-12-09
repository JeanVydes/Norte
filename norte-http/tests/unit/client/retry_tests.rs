//! Real requests with a deterministic connector: DNS fails exactly once, then
//! resolves to the loopback listener. Nothing depends on a race to bind a port.

use super::harness::*;
use crate::port::{HttpMethod, HttpRequest};
use crate::transports::native::NativeTransport;
use reqwest::dns::{Addrs, Name, Resolve, Resolving};
use std::net::{Ipv4Addr, SocketAddr};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use tokio::io::AsyncWriteExt;
use tokio::net::TcpListener;

struct ResolveAfter {
    address: SocketAddr,
    failures: usize,
    calls: AtomicUsize,
}

impl Resolve for ResolveAfter {
    fn resolve(&self, _: Name) -> Resolving {
        let fail = self.calls.fetch_add(1, Ordering::SeqCst) < self.failures;
        let address = self.address;
        Box::pin(async move {
            if fail {
                Err(std::io::Error::other("test resolver temporarily unavailable").into())
            } else {
                Ok(Box::new(std::iter::once(address)) as Addrs)
            }
        })
    }
}

#[tokio::test]
async fn connection_retries_are_counted_on_success_and_exhaustion() {
    for failures in [1, 3] {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
            .await
            .expect("loopback");
        let address = listener.local_addr().expect("address");
        let resolver = Arc::new(ResolveAfter {
            address,
            failures,
            calls: 0.into(),
        });
        let client = reqwest::Client::builder()
            .no_proxy()
            .retry(reqwest::retry::never())
            .dns_resolver(resolver.clone())
            .build()
            .expect("client");
        let server = tokio::spawn(async move {
            let mut peer = accept_request(&listener).await;
            peer.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n")
                .await
                .expect("response");
        });
        let url = url::Url::parse(&format!("http://retry.test:{}/", address.port())).expect("URL");
        let result = NativeTransport::with_client(client)
            .send_with_retry(
                HttpRequest::to(url, HttpMethod::Get),
                &TransportPolicy {
                    max_retries: 2,
                    base: Duration::ZERO,
                    ..policy()
                },
            )
            .await;
        if failures == 1 {
            assert_eq!(result.expect("eventual response").head.retry_count, 1);
            server.await.expect("server");
            assert_eq!(resolver.calls.load(Ordering::SeqCst), 2);
        } else {
            let norte_core::Error::Provider(error) = result.expect_err("DNS exhausted") else {
                panic!("provider error")
            };
            assert_eq!(error.transport_retries, 2);
            assert_eq!(resolver.calls.load(Ordering::SeqCst), 3);
            server.abort();
        }
    }
}
