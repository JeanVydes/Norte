use std::str::FromStr;

use norte_types::GenerationSupport;

use super::*;
use crate::{
    domain::{
        media::{MediaKind, MimeType},
        part::Part,
    },
    error::Error,
    id::ModelRef,
};

fn model() -> ModelRef {
    ModelRef::from_str("openai/gpt-5").expect("model")
}

#[test]
fn reasoning_errors_name_the_model_and_feature() {
    let capabilities = GenerationCapabilities::default();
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
        GenerationCapabilities::default()
            .check_parts(&model(), &[part])
            .is_err()
    );
}

#[test]
fn modality_limit_builder_and_deserializer_reject_zero() {
    assert!(ModalityLimits::builder().max_bytes(0).build().is_err());
    assert!(ModalityLimits::builder().max_count(0).build().is_err());
    assert!(serde_json::from_value::<ModalityLimits>(serde_json::json!({"max_bytes": 0})).is_err());
    assert!(serde_json::from_value::<ModalityLimits>(serde_json::json!({"max_count": 0})).is_err());
}

#[test]
fn configured_limits_are_enforced_and_optional() {
    use crate::domain::media::{MediaPart, MediaSource};
    let limits = ModalityLimits::builder()
        .mime_type(MimeType::new("image/png").expect("mime"))
        .max_count(1)
        .build()
        .expect("valid image limits");
    let capabilities = GenerationCapabilities::builder()
        .input_limits(Modality::Image, limits)
        .build()
        .expect("valid capabilities");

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
    let capabilities = GenerationCapabilities::builder()
        .input(Modality::Text)
        .input(Modality::Image)
        .output(Modality::Text)
        .tool_kind(ToolKind::Function)
        .feature(Feature::ParallelToolCalls)
        .streaming(StreamingGranularity::Delta)
        .reasoning(
            Reasoning::builder()
                .supported(true)
                .supports_budget(true)
                .build()
                .expect("valid reasoning support"),
        )
        .max_context(200_000)
        .max_output(32_000)
        .build()
        .expect("valid generation capabilities");

    assert!(capabilities.modalities().supports_input(Modality::Text));
    assert!(capabilities.modalities().supports_input(Modality::Image));
    assert!(capabilities.modalities().supports_output(Modality::Text));
    assert!(!capabilities.modalities().supports_output(Modality::Image));
    assert!(capabilities.supports(ToolKind::Function));
    assert!(capabilities.supports_feature(Feature::ParallelToolCalls));
    assert_eq!(capabilities.streaming(), Some(StreamingGranularity::Delta));
    assert!(capabilities.reasoning().supported());
    assert_eq!(capabilities.max_context(), Some(200_000));
    assert_eq!(capabilities.max_output(), Some(32_000));
}

#[test]
fn invalid_generation_limits_are_rejected_by_builder_and_deserialization() {
    for build in [
        GenerationCapabilities::builder().max_context(0).build(),
        GenerationCapabilities::builder().max_output(0).build(),
    ] {
        assert!(matches!(build, Err(Error::InvalidInput(_))));
    }

    for value in [
        serde_json::json!({"max_context": 0}),
        serde_json::json!({"max_output": 0}),
        serde_json::json!({
            "reasoning": {"supported": false, "efforts": ["high"]}
        }),
    ] {
        assert!(serde_json::from_value::<GenerationCapabilities>(value).is_err());
    }
}

#[test]
fn reasoning_deserialization_and_builder_reject_contradictory_support() {
    for value in [
        serde_json::json!({"supported": false, "can_disable": true}),
        serde_json::json!({"supported": true, "max_budget": 0}),
        serde_json::json!({"supported": true, "max_budget": 100}),
    ] {
        assert!(serde_json::from_value::<Reasoning>(value).is_err());
    }
    assert!(Reasoning::builder().max_budget(100).build().is_err());
    assert!(
        Reasoning::builder()
            .supported(true)
            .max_budget(100)
            .supports_budget(true)
            .build()
            .is_ok()
    );
}

#[test]
fn unknown_generation_support_is_not_treated_as_confirmed() {
    let model = model();
    let params = crate::GenerationParams {
        temperature: Some(0.25),
        ..crate::GenerationParams::default()
    };
    assert!(matches!(
        GenerationCapabilities::default().check_generation(&model, &params),
        Err(Error::Capability { feature, .. }) if feature.contains("unknown support")
    ));

    let supported = GenerationCapabilities::builder()
        .generation(
            GenerationSupport::builder()
                .supported(crate::SupportedParam::Temperature)
                .build(),
        )
        .build()
        .expect("valid capabilities");
    assert!(supported.check_generation(&model, &params).is_ok());
}

