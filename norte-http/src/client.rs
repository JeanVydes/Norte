use std::time::Duration;

use futures_util::StreamExt;
use reqwest::header::{ACCEPT, RETRY_AFTER};
use reqwest::{Method, RequestBuilder, Response, StatusCode};
use serde_json::Value;

use norte_core::{Error, ProviderError, ProviderErrorKind, Result};

use crate::port::{HttpHead, HttpMethod, HttpRequest, HttpResponse, HttpTransport, MultipartField};
use crate::sse::{SseDecoder, SseEvent, SseStream};
use crate::transport::{TransportPolicy, parse_retry_after, parse_retry_delay};
use crate::vendor::VendorProfile;

/// Names the stage a transport failure happened in, so a retry can tell "never
/// reached the provider" from "may already be running".
const STAGE: &str = "transport";

/// The shared transport. It owns the [`TransportPolicy`], auth application and
/// vendor headers, so adapters only deal with their own wire mapping.
#[derive(Clone)]
pub struct HttpClient {
    inner: reqwest::Client,
    policy: TransportPolicy,
}

impl HttpClient {
    /// # Errors
    ///
    /// Returns [`Error::Provider`] when the underlying `HTTP` client cannot be
    /// built.
    pub fn new() -> Result<Self> {
        Self::with_policy(TransportPolicy::default())
    }

    /// # Errors
    ///
    /// Returns [`Error::Provider`] when the underlying `HTTP` client cannot be
    /// built.
    pub fn with_policy(policy: TransportPolicy) -> Result<Self> {
        let inner = reqwest::Client::builder()
            .connect_timeout(policy.connect_timeout)
            .build()
            .map_err(|error| transport(&error))?;
        Ok(Self { inner, policy })
    }

    /// The policy this transport follows.
    #[must_use]
    pub fn policy(&self) -> TransportPolicy {
        self.policy
    }

    /// The underlying `reqwest` client, for a request the ad-hoc API does not
    /// cover.
    #[must_use]
    pub fn raw(&self) -> &reqwest::Client {
        &self.inner
    }

    /// Sends a `JSON` `POST` and decodes the `JSON` response body.
    ///
    /// The call is bounded by the policy's `request_timeout`, and only a
    /// connection that never reached the provider is retried. A provider error
    /// — a rate limit, a quota, a `5xx` — is returned as is, `Retry-After`
    /// included, for the host to act on.
    ///
    /// # Errors
    ///
    /// Returns a mapped [`Error::Provider`] for any non-success status or
    /// transport failure, and [`Error::Json`] when the body is not valid `JSON`.
    pub async fn send_post_json(
        &self,
        profile: &VendorProfile,
        path: &str,
        body: &Value,
    ) -> Result<Value> {
        self.send_json(profile, Method::POST, path, Some(body))
            .await
    }

    /// Sends a request through the port and reads its whole body.
    ///
    /// This is the one entry point a host that brings its own
    /// [`HttpTransport`] needs: retries, deadlines and `SSE` decoding are the
    /// policy of this implementation, and a host that wants them gets them by
    /// calling the methods below, not by reimplementing them.
    ///
    /// # Errors
    ///
    /// Returns whatever the transport returns, and a limit error when the body
    /// is larger than the response cap ([`crate::ported::MAX_RESPONSE_BYTES`]).
    pub async fn send_port(&self, request: HttpRequest) -> Result<HttpResponse> {
        self.send(request).await
    }

    /// Sends a `JSON` request and decodes the `JSON` response body.
    ///
    /// The call is bounded by the policy's `request_timeout`, and only a
    /// connection that never reached the provider is retried. A provider error
    /// — a rate limit, a quota, a `5xx` — is returned as is, `Retry-After`
    /// included, for the host to act on.
    ///
    /// # Errors
    ///
    /// Returns a mapped [`Error::Provider`] for any non-success status or
    /// transport failure, and [`Error::Json`] when the body is not valid `JSON`.
    pub async fn send_json(
        &self,
        profile: &VendorProfile,
        method: Method,
        path: &str,
        body: Option<&Value>,
    ) -> Result<Value> {
        deadline(self.policy.request_timeout, async {
            let response = self
                .send_retry(profile, method, path, body, "application/json")
                .await?
                .response;
            read_json(response).await
        })
        .await
    }

