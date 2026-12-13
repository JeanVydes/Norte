//! Native `ElevenLabs` sound effects and music composition; no text-generation emulation.
//! The complete, bounded result uses the default MP3 encoding explicitly.
//! [Sound effects](https://elevenlabs.io/docs/api-reference/text-to-sound-effects/convert) use seconds and looping;
//! [music composition](https://elevenlabs.io/docs/api-reference/music/compose) uses milliseconds and instrumental conditioning.
//! The client neither constructs composition plans nor performs background polling.
#![forbid(unsafe_code)]
/// Wire family name of native `ElevenLabs` sound and music generation.
pub const WIRE_AUDIO: &str = "elevenlabs.audio";

use norte_core::{
    Error, MediaKind, MediaPart, MediaSource, MimeType, ModelRef, Result, Usage,
    audio_inference::{
        GeneratedAudio, MusicGenerator, MusicRequest, SoundEnding, SoundGenerator, SoundRequest,
        VocalMode,
    },
};
use norte_http::{
    Endpoint, HttpRequest, ModelBinding,
    ported::{check_status, read_bounded},
};
use serde::Serialize;
use std::time::Duration;

/// Credential-free descriptors for the native service.
pub mod presets {
    use norte_core::Result;
    use norte_http::{
        AuthRequirement, Endpoint,
        vendor::{PresetRoute, WirePreset},
    };

    /// `ElevenLabs`' native sound and music service routes.
    ///
    /// # Errors
    /// Returns an error if the built-in service descriptor is invalid.
    pub fn audio() -> Result<WirePreset<'static>> {
        use norte_core::operation::InferenceOperation as Op;
        const ROUTES: &[PresetRoute<'static>] = &[
            PresetRoute::new(
                Endpoint::AudioGeneration,
                "sound-generation",
                Some(Op::AudioGeneration),
            ),
            PresetRoute::new(
                Endpoint::MusicGeneration,
                "music",
                Some(Op::MusicGeneration),
            ),
        ];
        Ok(WirePreset::new(
            "elevenlabs".parse()?,
            crate::WIRE_AUDIO.parse()?,
            "https://api.elevenlabs.io/v1",
            ROUTES,
        )?
        .with_auth_requirement(AuthRequirement::Header {
            name: norte_http::HeaderName::new("xi-api-key")?,
        }))
    }
}

/// A profile-bound native audio client.
pub struct ElevenLabsAudio {
    binding: ModelBinding,
}

impl ElevenLabsAudio {
    /// Bind a host-controlled profile and transport without contacting the service.
    ///
    /// # Errors
    /// Returns an error if the profile declares another wire family or a quirk this adapter cannot honor.
    pub fn new(binding: ModelBinding) -> Result<Self> {
        binding.profile().validate_wire_family(&[WIRE_AUDIO])?;
        binding.profile().validate_quirks(|_| false)?;
        Ok(Self { binding })
    }

    async fn render(
        &self,
        model: &ModelRef,
        endpoint: Endpoint,
        body: &impl Serialize,
        description: &str,
    ) -> Result<GeneratedAudio> {
        self.binding.profile().validate_quirks(|_| false)?;
        if model != self.binding.reference() || description.trim().is_empty() {
            return Err(Error::InvalidInput(
                "unbound model or empty audio prompt".into(),
            ));
        }
        if description.len() > 128 * 1024 {
            return Err(Error::LimitExceeded {
                what: "audio prompt bytes".into(),
                limit: 128 * 1024,
            });
        }
        let mut path = self.binding.profile().endpoint_for(model, endpoint)?;
        path.push_str(if path.contains('?') { "&" } else { "?" });
        path.push_str("output_format=mp3_44100_128");
        let mut request = HttpRequest::post_json(self.binding.profile(), &path, body)?;
        "audio/mpeg".clone_into(&mut request.accept);
        let response = check_status(self.binding.transport().send(request).await?).await?;
        if response.head.status != 200 {
            return Err(Error::Codec(
                "expected complete media response with HTTP 200".into(),
            ));
        }
        if response
            .head
            .header("content-type")
            .and_then(|h| h.split(';').next())
            .is_some_and(|ct| {
                !ct.eq_ignore_ascii_case("audio/mpeg")
                    && !ct.eq_ignore_ascii_case("application/octet-stream")
            })
        {
            return Err(Error::Codec(
                "unexpected generated audio content type".into(),
            ));
        }
        let usage = response
            .head
            .header("character-cost")
            .map(|s| {
                let cost = s
                    .parse::<u64>()
                    .map_err(|_| Error::Codec("invalid character-cost header".into()))?;
                let mut usage = Usage::default();
                usage.extension.insert("character_cost".into(), cost);
                Ok::<_, Error>(usage)
            })
            .transpose()?;
        let bytes = read_bounded(response).await?;
        if bytes.is_empty() {
            return Err(Error::Codec("empty generated audio".into()));
        }
        Ok(GeneratedAudio {
            audio: MediaPart::new(
                MediaKind::Audio,
                MediaSource::Inline(bytes),
                MimeType::new("audio/mpeg")?,
            ),
            usage,
        })
    }
}

#[derive(Serialize)]
struct SoundBody<'a> {
    model_id: &'a str,
    text: &'a str,
    #[serde(rename = "loop")]
    looping: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    duration_seconds: Option<f64>,
}
#[async_trait::async_trait]
impl SoundGenerator for ElevenLabsAudio {
    async fn generate_sound(&self, input: SoundRequest) -> Result<GeneratedAudio> {
        if input
            .duration
            .is_some_and(|d| !(Duration::from_millis(500)..=Duration::from_secs(30)).contains(&d))
        {
            return Err(Error::InvalidInput(
                "sound duration must be 0.5 to 30 seconds".into(),
            ));
        }
        self.render(
            &input.model,
            Endpoint::AudioGeneration,
            &SoundBody {
                model_id: input.model.model.as_str(),
                text: &input.description,
                looping: matches!(input.ending, SoundEnding::Loop),
                duration_seconds: input.duration.map(|d| d.as_secs_f64()),
            },
            &input.description,
        )
        .await
    }
}

#[derive(Serialize)]
struct MusicBody<'a> {
    model_id: &'a str,
    prompt: &'a str,
    force_instrumental: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    music_length_ms: Option<u64>,
}
#[async_trait::async_trait]
impl MusicGenerator for ElevenLabsAudio {
    async fn compose(&self, input: MusicRequest) -> Result<GeneratedAudio> {
        let ms = input
            .duration
            .map(|d| {
                if !(Duration::from_secs(3)..=Duration::from_secs(600)).contains(&d)
                    || d.subsec_millis().saturating_mul(1_000_000) != d.subsec_nanos()
                {
                    return Err(Error::InvalidInput(
                        "music duration must be 3000..600000 whole milliseconds".into(),
                    ));
                }
                u64::try_from(d.as_millis())
                    .map_err(|_| Error::InvalidInput("music duration exceeds milliseconds".into()))
            })
            .transpose()?;
        self.render(
            &input.model,
            Endpoint::MusicGeneration,
            &MusicBody {
                model_id: input.model.model.as_str(),
                prompt: &input.prompt,
                force_instrumental: matches!(input.vocals, VocalMode::Instrumental),
                music_length_ms: ms,
            },
            &input.prompt,
        )
        .await
    }
}
