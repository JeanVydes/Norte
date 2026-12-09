//! Loopback protocol fixtures for native Images and Audio; no provider calls.
use norte_core::image_inference::{ImageEdit, ImageEditor, ImageGenerator, ImagePrompt};
use norte_core::speech::{
    SpeechEncoding, SpeechRecognizer, SpeechRequest, SpeechSynthesizer, TranscriptionRequest,
};
use norte_core::{Error, MediaKind, MediaPart, MediaSource, MimeType, ModelRef, Result};
use norte_http::HttpClient;
use norte_openai::{
    media_inference::OpenAiMediaInference,
    presets::{openai_audio_preset, openai_images_preset},
};
use norte_testing::files_server::{Answer, Server};
use std::{num::NonZeroU32, sync::Arc};

fn media_profile() -> Result<norte_http::VendorProfile> {
    let mut images = openai_images_preset()?.profile(norte_http::AuthScheme::bearer("fixture"))?;
    images.endpoints.extend(
        openai_audio_preset()?
            .routes()
            .iter()
            .map(|r| (r.endpoint, r.path.to_owned())),
    );
    Ok(images)
}
fn setup(server: &Server) -> Result<(OpenAiMediaInference, ModelRef)> {
    let mut profile = media_profile()?;
    profile.base_url = server
        .base
        .parse()
        .map_err(|_| Error::InvalidInput("invalid fixture origin".into()))?;
    let model = ModelRef::new(profile.provider.clone(), "fixture-model".parse()?);
    Ok((
        OpenAiMediaInference::new(
            model.clone(),
            profile,
            Arc::new(HttpClient::new()?),
            Some("team".into()),
        )?,
        model,
    ))
}
fn prompt(model: ModelRef) -> ImagePrompt {
    ImagePrompt {
        model,
        prompt: "a blue square".into(),
        count: NonZeroU32::MIN,
        rendering: norte_core::image_inference::ImageRendering::default(),
        size: None,
    }
}
fn image() -> Result<MediaPart> {
    Ok(MediaPart::new(
        MediaKind::Image,
        MediaSource::Inline(b"fixture".to_vec()),
        MimeType::new("image/png")?,
    ))
}
fn speech(model: ModelRef) -> SpeechRequest {
    SpeechRequest {
        model,
        text: "hello".into(),
        voice: "fixture".into(),
        format: SpeechEncoding::Wav,
        instructions: None,
    }
}

