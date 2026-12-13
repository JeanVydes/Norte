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

/// Output aspect for a native video model, not a local crop.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum VideoAspect {
    /// 16:9 landscape.
    Landscape,
    /// 9:16 portrait.
    Portrait,
}
/// Native output resolution, not an instruction to upscale locally.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum VideoHeight {
    /// HD (720p).
    Hd720,
    /// Full HD (1080p).
    Hd1080,
    /// Ultra HD (2160p).
    Uhd2160,
}
/// Optional native rendering requests. Unsupported controls must fail explicitly.
#[derive(Default)]
pub struct VideoRendering {
    /// Output sample count; omission asks for one clip.
    pub count: Option<std::num::NonZeroU8>,
    /// Exact requested duration (whole seconds).
    pub duration_seconds: Option<std::num::NonZeroU8>,
    /// Requested aspect.
    pub aspect: Option<VideoAspect>,
    /// Requested resolution.
    pub height: Option<VideoHeight>,
    /// Native reproducibility hint; zero is a meaningful seed.
    pub seed: Option<u32>,
    /// Ask the model to generate or omit audio, if it supports this control.
    pub generate_audio: Option<bool>,
}

/// Generate or transform a clip in a host-selected provider storage location.
pub struct VideoRequest {
    /// Provider and model.
    pub model: ModelRef,
    /// Description of the clip or extension.
    pub prompt: String,
    /// Input media and operation.
    pub condition: VideoCondition,
    /// Requested native output controls.
    pub rendering: VideoRendering,
    /// Destination directory in provider-managed storage.
    pub destination: String,
}

impl VideoRequest {
    /// Creates a video request with explicit condition and destination, using
    /// provider-default rendering controls.
    #[must_use]
    pub fn new(
        model: ModelRef,
        prompt: impl Into<String>,
        condition: VideoCondition,
        destination: impl Into<String>,
    ) -> Self {
        Self {
            model,
            prompt: prompt.into(),
            condition,
            rendering: VideoRendering::default(),
            destination: destination.into(),
        }
    }

    /// Sets native rendering controls, which the selected wire validates.
    #[must_use]
    pub fn with_rendering(mut self, rendering: VideoRendering) -> Self {
        self.rendering = rendering;
        self
    }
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
