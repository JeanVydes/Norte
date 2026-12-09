//! The control-plane HTTP calls of the browser endpoint.
//!
//! They are ordinary HTTP requests to a local endpoint, so they go through the
//! shared port like every other HTTP call in Norte: the tool owns what the
//! endpoint means, and `norte-http` owns how a request is made. The `WebSocket`
//! that carries CDP commands is a different mechanism and stays in this crate.
//!
//! Sending and decoding are separate on purpose: a call that closes a tab only
//! needs its status, and would fail on an empty answer if it were forced through
//! a `JSON` decoder it does not need.

use std::sync::Arc;

use norte_core::Result;
use norte_http::BodyStream;
use norte_http::port::{HttpMethod, HttpRequest, HttpResponse, HttpTransport};
use serde_json::Value;

use crate::browser::error::tool_fail;
use crate::browser::limits::BrowserLimits;

/// The largest answer the browser endpoint may send for one control call.
///
/// The endpoint is local and its answers are small descriptions of tabs; the
/// bound exists so a hostile or broken endpoint cannot make the tool buffer
/// without end.
pub(super) const MAX_BROWSER_RESPONSE_BYTES: usize = 8 * 1024 * 1024;

/// One control call: `method` to `url`, checked for a successful status.
///
/// # Errors
///
/// Returns a tool failure when the request fails or the endpoint answers an
/// error status.
pub(super) async fn call(
    transport: &Arc<dyn HttpTransport>,
    limits: &BrowserLimits,
    method: HttpMethod,
    url: String,
    what: &str,
) -> Result<HttpResponse> {
    let parsed = url::Url::parse(&url)
        .map_err(|error| tool_fail(format!("Cannot reach the browser endpoint: {error}")))?;
    // The endpoint is the host's own, configured on the limits: its credential,
    // if it has one, travels with it, and there is none by default.
    let mut request = HttpRequest::to(parsed, method);
    "application/json".clone_into(&mut request.accept);
    if let Some(authorization) = &limits.authorization {
        request
            .headers
            .append("authorization", authorization.clone())
            .map_err(|error| tool_fail(format!("Cannot set the endpoint credential: {error}")))?;
    }
    let response = transport
        .send(request)
        .await
        .map_err(|error| tool_fail(format!("Cannot {what}: {error}")))?;
    if !(200..300).contains(&response.head.status) {
        return Err(tool_fail(format!(
            "{} failed with status {}",
            what, response.head.status
        )));
    }
    Ok(response)
}

/// One control call whose answer is `JSON`.
///
/// # Errors
///
/// Returns what [`call`] returns, and a tool failure when the answer is not
/// `JSON` within the bound.
pub(super) async fn call_json(
    transport: &Arc<dyn HttpTransport>,
    limits: &BrowserLimits,
    method: HttpMethod,
    url: String,
    what: &str,
) -> Result<Value> {
    let response = call(transport, limits, method, url, what).await?;
    bounded_json(response.body, what).await
}

/// Reads a browser endpoint answer as `JSON`, bounded.
pub(super) async fn bounded_json(mut body: BodyStream, what: &str) -> Result<Value> {
    use futures_util::StreamExt as _;

    let mut bytes = Vec::new();
    while let Some(chunk) = body.next().await {
        let chunk = chunk.map_err(|error| tool_fail(format!("Cannot read {what}: {error}")))?;
        if bytes.len().saturating_add(chunk.len()) > MAX_BROWSER_RESPONSE_BYTES {
            return Err(tool_fail(format!(
                "{what} is larger than the {MAX_BROWSER_RESPONSE_BYTES} byte limit"
            )));
        }
        bytes.extend_from_slice(&chunk);
    }
    serde_json::from_slice(&bytes).map_err(|error| tool_fail(format!("Invalid {what}: {error}")))
}
