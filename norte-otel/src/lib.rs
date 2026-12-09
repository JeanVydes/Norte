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
\nAn operation is measured from before the continuation is called to the end of
its stream, so an opening latency is part of it, and a span or a metric is
finalized exactly once: at the end of the stream, at its failure, or when it is
dropped. The provider is never guessed: the convention's name is used only when
the host configured one, and the host's own id otherwise.

[`Layer`]: norte_core::Layer
[`HttpTransport`]: norte_http::HttpTransport
[`EmbeddingModel`]: norte_core::EmbeddingModel"]

/// The configuration of one instrumented component.
pub mod config;
/// The `EmbeddingModel` decorator.
pub mod embedding;
/// The instruments, created once per host meter.
pub mod instruments;
/// The `Layer` implementation.
pub mod layer;
/// Logical capability calls, including remote-job lifecycle actions.
pub mod operation;
/// The semantic-convention revision this crate follows.
pub mod semconv;
/// What one operation observes, with bounded memory.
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
