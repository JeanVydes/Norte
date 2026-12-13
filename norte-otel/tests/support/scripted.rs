//! A scripted transport: the port, with an answer the test writes.
//!
//! It is what the decorator is tested against, because the decorator must not
//! know which transport it wraps: what it sees is the port's own request and
//! response, and this is the smallest faithful implementation of them.

use std::sync::{Arc, Mutex};

use bytes::Bytes;
use norte_core::{Error, ProviderErrorKind, Result};
use norte_http::port::TransportFuture;
use norte_http::{Body, HttpHead, HttpRequest, HttpResponse, HttpTransport};

/// What the scripted transport answers.
///
/// A body error is kept as its kind and message rather than as the `Error`
/// itself, which is not `Clone`: the transport builds a fresh one per call, as
/// a real one would.
#[derive(Clone)]
#[allow(
    dead_code,
    reason = "every test binary includes this module; only some script a failure"
)]
pub enum Answer {
    /// A response with this head and these body items.
    Response {
        head: HttpHead,
        chunks: Vec<std::result::Result<Bytes, (ProviderErrorKind, &'static str)>>,
    },
    /// A failure before any response.
    Failure(&'static str),
}

/// What the transport recorded of one request.
///
/// A request is not `Clone`, because its body may be a stream that can be sent
/// once, so the parts a test checks are kept instead of the whole request.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Recorded {
    /// The path it was sent to.
    pub path: String,
    /// What it accepted back.
    pub accept: String,
    /// The profile's headers, as they were when it was sent.
    pub profile_headers: std::collections::BTreeMap<String, String>,
    pub operation_headers: norte_http::Headers,
}

impl From<&HttpRequest> for Recorded {
    fn from(request: &HttpRequest) -> Self {
        Self {
            path: request.url().path().to_owned(),
            accept: request.accept.clone(),
            operation_headers: request.headers.clone(),
            profile_headers: request
                .default_headers
                .iter()
                .map(|(name, values)| {
                    (
                        name.as_str().to_owned(),
                        values.first().cloned().unwrap_or_default(),
                    )
                })
                .collect(),
        }
    }
}

/// A transport that answers with one script and records what it was sent.
#[derive(Clone)]
pub struct ScriptedTransport {
    answer: Answer,
    pub sent: Arc<Mutex<Vec<Recorded>>>,
}

impl ScriptedTransport {
    /// A transport that answers `answer`.
    pub fn new(answer: Answer) -> Self {
        Self {
            answer,
            sent: Arc::new(Mutex::new(Vec::new())),
        }
    }

    /// A transport answering one successful response whose body is `chunks`.
    pub fn streaming(chunks: &[&'static str]) -> Self {
        Self::new(Answer::Response {
            head: HttpHead {
                status: 200,
                request_id: Some("req-42".to_owned()),
                retry_count: 1,
                headers: norte_http::Headers::new(),
            },
            chunks: chunks
                .iter()
                .map(|chunk| Ok(Bytes::from_static(chunk.as_bytes())))
                .collect(),
        })
    }

    /// The requests it was sent, in order.
    #[allow(
        dead_code,
        reason = "every test binary includes this module; only some read the requests"
    )]
    pub fn requests(&self) -> Vec<Recorded> {
        self.sent
            .lock()
            .map(|sent| sent.clone())
            .unwrap_or_default()
    }
}

impl HttpTransport for ScriptedTransport {
    fn send(&self, request: HttpRequest) -> TransportFuture<'_> {
        if let Ok(mut sent) = self.sent.lock() {
            sent.push(Recorded::from(&request));
        }
        let answer = self.answer.clone();
        Box::pin(async move {
            match answer {
                Answer::Response { head, chunks } => Ok(HttpResponse {
                    head,
                    body: Box::pin(futures_util::stream::iter(chunks.into_iter().map(
                        |chunk| match chunk {
                            Ok(bytes) => Ok(bytes),
                            Err((kind, message)) => Err(Error::provider(
                                norte_core::ProviderError::new(kind, message),
                            )),
                        },
                    ))),
                }),
                Answer::Failure(message) => Err(Error::provider(norte_core::ProviderError::new(
                    norte_core::ProviderErrorKind::Transport,
                    message,
                ))),
            }
        })
    }
}

/// A profile pointing at a host with a non-default port, so the endpoint an
/// instrumentation reads is not the scheme's default.
///
/// # Errors
///
/// Returns an error when the provider id, wire family or URL is invalid.
pub fn profile() -> Result<norte_http::VendorProfile> {
    norte_http::VendorProfile::builder()
        .provider(norte_core::ProviderId::new("acme")?)
        .wire(norte_core::WireFamily::new("acme.wire")?)
        .base_url("http://127.0.0.1:8080/v1")
        .endpoint(norte_http::Endpoint::Inference, "events")
        .build()
}

/// A request to the scripted profile.
///
/// # Errors
///
/// Returns an error when the profile is invalid.
pub fn request() -> Result<HttpRequest> {
    Ok(
        HttpRequest::on(&profile()?, norte_http::HttpMethod::Post, "events")?.with_body(
            Body::Bytes {
                content_type: "application/json".to_owned(),
                bytes: Bytes::from_static(b"{\"a\":1}"),
            },
        ),
    )
}