#[tokio::test]
async fn image_routes_encode_generation_and_masked_reference_edit_differently() -> Result<()> {
    let raw = r#"{"data":[{"b64_json":"iVBORw0KGgo=","revised_prompt":"revised"}],"usage":{"input_tokens":0,"total_tokens":3}}"#;
    let server = Server::start(vec![
        Answer::json(raw),
        Answer::json(raw),
        Answer::json(r#"{"data":[]}"#),
    ]);
    let (adapter, model) = setup(&server)?;
    let got = adapter.generate_image(prompt(model.clone())).await?;
    assert_eq!(got.usage.expect("reported").input_tokens, Some(0));
    assert_eq!(got.images[0].revised_prompt.as_deref(), Some("revised"));
    let edited = adapter
        .edit_image(ImageEdit {
            instructions: prompt(model.clone()),
            image: image()?,
            references: vec![image()?],
            mask: Some(norte_core::image_inference::ImageMask {
                media: image()?,
                mode: norte_core::image_inference::MaskMode::Transparent,
            }),
        })
        .await?;
    assert_eq!(
        edited.images[0].media.source,
        MediaSource::Inline(b"\x89PNG\r\n\x1a\n".to_vec())
    );
    assert!(matches!(
        adapter.generate_image(prompt(model)).await,
        Err(Error::Codec(_))
    ));
    let recorded = server.recorded.lock().expect("recorded");
    assert_eq!(recorded[0].path(), "/images/generations");
    let body: serde_json::Value = serde_json::from_slice(&recorded[0].body)?;
    assert_eq!(body["output_format"], "png");
    assert_eq!(recorded[1].path(), "/images/edits");
    let fields = recorded[1].body_text();
    assert_eq!(fields.matches("name=\"image[]\"").count(), 2);
    assert!(fields.contains("name=\"mask\""));
    Ok(())
}

#[tokio::test]
async fn audio_sends_native_fields_and_never_interprets_errors_as_sound() -> Result<()> {
    let server = Server::start(vec![
        Answer::json(r#"{"text":"hola","usage":{"type":"duration","seconds":1}}"#),
        Answer::bytes(b"RIFFfixture"),
        Answer::status("403 Forbidden"),
        Answer::json("{}"),
    ]);
    let (adapter, model) = setup(&server)?;
    let input = |source| -> Result<_> {
        Ok(TranscriptionRequest {
            model: model.clone(),
            audio: MediaPart::new(MediaKind::Audio, source, MimeType::new("audio/wav")?),
            task: norte_core::speech::RecognitionTask::Transcribe {
                language: Some("es".into()),
                timing: norte_core::speech::TranscriptTiming::None,
            },
            prompt: None,
        })
    };
    assert!(matches!(
        adapter
            .transcribe(input(MediaSource::Url(
                "https://invalid.test/audio".into()
            ))?)
            .await,
        Err(Error::Capability { .. })
    ));
    let result = adapter
        .transcribe(input(MediaSource::Inline(vec![1; 12]))?)
        .await?;
    assert_eq!(result.text, "hola");
    assert_eq!(result.usage.expect("duration usage").vendor["seconds"], 1);
    assert_eq!(
        adapter.synthesize(speech(model.clone())).await?.source,
        MediaSource::Inline(b"RIFFfixture".to_vec())
    );
    assert!(adapter.synthesize(speech(model.clone())).await.is_err());
    assert!(matches!(
        adapter.synthesize(speech(model)).await,
        Err(Error::Codec(_))
    ));
    let recorded = server.recorded.lock().expect("recorder");
    assert_eq!(recorded.len(), 4);
    assert_eq!(recorded[0].path(), "/audio/transcriptions");
    assert!(recorded[0].body_text().contains("name=\"language\""));
    assert_eq!(recorded[1].path(), "/audio/speech");
    let body: serde_json::Value = serde_json::from_slice(&recorded[1].body)?;
    assert_eq!(body["response_format"], "wav");
    Ok(())
}

#[tokio::test]
async fn json_edit_preserves_file_scope_and_passes_provider_urls_without_downloading() -> Result<()>
{
    use norte_core::{MediaFile, ProviderFileRef};
    let server = Server::start(vec![Answer::json(
        r#"{"data":[{"b64_json":"iVBORw0KGgo="}]}"#,
    )]);
    let (api, model) = setup(&server)?;
    let request = |scope| -> Result<ImageEdit> {
        let reference = ProviderFileRef::new(model.provider.clone(), "file-1").with_scope(scope);
        Ok(ImageEdit {
            instructions: prompt(model.clone()),
            image: MediaPart::new(
                MediaKind::Image,
                MediaSource::ProviderFile(MediaFile {
                    reference,
                    expires_at: None,
                    blob: None,
                }),
                MimeType::new("image/png")?,
            ),
            references: vec![MediaPart::new(
                MediaKind::Image,
                MediaSource::Url("https://example.invalid/source.png".into()),
                MimeType::new("image/png")?,
            )],
            mask: None,
        })
    };
    assert!(matches!(
        api.edit_image(request("other")?).await,
        Err(Error::ProviderFileUnavailable { .. })
    ));
    api.edit_image(request("team")?).await?;
    let r = server.recorded.lock().expect("recorder");
    assert_eq!(r.len(), 1);
    let body: serde_json::Value = serde_json::from_slice(&r[0].body)?;
    assert_eq!(body["images"][0]["file_id"], "file-1");
    assert_eq!(
        body["images"][1]["image_url"],
        "https://example.invalid/source.png"
    );
    Ok(())
}

#[tokio::test]
async fn abandoning_audio_drops_the_pending_response_body_without_background_readers() -> Result<()>
{
    use futures_util::{StreamExt, stream};
    use norte_http::{
        HttpRequest, HttpTransport,
        port::{HttpHead, HttpResponse, TransportFuture},
    };
    use std::sync::atomic::{AtomicBool, Ordering};
    struct DropSignal(Arc<AtomicBool>);
    impl Drop for DropSignal {
        fn drop(&mut self) {
            self.0.store(true, Ordering::SeqCst);
        }
    }
    struct PendingAudio(Arc<AtomicBool>);
    impl HttpTransport for PendingAudio {
        fn send(&self, _: HttpRequest) -> TransportFuture<'_> {
            let signal = DropSignal(self.0.clone());
            Box::pin(async move {
                let body = stream::pending::<Result<bytes::Bytes>>().map(move |bytes| {
                    let _retain = &signal;
                    bytes
                });
                Ok(HttpResponse {
                    head: HttpHead {
                        status: 200,
                        ..HttpHead::default()
                    },
                    body: Box::pin(body),
                })
            })
        }
    }
    let dropped = Arc::new(AtomicBool::new(false));
    let profile = media_profile()?;
    let model = ModelRef::new(profile.provider.clone(), "fixture".parse()?);
    let api = OpenAiMediaInference::new(
        model.clone(),
        profile,
        Arc::new(PendingAudio(dropped.clone())),
        None,
    )?;
    let mut oversized = prompt(model.clone());
    oversized.count = NonZeroU32::new(11).expect("nonzero");
    assert!(matches!(
        api.generate_image(oversized).await,
        Err(Error::LimitExceeded { .. })
    ));
    let mut call = api.synthesize(speech(model));
    assert!(futures_util::poll!(call.as_mut()).is_pending());
    assert!(!dropped.load(Ordering::SeqCst));
    drop(call);
    assert!(dropped.load(Ordering::SeqCst));
    Ok(())
}

#[path = "media_inference/controls.rs"]
mod controls;
