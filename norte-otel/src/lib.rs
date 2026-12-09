#![forbid(unsafe_code)]
#![doc = "Optional OpenTelemetry instrumentation for `Norte`.
\nNorte already has the extension points observability needs: a [`Layer`] wraps
one model call, a [`HttpTransport`] decorator sees one logical HTTP operation,
and an [`EmbeddingModel`] decorator sees one embedding call. This crate
implements those, and adds no middleware system of its own: no second layer
trait, no interceptor registry, no observer bus.
\nThe telemetry follows one pinned revision of the OpenTelemetry semantic
conventions, documented in [`semconv`], and it is the host's to configure:
this crate never installs a global provider, reads the environment, spawns an
exporter or shuts one down. The SDK, the exporters and the subscribers are the
host's dependencies, not this crate's.
[`Layer`]: `norte_core::Layer`
[`HttpTransport`]: `norte_http::HttpTransport`
[`EmbeddingModel`]: `norte_core::EmbeddingModel`"]

/// The configuration of one instrumented component.
pub mod config;
/// The `EmbeddingModel` decorator.
pub mod embedding;
/// The instruments, created once per host meter.
pub mod instruments;
/// The `Layer` implementation.
pub mod layer;
/// The semantic-convention revision this crate follows.
pub mod semconv;
/// What one operation observes, in constant size.
pub mod state;
/// The transparent stream wrapper.
pub mod stream;
/// The shared tracer, instruments and configuration.
pub mod telemetry;
/// The `HttpTransport` decorator.
pub mod transport;

pub use config::OtelConfig;
pub use embedding::OtelEmbeddingModel;
pub use instruments::Instruments;
pub use layer::OtelLayer;
pub use semconv::{SCOPE, SCOPE_VERSION};
pub use state::{Observation, Outcome};
pub use stream::InstrumentedStream;
pub use telemetry::Telemetry;
pub use transport::{HttpMeasurement, OtelTransport, Propagation};
