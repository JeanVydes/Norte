//! Native music composition and sound design, independent of speech synthesis.
use crate::{MediaPart, ModelRef, Result, Usage};
use std::time::Duration;

/// Whether the sound effect ends or is conditioned to loop smoothly.
#[derive(Clone, Copy)]
pub enum SoundEnding {
    /// A standalone sound.
    OneShot,
    /// Ask the model to produce a seamless loop.
    Loop,
}

/// A general sound-effect prompt.
pub struct SoundRequest {
    /// Provider and model.
    pub model: ModelRef,
    /// Description of the effect.
    pub description: String,
    /// Requested length; omission leaves the choice to the model.
    pub duration: Option<Duration>,
    /// Loop conditioning.
    pub ending: SoundEnding,
}

/// Vocal conditioning, not an assertion about the result.
#[derive(Clone, Copy)]
pub enum VocalMode {
    /// Let the model choose.
    Automatic,
    /// Ask for instrumental music only.
    Instrumental,
}

/// A native music composition request, distinct from a sound effect.
pub struct MusicRequest {
    /// Provider and model.
    pub model: ModelRef,
    /// Description of the composition.
    pub prompt: String,
    /// Requested duration.
    pub duration: Option<Duration>,
    /// Vocal conditioning.
    pub vocals: VocalMode,
}

/// Generated audio and any provider-reported accounting.
pub struct GeneratedAudio {
    /// Encoded audio artifact.
    pub audio: MediaPart,
    /// Billing or usage only when reported.
    pub usage: Option<Usage>,
}

/// Produces general sounds, without synthesizing speech or composing music.
#[async_trait::async_trait]
pub trait SoundGenerator: Send + Sync {
    /// Generate the sound effect.
    ///
    /// # Errors
    /// Returns validation, protocol or transport errors.
    async fn generate_sound(&self, input: SoundRequest) -> Result<GeneratedAudio>;
}

/// Composes music with a model trained for music generation.
#[async_trait::async_trait]
pub trait MusicGenerator: Send + Sync {
    /// Compose a music artifact.
    ///
    /// # Errors
    /// Returns validation, protocol or transport errors.
    async fn compose(&self, input: MusicRequest) -> Result<GeneratedAudio>;
}
