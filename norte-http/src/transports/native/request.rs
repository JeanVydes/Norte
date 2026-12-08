//! Building the signed request of the native transport, and sending it.
//!
//! The URL is resolved, the headers are set, and only then is the signature
//! computed over all of it: a signer that ran earlier would sign something
//! other than what goes out. It is one file because the builder and the send
//! are one step: the signature covers the request this function sends and not
//! a rebuilt copy of it.

use bytes::Bytes;
use futures_util::StreamExt;
use norte_core::{Error, ProviderError, ProviderErrorKind, Result};
use reqwest::{Method, RequestBuilder, Response};

use super::NativeTransport;
use crate::port::{Body, HttpHead, HttpMethod, HttpRequest, HttpResponse, MultipartField};
use crate::transport::parse_retry_after;

impl NativeTransport {
    /// The builder for one port request: the URL, the headers, and the
    /// authentication of the profile, signed over the final request.
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidInput`] when the path cannot be joined onto the
    /// base `URL`, or when an auth header is not a valid header.
    pub fn builder(&self, request: &HttpRequest) -> Result<RequestBuilder> {
        let mut url = request.profile.endpoint(&request.path)?;
        if let Some((name, value)) = request.profile.auth.query_param() {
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
            .profile
            .headers
            .iter()
            .map(|(name, value)| (name.to_lowercase(), value.clone()))
            .collect();
        headers.push(("accept".to_owned(), request.accept.clone()));
        // The host is a header the signer must cover, even though the HTTP
        // client writes it from the URL rather than from this list.
        headers.push(("host".to_owned(), host_of(&url)));
        if let Body::Bytes { content_type, .. } = &request.body {
            headers.push(("content-type".to_owned(), content_type.clone()));
        }
        let body = match &request.body {
            Body::Bytes { bytes, .. } => bytes.as_ref(),
            Body::Empty | Body::Multipart(_) => &[],
        };
        let outgoing = crate::aws::Outgoing {
            method: method.as_str(),
            url: &url,
            headers: headers.clone(),
            body,
        };
        headers.extend(crate::aws::apply_auth(
            &request.profile,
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
        let builder = match &request.body {
            Body::Empty => builder,
            Body::Bytes { bytes, .. } => builder.body(bytes.clone()),
            Body::Multipart(fields) => builder.multipart(form(fields)?),
        };
        let response = builder.send().await.map_err(|error| transport(&error))?;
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
        };
        Ok(HttpResponse {
            head,
            body: Box::pin(response.bytes_stream().map(|chunk| match chunk {
                Ok(bytes) => Ok(bytes),
                Err(error) => Err(transport(&error)),
            })),
        })
    }
}

/// The host header value of `url`: the authority, port included when it has one.
pub(crate) fn host_of(url: &url::Url) -> String {
    match url.port() {
        Some(port) => format!("{}:{port}", url.host_str().unwrap_or_default()),
        None => url.host_str().unwrap_or_default().to_owned(),
    }
}

/// The headers a provider names its request with, in the order they are tried.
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

/// The body of a multipart request.
fn form(fields: &[MultipartField]) -> Result<reqwest::multipart::Form> {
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
                    .mime_str(mime)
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
    while let Some(chunk) = response.chunk().await.map_err(|error| transport(&error))? {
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
pub(crate) fn transport(error: &reqwest::Error) -> Error {
    Error::provider(
        ProviderError::new(ProviderErrorKind::Transport, error.to_string())
            .with_extension("transport", serde_json::Value::from("reqwest")),
    )
}

/// Names the chunk type the response stream yields, so the body's type is
/// explicit where the stream is built.
type _Chunk = Bytes;
