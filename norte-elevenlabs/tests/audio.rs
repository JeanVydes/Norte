//! Native sound and music request fixtures; the only HTTP server is loopback.
use norte_core::{
    Error, MediaSource, ModelRef, Result,
    audio_inference::{
        MusicGenerator, MusicRequest, SoundEnding, SoundGenerator, SoundRequest, VocalMode,
    },
};
use norte_elevenlabs::{ElevenLabsAudio, presets};
use norte_http::{AuthScheme, HttpClient, ServiceBinding, VendorProfile};
use norte_testing::files_server::{Answer, Server};
use std::{sync::Arc, time::Duration};

#[test]
fn audio_adapter_rejects_another_wire_before_http() -> Result<()> {
    let server = Server::start(vec![]);
    let profile = VendorProfile::builder()
        .provider("host")
        .wire("stability.image")
        .base_url(&server.base)
        .endpoint(norte_http::Endpoint::AudioGeneration, "sound-generation")
        .endpoint(norte_http::Endpoint::MusicGeneration, "music")
        .build()?;
    let model = ModelRef::new(profile.provider().clone(), "audio-model".parse()?);
    let binding = ServiceBinding::builder(profile)
        .build()?
        .bind_reference(model)?;
    assert!(ElevenLabsAudio::new(binding).is_err());
    assert!(server.recorded().is_empty());
    Ok(())
}

#[tokio::test]
async fn music_is_not_a_sound_effect_and_billing_is_not_a_token_count() -> Result<()> {
    let server = Server::start(vec![
        Answer::bytes(b"fake sound").with_header("character-cost", "17"),
        Answer::bytes(b"fake music"),
        Answer::status("403 Forbidden"),
    ]);
    let p = VendorProfile::builder()
        .preset(presets::audio()?)
        .auth(AuthScheme::header("xi-api-key", "fixture"))
        .base_url(&server.base)
        .build()?;
    let model = ModelRef::new(p.provider().clone(), "audio-model".parse()?);
    let port = ElevenLabsAudio::new(
        ServiceBinding::builder(p)
            .transport(Arc::new(HttpClient::new()?))
            .build()?
            .bind_reference(model.clone())?,
    )?;
    let music = |duration| {
        MusicRequest::new(model.clone(), "strings")
            .with_duration(duration)
            .with_vocals(VocalMode::Instrumental)
    };
    let sound = |duration| {
        SoundRequest::new(model.clone(), "a bell")
            .with_duration(duration)
            .with_ending(SoundEnding::Loop)
    };
    assert!(matches!(
        port.compose(music(Duration::from_millis(1))).await,
        Err(Error::InvalidInput(_))
    ));
    assert!(matches!(
        port.generate_sound(sound(Duration::from_secs(31))).await,
        Err(Error::InvalidInput(_))
    ));
    let audio = port
        .generate_sound(sound(Duration::from_millis(750)))
        .await?;
    assert_eq!(
        audio.usage.expect("reported").extension["character_cost"],
        17
    );
    assert_eq!(
        audio.audio.source,
        MediaSource::Inline(b"fake sound".to_vec())
    );
    let song = port.compose(music(Duration::from_secs(8))).await?;
    assert!(song.usage.is_none());
    assert!(port.compose(music(Duration::from_secs(8))).await.is_err());
    let r = server.recorded.lock().expect("recorder");
    assert_eq!(r.len(), 3);
    assert_eq!(r[0].path(), "/sound-generation?output_format=mp3_44100_128");
    assert_eq!(r[1].path(), "/music?output_format=mp3_44100_128");
    assert_eq!(r[0].header("xi-api-key"), Some("fixture"));
    let fx: serde_json::Value = serde_json::from_slice(&r[0].body)?;
    let music: serde_json::Value = serde_json::from_slice(&r[1].body)?;
    assert_eq!(fx["duration_seconds"], 0.75);
    assert_eq!(fx["loop"], true);
    assert_eq!(music["music_length_ms"], 8000);
    assert_eq!(music["force_instrumental"], true);
    Ok(())
}
