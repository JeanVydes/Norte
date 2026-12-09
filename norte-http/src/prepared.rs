//! One request, prepared once, for every transport.
//!
//! The three transports used to decide independently how headers combine, in
//! which order, and what the signer covers, and they disagreed: one appended
//! where another replaced, and the signer was handed the configured headers a
//! second time after they were already part of the request. That is how a
//! signature ends up covering something other than what is sent.
//!
//! Preparation happens here, once: the URL with its query parameter, the
//! effective headers in precedence order, and the authentication computed over
//! exactly that. A transport then only materializes it, in whatever shape its
//! runtime takes.

use bytes::Bytes;
use norte_types::Headers;

use crate::auth::AuthScheme;
use crate::port::{Body, HttpMethod, HttpRequest};

/// The body of a prepared request, as the transport will send it.
pub enum PreparedBody {
    /// Nothing to send.
    Empty,
    /// Bytes already in memory.
    Bytes(Bytes),
    /// Multipart fields, which only a transport with a boundary can assemble.
    Multipart(Vec<crate::port::MultipartField>),
    /// A stream, with its length when it is known.
    Stream {
        /// The bytes, chunk by chunk.
        bytes: norte_types::ByteStream<norte_core::Error>,
        /// The total length, when the producer knows it.
        content_length: Option<u64>,
    },
}

/// One request with everything decided: where it goes, what it carries, every
/// header in order, and the credential that covers it.
pub struct Prepared {
    /// The final URL, its query parameter included.
    pub url: url::Url,
    /// The method.
    pub method: HttpMethod,
    /// The headers to send, in the order they were decided, auth included.
    ///
    /// A repeated name keeps every value, in that order: a header is a list,
    /// not a slot.
    pub headers: Headers,
    /// The body to send.
    pub body: PreparedBody,
    /// Whether the credential covers the whole request.
    signed: bool,
}

impl Prepared {
    /// Prepares `request` for sending, signing it if its credential asks for it.
    ///
    /// The header order is: the destination's configured headers, the
    /// operation's own, `accept`, `host`, the body's content type, and last
    /// whatever authentication adds. Authentication is computed over exactly
    /// this list, so the signature covers the request that is sent.
    ///
    /// # Errors
    ///
    /// Returns an error when a header is not valid, when the query parameter
    /// cannot be applied, or when the signature cannot be computed.
    pub fn new(request: HttpRequest) -> norte_core::Result<Self> {
        let mut url = request.url.clone();
        if let Some((name, value)) = request.auth.query_param() {
            url.query_pairs_mut().append_pair(name, value);
        }
        let mut headers = configured_headers(&request)?;
        for (name, value) in [("accept", request.accept.clone()), ("host", host_of(&url))] {
            headers.remove(name);
            headers
                .append(name, value)
                .map_err(norte_core::Error::from)?;
        }
        let body_type = match &request.body {
            Body::Bytes { content_type, .. } | Body::Stream { content_type, .. } => {
                Some(content_type.clone())
            }
            Body::Empty | Body::Multipart(_) => None,
        };
        let body = match request.body {
            Body::Empty => PreparedBody::Empty,
            Body::Bytes { bytes, .. } => PreparedBody::Bytes(bytes),
            Body::Multipart(fields) => PreparedBody::Multipart(fields),
            Body::Stream {
                bytes,
                content_length,
                ..
            } => PreparedBody::Stream {
                bytes,
                content_length,
            },
        };
        settle_body_headers(&mut headers, &body, body_type)?;
        let signed_body: &[u8] = match &body {
            PreparedBody::Bytes(bytes) => bytes,
            PreparedBody::Empty | PreparedBody::Multipart(_) | PreparedBody::Stream { .. } => &[],
        };
        let outgoing = crate::aws::Outgoing {
            method: method_name(request.method),
            url: &url,
            headers: headers
                .iter()
                .flat_map(|(name, values)| {
                    values
                        .iter()
                        .map(move |value| (name.as_str().to_owned(), value.clone()))
                })
                .collect(),
            body: signed_body,
            body_kind: match &body {
                PreparedBody::Empty => crate::aws::SignedBody::Empty,
                PreparedBody::Bytes(_) => crate::aws::SignedBody::Bytes,
                PreparedBody::Multipart(_) => crate::aws::SignedBody::Unavailable {
                    reason: "a multipart body is assembled by the transport",
                },
                PreparedBody::Stream { .. } => crate::aws::SignedBody::Unavailable {
                    reason: "a streamed body is produced while it is sent",
                },
            },
        };
        let signed = matches!(request.auth, AuthScheme::AwsSigV4(_));
        let auth_values = crate::aws::apply_auth(&request.auth, &outgoing, chrono::Utc::now())?;
        // The names the credential owns are replaced, whatever they are: a
        // custom scheme's header is as authoritative as `authorization`, and a
        // fixed list of known names would leave the old value beside the new one.
        for name in request.auth.owned_headers() {
            headers.remove(&name);
        }
        for (name, value) in auth_values {
            headers
                .append(name, value)
                .map_err(norte_core::Error::from)?;
        }
        // A header that carries one value must have exactly one, whatever layer
        // it came from: two credentials in one request is not a precedence to
        // resolve, it is an ambiguous configuration to refuse.
        for name in headers
            .iter()
            .map(|(name, _)| name.as_str().to_owned())
            .collect::<Vec<_>>()
        {
            let count = headers.get_all(&name).len();
            if count > 1 && is_single_valued(&name) {
                return Err(norte_core::Error::InvalidInput(format!(
                    "the header `{name}` has {count} values but carries one"
                )));
            }
        }
        Ok(Self {
            url,
            method: request.method,
            headers,
            body,
            signed,
        })
    }

