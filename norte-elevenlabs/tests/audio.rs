//! Native sound and music request fixtures; the only HTTP server is loopback.
use norte_core::{
    Error, MediaSource, ModelRef, Result,
    audio_inference::{
        MusicGenerator, MusicRequest, SoundEnding, SoundGenerator, SoundRequest, VocalMode,
    },
};
use norte_elevenlabs::{ElevenLabsAudio, profile};
use norte_http::HttpClient;
use norte_testing::files_server::{Answer, Server};
use std::{sync::Arc, time::Duration};

#[tokio::test]
async fn music_is_not_a_sound_effect_and_billing_is_not_a_token_count() -> Result<()> {
    let server = Server::start(vec![
        Answer::bytes(b"fake sound").with_header("character-cost", "17"),
        Answer::bytes(b"fake music"),
        Answer::status("403 Forbidden"),
    ]);
    let mut p = profile("fixture")?;
    p.base_url = server.base.parse().expect("loopback");
    let model = ModelRef::new(p.provider.clone(), "audio-model".parse()?);
    let port = ElevenLabsAudio::new(p, Arc::new(HttpClient::new()?));
    let music = |duration| MusicRequest {
        model: model.clone(),
        prompt: "strings".into(),
        duration: Some(duration),
        vocals: VocalMode::Instrumental,
    };
    let sound = |duration| SoundRequest {
        model: model.clone(),
        description: "a bell".into(),
        duration: Some(duration),
        ending: SoundEnding::Loop,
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
