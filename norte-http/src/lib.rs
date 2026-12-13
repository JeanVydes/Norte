#![forbid(unsafe_code)]
#![doc = "Shared `HTTP` transport for `Norte`: `SSE` parsing, vendor profiles, auth schemes, secrets, and the `TransportPolicy` that bounds its reconnects and timeouts."]

/// Authentication schemes for outgoing requests.
pub mod auth;
/// AWS EventStream framing and Signature Version 4.
pub mod aws;
/// The HTTP client and the SSE stream it returns.
///
/// Native targets only: on wasm32 there is no socket to read, so a wasm host
/// wires its own HTTP client and uses [`sse`] and
/// [`decode_model_stream`] directly.
#[cfg(not(target_arch = "wasm32"))]
pub mod client;
/// The transport a host gets when it names none, chosen per target.
mod default;
#[cfg(all(feature = "websocket", not(target_arch = "wasm32")))]
pub mod duplex;
mod ending;
mod event;
/// The AWS `EventStream` framing: binary frames of headers and a payload.
pub mod eventstream;
mod guard;
mod limit;
/// Downloading media over HTTP.
#[cfg(not(target_arch = "wasm32"))]
pub mod media;
mod model_stream;
/// The transport as a port a host implements.
pub mod port;
/// A transport-agnostic client built on that port.
pub mod ported;
/// One request, prepared once, for every transport.
pub mod prepared;
/// Vendor deviations from a reference wire format.
pub mod quirk;
/// Secrets that never reach logs or debug output.
pub mod secret;
/// Service and model bindings that own validated profiles and selected transports.
pub mod service;
/// Server-sent events: the event shape and the incremental decoder.
pub mod sse;
mod status;
pub mod transport;
/// The transports, one per runtime: native, browser `Fetch`, and `WASI` HTTP.
pub mod transports;
/// Vendor profiles: where to send requests and how to authenticate.
pub mod vendor;
/// The surface every wire adapter exposes.
pub mod wire;

pub use auth::AuthScheme;
pub use aws::{
    AwsCredentials, AwsSigV4, AwsSigningConfig, SignedHeaders, SigningRequest, UriCanonicalization,
};
#[cfg(not(target_arch = "wasm32"))]
pub use client::{HttpClient, is_transient, never_reached_provider};
pub use ending::Ending;
pub use event::WireEvent;
#[cfg(not(target_arch = "wasm32"))]
pub use media::HttpMedia;
pub use model_stream::decode_model_stream;
pub use norte_types::AuthRequirement;
pub use norte_types::{Endpoint, Endpoints, HeaderName, Headers, encode_path_segment};
pub use port::{
    Body, BodyStream, HttpHead, HttpMethod, HttpRequest, HttpResponse, HttpTransport,
    MultipartField,
};
pub use quirk::{
    FieldValue, MaxTokensField, Quirk, Quirks, ReasoningFormat, ReasoningReplay, StreamFraming,
    StreamTermination, StreamUsageMode, ThinkingControl, ToolArgumentsFormat,
};
pub use secret::Secret;
pub use service::{ModelBinding, ServiceBinding, ServiceBindingBuilder};
pub use sse::{SseDecoder, SseEvent, SseStream};
pub use transport::{TransportPolicy, parse_retry_after, parse_retry_delay};
pub use vendor::{VendorProfile, VendorProfileBuilder};
pub use wire::GenerationWire;
