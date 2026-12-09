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
use norte_core::Result;
use norte_types::Headers;

mod request;

pub use request::HttpRequest;

/// One field of a `multipart/form-data` body.
///
/// The transport builds the body so an adapter that uploads a file — the
/// `OpenAI` Files API, say — does not have to spell out boundaries or headers.
///
/// It derives neither `Clone` nor `Debug`: a streamed field holds a stream,
/// which can be consumed once and has no printable form, and a file's bytes are
/// content that must not reach a log.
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
    /// A binary file field whose bytes are produced as the body is written.
    ///
    /// It is how a large upload stays bounded: the transport pulls one chunk
    /// at a time instead of holding the whole file. A transport that cannot
    /// stream a request body refuses it rather than buffering it silently.
    StreamedFile {
        /// The field name.
        name: String,
        /// The filename the vendor records.
        filename: String,
        /// The part's media type.
        mime: String,
        /// The bytes, chunk by chunk.
        bytes: BodyStream,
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
///
/// It is not `Clone`: a streamed body can be sent once, and pretending otherwise
/// would promise a replay the bytes may not allow.
#[derive(Default)]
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
    /// Raw bytes produced as they are sent, with the media type they are and
    /// the length when the producer knows it.
    ///
    /// A transport that cannot stream a request body refuses it; the length,
    /// when known, is what lets a transport state it up front instead of
    /// buffering to find out.
    Stream {
        /// The media type of the body.
        content_type: String,
        /// The bytes, chunk by chunk.
        bytes: BodyStream,
        /// The total length, when the producer knows it without consuming.
        content_length: Option<u64>,
    },
    /// A `multipart/form-data` body, which the transport assembles.
    Multipart(Vec<MultipartField>),
}

/// Preferred request identifiers exposed by the supported wire families.
pub(crate) const REQUEST_ID_HEADERS: [&str; 5] = [
    "x-request-id",
    "request-id",
    "x-goog-request-id",
    "x-amzn-requestid",
    "x-amz-request-id",
];

/// The response head, before its body is read.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HttpHead {
    /// The status code.
    pub status: u16,
    /// The provider's id for the request, whichever usual header carried it.
    pub request_id: Option<String>,
    /// How many connection retries preceded this response.
    pub retry_count: u32,
    /// Every header the response carried, case-insensitive, repeats kept.
    ///
    /// Values are not printed by `Debug`: a response can carry a signed URL.
    pub headers: Headers,
}

impl HttpHead {
    /// Whether the status is a success.
    #[must_use]
    pub fn is_success(&self) -> bool {
        (200..300).contains(&self.status)
    }

    /// The first value of `name`, whatever its case.
    #[must_use]
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.get(name)
    }
}

/// A response body as it arrives.
///
/// It is the shared byte stream with this crate's error: the transport and the
/// provider-file port move the same type, so a file download is an HTTP body
/// and not a second system of streams.
pub type BodyStream = norte_types::ByteStream<norte_core::Error>;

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
    /// Returns an error when transport fails. Every valid HTTP status is returned
    /// as a raw response for the calling protocol to interpret.
    fn send(&self, request: HttpRequest) -> TransportFuture<'_>;
}
