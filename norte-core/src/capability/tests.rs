use std::str::FromStr;

use super::*;

fn model() -> ModelRef {
    ModelRef::from_str("openai/gpt-5").expect("model")
}

#[test]
fn reasoning_errors_name_the_model_and_feature() {
    let capabilities = Capabilities::default();
    let error = capabilities
        .check_reasoning(&model(), ReasoningRequest::Effort(ReasoningEffort::High))
        .expect_err("unsupported");
    match error {
        Error::Capability {
            model: named,
            feature,
        } => {
            assert_eq!(named, model());
            assert!(feature.contains("reasoning"));
        }
        other => panic!("unexpected error: {other:?}"),
    }
}

#[test]
fn the_top_efforts_use_their_provider_names() {
    assert_eq!(
        serde_json::to_string(&ReasoningEffort::XHigh).expect("xhigh"),
        "\"xhigh\""
    );
    assert_eq!(
        serde_json::to_string(&ReasoningEffort::Max).expect("max"),
        "\"max\""
    );
}

#[test]
fn media_needs_the_input_modality() {
    use crate::domain::media::{MediaPart, MediaSource};
    let part = Part::Media(MediaPart::new(
        MediaKind::Image,
        MediaSource::Url("https://example.com/a.png".to_owned()),
        MimeType::new("image/png").expect("mime"),
    ));
    assert!(
        Capabilities::default()
            .check_parts(&model(), &[part])
            .is_err()
    );
}

#[test]
fn configured_limits_are_enforced_and_optional() {
    use crate::domain::media::{MediaPart, MediaSource};
    let mut capabilities = Capabilities::default();
    let mut limits = ModalityLimits::default();
    limits
        .mime_types
        .insert(MimeType::new("image/png").expect("mime"));
    limits.max_count = Some(1);
    capabilities.modalities.allow_input(Modality::Image, limits);

    let png = || {
        Part::Media(MediaPart::new(
            MediaKind::Image,
            MediaSource::Inline(vec![0u8; 4]),
            MimeType::new("image/png").expect("mime"),
        ))
    };
    assert!(capabilities.check_parts(&model(), &[png()]).is_ok());
    assert!(capabilities.check_parts(&model(), &[png(), png()]).is_err());

    let webp = Part::Media(MediaPart::new(
        MediaKind::Image,
        MediaSource::Inline(vec![0u8; 4]),
        MimeType::new("image/webp").expect("mime"),
    ));
    assert!(capabilities.check_parts(&model(), &[webp]).is_err());
}

#[test]
fn the_builder_composes_a_descriptor_without_strings() {
    let capabilities = Capabilities::builder()
        .input(Modality::Text)
        .input(Modality::Image)
        .output(Modality::Text)
        .tool_kind(ToolKind::Function)
        .feature(Feature::ParallelToolCalls)
        .streaming(StreamingGranularity::Delta)
        .reasoning(Reasoning {
            supported: true,
            supports_budget: true,
            ..Reasoning::default()
        })
        .max_context(200_000)
        .max_output(32_000)
        .build();

    assert!(capabilities.modalities.supports_input(Modality::Text));
    assert!(capabilities.modalities.supports_input(Modality::Image));
    assert!(capabilities.modalities.supports_output(Modality::Text));
    assert!(!capabilities.modalities.supports_output(Modality::Image));
    assert!(capabilities.supports(ToolKind::Function));
    assert!(capabilities.supports_feature(Feature::ParallelToolCalls));
    assert_eq!(capabilities.streaming, Some(StreamingGranularity::Delta));
    assert!(capabilities.reasoning.supported);
    assert_eq!(capabilities.max_context, Some(200_000));
    assert_eq!(capabilities.max_output, Some(32_000));
}
