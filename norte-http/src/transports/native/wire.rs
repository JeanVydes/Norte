//! The pieces of the native transport that are not the send itself: a
//! `reqwest` failure as the neutral error, the response head, and a multipart
//! body.

use futures_util::StreamExt as _;
use norte_core::{Error, ProviderError, ProviderErrorKind, Result};
use reqwest::Response;

use crate::client::STAGE;
use crate::port::MultipartField;

/// A transport failure, with the stage it happened in named.
///
/// The stage is what a retry decides on: a failure before the connection was
/// established never reached the provider, while one after it may already have
/// made it work, so it is reported instead of replayed. A body that ends early
/// is a failure of the exchange, not a malformed answer, so it keeps the
/// transport kind. The URL is dropped, as in [`crate::client`]: it can carry a
/// credential.
pub(crate) fn transport(error: reqwest::Error) -> Error {
    let stage = if error.is_timeout() {
        "timeout"
    } else if error.is_connect() {
        "connect"
    } else if error.is_decode() {
        "decode"
    } else {
        "stream"
    };
    Error::provider(
        ProviderError::new(
            ProviderErrorKind::Transport,
            error.without_url().to_string(),
        )
        .with_extension(STAGE, serde_json::Value::from(stage)),
    )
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

/// The status, request id and headers of one `reqwest` answer.
pub(crate) fn head_of(response: &Response) -> crate::port::HttpHead {
    crate::port::HttpHead {
        status: response.status().as_u16(),
        request_id: request_id(response.headers()),
        retry_count: 0,
        headers: headers_of(response.headers()),
    }
}

/// The body of a multipart request.
///
/// # Errors
///
/// Returns an input error when a field's media type is not valid.
pub(crate) fn form(fields: Vec<MultipartField>) -> Result<reqwest::multipart::Form> {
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