#[test]
fn modality_composition_intersects_mime_and_uses_stricter_numeric_limits() {
    let png = MimeType::new("image/png").expect("mime");
    let both = MimeType::new("image/jpeg").expect("mime");
    let first = ModalityCapabilities::builder()
        .input_limits(
            Modality::Image,
            ModalityLimits::builder()
                .mime_types([png.clone(), both.clone()])
                .max_bytes(4096)
                .max_count(4)
                .build()
                .expect("valid limits"),
        )
        .build();
    let second = ModalityCapabilities::builder()
        .input_limits(
            Modality::Image,
            ModalityLimits::builder()
                .mime_type(both.clone())
                .max_bytes(1024)
                .max_count(2)
                .build()
                .expect("valid limits"),
        )
        .build();

    let merged = ModalityCapabilities::builder()
        .extend(&first)
        .expect("first declaration")
        .extend(&second)
        .expect("compatible declarations")
        .build();
    let limits = merged.limits(Modality::Image).expect("image limits");
    assert_eq!(limits.mime_types(), &[both].into_iter().collect());
    assert_eq!(limits.max_bytes(), Some(1024));
    assert_eq!(limits.max_count(), Some(2));
    assert!(!limits.accepts_mime(&png));
}

#[test]
fn modality_composition_rejects_disjoint_mime_limits() {
    let png = ModalityCapabilities::builder()
        .input_limits(
            Modality::Image,
            ModalityLimits::builder()
                .mime_type(MimeType::new("image/png").expect("mime"))
                .build()
                .expect("valid limits"),
        )
        .build();
    let jpeg = ModalityCapabilities::builder()
        .input_limits(
            Modality::Image,
            ModalityLimits::builder()
                .mime_type(MimeType::new("image/jpeg").expect("mime"))
                .build()
                .expect("valid limits"),
        )
        .build();
    assert!(matches!(
        ModalityCapabilities::builder().extend(&png).unwrap().extend(&jpeg),
        Err(Error::InvalidInput(message)) if message.contains("conflicting MIME limits")
    ));
}

#[test]
fn cache_mechanisms_compose_and_round_trip() {
    let capabilities = GenerationCapabilities::builder()
        .cache_mechanisms([CacheMechanism::Automatic, CacheMechanism::Explicit])
        .build()
        .expect("valid capabilities");
    assert_eq!(
        capabilities.cache_mechanisms(),
        &[CacheMechanism::Automatic, CacheMechanism::Explicit]
            .into_iter()
            .collect()
    );
    let encoded = serde_json::to_value(&capabilities).expect("serialized descriptor");
    let decoded: GenerationCapabilities = serde_json::from_value(encoded).expect("descriptor");
    assert_eq!(decoded.cache_mechanisms(), capabilities.cache_mechanisms());
}

#[test]
fn output_minimum_is_validated_and_enforced_per_request() {
    let capabilities = GenerationCapabilities::builder()
        .min_output(128)
        .max_output(1024)
        .build()
        .expect("valid limits");
    let mut request = crate::ModelRequest::new(model(), vec![crate::Message::user("hi")]);
    request.params.max_output_tokens = Some(64);
    let error = capabilities
        .validate_request(&request)
        .expect_err("below minimum");
    assert!(matches!(error, Error::Capability { .. }), "{error:?}");
    request.params.max_output_tokens = Some(128);
    capabilities.validate_request(&request).expect("at minimum");
    request.params.max_output_tokens = None;
    capabilities.validate_request(&request).expect("omitted");
    assert!(
        GenerationCapabilities::builder()
            .min_output(2048)
            .max_output(1024)
            .build()
            .is_err()
    );
    assert!(
        GenerationCapabilities::builder()
            .min_output(0)
            .build()
            .is_err()
    );
}

#[test]
fn reasoning_default_effort_requires_support_and_membership() {
    assert!(
        Reasoning::builder()
            .default_effort(ReasoningEffort::High)
            .build()
            .is_err()
    );
    assert!(
        Reasoning::builder()
            .supported(true)
            .efforts([ReasoningEffort::Low])
            .default_effort(ReasoningEffort::High)
            .build()
            .is_err()
    );
    let reasoning = Reasoning::builder()
        .supported(true)
        .efforts([ReasoningEffort::Low, ReasoningEffort::High])
        .default_effort(ReasoningEffort::High)
        .build()
        .expect("valid default");
    assert_eq!(reasoning.default_effort(), Some(ReasoningEffort::High));
}
