//! Bidirectional inference ports; only the owner can receive events or close
//! the session. Sending admits a bounded local command, not a remote promise.
use crate::{Result, ToolSpec, Usage};
use std::sync::Arc;

mod observation;
pub use observation::{DetailedRealtimeFrame, RealtimeAudioFormat};
mod resume;
pub use resume::ResumeHandle;

/// Primary output chosen for a session, not the list of input modalities.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LiveOutput {
    /// Text deltas.
    Text,
    /// Audio chunks, optionally with accompanying transcripts.
    Audio,
}
/// How a turn boundary is detected.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TurnDetection {
    /// Use the provider's default.
    Provider,
    /// Host explicitly marks turn boundaries.
    Manual,
}
/// Initial session configuration. Resumption is explicitly requested at
/// connect time; there is no automatic replay of input or host tool actions.
pub struct RealtimeConfig {
    /// Primary output mode.
    pub output: LiveOutput,
    /// Optional system instruction.
    pub instructions: Option<String>,
    /// Optional provider voice id.
    pub voice: Option<String>,
    /// Turn boundary strategy.
    pub detection: TurnDetection,
    /// Functions the host makes available; the SDK never executes a call.
    pub tools: Vec<ToolSpec>,
    /// Non-secret account/deployment namespace used to scope resume handles.
    pub scope: Option<String>,
    /// Request provider-native resumption.
    pub resume: Resumption,
}
/// Resumption is independent of the local connection lifetime.
#[derive(Default)]
pub enum Resumption {
    /// Do not request resume handles.
    #[default]
    Disabled,
    /// Ask the provider to issue handles.
    Enable,
    /// Present a provider-issued handle to the same provider/account.
    Handle(ResumeHandle),
}
impl RealtimeConfig {
    /// Configure the output and accept native defaults for remaining fields.
    #[must_use]
    pub fn new(output: LiveOutput) -> Self {
        Self {
            output,
            instructions: None,
            voice: None,
            detection: TurnDetection::Provider,
            tools: vec![],
            scope: None,
            resume: Resumption::Disabled,
        }
    }
}
/// Ordered user commands. A wire rejects operations it cannot represent.
pub enum RealtimeCommand {
    /// Add user text to the conversation.
    Text(String),
    /// Add little-endian mono PCM16 at the supplied sample rate (Hz).
    Audio {
        /// Mono PCM16 samples in little-endian byte order.
        pcm: Vec<u8>,
        /// Sample rate in Hz.
        rate: u32,
    },
    /// Commit buffered input on a protocol that supports it.
    CommitAudio,
    /// Start a manual user activity on a supporting protocol.
    ActivityStart,
    /// Finish a manual user activity on a supporting protocol.
    ActivityEnd,
    /// Ask the provider to generate a response.
    Respond,
    /// Cancel an in-progress response.
    CancelResponse,
    /// Return a function result to the provider, without executing anything.
    ToolResult {
        /// Id assigned by the provider.
        call_id: String,
        /// Declared tool name.
        name: crate::ToolName,
        /// JSON result defined by the host's tool schema.
        result: serde_json::Value,
    },
}
/// A provider notification. No event implies application policy.
pub enum RealtimeEvent {
    /// Generated text or transcript delta.
    Text(String),
    /// Generated audio. Use [`RealtimeSession::receive_detailed`] for its
    /// format when reported by the wire.
    Audio(Vec<u8>),
    /// Generated audio transcript delta, not assistant text.
    Transcript(String),
    /// VAD reports that user speech began; not proof a response was cancelled.
    SpeechStarted,
    /// Provider explicitly reports interrupted output.
    Interrupted,
    /// The response finished, retaining the provider status where present.
    ResponseEnded(Option<String>),
    /// A host-executed function is requested.
    ToolCall {
        /// Provider call id, distinct from a host-generated id.
        call_id: String,
        /// Function name.
        name: crate::ToolName,
        /// JSON arguments under the tool's declared schema.
        arguments: serde_json::Value,
    },
    /// Provider-reported usage snapshot; never estimated.
    Usage(Usage),
    /// Resume information from the provider. No automatic reconnection occurs.
    Resume(Option<ResumeHandle>),
    /// Provider announces the connection will close.
    GoAway,
    /// A protocol-level error that is not necessarily fatal to the session.
    ProviderError {
        /// Optional machine-readable code.
        code: Option<String>,
        /// Human-readable provider message; do not log by default.
        message: String,
    },
    /// A native wire notification without a neutral shape. Preserve its full
    /// original payload rather than silently swallowing it.
    Native(serde_json::Value),
}
/// Correlation for all deltas carried by one wire message. A missing id or
/// position stays unavailable; timestamps cannot substitute for provider ids.
#[derive(Default)]
pub struct RealtimeFrame {
    /// Native event id.
    pub event_id: Option<String>,
    /// Native response id.
    pub response_id: Option<String>,
    /// Conversation item id.
    pub item_id: Option<String>,
    /// Output item index when the wire assigns one.
    pub output_index: Option<u64>,
    /// Content part index when the wire assigns one.
    pub content_index: Option<u64>,
    /// Ordered observations carried by this message.
    pub events: Vec<RealtimeEvent>,
}
/// A cloneable, send-only capability shared by reference.
pub trait RealtimeSender: Send + Sync {
    /// Admit one command locally, without blocking or claiming remote delivery.
    ///
    /// # Errors
    /// Fails for full queues, a closed owner, invalid media, or unsupported commands.
    fn try_send(&self, command: RealtimeCommand) -> Result<()>;
}
/// The exclusive owner of a live connection, not another form of model SSE.
#[async_trait::async_trait]
pub trait RealtimeSession: Send {
    /// Obtain a send-only handle that becomes unusable when the owner closes.
    fn sender(&self) -> Arc<dyn RealtimeSender>;
    /// Wait for the next event. Cancelling this read does not discard frames.
    ///
    /// # Errors
    /// Returns the terminal protocol/transport failure once, then ends.
    async fn receive(&mut self) -> Result<Option<RealtimeFrame>>;
    /// Read the next frame from the **same cursor** as [`Self::receive`], also
    /// carrying any reported per-event audio format. Older implementations
    /// automatically return their original frame with no extra metadata.
    ///
    /// # Errors
    /// Has the same cancellation and terminal error contract as [`Self::receive`].
    async fn receive_detailed(&mut self) -> Result<Option<DetailedRealtimeFrame>> {
        Ok(self.receive().await?.map(Into::into))
    }
    /// Stop locally, join any workers, and invalidate every sender. Local close
    /// is not a provider-confirmed cancellation of external work.
    async fn shutdown(&mut self);
}

/// Model-bound entry point, independent of the underlying bidirectional
/// transport or provider. Implementing it does not require a global registry.
#[async_trait::async_trait]
pub trait RealtimeConnector: Send + Sync {
    /// Model and host namespace this connection configuration targets.
    fn model(&self) -> &crate::ModelRef;
    /// Negotiate a single session. Dropping the returned owner closes it locally.
    async fn open(&self, config: &RealtimeConfig) -> Result<Box<dyn RealtimeSession>>;
}
