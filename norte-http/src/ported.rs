//! A transport built from the port alone: what a host outside the native
//! runtime gets for free.
//!
//! `SSE` decoding, the `JSON` body of a call, deadline and idle guards are all
//! runtime-independent: they work on the response the port hands back. What a
//! host has to supply is only the one primitive, [`HttpTransport::send`].

use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use bytes::Bytes;
use futures_util::StreamExt;
use norte_core::{Error, Result};
use serde_json::Value;

use crate::port::{HttpRequest, HttpResponse, HttpTransport};
use crate::sse::{SseDecoder, SseEvent, SseStream};
use crate::vendor::VendorProfile;

/// How much of a response body is read before it is refused: a hostile or
/// broken server cannot make the client buffer without end.
pub const MAX_RESPONSE_BYTES: usize = 64 * 1024 * 1024;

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
        let status = response.head.status;
        let retry_count = response.head.retry_count;
        let provider_request_id = Arc::new(response.head.request_id.clone());
        Box::pin(futures_util::stream::unfold(
            Some((
                response.body,
                SseDecoder::new(),
                std::collections::VecDeque::<Result<SseEvent>>::new(),
                false,
                provider_request_id,
            )),
            move |state| async move {
                let (mut stream, mut decoder, mut pending, mut attached, request_id) = state?;
                loop {
                    if let Some(event) = pending.pop_front() {
                        let mut event = match event {
                            Ok(event) => event,
                            Err(error) => return Some((Err(error), None)),
                        };
                        if !attached {
                            event.response_status = Some(status);
                            event.transport_retries = Some(retry_count);
                            event.request_id.clone_from(request_id.as_ref());
                            attached = true;
                        }
                        return Some((
                            Ok(event),
                            Some((stream, decoder, pending, attached, request_id)),
                        ));
                    }
                    match stream.next().await {
                        Some(Ok(bytes)) => pending.extend(decoder.push(&bytes)),
                        Some(Err(error)) => return Some((Err(error), None)),
                        None => {
                            if let Err(error) = decoder.finish() {
                                return Some((Err(error), None));
                            }
                            if !attached {
                                return Some((
                                    Ok(SseEvent {
                                        response_status: Some(status),
                                        transport_retries: Some(retry_count),
                                        request_id: request_id.as_ref().clone(),
                                        ..SseEvent::default()
                                    }),
                                    None,
                                ));
                            }
                            return None;
                        }
                    }
                }
            },
        ))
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
        let bytes = read_bounded(response).await?;
        if bytes.is_empty() {
            return Ok(Value::Null);
        }
        serde_json::from_slice(&bytes).map_err(Error::from)
    }

    /// Sends a request and decodes its body as a stream of `SSE` events.
    ///
    /// # Errors
    ///
    /// Returns whatever the transport returns.
    pub async fn send_sse(&self, request: HttpRequest) -> Result<SseStream> {
        let response = self.transport.send(request).await?;
        let status = response.head.status;
        let retry_count = response.head.retry_count;
        let provider_request_id = Arc::new(response.head.request_id.clone());
        Ok(Box::pin(futures_util::stream::unfold(
            Some((
                response.body,
                SseDecoder::new(),
                std::collections::VecDeque::<Result<SseEvent>>::new(),
                false,
                provider_request_id,
            )),
            move |state| async move {
                let (mut stream, mut decoder, mut pending, mut attached, request_id) = state?;
                loop {
                    if let Some(event) = pending.pop_front() {
                        let mut event = match event {
                            Ok(event) => event,
                            Err(error) => return Some((Err(error), None)),
                        };
                        if !attached {
                            event.response_status = Some(status);
                            event.transport_retries = Some(retry_count);
                            event.request_id.clone_from(request_id.as_ref());
                            attached = true;
                        }
                        return Some((
                            Ok(event),
                            Some((stream, decoder, pending, attached, request_id)),
                        ));
                    }
                    match stream.next().await {
                        Some(Ok(bytes)) => pending.extend(decoder.push(&bytes)),
                        Some(Err(error)) => return Some((Err(error), None)),
                        None => {
                            if let Err(error) = decoder.finish() {
                                return Some((Err(error), None));
                            }
                            if !attached {
                                return Some((
                                    Ok(SseEvent {
                                        response_status: Some(status),
                                        transport_retries: Some(retry_count),
                                        request_id: request_id.as_ref().clone(),
                                        ..SseEvent::default()
                                    }),
                                    None,
                                ));
                            }
                            return None;
                        }
                    }
                }
            },
        )))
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
    body: &serde_json::Value,
) -> Result<SseStream> {
    let request = HttpRequest::post_json(profile, path, body);
    let response = transport.send(request).await?;
    Ok(PortedClient::decode(response))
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
        path.push_str(cursor);
    }
    let request = HttpRequest {
        profile: profile.clone(),
        method: crate::HttpMethod::Get,
        path,
        body: crate::Body::Empty,
        accept: "application/json".to_owned(),
        timeout: None,
    };
    let response = transport.send(request).await?;
    let body = read_json(response).await?;
    norte_core::model_catalog::ModelPage::from_value(&body)
}

/// Reads a response body as `JSON`, under the shared cap.
///
/// # Errors
///
/// Returns the stream's own error, a limit error when the body is too large, and
/// a `JSON` error when it is not a document.
pub async fn read_json(response: HttpResponse) -> Result<Value> {
    let bytes = read_bounded(response).await?;
    if bytes.is_empty() {
        return Ok(Value::Null);
    }
    Ok(serde_json::from_slice(&bytes)?)
}

/// Reads a response body under [`MAX_RESPONSE_BYTES`].
///
/// # Errors
///
/// Returns the stream's own error, and a limit error when the body is larger
/// than the cap.
pub async fn read_bounded(response: HttpResponse) -> Result<Vec<u8>> {
    let mut body = response.body;
    let mut bytes = Vec::new();
    while let Some(chunk) = body.next().await {
        let chunk: Bytes = chunk?;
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

/// Fails the stream with a transport error when the provider stays silent for
/// longer than `idle`, so a stalled answer cannot hang a turn forever.
pub fn guard_idle(stream: SseStream, idle: Option<Duration>) -> SseStream {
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
                Err(_elapsed) => Some((
                    Err(Error::provider(norte_core::ProviderError::new(
                        norte_core::ProviderErrorKind::Transport,
                        format!("no event from the provider for {idle:?}"),
                    ))),
                    None,
                )),
            }
        },
    ))
}

/// A boxed body stream over bytes already read.
pub fn body_of(bytes: Vec<u8>) -> crate::port::BodyStream {
    Box::pin(futures_util::stream::once(
        async move { Ok(Bytes::from(bytes)) },
    ))
}

/// Keeps the `Pin` import used by the stream types this module returns.
type _Pinned = Pin<Box<dyn std::future::Future<Output = ()>>>;
