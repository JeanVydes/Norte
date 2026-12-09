//! Additional wire controls and streaming contracts.
use super::*;
#[tokio::test]
async fn native_translation_and_timestamps_do_not_degrade_to_plain_transcription() -> Result<()> {
    use norte_core::speech::{RecognitionTask, TranscriptTiming};
    use norte_openai::media_inference::MediaFeature;
    let timed = r#"{"text":"bonjour","language":"french","words":[{"word":"bonjour","start":0,"end":0.75}],"segments":[{"text":"bonjour","start":0.0,"end":1.25}]}"#;
    let server = Server::start(vec![
        Answer::json(timed),
        Answer::json(r#"{"text":"hello"}"#),
        Answer::json(r#"{"text":"missing"}"#),
    ]);
    let (api, model) = setup(&server)?;
    let request = |task| -> Result<_> {
        Ok(TranscriptionRequest {
            model: model.clone(),
            audio: MediaPart::new(
                MediaKind::Audio,
                MediaSource::Inline(vec![1; 8]),
                MimeType::new("audio/wav")?,
            ),
            task,
            prompt: None,
        })
    };
    let word_request = || RecognitionTask::Transcribe {
        language: None,
        timing: TranscriptTiming::WordsAndSegments,
    };
    assert!(matches!(
        api.transcribe(request(word_request())?).await,
        Err(Error::Capability { .. })
    ));
    assert!(matches!(
        api.transcribe(request(RecognitionTask::TranslateToEnglish)?)
            .await,
        Err(Error::Capability { .. })
    ));
    let api = api.with_features([
        MediaFeature::TranscriptTimestamps,
        MediaFeature::EnglishTranslation,
    ]);
    let t = api.transcribe(request(word_request())?).await?;
    assert_eq!(t.language.as_deref(), Some("french"));
    assert_eq!(t.words.expect("words")[0].end.as_millis(), 750);
    assert_eq!(t.segments.expect("segments")[0].end.as_millis(), 1250);
    assert_eq!(
        api.transcribe(request(RecognitionTask::TranslateToEnglish)?)
            .await?
            .text,
        "hello"
    );
    assert!(matches!(
        api.transcribe(request(word_request())?).await,
        Err(Error::Codec(_))
    ));
    let r = server.recorded.lock().expect("recorder");
    assert_eq!(r.len(), 3);
    assert!(r[0].body_text().contains("verbose_json"));
    assert_eq!(
        r[0].body_text()
            .matches("name=\"timestamp_granularities[]\"")
            .count(),
        2
    );
    assert_eq!(r[1].path(), "/audio/translations");
    assert!(!r[1].body_text().contains("timestamp_granularities"));
    Ok(())
}
#[tokio::test]
async fn incompatible_image_controls_fail_locally_and_supported_controls_reach_the_wire()
-> Result<()> {
    use norte_core::image_inference::{
        ImageBackground, ImageRendering, RasterEncoding, RenderQuality,
    };
    use norte_openai::media_inference::MediaFeature;
    let server = Server::start(vec![Answer::json(
        r#"{"data":[{"b64_json":"UklGRgAAAABXRUJQ"}]}"#,
    )]);
    let (api, model) = setup(&server)?;
    let request = |encoding| {
        let mut p = prompt(model.clone());
        p.rendering = ImageRendering {
            encoding,
            quality: Some(RenderQuality::High),
            seed: None,
            background: Some(ImageBackground::Transparent),
        };
        p
    };
    assert!(matches!(
        api.generate_image(request(RasterEncoding::Webp)).await,
        Err(Error::Capability { .. })
    ));
    let api = api.with_features([
        MediaFeature::AlternativeImageFormats,
        MediaFeature::ImageQuality,
        MediaFeature::ImageBackground,
    ]);
    assert!(matches!(
        api.generate_image(request(RasterEncoding::Jpeg)).await,
        Err(Error::InvalidInput(_))
    ));
    let result = api.generate_image(request(RasterEncoding::Webp)).await?;
    assert_eq!(result.images[0].media.mime.as_str(), "image/webp");
    let r = server.recorded.lock().expect("recorder");
    assert_eq!(r.len(), 1);
    let body: serde_json::Value = serde_json::from_slice(&r[0].body)?;
    assert_eq!(body["quality"], "high");
    assert_eq!(body["background"], "transparent");
    assert_eq!(body["output_format"], "webp");
    Ok(())
}
#[tokio::test]
async fn speech_stream_has_an_owned_body_and_an_aggregate_limit() -> Result<()> {
    use norte_core::speech::SpeechStream;
    use std::num::NonZeroUsize;
    let server = Server::start(vec![
        Answer::bytes(b"abcdef").split_at(2),
        Answer::bytes(b"abcdef"),
        Answer {
            status: "206 Partial Content",
            ..Answer::bytes(b"abc")
        },
    ]);
    let (api, model) = setup(&server)?;
    let download = api
        .stream_speech(
            speech(model.clone()),
            NonZeroUsize::new(6).expect("nonzero"),
        )
        .await?;
    assert_eq!(download.content_length, Some(6));
    assert_eq!(download.collect_with_limit(6).await?, b"abcdef");
    assert!(matches!(
        api.stream_speech(
            speech(model.clone()),
            NonZeroUsize::new(5).expect("nonzero")
        )
        .await,
        Err(Error::LimitExceeded { .. })
    ));
    assert!(matches!(
        api.stream_speech(speech(model), NonZeroUsize::new(6).expect("nonzero"))
            .await,
        Err(Error::Codec(_))
    ));
    Ok(())
}
