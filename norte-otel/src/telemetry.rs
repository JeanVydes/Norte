//! The handles one instrumentation records through: a tracer to start spans
//! with, and the instruments to record measurements on.
//!
//! It is a bundle, not a provider abstraction: the host builds it from whatever
//! OpenTelemetry provider it configured, and each component takes the one it
//! uses, so the layer, the transport and the embedding decorator are
//! independent of each other.
//!
//! Nothing here installs a global provider, reads the environment, or shuts a
//! provider down: the SDK and its exporters belong to the host.

use std::sync::Arc;

use opentelemetry::global::BoxedTracer;
use opentelemetry::metrics::Meter;

use crate::config::OtelConfig;
use crate::instruments::Instruments;

/// The tracer, the instruments and the configuration of one instrumented
/// component.
#[derive(Clone)]
pub struct Telemetry {
    tracer: Arc<BoxedTracer>,
    instruments: Arc<Instruments>,
    config: OtelConfig,
}

impl Telemetry {
    /// A bundle over `tracer` and `meter`, with `config`.
    #[must_use]
    pub fn new(tracer: BoxedTracer, meter: &Meter, config: OtelConfig) -> Self {
        Self {
            tracer: Arc::new(tracer),
            instruments: Arc::new(Instruments::new(meter)),
            config,
        }
    }

    /// The tracer a span is started from.
    #[must_use]
    pub fn tracer(&self) -> &BoxedTracer {
        &self.tracer
    }

    /// The instruments once created for this telemetry.
    #[must_use]
    pub fn instruments(&self) -> &Instruments {
        &self.instruments
    }

    /// What may be recorded.
    #[must_use]
    pub fn config(&self) -> &OtelConfig {
        &self.config
    }
}

/// The `Debug` reports the configuration, never the provider's internals.
impl std::fmt::Debug for Telemetry {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Telemetry")
            .field("config", &self.config)
            .finish_non_exhaustive()
    }
}
