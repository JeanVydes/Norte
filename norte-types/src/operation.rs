//! Shared operation, modality and execution vocabulary; contains no executable ports.
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
macro_rules! operations {
    ($(($name:ident, $key:literal, $doc:literal)),+ $(,)?) => {
        /// What inference the caller requested, distinct from its execution strategy.
        #[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
        #[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
        #[non_exhaustive]
        pub enum InferenceOperation {
            $(#[doc = $doc] #[serde(rename = $key)] $name,)+
        }
        impl InferenceOperation {
            /// A stable low-cardinality identifier for configuration and telemetry.
            #[must_use]
            pub const fn as_str(self) -> &'static str {
                match self { $(Self::$name => $key,)+ }
            }
        }
    };
}
operations!(
    (Generation, "generation", "Produces a model turn."),
    (Embeddings, "embeddings", "Produces vectors for inputs."),
    (
        Batch,
        "batch",
        "Submits a native asynchronous collection of inference requests."
    ),
    (Rerank, "rerank", "Ranks documents relative to a query."),
    (
        CountTokens,
        "count_tokens",
        "Counts the supplied request at the provider."
    ),
    (
        ImageGeneration,
        "image_generation",
        "Produces images from conditioning inputs."
    ),
    (ImageEditing, "image_editing", "Transforms supplied images."),
    (Transcription, "transcription", "Recognizes speech."),
    (SpeechSynthesis, "speech_synthesis", "Synthesizes speech."),
    (
        AudioGeneration,
        "audio_generation",
        "Generates non-speech sounds."
    ),
    (MusicGeneration, "music_generation", "Generates music."),
    (VideoGeneration, "video_generation", "Produces a video."),
    (
        VideoEditing,
        "video_editing",
        "Transforms an existing video."
    ),
    (
        Realtime,
        "realtime",
        "Participates in a bidirectional inference session."
    ),
    (
        Moderation,
        "moderation",
        "Reports provider moderation categories and scores."
    ),
    (
        Classification,
        "classification",
        "Assigns native labels to inputs."
    ),
    (
        Decision,
        "decision",
        "Selects from bounded alternatives with an explicit mechanism."
    ),
);

/// A remote-job action supported independently of submission.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum JobAction {
    /// Retrieve a job snapshot.
    Retrieve,
    /// List jobs visible in the namespace.
    List,
    /// Request cancellation at the provider.
    Cancel,
    /// Read individual correlated results or output artifacts.
    Results,
}

/// A distinct way to execute an operation, not a property of every model call.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case", tag = "mode", content = "actions")]
#[non_exhaustive]
pub enum ExecutionMode {
    /// Return one complete response.
    Unary,
    /// Return an incrementally consumed response.
    Stream,
    /// Submit a remote job and release the request.
    Job(BTreeSet<JobAction>),
    /// Hold a bidirectional session; not a response stream.
    Duplex,
}

/// A runtime transport required for a concrete execution mode.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum OperationTransport {
    /// Single HTTP exchange, including response streaming.
    Http,
    /// HTTP requiring a request body that streams from the host.
    StreamingUpload,
    /// Bidirectional WebSocket connection.
    WebSocket,
    /// WebRTC media and control channels.
    WebRtc,
}

/// Normalized remote state. Preserve native details separately; an unknown
/// provider state does not imply completion or success.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum JobPhase {
    /// Waiting to start.
    Queued,
    /// In progress, including final processing.
    Running,
    /// Cancellation requested, but not yet acknowledged as terminal.
    Cancelling,
    /// Job completed; individual results may still contain failures.
    Succeeded,
    /// Provider reports a terminal partial completion rather than a full success or failure.
    PartiallySucceeded,
    /// Job execution failed.
    Failed,
    /// Provider confirmed cancellation.
    Cancelled,
    /// Job expired at the provider.
    Expired,
    /// A provider state without a known normalized meaning.
    Other(String),
}

impl JobPhase {
    /// Whether a known state is terminal; unknown states have no inferred answer.
    #[must_use]
    pub const fn is_terminal(&self) -> Option<bool> {
        match self {
            Self::Queued | Self::Running | Self::Cancelling => Some(false),
            Self::Succeeded
            | Self::PartiallySucceeded
            | Self::Failed
            | Self::Cancelled
            | Self::Expired => Some(true),
            Self::Other(_) => None,
        }
    }
}

/// A kind of content a model can accept or produce.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum Modality {
    /// Text.
    Text,
    /// Images.
    Image,
    /// Audio.
    Audio,
    /// Video.
    Video,
    /// Documents, such as PDFs.
    Document,
}
