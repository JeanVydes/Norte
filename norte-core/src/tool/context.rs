//! The context a tool call runs with: cancellation, signals and progress.

use super::{
    Arc, BTreeMap, CallId, CancellationToken, CorrelationId, Debug, ToolName, ToolProgress, Value,
    mpsc,
};

/// A cooperative cancellation signal, owned by the core (NFR-4).
///
/// The reference implementation wraps [`tokio_util::sync::CancellationToken`],
/// but the boundary type is ours, so the tool trait surface stays async-runtime
/// agnostic.
#[derive(Clone, Debug, Default)]
pub struct Cancellation(CancellationToken);

impl Cancellation {
    /// A token that starts uncancelled.
    #[must_use]
    pub fn new() -> Self {
        Self(CancellationToken::new())
    }

    /// Signals every waiter bound to this token.
    pub fn cancel(&self) {
        self.0.cancel();
    }

    /// Whether cancellation has been signalled.
    #[must_use]
    pub fn is_cancelled(&self) -> bool {
        self.0.is_cancelled()
    }

    /// Resolves when cancellation is signalled (or immediately if it already is).
    pub async fn cancelled(&self) {
        self.0.cancelled().await;
    }
}

impl From<CancellationToken> for Cancellation {
    fn from(value: CancellationToken) -> Self {
        Self(value)
    }
}

/// A sink for best-effort tool progress (FR-TOOL-5, NFR-4).
///
/// Runtime-agnostic on purpose: the reference implementation provides a blanket
/// impl for [`tokio::sync::mpsc::Sender`].
pub trait ProgressSink: Send + Sync {
    /// Delivers one progress chunk; a slow or gone consumer may drop it.
    fn send(&self, progress: ToolProgress);
}

impl ProgressSink for mpsc::Sender<ToolProgress> {
    fn send(&self, progress: ToolProgress) {
        if self.try_send(progress).is_err() {
            tracing::debug!("tool progress dropped: consumer full or closed");
        }
    }
}

/// The two independent control signals a host may raise against a call.
///
/// `cancellation` kills what the call runs; `detach` asks it to stop waiting
/// while leaving the process alive. They are kept together so the context
/// carries one signals value instead of two loose tokens, but they remain
/// distinct signals with opposite semantics.
#[derive(Clone)]
pub struct ToolSignals {
    /// The cancellation token the turn shares with the tool.
    pub cancellation: Cancellation,
    /// The token a host signals to detach the call.
    pub detach: Cancellation,
}

impl ToolSignals {
    /// A signals value with both tokens uncancelled.
    #[must_use]
    pub fn new() -> Self {
        Self {
            cancellation: Cancellation::new(),
            detach: Cancellation::new(),
        }
    }
}

impl Default for ToolSignals {
    fn default() -> Self {
        Self::new()
    }
}

/// Ambient data available to a tool while it runs: identity, cancellation and a
/// bounded progress channel.
///
/// It reaches tools through [`crate::FnExecutor::call_with_context`], whose default
/// implementation ignores it, so a tool written against the simpler `call`
/// signature keeps compiling unchanged.
#[derive(Clone)]
pub struct ToolContext {
    /// An opaque host-assigned correlation identifier for the call.
    pub correlation: Option<CorrelationId>,
    /// The call.
    pub call_id: Option<CallId>,
    /// Free-form data the host attached to the call.
    pub metadata: BTreeMap<String, Value>,
    /// The two independent control signals a host may raise against a call.
    ///
    /// `cancellation` kills what the call runs; `detach` asks it to stop
    /// waiting while leaving the process alive. They are kept together so the
    /// context carries one signals value instead of two loose tokens.
    signals: ToolSignals,
    progress: Option<Arc<dyn ProgressSink>>,
}

impl ToolContext {
    /// A context with no correlation, call, metadata or progress sink.
    #[must_use]
    pub fn new() -> Self {
        Self {
            correlation: None,
            call_id: None,
            metadata: BTreeMap::new(),
            signals: ToolSignals::new(),
            progress: None,
        }
    }

