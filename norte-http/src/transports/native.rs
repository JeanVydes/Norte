//! The native transport: this host's process, over `reqwest`.
//!
//! The operating system owns the sockets, the `TLS` and the DNS, and `tokio`
//! drives them. This is the default a host gets on a native target.
//!
//! The transport does not decide what a status means: a `404` or a `500` is a
//! response the protocol above interprets, and only a failure to communicate is
//! an error here. The one exception is kept where it was: the error body of a
//! non-success status is read and returned as the provider error the adapters
//! already expect, with its status and retry-after preserved.

use bytes::Bytes;
use futures_util::StreamExt;
use norte_core::{Error, ProviderError, ProviderErrorKind, Result};
use reqwest::{Method, RequestBuilder, Response};

use crate::port::{
    HttpHead, HttpMethod, HttpRequest, HttpResponse, HttpTransport, MultipartField, TransportFuture,
};
use crate::prepared::{Prepared, PreparedBody};
use crate::transport::parse_retry_after;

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
        Ok(Self::with_client(reqwest::Client::new()))
    }

    /// A transport over an existing client.
    #[must_use]
    pub fn with_client(client: reqwest::Client) -> Self {
        Self { client }
    }

    /// The underlying client.
    #[must_use]
    pub fn raw(&self) -> &reqwest::Client {
        &self.client
    }

    /// Sends one request once, with no retry policy of its own.
    ///
    /// # Errors
    ///
    /// Returns a mapped [`Error::Provider`] for a transport failure, and the
    /// provider's error for a non-success status, whose body is read first so
    /// the message is the vendor's.
    pub async fn send_once(&self, request: HttpRequest) -> Result<HttpResponse> {
        let prepared = Prepared::new(request)?;
        let builder = self.builder(prepared)?;
        let response = builder.send().await.map_err(transport)?;
        self.answer(response).await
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
            PreparedBody::Stream {
                bytes,
                content_length,
            } => {
                // `reqwest` takes a stream of `Result<Bytes, E>` whose error is
                // `Into<BoxError>`; the port's error is ours, so it is boxed.
                let stream = bytes.map(|chunk| {
                    chunk.map_err(|error| -> Box<dyn std::error::Error + Send + Sync> {
                        Box::new(error)
                    })
                });
                let mut builder = builder.body(reqwest::Body::wrap_stream(stream));
                if let Some(length) = content_length {
                    builder = builder.header(reqwest::header::CONTENT_LENGTH, length);
                }
                builder
            }
        })
    }

    /// One `reqwest` answer as the port's response.
    ///
    /// A non-success status is still an `HTTP` answer, but the adapters above
    /// were written against a transport that turned it into a provider error,
    /// and the error body is the vendor's own message. The conversion is kept
    /// here, once, until every consumer reads a status itself.
    async fn answer(&self, response: Response) -> Result<HttpResponse> {
        let status = response.status();
        if !status.is_success() {
            let retry_after = response
                .headers()
                .get(reqwest::header::RETRY_AFTER)
                .and_then(|value| value.to_str().ok())
                .and_then(parse_retry_after);
            let text =
                String::from_utf8_lossy(&read_all(response).await.unwrap_or_default()).into_owned();
            return Err(crate::status::status_error(
                status.as_u16(),
                &text,
                retry_after,
            ));
        }
        let head = HttpHead {
            status: status.as_u16(),
            request_id: request_id(response.headers()),
            retry_count: 0,
            headers: headers_of(response.headers()),
        };
        Ok(HttpResponse {
            head,
            body: Box::pin(response.bytes_stream().map(|chunk| match chunk {
                Ok(bytes) => Ok(bytes),
                Err(error) => Err(transport(error)),
            })),
        })
    }
}

/// The provider's request id, whichever of its usual headers carries it.
pub(crate) fn request_id(headers: &reqwest::header::HeaderMap) -> Option<String> {
    REQUEST_ID_HEADERS.iter().find_map(|name| {
        headers
            .get(*name)
            .and_then(|value| value.to_str().ok())
            .filter(|value| !value.is_empty())
            .map(ToOwned::to_owned)
    })
}

impl HttpTransport for NativeTransport {
    fn send(&self, request: HttpRequest) -> TransportFuture<'_> {
        Box::pin(self.send_once(request))
    }
}

/// The headers a provider names its request with, in the order they are tried.
const REQUEST_ID_HEADERS: [&str; 3] = ["x-request-id", "request-id", "x-goog-request-id"];

/// Every response header as the neutral type.
///
/// A header whose name or value is not representable is skipped rather than
/// failing the response: the head is still a usable answer without it.
pub(crate) fn headers_of(headers: &reqwest::header::HeaderMap) -> norte_types::Headers {
    let mut out = norte_types::Headers::new();
    for (name, value) in headers {
        if let Ok(value) = value.to_str() {
            let _ = out.append(name.as_str(), value);
        }
    }
    out
}

/// The body of a multipart request.
///
/// # Errors
///
/// Returns an input error when a field's media type is not valid.
fn form(fields: Vec<MultipartField>) -> Result<reqwest::multipart::Form> {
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
            MultipartField::StreamedFile {
                name,
                filename,
                mime,
                bytes,
            } => {
                // A multipart part is assembled by `reqwest` from a body it can
                // stream: the file is never held whole, only the chunk being
                // written.
                let stream = bytes.map(|chunk| {
                    chunk.map_err(|error| -> Box<dyn std::error::Error + Send + Sync> {
                        Box::new(error)
                    })
                });
                let part = reqwest::multipart::Part::stream(reqwest::Body::wrap_stream(stream))
                    .file_name(filename)
                    .mime_str(&mime)
                    .map_err(|error| Error::InvalidInput(format!("multipart part: {error}")))?;
                form.part(name, part)
            }
        };
    }
    Ok(form)
}

/// Every byte of a response, under the shared cap.
async fn read_all(mut response: Response) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(transport)? {
        if bytes.len().saturating_add(chunk.len()) > crate::ported::MAX_RESPONSE_BYTES {
            return Err(Error::LimitExceeded {
                what: "response body".to_owned(),
                limit: crate::ported::MAX_RESPONSE_BYTES,
            });
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}

/// A transport failure, named as such.
pub(crate) fn transport(error: reqwest::Error) -> Error {
    Error::provider(
        ProviderError::new(
            ProviderErrorKind::Transport,
            error.without_url().to_string(),
        )
        .with_extension("transport", serde_json::Value::from("reqwest")),
    )
}

/// Names the chunk type the response stream yields, so the body's type is
/// written down once.
type _Chunk = Bytes;
