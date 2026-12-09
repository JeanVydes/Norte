//! Independent inference operations and their host-declared execution contracts.
//!
//! Declaring support does not install an adapter. A host binds a narrow executable
//! port separately; a native operation is never synthesized from text generation.
use crate::{Error, ModalityCapabilities, ModelRef, Result};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

mod check;
pub use check::OperationRequirements;
mod job;
pub use job::{JobPhase, JobRef};

macro_rules! operations {
    ($(($name:ident, $key:literal, $doc:literal)),+ $(,)?) => {
        /// What inference the caller requested, distinct from its execution strategy.
        #[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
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

/// One host-advertised execution option. Grouped by mode: an HTTP fallback
/// does not imply the runtime supports bidirectional transport.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OperationSupport {
    /// How the host expects the operation to execute.
    pub execution: ExecutionMode,
    /// Which transport this execution needs.
    pub transport: OperationTransport,
    /// Content accepted and produced in this mode.
    pub modalities: ModalityCapabilities,
}

impl crate::Capabilities {
    /// Returns modes explicitly declared for this model and operation.
    /// Unknown or absent support is not silently treated as permission.
    ///
    /// # Errors
    ///
    /// Returns a capability error for a missing or empty declaration.
    pub fn require_operation(
        &self,
        model: &ModelRef,
        operation: InferenceOperation,
    ) -> Result<&[OperationSupport]> {
        self.operations
            .get(&operation)
            .filter(|options| !options.is_empty())
            .map(Vec::as_slice)
            .ok_or_else(|| Error::Capability {
                model: model.clone(),
                feature: operation.as_str().to_owned(),
            })
    }
}