    /// The headers as `(name, value)` pairs, each value of each name in order.
    #[must_use]
    pub fn header_pairs(&self) -> Vec<(String, String)> {
        self.headers
            .iter()
            .flat_map(|(name, values)| {
                values
                    .iter()
                    .map(move |value| (name.as_str().to_owned(), value.clone()))
            })
            .collect()
    }

    /// The body's content type, for a transport that has to write it itself.
    #[must_use]
    pub fn content_type(&self) -> Option<&str> {
        self.headers.get("content-type")
    }

    /// Whether the credential covers the whole request, which is what a
    /// signature does and a static header does not.
    #[must_use]
    pub fn is_signed(&self) -> bool {
        self.signed
    }
}

/// The destination's headers and the operation's own, in precedence order.
///
/// The operation's headers are the more specific layer, so a header that can
/// only carry one value is replaced by them, while one that is a list (a
/// `cookie`, a `via`, a signed range) keeps every value.
///
/// # Errors
///
/// Returns an error when a header name or value is not valid.
fn configured_headers(request: &HttpRequest) -> norte_core::Result<Headers> {
    let mut headers = Headers::new();
    for (name, values) in request.default_headers.iter() {
        for value in values {
            headers
                .append(name.as_str(), value.clone())
                .map_err(norte_core::Error::from)?;
        }
    }
    for (name, values) in request.headers.iter() {
        if is_single_valued(name.as_str()) {
            headers.remove(name.as_str());
        }
        for value in values {
            headers
                .append(name.as_str(), value.clone())
                .map_err(norte_core::Error::from)?;
        }
    }
    Ok(headers)
}

/// Settles the headers a body decides: its length, and its media type.
///
/// The body knows what it carries and the headers may say otherwise, so the
/// body wins: a `content-type` beside a body of another type is a request that
/// describes two different things. Multipart is the exception: its type carries
/// the boundary, which only the transport that assembles it can generate, so the
/// type is dropped and the transport writes it.
///
/// A length that contradicts the bytes is the same kind of lie. It runs before
/// authentication, because a signature covers the request that is sent,
/// `content-length` and `content-type` included.
fn settle_body_headers(
    headers: &mut Headers,
    body: &PreparedBody,
    content_type: Option<String>,
) -> norte_core::Result<()> {
    headers.remove("content-length");
    match body {
        PreparedBody::Bytes(bytes) => headers
            .append("content-length", bytes.len().to_string())
            .map_err(norte_core::Error::from)?,
        PreparedBody::Stream {
            content_length: Some(length),
            ..
        } => headers
            .append("content-length", length.to_string())
            .map_err(norte_core::Error::from)?,
        PreparedBody::Empty | PreparedBody::Multipart(_) | PreparedBody::Stream { .. } => {}
    }
    headers.remove("content-type");
    if let Some(content_type) = content_type {
        headers
            .append("content-type", content_type)
            .map_err(norte_core::Error::from)?;
    }
    Ok(())
}

/// Whether a header carries one value, so a later layer replaces it instead
/// of adding a second one.
///
/// A header that is a list (a `cookie` is sent as several lines, a `range` may
/// be repeated, `accept` is a list by grammar) keeps every value. The ones here
/// are the headers where two values are two contradictory requests: a
/// credential, a host, a content type, a signature.
fn is_single_valued(name: &str) -> bool {
    matches!(
        name.to_ascii_lowercase().as_str(),
        "authorization"
            | "host"
            | "content-type"
            | "content-length"
            | "accept"
            | "x-amz-date"
            | "x-amz-security-token"
            | "x-api-key"
            | "api-key"
    )
}

/// The HTTP method as the signature spells it.
fn method_name(method: HttpMethod) -> &'static str {
    match method {
        HttpMethod::Get => "GET",
        HttpMethod::Post => "POST",
        HttpMethod::Put => "PUT",
        HttpMethod::Patch => "PATCH",
        HttpMethod::Delete => "DELETE",
    }
}

/// The host header value of `url`: the authority, port included when it has one.
fn host_of(url: &url::Url) -> String {
    match url.port() {
        Some(port) => format!("{}:{port}", url.host_str().unwrap_or_default()),
        None => url.host_str().unwrap_or_default().to_owned(),
    }
}
