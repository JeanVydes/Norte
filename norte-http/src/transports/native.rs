//! The native transport: this host's process, over `reqwest`.
//!
//! The operating system owns the sockets, the `TLS` and the DNS, and `tokio`
//! drives them. This is the default a host gets on a native target.

use bytes::Bytes;
use futures_util::StreamExt;
use norte_core::{Error, ProviderError, ProviderErrorKind, Result};
use reqwest::{Method, RequestBuilder, Response};

use crate::port::{
    Body, HttpHead, HttpMethod, HttpRequest, HttpResponse, HttpTransport, MultipartField,
    TransportFuture,
};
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

    /// The underlying client, for a request the port does not cover.
    #[must_use]
    pub fn raw(&self) -> &reqwest::Client {
        &self.client
    }

    /// The builder for one port request: the URL, the credential, the headers
    /// and the query parameter.
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidInput`] when an auth header or a header of the
    /// request is not valid.
    pub fn builder(&self, request: &HttpRequest) -> Result<RequestBuilder> {
        let mut url = request.url.clone();
        if let Some((name, value)) = request.auth.query_param() {
            url.query_pairs_mut().append_pair(name, value);
        }
        let method = match request.method {
            HttpMethod::Get => Method::GET,
            HttpMethod::Post => Method::POST,
            HttpMethod::Put => Method::PUT,
            HttpMethod::Patch => Method::PATCH,
            HttpMethod::Delete => Method::DELETE,
        };
        let mut headers: Vec<(String, String)> = request
            .default_headers
            .iter()
            .flat_map(|(name, values)| {
                values
                    .iter()
                    .map(move |value| (name.as_str().to_owned(), value.clone()))
            })
            .collect();
        // Operation headers come after the configured ones: they describe this
        // request, and authentication is applied last over both.
        headers.extend(request.headers.iter().flat_map(|(name, values)| {
            values
                .iter()
                .map(move |value| (name.as_str().to_owned(), value.clone()))
        }));
        headers.push(("accept".to_owned(), request.accept.clone()));
        // The host is a header the signer must cover, even though the HTTP
        // client writes it from the URL rather than from this list.
        headers.push(("host".to_owned(), host_of(&url)));
        match &request.body {
            Body::Bytes { content_type, .. } | Body::Stream { content_type, .. } => {
                headers.push(("content-type".to_owned(), content_type.clone()));
            }
            Body::Empty | Body::Multipart(_) => {}
        }
        let body = match &request.body {
            Body::Bytes { bytes, .. } => bytes.as_ref(),
            Body::Empty | Body::Multipart(_) | Body::Stream { .. } => &[],
        };
        let outgoing = crate::aws::Outgoing {
            method: method.as_str(),
            url: &url,
            headers: headers.clone(),
            body,
        };
        headers.extend(crate::aws::apply_auth(
            &request.auth,
            &request.default_headers,
            &outgoing,
            chrono::Utc::now(),
        )?);
        let mut builder = self.client.request(method, url);
        for (name, value) in headers {
            builder = builder.header(name, value);
        }
        Ok(builder)
    }

    /// Sends one request once, without the retry policy of
    /// [`HttpClient`](crate::HttpClient).
    ///
    /// # Errors
    ///
    /// Returns a mapped [`Error::Provider`] for any non-success status or
    /// transport failure.
    pub async fn send_once(&self, request: HttpRequest) -> Result<HttpResponse> {
        let builder = self.builder(&request)?;
        let builder = match request.body {
            Body::Empty => builder,
            Body::Bytes { bytes, .. } => builder.body(bytes),
            Body::Multipart(fields) => builder.multipart(form(fields)?),
            Body::Stream {
                bytes,
                content_length,
                ..
            } => {
                // `reqwest` takes a stream of `Result<Bytes, E>` whose error is
                // `Into<BoxError>`; the port's error is ours, so it is boxed.
                // The stream is moved out, not cloned: it is consumed once.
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
        };
        let response = builder.send().await.map_err(transport)?;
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
fn request_id(headers: &reqwest::header::HeaderMap) -> Option<String> {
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
fn form(fields: Vec<MultipartField>) -> Result<reqwest::multipart::Form> {
    let mut form = reqwest::multipart::Form::new();
    for field in fields {
        form = match field {
            MultipartField::Text { name, value } => form.text(name.clone(), value.clone()),
            MultipartField::Json { name, value } => {
                let part = reqwest::multipart::Part::text(value.clone())
                    .mime_str("application/json")
                    .map_err(|error| Error::InvalidInput(format!("multipart part: {error}")))?;
                form.part(name.clone(), part)
            }
            MultipartField::File {
                name,
                filename,
                mime,
                bytes,
            } => {
                let part = reqwest::multipart::Part::bytes(bytes.clone())
                    .file_name(filename.clone())
                    .mime_str(&mime)
                    .map_err(|error| Error::InvalidInput(format!("multipart part: {error}")))?;
                form.part(name.clone(), part)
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
                    .file_name(filename.clone())
                    .mime_str(&mime)
                    .map_err(|error| Error::InvalidInput(format!("multipart part: {error}")))?;
                form.part(name.clone(), part)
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

/// The host header value of `url`: the authority, port included when it has one.
fn host_of(url: &url::Url) -> String {
    match url.port() {
        Some(port) => format!("{}:{port}", url.host_str().unwrap_or_default()),
        None => url.host_str().unwrap_or_default().to_owned(),
    }
}