    /// Sends a `multipart/form-data` `POST` and decodes the `JSON` response
    /// body.
    ///
    /// One attempt, not a retry: a body cannot be rebuilt between tries, and an
    /// upload the provider may already have received is not safe to repeat on a
    /// guess. The call is bounded by the policy's `request_timeout`.
    ///
    /// # Errors
    ///
    /// Returns a mapped [`Error::Provider`] for any non-success status or
    /// transport failure, [`Error::InvalidInput`] when a part's media type is
    /// not valid, and [`Error::Json`] when the body is not valid `JSON`.
    pub async fn send_post_multipart(
        &self,
        profile: &VendorProfile,
        path: &str,
        fields: Vec<MultipartField>,
    ) -> Result<Value> {
        let mut form = reqwest::multipart::Form::new();
        for field in fields {
            form = match field {
                MultipartField::Text { name, value } => form.text(name, value),
                MultipartField::Json { name, value } => {
                    let part = reqwest::multipart::Part::text(value)
                        .mime_str("application/json")
                        .map_err(|error| Error::InvalidInput(format!("multipart part: {error}")))?;
                    form.part(name, part)
                }
                MultipartField::File {
                    name,
                    filename,
                    mime,
                    bytes,
                } => {
                    let part = reqwest::multipart::Part::bytes(bytes)
                        .file_name(filename)
                        .mime_str(&mime)
                        .map_err(|error| Error::InvalidInput(format!("multipart part: {error}")))?;
                    form.part(name, part)
                }
            };
        }
        let builder = self.request(profile, Method::POST, path)?.multipart(form);
        deadline(self.policy.request_timeout, async {
            read_json(send(builder).await?).await
        })
        .await
    }

    /// Sends a `GET` and returns the raw response body.
    ///
    /// One attempt, like [`send_post_multipart`](Self::send_post_multipart): a
    /// download can be retried by the host, and the transport does not guess.
    ///
    /// # Errors
    ///
    /// Returns a mapped [`Error::Provider`] for any non-success status or
    /// transport failure.
    pub async fn send_get_bytes(&self, profile: &VendorProfile, path: &str) -> Result<Vec<u8>> {
        let builder = self
            .request(profile, Method::GET, path)?
            .header(ACCEPT, "application/octet-stream");
        deadline(self.policy.request_timeout, async {
            let bytes = send(builder)
                .await?
                .bytes()
                .await
                .map_err(|error| transport(&error))?;
            Ok(bytes.to_vec())
        })
        .await
    }

    /// Opens an `SSE` stream, retrying a connection that never reached the
    /// provider.
    ///
    /// Unlike a `JSON` call the stream is not bounded as a whole — a long answer
    /// is normal. `request_timeout` bounds opening through successful response
    /// headers, including connection attempts and retry backoffs (and error-body
    /// reads for non-success statuses). It never follows a successful body.
    /// After opening, only `stream_idle_timeout` bounds the wait for each event.
    /// Neither a timeout nor any failure after headers is retried: the provider
    /// may already be doing billable work.
    ///
    /// # Errors
    ///
    /// Returns a mapped [`Error::Provider`] when the connection cannot be
    /// established within the retry budget.
    pub async fn send_sse(
        &self,
        profile: &VendorProfile,
        path: &str,
        body: &Value,
    ) -> Result<SseStream> {
        let opened = deadline(
            self.policy.request_timeout,
            self.send_retry(profile, Method::POST, path, Some(body), "text/event-stream"),
        )
        .await?;
        let (response, retry_count) = (opened.response, opened.retry_count);
        let status = response.status().as_u16();
        Ok(guard_idle(
            decode_sse(response, status, retry_count),
            self.policy.stream_idle_timeout,
        ))
    }

    /// The delay before retrying `error`, or `None` when the transport does not
    /// retry it or the policy is exhausted.
    fn backoff(&self, retries: u32, error: &Error) -> Option<Duration> {
        if !never_reached_provider(error) {
            return None;
        }
        self.policy.delay(retries)
    }

    fn request(
        &self,
        profile: &VendorProfile,
        method: Method,
        path: &str,
    ) -> Result<RequestBuilder> {
        let url = profile.endpoint(path)?;
        let mut builder = self.inner.request(method, url);
        for (name, value) in profile.auth.headers()? {
            builder = builder.header(name, value);
        }
        for (name, value) in &profile.headers {
            builder = builder.header(name.as_str(), value.as_str());
        }
        if let Some((name, value)) = profile.auth.query_param() {
            builder = builder.query(&[(name, value)]);
        }
        Ok(builder)
    }

