//! Sending a request through the native client: building it, retrying the
//! connection, and bounding the wait.
//!
//! Only a connection that never reached the provider is retried here. A
//! provider error (a rate limit, a quota, a `5xx`) is returned as is, with its
//! `Retry-After`, for the host to decide what to do with it: retrying after the
//! provider started working could make it work twice.

use std::time::Duration;

use reqwest::header::{ACCEPT, RETRY_AFTER};
use reqwest::{Method, RequestBuilder, Response};
use serde_json::Value;

use norte_core::{Error, ProviderError, ProviderErrorKind, Result};

use super::body::read_bounded;
use super::failure::{never_reached_provider, transport};
use super::{HttpClient, STAGE};
use crate::status::status_error;
use crate::transport::parse_retry_after;
use crate::vendor::VendorProfile;

/// A response that was opened, with how many connection retries it took.
pub(super) struct Opened {
    pub response: Response,
    pub retry_count: u32,
}

impl HttpClient {
    /// Opens `path` on `profile`, retrying only a connection that never
    /// reached it.
    pub(super) async fn send_retry(
        &self,
        profile: &VendorProfile,
        method: Method,
        path: &str,
        body: Option<&Value>,
        accept: &str,
    ) -> Result<Opened> {
        let mut retries = 0;
        loop {
            let builder = request(self, profile, method.clone(), path)?.header(ACCEPT, accept);
            let builder = match body {
                Some(body) => builder.json(body),
                None => builder,
            };
            match send(builder).await {
                Ok(response) => {
                    return Ok(Opened {
                        response,
                        retry_count: retries,
                    });
                }
                Err(error) => match delay(self, retries, &error) {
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

/// The delay before retrying `error`, or `None` when the transport does not
/// retry it or the policy is exhausted.
pub(crate) fn delay(client: &HttpClient, retries: u32, error: &Error) -> Option<Duration> {
    if !never_reached_provider(error) {
        return None;
    }
    client.policy.delay(retries)
}

/// The request builder for `path` on `profile`, with its auth and headers.
///
/// # Errors
///
/// Returns an input error when the profile's `URL` or auth cannot be applied.
pub(super) fn request(
    client: &HttpClient,
    profile: &VendorProfile,
    method: Method,
    path: &str,
) -> Result<RequestBuilder> {
    let url = profile.endpoint(path)?;
    let mut builder = client.inner.request(method, url);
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

/// Waits at most `timeout` for `future`, failing with a transport error when it
/// elapses.
pub(super) async fn deadline<T>(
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

/// Sends one request, mapping a non-success status to a provider error.
pub(super) async fn send(builder: RequestBuilder) -> Result<Response> {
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
    Err(status_error(status.as_u16(), &text, retry_after))
}
