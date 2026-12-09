//! A transport built from the port alone: what a host outside the native
//! runtime gets for free.
//!
//! `SSE` decoding, the `JSON` body of a call, deadline and idle guards are all
//! runtime-independent: they work on the response the port hands back. What a
//! host has to supply is only the one primitive, [`HttpTransport::send`].

use std::sync::Arc;
use std::time::Duration;

use bytes::Bytes;
use norte_core::Result;
use serde_json::Value;

use crate::port::{HttpRequest, HttpResponse, HttpTransport};
use crate::sse::SseStream;

mod decode;

pub use crate::limit::{MAX_RESPONSE_BYTES, read_bounded, read_dto, read_json};
pub(crate) use decode::stream_accept;
pub use decode::{check_status, decode, decode_for};

use crate::vendor::VendorProfile;

/// A transport-agnostic client: it owns a port, and the decoding around it.
#[derive(Clone)]
pub struct PortedClient {
    transport: Arc<dyn HttpTransport>,
}

impl std::fmt::Debug for PortedClient {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("PortedClient")
            .finish_non_exhaustive()
    }
}

impl PortedClient {
    /// A client that sends through `transport`.
    #[must_use]
    pub fn new(transport: Arc<dyn HttpTransport>) -> Self {
        Self { transport }
    }

    /// Decodes a response that was opened elsewhere as a stream of `SSE`
    /// events: an adapter may open the connection itself and still wants the
    /// decoder and the metadata it attaches.
    ///
    /// # Errors
    ///
    /// The stream fails with the transport's error, once, if the body fails.
    pub fn decode(response: HttpResponse) -> SseStream {
        decode(response)
    }

    /// The port this client sends through.
    #[must_use]
    pub fn transport(&self) -> &Arc<dyn HttpTransport> {
        &self.transport
    }

    /// Sends a request and decodes its `JSON` body.
    ///
    /// # Errors
    ///
    /// Returns whatever the transport returns, and a codec error when the body
    /// is not `JSON`.
    pub async fn send_json(&self, request: HttpRequest) -> Result<Value> {
        let response = self.transport.send(request).await?;
        read_json(check_status(response).await?).await
    }

    /// Decode a successful response directly into its known wire shape.
    ///
    /// # Errors
    /// Reports transport, status, size-limit, or wire schema errors.
    pub async fn send_dto<T: serde::de::DeserializeOwned>(
        &self,
        request: HttpRequest,
    ) -> Result<T> {
        read_dto(check_status(self.transport.send(request).await?).await?).await
    }

    /// Sends a request and decodes its body as a stream of `SSE` events.
    ///
    /// # Errors
    ///
    /// Returns whatever the transport returns.
    pub async fn send_sse(&self, request: HttpRequest) -> Result<SseStream> {
        let response = self.transport.send(request).await?;
        let response = check_status(response).await?;
        Ok(Self::decode(response))
    }
}

/// Opens a stream through a transport and decodes it as `SSE` events.
///
/// It is the step every adapter takes before decoding its own wire, so it lives
/// beside the port rather than in each adapter.
///
/// # Errors
///
/// Returns whatever the transport returns.
pub async fn open_stream(
    transport: &dyn HttpTransport,
    profile: &VendorProfile,
    path: &str,
    body: &impl serde::Serialize,
) -> Result<SseStream> {
    let mut request = HttpRequest::post_json(profile, path, body)?;
    stream_accept(profile).clone_into(&mut request.accept);
    let response = transport.send(request).await?;
    // An error status is explained before it is decoded: its body is the
    // vendor's message, not an event stream.
    let response = check_status(response).await?;
    Ok(decode_for(response, profile))
}

/// Lists the models a vendor offers, through the profile's `models` endpoint.
///
/// Discovery is the one operation every wire has and none of them shapes
/// differently: a `GET` to one path, and a page of models back. What differs is
/// only what the vendor puts in each entry, which
/// [`ModelInfo`](norte_core::model_catalog::ModelInfo) keeps verbatim.
///
/// # Errors
///
/// Returns a capability error when the profile declares no `models` endpoint,
/// and whatever the transport returns.
pub async fn list_models(
    transport: &dyn HttpTransport,
    profile: &VendorProfile,
    cursor: Option<&str>,
) -> Result<norte_core::model_catalog::ModelPage> {
    let mut path = profile.listing_path(crate::Endpoint::Models)?;
    if let Some(cursor) = cursor {
        path.push_str(if path.contains('?') { "&" } else { "?" });
        path.push_str("after_id=");
        path.extend(url::form_urlencoded::byte_serialize(cursor.as_bytes()));
    }
    let request = HttpRequest::on(profile, crate::HttpMethod::Get, &path)?;
    let response = transport.send(request).await?;
    let response = check_status(response).await?;
    let body = read_json(response).await?;
    norte_core::model_catalog::ModelPage::from_value(&body)
}

/// Fails the stream with a transport error when the provider stays silent for
/// longer than `idle`, so a stalled answer cannot hang a turn forever.
///
/// It is the same guard the native client puts on a body: one primitive, so a
/// stalled provider is one error whichever transport reported it.
pub fn guard_idle(stream: SseStream, idle: Option<Duration>) -> SseStream {
    crate::guard::guard_idle(stream, idle)
}

/// A boxed body stream over bytes already read.
pub fn body_of(bytes: Vec<u8>) -> crate::port::BodyStream {
    Box::pin(futures_util::stream::once(
        async move { Ok(Bytes::from(bytes)) },
    ))
}

/// Shared, bounded native file-job exchanges.
pub mod file_jobs;
/// HTTP ranking with an injected codec.
pub mod ranking;

/// Host-bound, byte-limited JSON operations.
pub mod binding;
