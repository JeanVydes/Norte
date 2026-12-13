//! OpenAI speech synthesis and recognition using one manually configured media port.
//!
//! ```sh
//! OPENAI_API_KEY=... OPENAI_SPEECH_MODEL=... OPENAI_TTS_VOICE=... \
//! cargo run --manifest-path examples/cookbook/Cargo.toml --example speech
//! ```
//!
//! This synthetic round trip uses the bytes returned by synthesis as the
//! recognition input. The transcript is a provider result, not a semantic test.

use std::{error::Error, num::NonZeroUsize};

use norte::http::{AuthScheme, Endpoint, ServiceBinding, VendorProfile};
use norte::speech::{SpeechEncoding, SpeechRequest, SpeechStream};
use norte::speech::{SpeechRecognizer, TranscriptionRequest};
use norte::{MediaKind, MediaPart, MediaSource, ModelId, ModelRef, ProviderId};

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error>> {
    let model = ModelRef::new(
        ProviderId::new("openai")?,
        ModelId::new(std::env::var("OPENAI_SPEECH_MODEL")?)?,
    );
    let profile = VendorProfile::builder()
        .provider(model.provider.clone())
        .wire("openai.media")
        .base_url("https://api.openai.com/v1")
        .endpoint(Endpoint::SpeechSynthesis, "audio/speech")
        .endpoint(Endpoint::SpeechRecognition, "audio/transcriptions")
        .auth(AuthScheme::bearer(std::env::var("OPENAI_API_KEY")?))
        .build()?;
    let binding = ServiceBinding::builder(profile)
        .build()?
        .bind_reference(model.clone())?;
    let media = norte::openai::media_inference::OpenAiMediaInference::new(binding, None)?;

    let request = SpeechRequest::new(
        model.clone(),
        "Synthetic speech for a local SDK round trip.",
        std::env::var("OPENAI_TTS_VOICE")?,
        SpeechEncoding::Mp3,
    );
    let mut stream = media
        .stream_speech(
            request,
            NonZeroUsize::new(8 * 1024 * 1024).ok_or("zero byte limit")?,
        )
        .await?;
    let mut audio = Vec::new();
    while let Some(chunk) = futures_util::StreamExt::next(&mut stream.body).await {
        let chunk = chunk?;
        if audio.len().saturating_add(chunk.len()) > 8 * 1024 * 1024 {
            return Err("synthesized audio exceeded local bound".into());
        }
        audio.extend_from_slice(&chunk);
    }
    println!(
        "synthesized {} audio bytes, mime={:?}",
        audio.len(),
        stream.mime
    );

    let audio = MediaPart::new(
        MediaKind::Audio,
        MediaSource::Inline(audio),
        stream.mime.ok_or("synthesis returned no media type")?,
    );
    let transcript = media
        .transcribe(TranscriptionRequest::new(model, audio))
        .await?;
    println!("transcript: {}", transcript.text);
    println!("provider-reported usage: {:?}", transcript.usage);
    Ok(())
}
