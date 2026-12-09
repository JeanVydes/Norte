//! The native transport: this host's process, over `reqwest`.
//!
//! The operating system owns the sockets, the `TLS` and the DNS, and `tokio`
//! drives them. This is the default a host gets on a native target.
//!
//! The transport does not decide what a status means: a `404` or a `500` is a
//! response the protocol above interprets, and only a failure to communicate is
//! an error here.

use futures_util::StreamExt;
use norte_core::{Error, Result};
use reqwest::{Method, RequestBuilder, Response};

use crate::port::{HttpMethod, HttpRequest, HttpResponse, HttpTransport, TransportFuture};
use crate::prepared::{Prepared, PreparedBody};

pub(crate) mod wire;

pub(crate) use wire::transport;
use wire::{form, head_of};

/// The `reqwest` client behind the native transport.
#[derive(Clone, Debug)]
pub struct NativeTransport {
    client: reqwest::Client,
}

impl NativeTransport {
    /// A transport with a client of its own.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Provider`] when the underlying `HTTP` client cannot be
    /// built.
    pub fn new() -> Result<Self> {
        let client = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .retry(reqwest::retry::never())
            .build()
            .map_err(transport)?;
        Ok(Self::with_client(client))
    }

    /// A transport over an existing client.
    #[must_use]
    pub(crate) fn with_client(client: reqwest::Client) -> Self {
        Self { client }
    }

    /// Sends one request once, with no retry policy of its own.
    ///
    /// # Errors
    ///
    /// Returns a mapped [`Error::Provider`] for a transport failure. A
    /// non-success status is an answer: the head and the body are returned as
    /// the server sent them.
    pub async fn send_once(&self, request: HttpRequest) -> Result<HttpResponse> {
        let timeout = request.timeout;
        let prepared = Prepared::new(request)?;
        let builder = self.builder(prepared)?;
        let response =
            crate::client::deadline(timeout, async { builder.send().await.map_err(transport) })
                .await?;
        Ok(Self::answer(response))
    }

    /// Sends one request, retrying a connection that never reached the server.
    ///
    /// The retry is only for a request whose body can be rebuilt: `reqwest`
    /// clones a builder only when it can, so a streamed body is sent once and a
    /// failure is reported instead of being replayed. A provider's own error is
    /// never retried, because the provider may already have done the work.
    ///
    /// # Errors
    ///
    /// Returns a mapped [`Error::Provider`] for a transport failure, after the
    /// policy's attempts are exhausted, and the count of retries it performed is
    /// kept on the error.
    pub async fn send_with_retry(
        &self,
        request: HttpRequest,
        policy: &crate::TransportPolicy,
    ) -> Result<HttpResponse> {
        let prepared = Prepared::new(request)?;
        // A signature covers its issue time as well as the body. Never replay it.
        let signed = prepared.is_signed();
        let mut attempt = self.builder(prepared)?;
        let mut retries = 0;
        loop {
            // The builder is cloned before it is sent: only a request whose
            // body is reproducible can be cloned, so a streamed body simply
            // has no retry.
            let next = if signed { None } else { attempt.try_clone() };
            match attempt.send().await {
                // The count travels on the answer, so a request that succeeded
                // on its third attempt is not reported as one that never
                // retried.
                Ok(response) => {
                    let mut answer = Self::answer(response);
                    answer.head.retry_count = retries;
                    return Ok(answer);
                }
                Err(error) => {
                    let mapped = transport(error);
                    let delay = if crate::client::never_reached_provider(&mapped) {
                        policy.delay(retries)
                    } else {
                        None
                    };
                    match (delay, next) {
                        (Some(delay), Some(next)) => {
                            tracing::debug!(retries, ?delay, "retrying HTTP connection");
                            tokio::time::sleep(delay).await;
                            retries = retries.saturating_add(1);
                            attempt = next;
                        }
                        _ => {
                            return Err(match mapped {
                                Error::Provider(provider) => Error::Provider(Box::new(
                                    provider.with_transport_retries(retries),
                                )),
                                other => other,
                            });
                        }
                    }
                }
            }
        }
    }

    /// The `reqwest` builder for a prepared request: every header in order, and
    /// the body in whatever shape it has.
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidInput`] when a multipart field's media type is
    /// not valid: a request that cannot be built correctly never reaches the
    /// network, rather than being sent with an error message as its body.
    fn builder(&self, prepared: Prepared) -> Result<RequestBuilder> {
        let method = match prepared.method {
            HttpMethod::Get => Method::GET,
            HttpMethod::Post => Method::POST,
            HttpMethod::Put => Method::PUT,
            HttpMethod::Patch => Method::PATCH,
            HttpMethod::Delete => Method::DELETE,
        };
        let mut builder = self.client.request(method, prepared.url.clone());
        for (name, value) in prepared.header_pairs() {
            builder = builder.header(name, value);
        }
        Ok(match prepared.body {
            PreparedBody::Empty => builder,
            PreparedBody::Bytes(bytes) => builder.body(bytes),
            PreparedBody::Multipart(fields) => builder.multipart(form(fields)?),
            PreparedBody::Stream { bytes, .. } => {
                // `reqwest` takes a stream of `Result<Bytes, E>` whose error is
                // `Into<BoxError>`; the port's error is ours, so it is boxed.
                // The length, when the producer knows it, is already a header of
                // the preparation: the transport does not decide it again.
                let stream = bytes.map(|chunk| {
                    chunk.map_err(|error| -> Box<dyn std::error::Error + Send + Sync> {
                        Box::new(error)
                    })
                });
                builder.body(reqwest::Body::wrap_stream(stream))
            }
        })
    }

    /// One `reqwest` answer as the port's response.
    ///
    /// Every status is an answer, a `429` or a `404` included: the head and the
    /// body are handed over as the provider sent them, and what they mean is
    /// decided by the protocol above
    /// ([`check_status`](crate::ported::check_status)). Only a failure to
    /// communicate is an error here.
    fn answer(response: Response) -> HttpResponse {
        let head = head_of(&response);
        HttpResponse {
            head,
            body: Box::pin(response.bytes_stream().map(|chunk| match chunk {
                Ok(bytes) => Ok(bytes),
                Err(error) => Err(transport(error)),
            })),
        }
    }
}

impl HttpTransport for NativeTransport {
    fn send(&self, request: HttpRequest) -> TransportFuture<'_> {
        Box::pin(self.send_once(request))
    }
}
