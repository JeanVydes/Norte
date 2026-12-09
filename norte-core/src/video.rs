//! Remote video inference; polling is caller-controlled and never implies cancellation.
use crate::{
    MediaPart, ModelRef, Result,
    operation::{JobPhase, JobRef},
};

/// Generate from text, animate a first frame, or extend an existing video.
pub enum VideoCondition {
    /// Generate a new clip.
    Text,
    /// Condition a new clip on its first image.
    FirstFrame(MediaPart),
    /// Continue an existing clip, not a new generation from its caption.
    Extend(MediaPart),
}

/// Generate or transform a clip in a host-selected provider storage location.
pub struct VideoRequest {
    /// Provider and model.
    pub model: ModelRef,
    /// Description of the clip or extension.
    pub prompt: String,
    /// Input media and operation.
    pub condition: VideoCondition,
    /// Destination directory in provider-managed storage.
    pub destination: String,
}

/// One provider snapshot, including filtered results even when no clip was returned.
pub struct VideoSnapshot {
    /// Address for subsequent calls.
    pub job: JobRef,
    /// Known lifecycle, or none while the provider says only “not done” without a stage.
    pub phase: Option<JobPhase>,
    /// Ready video artifacts, not downloaded or signed by Norte.
    pub videos: Vec<MediaPart>,
    /// Number of outputs withheld when reported.
    pub filtered: Option<u32>,
    /// Native failure code, not a fabricated success.
    pub error_code: Option<i64>,
}

/// Asynchronous video inference without a background poller.
#[async_trait::async_trait]
pub trait VideoJobs: Send + Sync {
    /// Submit one new operation without waiting for generation.
    ///
    /// # Errors
    /// Returns validation, resource, transport or protocol errors.
    async fn submit(&self, input: VideoRequest) -> Result<VideoSnapshot>;
    /// Retrieve a snapshot for an operation in the same namespace.
    ///
    /// # Errors
    /// Returns an error for invalid ownership, responses or transport.
    async fn retrieve(&self, job: &JobRef) -> Result<VideoSnapshot>;
}