    async fn send_retry(
        &self,
        profile: &VendorProfile,
        method: Method,
        path: &str,
        body: Option<&Value>,
        accept: &str,
    ) -> Result<RetryResponse> {
        let mut retries = 0;
        loop {
            let builder = self
                .request(profile, method.clone(), path)?
                .header(ACCEPT, accept);
            let builder = match body {
                Some(body) => builder.json(body),
                None => builder,
            };
            match send(builder).await {
                Ok(response) => {
                    return Ok(RetryResponse {
                        response,
                        retry_count: retries,
                    });
                }
                Err(error) => match self.backoff(retries, &error) {
                    Some(delay) => {
                        tracing::debug!(retries, delay = ?delay, "retrying HTTP connection");
                        tokio::time::sleep(delay).await;
                        retries = retries.saturating_add(1);
                    }
                    None => {
                        return Err(match error {
                            Error::Provider(provider) => {
                                Error::Provider(Box::new(provider.with_transport_retries(retries)))
                            }
                            other => other,
                        });
                    }
                },
            }
        }
    }
}

impl HttpTransport for HttpClient {
    fn send(
        &self,
        request: HttpRequest,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<HttpResponse>> + Send + '_>>
    {
        Box::pin(async move {
            let profile = request.profile.clone();
            let method = match request.method {
                HttpMethod::Get => Method::GET,
                HttpMethod::Post => Method::POST,
                HttpMethod::Put => Method::PUT,
                HttpMethod::Patch => Method::PATCH,
                HttpMethod::Delete => Method::DELETE,
            };
            let opened = deadline(
                self.policy.request_timeout,
                self.send_retry(&profile, method, &request.path, None, &request.accept),
            )
            .await?;
            let retry_count = opened.retry_count;
            let response = opened.response;
            let head = HttpHead {
                status: response.status().as_u16(),
                request_id: request_id(response.headers()),
                retry_count,
            };
            Ok(HttpResponse {
                head,
                body: Box::pin(
                    response
                        .bytes_stream()
                        .map(|chunk| chunk.map_err(|error| transport(&error))),
                ),
            })
        })
    }
}

struct RetryResponse {
    response: Response,
    retry_count: u32,
}

async fn deadline<T>(
    timeout: Option<Duration>,
    future: impl std::future::Future<Output = Result<T>>,
) -> Result<T> {
    match timeout {
        Some(timeout) => tokio::time::timeout(timeout, future)
            .await
            .unwrap_or_else(|_| {
                Err(Error::provider(
                    ProviderError::new(
                        ProviderErrorKind::Transport,
                        "HTTP request deadline elapsed",
                    )
                    .with_extension(STAGE, Value::from("timeout")),
                ))
            }),
        None => future.await,
    }
}

async fn send(builder: RequestBuilder) -> Result<Response> {
    let response = builder.send().await.map_err(|error| transport(&error))?;
    let status = response.status();
    if status.is_success() {
        return Ok(response);
    }
    let retry_after = response
        .headers()
        .get(RETRY_AFTER)
        .and_then(|value| value.to_str().ok())
        .and_then(parse_retry_after);
    let text =
        String::from_utf8_lossy(&read_bounded(response).await.unwrap_or_default()).into_owned();
    Err(status_error(status, &text, retry_after))
}

async fn read_json(response: Response) -> Result<Value> {
    let bytes = read_bounded(response).await?;
    if bytes.is_empty() {
        return Ok(Value::Null);
    }
    serde_json::from_slice(&bytes).map_err(Error::from)
}

/// How much of a response body is read before it is refused: a hostile or
/// broken server cannot make the client buffer without end.
pub(crate) const MAX_RESPONSE_BYTES: usize = crate::ported::MAX_RESPONSE_BYTES;

/// Reads a response body under [`MAX_RESPONSE_BYTES`].
///
/// # Errors
///
/// Returns a transport error when the body cannot be read, and a limit error
/// when it is larger than the cap.
async fn read_bounded(response: Response) -> Result<Vec<u8>> {
    let mut body = response;
    let mut bytes = Vec::new();
    while let Some(chunk) = body.chunk().await.map_err(|error| transport(&error))? {
        if bytes.len().saturating_add(chunk.len()) > MAX_RESPONSE_BYTES {
            return Err(Error::LimitExceeded {
                what: "response body".to_owned(),
                limit: MAX_RESPONSE_BYTES,
            });
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}

/// The headers a provider names its request with, in the order they are tried.
/// `OpenAI` (and the routers that copy it) use `x-request-id`, `Anthropic`
/// `request-id`, and `Google` `x-goog-request-id`.
const REQUEST_ID_HEADERS: [&str; 3] = ["x-request-id", "request-id", "x-goog-request-id"];

/// The provider's request id, whichever of its usual headers carries it.
fn request_id(headers: &reqwest::header::HeaderMap) -> Option<String> {
    REQUEST_ID_HEADERS.iter().find_map(|name| {
        headers
            .get(*name)
            .and_then(|value| value.to_str().ok())
            .filter(|value| !value.is_empty())
            .map(ToOwned::to_owned)
    })
}

fn decode_sse(response: Response, status: u16, retry_count: u32) -> SseStream {
    let provider_request_id = std::sync::Arc::new(request_id(response.headers()));
    Box::pin(futures_util::stream::unfold(
        Some((
            response.bytes_stream(),
            SseDecoder::new(),
            std::collections::VecDeque::<Result<SseEvent>>::new(),
            false,
        )),
        move |state| {
            let provider_request_id = std::sync::Arc::clone(&provider_request_id);
            async move {
                let (mut stream, mut decoder, mut pending, mut attached_metadata) = state?;
                loop {
                    if let Some(event) = pending.pop_front() {
                        let mut event = match event {
                            Ok(event) => event,
                            Err(error) => {
                                let event = response_error(error, status, retry_count);
                                return Some((Err(event), None));
                            }
                        };
                        if !attached_metadata {
                            event.response_status = Some(status);
                            event.transport_retries = Some(retry_count);
                            event.request_id.clone_from(provider_request_id.as_ref());
                            attached_metadata = true;
                        }
                        return Some((
                            Ok(event),
                            Some((stream, decoder, pending, attached_metadata)),
                        ));
                    }
                    match stream.next().await {
                        Some(Ok(bytes)) => pending.extend(decoder.push(&bytes)),
                        Some(Err(error)) => {
                            return Some((
                                Err(response_error(transport(&error), status, retry_count)),
                                None,
                            ));
                        }
                        None => {
                            if let Err(error) = decoder.finish() {
                                return Some((
                                    Err(response_error(error, status, retry_count)),
                                    None,
                                ));
                            }
                            if !attached_metadata {
                                return Some((
                                    Ok(SseEvent {
                                        response_status: Some(status),
                                        transport_retries: Some(retry_count),
                                        request_id: provider_request_id.as_ref().clone(),
                                        ..SseEvent::default()
                                    }),
                                    None,
                                ));
                            }
                            return None;
                        }
                    }
                }
            }
        },
    ))
}

fn response_error(error: Error, status: u16, retry_count: u32) -> Error {
    match error {
        Error::Provider(provider) => Error::Provider(Box::new(
            provider
                .with_status(status)
                .with_transport_retries(retry_count),
        )),
        other => other,
    }
}

/// Fails the stream with a transport error when the provider stays silent for
/// longer than `idle`, so a stalled answer cannot hang a turn forever.
fn guard_idle(stream: SseStream, idle: Option<Duration>) -> SseStream {
    let Some(idle) = idle else {
        return stream;
    };
    Box::pin(futures_util::stream::unfold(
        Some(stream),
        move |state| async move {
            let mut stream = state?;
            match tokio::time::timeout(idle, stream.next()).await {
                Ok(Some(item)) => Some((item, Some(stream))),
                Ok(None) => None,
                Err(_elapsed) => Some((Err(stalled(idle)), None)),
            }
        },
    ))
}

/// The error for a provider that went silent mid-stream. It is a transport
/// failure the transport does not retry, because the provider may still be
/// working on the request.
fn stalled(idle: Duration) -> Error {
    Error::provider(
        ProviderError::new(
            ProviderErrorKind::Transport,
            format!("no event from the provider for {idle:?}"),
        )
        .with_extension(STAGE, Value::from("timeout")),
    )
}

/// Whether a failure may clear on its own, so a host may retry the call: a rate
/// limit, an overloaded model, a server error, or a transport failure.
///
/// This is the host's helper, not the transport's rule. The transport itself
/// retries only a connection that never reached the provider (see
/// [`TransportPolicy`]), since a retry after the provider started working can
/// make it work twice. The host decides whether retrying is safe for its own
/// operation and should respect any [`retry_after`](Error::retry_after) the
/// provider asked for. This classification does not promise resumable sessions.
#[must_use]
pub fn is_transient(error: &Error) -> bool {
    matches!(
        error.provider_kind(),
        Some(
            ProviderErrorKind::RateLimited
                | ProviderErrorKind::ServerError
                | ProviderErrorKind::ModelOverloaded
                | ProviderErrorKind::Transport
        )
    )
}

/// Whether the request failed before reaching the provider, so retrying it
/// cannot make the provider work twice.
fn never_reached_provider(error: &Error) -> bool {
    matches!(
        error,
        Error::Provider(provider)
            if provider.kind == ProviderErrorKind::Transport
                && provider.extensions.get(STAGE).and_then(Value::as_str) == Some("connect")
    )
}

fn transport(error: &reqwest::Error) -> Error {
    let (kind, stage) = if error.is_timeout() {
        (ProviderErrorKind::Transport, "timeout")
    } else if error.is_connect() {
        (ProviderErrorKind::Transport, "connect")
    } else if error.is_decode() {
        (ProviderErrorKind::Decode, "decode")
    } else {
        (ProviderErrorKind::Transport, "stream")
    };
    Error::provider(
        ProviderError::new(kind, error.to_string()).with_extension(STAGE, Value::from(stage)),
    )
}

fn status_error(status: StatusCode, body: &str, retry_after: Option<Duration>) -> Error {
    let code = error_code(body);
    let kind = match (status.as_u16(), code.as_deref()) {
        (429, Some("insufficient_quota" | "billing_hard_limit_reached")) => {
            ProviderErrorKind::QuotaExceeded
        }
        (429, _) => ProviderErrorKind::RateLimited,
        (401, _) => ProviderErrorKind::Authentication,
        (403, _) => ProviderErrorKind::Permission,
        (404, _) => ProviderErrorKind::NotFound,
        (529, _) => ProviderErrorKind::ModelOverloaded,
        (code, _) if (500..=599).contains(&code) => ProviderErrorKind::ServerError,
        (code, _) if (400..=499).contains(&code) => ProviderErrorKind::InvalidRequest,
        _ => ProviderErrorKind::Other,
    };
    let message = error_message(body).unwrap_or_else(|| body.to_owned());
    let mut provider = ProviderError::new(kind, message).with_status(status.as_u16());
    if let Some(code) = code {
        provider = provider.with_code(code);
    }
    if let Some(retry_after) = retry_after.or_else(|| body_retry_delay(body)) {
        provider = provider.with_retry_after(retry_after);
    }
    Error::provider(provider)
}

/// Reads the delay Google sends in a `google.rpc.RetryInfo` detail instead of a
/// `Retry-After` header.
fn body_retry_delay(body: &str) -> Option<Duration> {
    let value: Value = serde_json::from_str(body).ok()?;
    let error = value.get("error").unwrap_or(&value);
    error
        .get("details")
        .and_then(Value::as_array)?
        .iter()
        .find_map(|detail| detail.get("retryDelay").and_then(Value::as_str))
        .and_then(parse_retry_delay)
}

fn error_code(body: &str) -> Option<String> {
    let value: Value = serde_json::from_str(body).ok()?;
    let error = value.get("error").unwrap_or(&value);
    error
        .get("code")
        .or_else(|| error.get("type"))
        .and_then(Value::as_str)
        .map(ToOwned::to_owned)
}

fn error_message(body: &str) -> Option<String> {
    let value: Value = serde_json::from_str(body).ok()?;
    let error = value.get("error").unwrap_or(&value);
    if let Some(message) = error.get("message").and_then(Value::as_str) {
        return Some(message.to_owned());
    }
    error.as_str().map(ToOwned::to_owned)
}

#[cfg(test)]
#[path = "../tests/unit/client_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "../tests/unit/client/transport_tests.rs"]
mod transport_tests;
