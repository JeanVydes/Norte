//! Public request helpers preserve typed native controls and reject invalid ranges.

use norte::{
    Error, MediaKind, MediaPart, MediaSource, MimeType, ModelRef, Result,
    audio_inference::{MusicRequest, SoundEnding, SoundRequest, VocalMode},
    decision::{ChoiceValue, DecisionRequest, Evidence, Level, Question},
    embedding::EmbeddingRequest,
    image_inference::{ImagePrompt, ImageRendering},
    realtime::RealtimeCommand,
    rerank::{RankDocument, RankInput, RankLimits, RerankRequest},
    speech::{RecognitionTask, SpeechEncoding, SpeechRequest, TranscriptionRequest},
    video::{VideoCondition, VideoRequest},
};
use std::{num::NonZeroU32, time::Duration};

#[test]
fn public_requests_have_named_construction_and_validated_bounds() -> Result<()> {
    let model = ModelRef::new("example".parse()?, "model".parse()?);

    let embeddings =
        EmbeddingRequest::text(model.clone(), ["ownership", "borrowing"]).with_dimensions(256);
    assert_eq!(embeddings.inputs.len(), 2);
    assert_eq!(embeddings.inputs[0][0].as_text(), Some("ownership"));
    let multimodal = EmbeddingRequest::new(model.clone(), vec![vec![norte::Part::text("caption")]]);
    assert_eq!(multimodal.inputs.len(), 1);

    let ranked = RerankRequest::text("memory safety", ["ownership", "lifetimes"]).with_top_k(2)?;
    assert_eq!(ranked.documents.len(), 2);
    assert!(matches!(ranked.query, RankInput::Text(_)));
    assert!(matches!(
        RerankRequest::text("query", ["candidate"]).with_top_k(0),
        Err(Error::InvalidInput(_))
    ));
    let limits = RankLimits::builder()
        .documents(8)
        .input_bytes(32_768)
        .build()?;
    assert_eq!(limits.documents.get(), 8);
    assert!(matches!(
        RankLimits::builder().documents(0).input_bytes(1).build(),
        Err(Error::InvalidInput(_))
    ));
    let labelled = RerankRequest::new(
        RankInput::Text("query".into()),
        vec![RankDocument::new(RankInput::JsonDocument("{\"a\":1}".into())).with_id("candidate-1")],
    );
    assert_eq!(labelled.documents[0].id.as_deref(), Some("candidate-1"));

    let audio = MediaPart::new(
        MediaKind::Audio,
        MediaSource::Inline(vec![1, 2]),
        MimeType::new("audio/wav")?,
    );
    let decision = DecisionRequest::new(Evidence::structured("{\"ready\":true}"))
        .with_media([audio.clone()])
        .with_question("ready", Question::predicate("Is it ready?"))?;
    assert_eq!(decision.questions().len(), 1);
    assert_eq!(decision.media().len(), 1);
    let duplicate = DecisionRequest::new(Evidence::text("evidence"))
        .with_question("same", Question::predicate("first"))?
        .with_question("same", Question::predicate("second"));
    assert!(matches!(duplicate, Err(Error::InvalidInput(_))));
    let choice = Question::choice(
        "Select the color",
        [ChoiceValue::text("blue"), ChoiceValue::text("red")],
    );
    let score = Question::score(
        "Rate the result",
        [
            Level::new("low"),
            Level::new("high").with_description("strong result"),
        ],
    );
    assert_eq!(choice.instructions, "Select the color");
    assert_eq!(score.instructions, "Rate the result");

    let image = ImagePrompt::new(model.clone(), "a mountain")
        .with_size(1024, 1024)?
        .with_count(2)?
        .with_rendering(ImageRendering::default());
    assert_eq!(image.size.map(|size| size.width.get()), Some(1024));
    assert_eq!(image.count.get(), 2);
    assert!(matches!(
        ImagePrompt::new(model.clone(), "invalid size").with_size(0, 512),
        Err(Error::InvalidInput(_))
    ));

    let transcription = TranscriptionRequest::new(model.clone(), audio)
        .with_task(RecognitionTask::transcribe())
        .with_prompt("Product names");
    assert!(transcription.prompt.is_some());
    let speech = SpeechRequest::new(model.clone(), "Hello", "host-voice", SpeechEncoding::Wav)
        .with_instructions("Calm and clear");
    assert_eq!(speech.voice, "host-voice");
    assert!(speech.instructions.is_some());
    let sound = SoundRequest::new(model.clone(), "bell")
        .with_duration(Duration::from_secs(2))
        .with_ending(SoundEnding::Loop);
    assert_eq!(sound.duration, Some(Duration::from_secs(2)));
    let music = MusicRequest::new(model.clone(), "strings")
        .with_duration(Duration::from_secs(30))
        .with_vocals(VocalMode::Instrumental);
    assert_eq!(music.duration, Some(Duration::from_secs(30)));
    let video = VideoRequest::new(model, "a tree", VideoCondition::Text, "gs://bucket/out/");
    assert!(video.rendering.count.is_none());

    let command = RealtimeCommand::Audio {
        pcm: vec![0, 0],
        rate: NonZeroU32::MIN,
    };
    assert!(matches!(command, RealtimeCommand::Audio { rate, .. } if rate.get() == 1));
    Ok(())
}
