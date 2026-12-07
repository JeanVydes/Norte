//! The HTTP transport as a port a host implements.
//!
//! An adapter never names a transport and the transport never names a runtime,
//! so this file is the contract between them: the request and response in
//! types of our own, and the trait a host implements.
//!
//! [`HttpClient`](crate::HttpClient) is the default implementation for a native
//! process. A host building for wasm, an edge worker or a test harness
//! implements [`HttpTransport`] instead: the browser has no socket to open, it
//! has the `Fetch` API, and a runtime like `Wasmtime` has whatever `wasi:http`
//! its host provides.

use std::pin::Pin;

use bytes::Bytes;
use futures_core::stream::Stream;
use norte_core::Result;

use crate::vendor::VendorProfile;

/// One field of a `multipart/form-data` body.
///
/// The transport builds the body so an adapter that uploads a file — the
/// `OpenAI` Files API, say — does not have to spell out boundaries or headers.
#[derive(Clone, Debug)]
pub enum MultipartField {
    /// A plain text field.
    Text {
        /// The field name.
        name: String,
        /// The field value.
        value: String,
    },
    /// A `JSON` field, sent with an `application/json` content type.
    Json {
        /// The field name.
        name: String,
        /// The field value, already serialized.
        value: String,
    },
    /// A binary file field.
    File {
        /// The field name.
        name: String,
        /// The filename the vendor records.
        filename: String,
        /// The part's media type.
        mime: String,
        /// The bytes.
        bytes: Vec<u8>,
    },
}

/// The `HTTP` methods a provider API uses.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum HttpMethod {
    /// A read with no body.
    Get,
    /// A create, or a call that carries its parameters in the body.
    Post,
    /// A replace.
    Put,
    /// A partial change.
    Patch,
    /// A removal.
    Delete,
}

/// What a request carries.
#[derive(Clone, Debug, Default)]
pub enum Body {
    /// Nothing: a `GET`, or a `POST` whose parameters are all in the path.
    #[default]
    Empty,
    /// Serialized bytes, with the media type they are.
    Bytes {
        /// The media type of the body.
        content_type: String,
        /// The bytes.
        bytes: Bytes,
    },
    /// A `multipart/form-data` body, which the transport assembles.
    Multipart(Vec<MultipartField>),
}

/// A request as the transport receives it: where it goes, how it is
/// authenticated, and what it carries.
///
/// The profile travels with the request because authentication is the vendor's,
/// not the adapter's: the transport applies the scheme and the extra headers.
#[derive(Clone, Debug)]
pub struct HttpRequest {
    /// The vendor to reach.
    pub profile: VendorProfile,
    /// The method.
    pub method: HttpMethod,
    /// The path, joined onto the profile's base `URL`.
    pub path: String,
    /// What the request carries.
    pub body: Body,
    /// What the caller accepts back.
    pub accept: String,
    /// How long the caller is willing to wait for the response, when it said.
    ///
    /// A transport that can bound the wait uses it (a `WASI` host's own
    /// timeout options, say); one that cannot leaves it to its runtime.
    pub timeout: Option<std::time::Duration>,
}

impl HttpRequest {
    /// A `JSON` `POST` of `body` to `path`.
    #[must_use]
    pub fn post_json(profile: &VendorProfile, path: &str, body: &serde_json::Value) -> Self {
        Self {
            profile: profile.clone(),
            method: HttpMethod::Post,
            path: path.to_owned(),
            body: Body::Bytes {
                content_type: "application/json".to_owned(),
                bytes: Bytes::from(body.to_string()),
            },
            accept: "application/json".to_owned(),
            timeout: None,
        }
    }

    /// Bounds how long the response may take.
    #[must_use]
    pub fn with_timeout(mut self, timeout: std::time::Duration) -> Self {
        self.timeout = Some(timeout);
        self
    }
}

/// The response head, before its body is read.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HttpHead {
    /// The status code.
    pub status: u16,
    /// The provider's id for the request, whichever usual header carried it.
    pub request_id: Option<String>,
    /// How many connection retries preceded this response.
    pub retry_count: u32,
}

impl HttpHead {
    /// Whether the status is a success.
    #[must_use]
    pub fn is_success(&self) -> bool {
        (200..300).contains(&self.status)
    }
}

/// A response body as it arrives.
pub type BodyStream = Pin<Box<dyn Stream<Item = Result<Bytes>> + Send + 'static>>;

/// A response: its head, and its body still streaming.
pub struct HttpResponse {
    /// The status and the metadata of the response.
    pub head: HttpHead,
    /// The body, chunk by chunk.
    pub body: BodyStream,
}

impl std::fmt::Debug for HttpResponse {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("HttpResponse")
            .field("head", &self.head)
            .finish_non_exhaustive()
    }
}

/// The future a transport returns for one request.
///
/// It is always `Send`: a transport that talks to a single-threaded runtime
/// (a browser's `fetch`) keeps its `JavaScript` objects on a task of that
/// thread and answers through a channel, which is `Send`. Promising it is what
/// keeps an adapter's own futures `Send` on every target.
pub type TransportFuture<'a> = Pin<Box<dyn Future<Output = Result<HttpResponse>> + Send + 'a>>;

/// Sends one request and answers with the response head and a streaming body.
///
/// The body streams because a provider answer does: `SSE` events, token deltas
/// and file downloads all arrive incrementally, and buffering them whole would
/// undo the reason the transport is a stream in the first place.
///
/// The future is boxed so an implementation may borrow from `self`, and is
/// [`TransportFuture`]: `Send` where the runtime is threaded, plain where it is
/// not.
pub trait HttpTransport: Send + Sync {
    /// Sends `request`.
    ///
    /// # Errors
    ///
    /// Returns a mapped provider error for any non-success status or transport
    /// failure.
    fn send(&self, request: HttpRequest) -> TransportFuture<'_>;
}
