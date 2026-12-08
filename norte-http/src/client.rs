use futures_util::StreamExt;
use reqwest::Method;
use reqwest::header::ACCEPT;
use serde_json::Value;

use norte_core::{Error, Result};

use crate::port::{
    HttpHead, HttpMethod, HttpRequest, HttpResponse, HttpTransport, MultipartField, TransportFuture,
};
use crate::sse::SseStream;
use crate::transport::TransportPolicy;
use crate::vendor::VendorProfile;

mod body;
mod failure;
mod send;

use body::{guard_idle, read_json, request_id};
use failure::transport;
use send::{deadline, request, send};

pub use failure::is_transient;

/// Names the stage a transport failure happened in, so a retry can tell "never
/// reached the provider" from "may already be running".
pub(crate) const STAGE: &str = "transport";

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
        let builder = request(self, profile, Method::POST, path)?.multipart(form);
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
        let builder =
            request(self, profile, Method::GET, path)?.header(ACCEPT, "application/octet-stream");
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
        let request_id = request_id(response.headers());
        let body = HttpResponse {
            head: HttpHead {
                status,
                request_id,
                retry_count,
            },
            body: Box::pin(
                response
                    .bytes_stream()
                    .map(|chunk| chunk.map_err(|error| transport(&error))),
            ),
        };
        Ok(guard_idle(
            crate::ported::decode_for(body, profile),
            self.policy.stream_idle_timeout,
        ))
    }
}

impl HttpTransport for HttpClient {
    fn send(&self, request: HttpRequest) -> TransportFuture<'_> {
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

#[cfg(test)]
#[path = "../tests/unit/client_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "../tests/unit/client/transport_tests.rs"]
mod transport_tests;
