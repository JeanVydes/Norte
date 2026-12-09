use serde_json::Value;

use norte_core::{Error, ProviderError, ProviderErrorKind, Result};

use crate::port::{
    Body, HttpMethod, HttpRequest, HttpResponse, HttpTransport, MultipartField, TransportFuture,
};
use crate::sse::SseStream;
use crate::transport::TransportPolicy;
use crate::vendor::VendorProfile;

mod body;
mod failure;

use crate::limit::{read_bounded, read_json};
use body::{guard_idle, guard_items};
use failure::transport;

pub use failure::{is_transient, never_reached_provider};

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
            .map_err(transport)?;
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
    /// It is a convenience over the port, not another transport: the request is
    /// built by [`HttpRequest::on`] and sent through
    /// [`HttpTransport::send`], so the same
    /// preparation, credential and deadline rules apply as anywhere else.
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
        let request = HttpRequest::post_json(profile, path, body)?;
        match self.send_json(request).await {
            Ok(value) => Ok(value),
            Err(error) => Err(error),
        }
    }

    /// Sends a `JSON` request and decodes the `JSON` response body.
    ///
    /// # Errors
    ///
    /// Returns a mapped [`Error::Provider`] for any non-success status or
    /// transport failure, and [`Error::Json`] when the body is not valid `JSON`.
    pub async fn send_json(&self, request: HttpRequest) -> Result<Value> {
        let response = self.send(request).await?;
        read_json(response).await
    }

    /// Sends a `multipart/form-data` `POST` and decodes the `JSON` response
    /// body.
    ///
    /// It is a convenience over the port, not another transport: the request is
    /// built by [`HttpRequest::on`] and sent through
    /// [`HttpTransport::send`].
    ///
    /// # Errors
    ///
    /// Returns a mapped [`Error::Provider`] for any non-success status or
    /// transport failure, and [`Error::Json`] when the body is not valid `JSON`.
    pub async fn send_post_multipart(
        &self,
        profile: &VendorProfile,
        path: &str,
        fields: Vec<MultipartField>,
    ) -> Result<Value> {
        let mut request = HttpRequest::on(profile, HttpMethod::Post, path)?;
        request.body = Body::Multipart(fields);
        match self.send_json(request).await {
            Ok(value) => Ok(value),
            Err(error) => Err(error),
        }
    }

    /// Sends a `GET` and returns the raw response body, bounded.
    ///
    /// It is a convenience over the port, not another transport.
    ///
    /// # Errors
    ///
    /// Returns a mapped [`Error::Provider`] for any non-success status or
    /// transport failure, and a limit error when the body is larger than the
    /// response cap.
    pub async fn send_get_bytes(&self, profile: &VendorProfile, path: &str) -> Result<Vec<u8>> {
        let mut request = HttpRequest::on(profile, HttpMethod::Get, path)?;
        "application/octet-stream".clone_into(&mut request.accept);
        let response = self.send(request).await?;
        read_bounded(response).await
    }

    /// Opens an `SSE` stream over the port, with the policy's idle timeout.
    ///
    /// Unlike a `JSON` call the stream is not bounded as a whole: a long answer
    /// is normal. `request_timeout` bounds opening through the response head,
    /// and after that only `stream_idle_timeout` bounds the wait for each event.
    ///
    /// # Errors
    ///
    /// Returns a mapped [`Error::Provider`] when the connection cannot be
    /// established within the deadline.
    pub async fn send_sse(
        &self,
        profile: &VendorProfile,
        path: &str,
        body: &Value,
    ) -> Result<SseStream> {
        let request = HttpRequest::post_json(profile, path, body)?;
        let response = self.send(request).await?;
        Ok(guard_idle(
            crate::ported::decode_for(response, profile),
            self.policy.stream_idle_timeout,
        ))
    }
}

impl HttpTransport for HttpClient {
    /// Sends the whole request under this client's policy.
    ///
    /// The policy is the client's reason to exist, so the port path applies it
    /// like the ad-hoc methods do: the request's own deadline bounds the whole
    /// exchange, the policy's deadline bounds it when the caller named none, a
    /// connection that never reached the provider is retried, and the response
    /// body is guarded against a stalled provider.
    ///
    /// It is one attempt of the framing itself: the body is a stream that can
    /// be consumed once, so it is never re-sent after a failure that may already
    /// have reached the provider.
    fn send(&self, request: HttpRequest) -> TransportFuture<'_> {
        Box::pin(async move {
            let timeout = request.timeout.or(self.policy.request_timeout);
            let transport =
                crate::transports::native::NativeTransport::with_client(self.inner.clone());
            let response = deadline(timeout, transport.send_once(request)).await?;
            let head = response.head;
            Ok(HttpResponse {
                head,
                body: guard_items(response.body, self.policy.stream_idle_timeout),
            })
        })
    }
}

/// Waits at most `timeout` for `future`, failing with a transport error when it
/// elapses.
///
/// It bounds the wait for the response head: a body is bounded by the idle
/// timeout that guards it once it is open.
async fn deadline<T>(
    timeout: Option<std::time::Duration>,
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

#[cfg(test)]
#[path = "../tests/unit/client_tests.rs"]
mod tests;
