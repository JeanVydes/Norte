//! Observing one explicit logical capability call without inspecting request
//! content. HTTP attempts have separate child spans; polling a job records a
//! lookup, not another execution or another billable token counter.
use crate::{
    Telemetry,
    semconv::{ERROR_TYPE, gen_ai, norte},
};
use norte_core::operation::{InferenceOperation, JobAction, JobPhase};
use norte_core::{Error, ProviderId, Result, Usage};
use opentelemetry::context::FutureExt;
use opentelemetry::trace::{SpanKind, Status, TraceContextExt, Tracer};
use opentelemetry::{Context, KeyValue};
use std::future::Future;
use web_time::Instant;

/// Which part of an operation this local call represents.
#[derive(Clone, Copy, Debug)]
pub enum OperationStage {
    /// One request with its complete response.
    Invoke,
    /// Submit a remote job; acceptance does not imply completion.
    Submit,
    /// An action on an existing remote job.
    Job(JobAction),
    /// Establish a bidirectional session; success means open, not complete.
    Connect,
    /// Close a locally owned session.
    Close,
    /// Await consumption of a complete response stream.
    Consume,
}
impl OperationStage {
    fn label(self) -> &'static str {
        match self {
            Self::Invoke => "invoke",
            Self::Submit => "submit",
            Self::Connect => "connect",
            Self::Close => "close",
            Self::Consume => "consume",
            Self::Job(JobAction::Retrieve) => "retrieve",
            Self::Job(JobAction::Cancel) => "cancel",
            Self::Job(JobAction::List) => "list",
            Self::Job(JobAction::Results) => "results",
            Self::Job(_) => "other_job_action",
        }
    }
}

/// Optional facts actually present in the returned output. Job polling may
/// observe the same usage repeatedly, so these are span snapshots, not counters.
#[derive(Default)]
pub struct OperationFacts<'a> {
    /// Provider-reported token usage, never a local estimate or token count result.
    pub usage: Option<&'a Usage>,
    /// Remote state observed, independent of the local call outcome.
    pub job_phase: Option<&'a JobPhase>,
}

impl Telemetry {
    /// Observe a capability future through its complete local lifetime. The
    /// host wraps each logical call once. For a stream or session, observe
    /// opening and consumption separately rather than equating headers with end.
    ///
    /// Unpolled futures do not create spans. Dropping a polled future records
    /// local interruption exactly once and infers no remote outcome. Neither
    /// errors nor provider payloads are serialized as attributes.
    ///
    /// # Errors
    ///
    /// Returns the original error unchanged.
    pub async fn observe_operation<T>(
        &self,
        operation: InferenceOperation,
        stage: OperationStage,
        provider: &ProviderId,
        future: impl Future<Output = Result<T>>,
        facts: impl FnOnce(&T) -> OperationFacts<'_>,
    ) -> Result<T> {
        let attrs = vec![
            KeyValue::new("norte.operation", operation.as_str()),
            KeyValue::new("norte.operation.stage", stage.label()),
            KeyValue::new(norte::PROVIDER, provider.to_string()),
        ];
        let tracer = self.tracer();
        let parent = Context::current();
        let span = tracer
            .span_builder("norte.inference.operation")
            .with_kind(SpanKind::Client)
            .with_attributes(attrs.clone())
            .start_with_context(tracer, &parent);
        let context = parent.with_span(span);
        let mut guard = Call {
            context: context.clone(),
            started: Instant::now(),
            telemetry: self,
            attrs: Some(attrs),
        };
        let result = future.with_context(context).await;
        match &result {
            Ok(value) => {
                let observed = facts(value);
                let span = guard.context.span();
                if let Some(usage) = observed.usage {
                    for (name, n) in [
                        (gen_ai::USAGE_INPUT_TOKENS, usage.input_tokens),
                        (gen_ai::USAGE_OUTPUT_TOKENS, usage.output_tokens),
                    ] {
                        if let Some(n) = n.and_then(|v| i64::try_from(v).ok()) {
                            span.set_attribute(KeyValue::new(name, n));
                        }
                    }
                }
                if let Some(phase) = observed.job_phase {
                    let label = match phase {
                        JobPhase::Queued => "queued",
                        JobPhase::Running => "running",
                        JobPhase::Cancelling => "cancelling",
                        JobPhase::Succeeded => "succeeded",
                        JobPhase::PartiallySucceeded => "partial",
                        JobPhase::Failed => "failed",
                        JobPhase::Cancelled => "cancelled",
                        JobPhase::Expired => "expired",
                        _ => "unknown",
                    };
                    span.set_attribute(KeyValue::new("norte.job.phase", label));
                }
                guard.end("completed", None);
            }
            Err(Error::Cancelled) => guard.end("local_cancelled", None),
            Err(e) => guard.end("failed", Some(crate::transport::error_kind(e))),
        }
        result
    }
}
struct Call<'a> {
    context: Context,
    started: Instant,
    telemetry: &'a Telemetry,
    attrs: Option<Vec<KeyValue>>,
}
impl Call<'_> {
    fn end(&mut self, outcome: &'static str, error: Option<String>) {
        let Some(mut attrs) = self.attrs.take() else {
            return;
        };
        let span = self.context.span();
        let result = KeyValue::new(norte::OUTCOME, outcome);
        span.set_attribute(result.clone());
        attrs.push(result);
        if let Some(kind) = error {
            let e = KeyValue::new(ERROR_TYPE, kind);
            span.set_attribute(e.clone());
            attrs.push(e);
            span.set_status(Status::error(String::new()));
        }
        span.end();
        self.telemetry
            .instruments()
            .operation_duration
            .record(self.started.elapsed().as_secs_f64(), &attrs);
    }
}
impl Drop for Call<'_> {
    fn drop(&mut self) {
        self.end("local_dropped", None);
    }
}
