//! Exercises the public Responses adapter over a real local TLS/HTTP/2 peer.
//!
//! The adapter receives a host-injected reqwest client so the ephemeral local
//! certificate can be trusted without changing machine trust stores. The
//! fixture accepts only ALPN `h2`; every successful request therefore proves
//! TLS negotiation, HTTP/2 framing, streaming decode and client reuse.

#[path = "tls_h2_server.rs"]
mod server;

use std::{error::Error, sync::Arc, time::Instant};

use futures_util::StreamExt;
use norte_core::Error as NorteError;
use norte_http::{
    AuthScheme, HttpHead, HttpMethod, HttpRequest, HttpResponse, HttpTransport, GenerationWire,
    port::TransportFuture,
    prepared::{Prepared, PreparedBody},
};
use reqwest::{Client, Method, Version};

type BenchError = Box<dyn Error + Send + Sync>;

pub(super) async fn run() -> Result<(), BenchError> {
    println!(
        "scenario measured_requests observed_requests sockets tls_h2_connections h2_requests max_active_requests connection_errors elapsed_ms"
    );

    let server = server::Server::start().await?;
    let transport = Arc::new(ReqwestTransport::new(&server.root_certificate_der)?);
    let transport: Arc<dyn HttpTransport> = transport;
    let adapter = super::adapter(&server.base_url, Some(transport))?;
    let request = super::request(&adapter, "TLS HTTP/2 reuse fixture");
    let before = Instant::now();
    for _ in 0..40 {
        super::finish(&adapter, request.clone()).await?;
    }
    check_metrics(&server, 40, Some(1), "tls_h2_reuse")?;
    print_metrics("tls_h2_reuse", 40, &server, before.elapsed());
    server.stop().await?;

    let server = server::Server::start().await?;
    let transport = Arc::new(ReqwestTransport::new(&server.root_certificate_der)?);
    let transport: Arc<dyn HttpTransport> = transport;
    let adapter = super::adapter(&server.base_url, Some(transport))?;
    let request = super::request(&adapter, "TLS HTTP/2 concurrency fixture");
    // Establish the shared HTTP/2 connection before fanning out requests. This
    // isolates multiplexing behavior from the client's cold-start connection race.
    super::finish(&adapter, request.clone()).await?;
    let before = Instant::now();
    let mut tasks = Vec::new();
    for _ in 0..8 {
        let adapter = adapter.clone();
        let request = request.clone();
        tasks.push(tokio::spawn(async move {
            for _ in 0..8 {
                super::finish(&adapter, request.clone()).await?;
            }
            Ok::<(), BenchError>(())
        }));
    }
    for task in tasks {
        task.await??;
    }
    check_metrics(&server, 65, Some(1), "tls_h2_concurrent")?;
    let max = server
        .metrics
        .maximum_active
        .load(std::sync::atomic::Ordering::Relaxed);
    if max < 2 {
        return Err(
            format!("HTTP/2 concurrency fixture observed only {max} active requests").into(),
        );
    }
    print_metrics("tls_h2_concurrent", 64, &server, before.elapsed());
    server.stop().await?;
    Ok(())
}

fn check_metrics(
    server: &server::Server,
    expected_requests: usize,
    expected_connections: Option<usize>,
    scenario: &str,
) -> Result<(), BenchError> {
    use std::sync::atomic::Ordering::Relaxed;

    let observed = server.metrics.requests.load(Relaxed);
    let h2_requests = server.metrics.h2_requests.load(Relaxed);
    let connections = server.metrics.tls_h2_connections.load(Relaxed);
    let accepted = server.metrics.accepted.load(Relaxed);
    let connections_match = expected_connections.map_or(connections > 0, |expected| {
        connections == expected && accepted == expected
    });
    if observed != expected_requests || h2_requests != expected_requests || !connections_match {
        return Err(format!(
            "{scenario}: expected {expected_requests} HTTP/2 requests with connection condition {expected_connections:?}, got requests={observed}, h2={h2_requests}, connections={connections}, sockets={accepted}"
        ).into());
    }
    Ok(())
}

fn print_metrics(
    scenario: &str,
    expected: usize,
    server: &server::Server,
    elapsed: std::time::Duration,
) {
    use std::sync::atomic::Ordering::Relaxed;

    let metrics = &server.metrics;
    println!(
        "{scenario} {expected} {} {} {} {} {} {} {:.3}",
        metrics.requests.load(Relaxed),
        metrics.accepted.load(Relaxed),
        metrics.tls_h2_connections.load(Relaxed),
        metrics.h2_requests.load(Relaxed),
        metrics.maximum_active.load(Relaxed),
        metrics.connection_errors.load(Relaxed),
        elapsed.as_secs_f64() * 1_000.0,
    );
}

struct ReqwestTransport {
    client: Client,
}

impl ReqwestTransport {
    fn new(root_der: &[u8]) -> Result<Self, BenchError> {
        let root = reqwest::Certificate::from_der(root_der)?;
        let client = Client::builder()
            .add_root_certificate(root)
            .redirect(reqwest::redirect::Policy::none())
            .http2_adaptive_window(true)
            .build()?;
        Ok(Self { client })
    }
}

impl HttpTransport for ReqwestTransport {
    fn send(&self, request: HttpRequest) -> TransportFuture<'_> {
        let client = self.client.clone();
        Box::pin(async move {
            if !matches!(&request.auth, AuthScheme::None) {
                return Err(NorteError::InvalidInput(
                    "TLS/HTTP2 fixture only accepts credential-free requests".into(),
                ));
            }
            let prepared = Prepared::new(request)?;
            let method = match prepared.method {
                HttpMethod::Get => Method::GET,
                HttpMethod::Post => Method::POST,
                HttpMethod::Put => Method::PUT,
                HttpMethod::Patch => Method::PATCH,
                HttpMethod::Delete => Method::DELETE,
            };
            let mut builder = client.request(method, prepared.url.clone());
            for (name, value) in prepared.header_pairs() {
                builder = builder.header(name, value);
            }
            builder = match prepared.body {
                PreparedBody::Empty => builder,
                PreparedBody::Bytes(bytes) => builder.body(bytes),
                PreparedBody::Multipart(_) | PreparedBody::Stream { .. } => {
                    return Err(NorteError::InvalidInput(
                        "TLS/HTTP2 fixture transport only supports byte request bodies".into(),
                    ));
                }
            };
            let response = builder
                .send()
                .await
                .map_err(|error| NorteError::Other(format!("{:?}", error.without_url())))?;
            if response.version() != Version::HTTP_2 {
                return Err(NorteError::Other(format!(
                    "expected HTTP/2 response, received {:?}",
                    response.version()
                )));
            }
            let status = response.status().as_u16();
            let mut headers = norte_http::Headers::new();
            for (name, value) in response.headers() {
                if let Ok(value) = value.to_str() {
                    let _ = headers.append(name.as_str(), value);
                }
            }
            let request_id = headers.get("x-request-id").map(str::to_owned);
            let body = Box::pin(response.bytes_stream().map(|chunk| {
                chunk.map_err(|error| NorteError::Other(error.without_url().to_string()))
            }));
            Ok(HttpResponse {
                head: HttpHead {
                    status,
                    request_id,
                    retry_count: 0,
                    headers,
                },
                body,
            })
        })
    }
}
