use std::{
    error::Error,
    io,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};

use bytes::Bytes;
use http_body_util::{BodyExt, Full};
use hyper::{
    Request, Response,
    body::Incoming,
    http::{HeaderValue, StatusCode, Version, header::CONTENT_TYPE},
    server::conn::http2,
    service::service_fn,
};
use hyper_util::rt::{TokioExecutor, TokioIo};
use rcgen::{CertifiedKey, generate_simple_self_signed};
use tokio::{
    net::{TcpListener, TcpStream},
    sync::oneshot,
    task::{JoinHandle, JoinSet},
    time::{sleep, timeout},
};
use tokio_rustls::{TlsAcceptor, rustls};

type DynError = Box<dyn Error + Send + Sync>;

const SSE_RESPONSE: &[u8] = b"data: {\"type\":\"response.created\",\"response\":{\"id\":\"tls-h2\",\"status\":\"in_progress\"}}\n\ndata: {\"type\":\"response.output_text.delta\",\"output_index\":0,\"delta\":\"fixture\"}\n\ndata: {\"type\":\"response.completed\",\"response\":{\"id\":\"tls-h2\",\"status\":\"completed\"}}\n\n";

#[derive(Default)]
pub(super) struct Metrics {
    pub(super) accepted: AtomicUsize,
    pub(super) tls_h2_connections: AtomicUsize,
    pub(super) requests: AtomicUsize,
    pub(super) h2_requests: AtomicUsize,
    pub(super) connection_errors: AtomicUsize,
    active: AtomicUsize,
    pub(super) maximum_active: AtomicUsize,
}

pub(super) struct Server {
    pub(super) base_url: String,
    pub(super) root_certificate_der: Vec<u8>,
    pub(super) metrics: Arc<Metrics>,
    stop: oneshot::Sender<()>,
    task: JoinHandle<io::Result<()>>,
}

impl Server {
    pub(super) async fn start() -> Result<Self, DynError> {
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let address = listener.local_addr()?;
        let CertifiedKey { cert, key_pair } =
            generate_simple_self_signed(vec!["localhost".to_owned(), "127.0.0.1".to_owned()])?;
        let root_certificate_der = cert.der().to_vec();
        #[allow(deprecated)]
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let mut tls_config = rustls::ServerConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()?
            .with_no_client_auth()
            .with_single_cert(
                vec![cert.der().clone()],
                rustls::pki_types::PrivateKeyDer::Pkcs8(
                    rustls::pki_types::PrivatePkcs8KeyDer::from(key_pair.serialize_der()),
                ),
            )?;
        tls_config.alpn_protocols = vec![b"h2".to_vec()];
        let acceptor = TlsAcceptor::from(Arc::new(tls_config));
        let metrics = Arc::new(Metrics::default());
        let server_metrics = Arc::clone(&metrics);
        let (stop, mut stopped) = oneshot::channel();
        let task = tokio::spawn(async move {
            let mut connections = JoinSet::new();
            loop {
                tokio::select! {
                    _ = &mut stopped => break,
                    accepted = listener.accept() => {
                        let (socket, _) = accepted?;
                        server_metrics.accepted.fetch_add(1, Ordering::Relaxed);
                        let acceptor = acceptor.clone();
                        let metrics = Arc::clone(&server_metrics);
                        connections.spawn(async move { serve_tls_h2(socket, acceptor, metrics).await });
                    }
                    Some(joined) = connections.join_next(), if !connections.is_empty() => {
                        match joined {
                            Ok(Ok(())) => {}
                            Ok(Err(error)) => {
                                server_metrics.connection_errors.fetch_add(1, Ordering::Relaxed);
                                eprintln!("TLS/HTTP2 loopback connection ended with error: {error}");
                            }
                            Err(error) => {
                                server_metrics.connection_errors.fetch_add(1, Ordering::Relaxed);
                                eprintln!("TLS/HTTP2 loopback connection task failed: {error}");
                            }
                        }
                    }
                }
            }
            connections.abort_all();
            while connections.join_next().await.is_some() {}
            Ok(())
        });
        Ok(Self {
            base_url: format!("https://{address}/v1"),
            root_certificate_der,
            metrics,
            stop,
            task,
        })
    }

    pub(super) async fn stop(self) -> Result<(), DynError> {
        let _ = self.stop.send(());
        timeout(Duration::from_secs(2), self.task).await???;
        Ok(())
    }
}

async fn serve_tls_h2(
    socket: TcpStream,
    acceptor: TlsAcceptor,
    metrics: Arc<Metrics>,
) -> io::Result<()> {
    let tls = acceptor.accept(socket).await.map_err(io::Error::other)?;
    if tls.get_ref().1.alpn_protocol() != Some(b"h2") {
        return Err(io::Error::other("TLS ALPN did not negotiate HTTP/2"));
    }
    metrics.tls_h2_connections.fetch_add(1, Ordering::Relaxed);
    let service = service_fn(move |request: Request<Incoming>| {
        let metrics = Arc::clone(&metrics);
        async move { answer(request, metrics).await }
    });
    let builder = http2::Builder::new(TokioExecutor::new());
    builder
        .serve_connection(TokioIo::new(tls), service)
        .await
        .map_err(io::Error::other)
}

async fn answer(
    request: Request<Incoming>,
    metrics: Arc<Metrics>,
) -> Result<Response<Full<Bytes>>, std::convert::Infallible> {
    metrics.requests.fetch_add(1, Ordering::Relaxed);
    let version_is_h2 = request.version() == Version::HTTP_2;
    if version_is_h2 {
        metrics.h2_requests.fetch_add(1, Ordering::Relaxed);
    }
    let active = metrics.active.fetch_add(1, Ordering::Relaxed) + 1;
    metrics.maximum_active.fetch_max(active, Ordering::Relaxed);
    let path_is_responses = request.uri().path() == "/v1/responses";
    let post = request.method() == hyper::Method::POST;
    let body_is_valid = request
        .into_body()
        .collect()
        .await
        .ok()
        .is_some_and(|body| {
            serde_json::from_slice::<serde_json::Value>(&body.to_bytes())
                .is_ok_and(|value| value["stream"] == true)
        });
    sleep(Duration::from_millis(10)).await;
    metrics.active.fetch_sub(1, Ordering::Relaxed);

    let accepted = version_is_h2 && path_is_responses && post && body_is_valid;
    let mut response = if accepted {
        Response::new(Full::new(Bytes::from_static(SSE_RESPONSE)))
    } else {
        Response::new(Full::new(Bytes::from_static(b"invalid loopback request")))
    };
    *response.status_mut() = if accepted {
        StatusCode::OK
    } else {
        StatusCode::BAD_REQUEST
    };
    response.headers_mut().insert(
        CONTENT_TYPE,
        HeaderValue::from_static(if accepted {
            "text/event-stream"
        } else {
            "text/plain"
        }),
    );
    Ok(response)
}