    /// Sets the opaque correlation ID for the call.
    #[must_use]
    pub fn with_correlation(mut self, correlation: CorrelationId) -> Self {
        self.correlation = Some(correlation);
        self
    }

    /// Sets the call.
    #[must_use]
    pub fn with_call(mut self, call_id: CallId) -> Self {
        self.call_id = Some(call_id);
        self
    }

    /// Binds the context to a cancellation token.
    #[must_use]
    pub fn with_cancellation(mut self, cancellation: impl Into<Cancellation>) -> Self {
        self.signals.cancellation = cancellation.into();
        self
    }

    /// Delivers progress to the given sink.
    #[must_use]
    pub fn with_progress(mut self, progress: Arc<dyn ProgressSink>) -> Self {
        self.progress = Some(progress);
        self
    }

    /// Keeps one more host value under its own key.
    #[must_use]
    pub fn with_metadata(mut self, key: impl Into<String>, value: Value) -> Self {
        self.metadata.insert(key.into(), value);
        self
    }

    /// The cancellation token the turn shares with the tool.
    #[must_use]
    pub fn cancellation(&self) -> Cancellation {
        self.signals.cancellation.clone()
    }

    /// Resolves when the turn cancels (or immediately if it already did).
    pub async fn cancelled(&self) {
        self.signals.cancellation.cancelled().await;
    }

    /// Whether the turn was cancelled.
    #[must_use]
    pub fn is_cancelled(&self) -> bool {
        self.signals.cancellation.is_cancelled()
    }

    /// Sets the token a host signals to detach the call.
    #[must_use]
    pub fn with_detach(mut self, detach: Cancellation) -> Self {
        self.signals.detach = detach;
        self
    }

    /// The detach token, so a host can signal it from outside the call.
    #[must_use]
    pub fn detach(&self) -> Cancellation {
        self.signals.detach.clone()
    }

    /// Resolves when the call is asked to stop waiting (or at once if it was).
    pub async fn detached(&self) {
        self.signals.detach.cancelled().await;
    }

    /// Whether the call was asked to stop waiting.
    #[must_use]
    pub fn is_detached(&self) -> bool {
        self.signals.detach.is_cancelled()
    }

    /// The sink progress goes to, so a wrapper can pass it on.
    ///
    /// A host that wraps a call to watch it substitutes a sink of its own; this
    /// is what lets that sink keep delivering to the engine's while it decides
    /// not to, and stop when the call is no longer the engine's to report.
    #[must_use]
    pub fn progress(&self) -> Option<Arc<dyn ProgressSink>> {
        self.progress.clone()
    }

    /// Best-effort progress. It is not a durability event: if the consumer is
    /// slow or gone, the update is dropped.
    pub fn emit(&self, progress: ToolProgress) {
        if let Some(sink) = &self.progress {
            sink.send(progress);
        }
    }
}

impl Default for ToolContext {
    fn default() -> Self {
        Self::new()
    }
}

impl Debug for ToolContext {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ToolContext")
            .field("correlation", &self.correlation)
            .field("call_id", &self.call_id)
            .field("cancelled", &self.is_cancelled())
            .finish_non_exhaustive()
    }
}

/// What the engine tells the host's metadata provider about one call.
///
/// The fields are the call the executor is about to receive: the session and
/// turn it belongs to, the call id, the tool and the arguments after any policy
/// transform. The provider is consulted immediately before execution, so a call
/// inline.
#[derive(Clone, Debug)]
pub struct ToolCallInfo {
    /// An opaque host-assigned correlation identifier.
    pub correlation: CorrelationId,
    /// The turn the call belongs to.
    pub turn: u64,
    /// The call.
    pub call_id: CallId,
    /// The tool the call names.
    pub tool: ToolName,
    /// The arguments, after any policy transform.
    pub arguments: Value,
}
