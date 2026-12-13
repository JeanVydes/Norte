//! Requests enforce declared capabilities and wire quirks before any I/O.

use norte_anthropic::{AnthropicMessages, WIRE_MESSAGES};
use norte_core::{
    Error, GenerationCapabilities, GenerationSupport, Message, ModelRef, ModelRequest,
    ParameterSupport, StructuredOutputMode, SupportedParam,
};
use norte_http::{GenerationWire, Quirk, ServiceBinding, VendorProfile};

fn adapter(
    capabilities: GenerationCapabilities,
) -> norte_core::Result<(AnthropicMessages, ModelRef)> {
    let model = ModelRef::new("example".parse()?, "model".parse()?);
    let profile = VendorProfile::builder()
        .provider(model.provider.clone())
        .wire(WIRE_MESSAGES)
        .base_url("https://example.invalid")
        .quirk(Quirk::NoPromptCacheBreakpoints)
        .build()?;
    let binding = ServiceBinding::builder(profile)
        .build()?
        .bind_reference(model.clone())?;
    Ok((AnthropicMessages::new(binding, capabilities)?, model))
}

#[test]
fn complete_declarations_reject_unsupported_parameters_before_encoding() {
    let generation = GenerationSupport::builder()
        .supported(SupportedParam::TopP)
        .complete(true)
        .build();
    assert_eq!(
        generation.support(SupportedParam::TopP),
        ParameterSupport::Supported
    );
    assert_eq!(
        generation.support(SupportedParam::Seed),
        ParameterSupport::Unsupported
    );
    let (adapter, model) = adapter(
        GenerationCapabilities::builder()
            .generation(generation)
            .build()
            .expect("valid generation capabilities"),
    )
    .expect("adapter");
    let mut request = ModelRequest::new(model, vec![Message::user("hello")]);
    request.params.temperature = Some(0.5);
    assert!(
        matches!(adapter.request_body(&request), Err(Error::Capability { feature, .. }) if feature.contains("Temperature"))
    );
}

#[test]
fn model_support_does_not_make_an_unmapped_wire_parameter_sendable() {
    let generation = GenerationSupport::builder()
        .supported(SupportedParam::Seed)
        .complete(true)
        .build();
    let (adapter, model) = adapter(
        GenerationCapabilities::builder()
            .generation(generation)
            .build()
            .expect("valid generation capabilities"),
    )
    .expect("adapter");
    let mut request = ModelRequest::new(model, vec![Message::user("hello")]);
    request.params.seed = Some(42);
    assert!(
        matches!(adapter.request_body(&request), Err(Error::Capability { feature, .. }) if feature.contains(WIRE_MESSAGES))
    );
}

#[test]
fn partial_declarations_preserve_unknown_support_and_quirks_omit_automatic_markers() {
    let caps = GenerationCapabilities::builder()
        .generation(
            GenerationSupport::builder()
                .supported(SupportedParam::Temperature)
                .build(),
        )
        .structured_output(StructuredOutputMode::JsonSchema)
        .build()
        .expect("valid generation capabilities");
    assert_eq!(
        caps.generation().support(SupportedParam::Temperature),
        ParameterSupport::Supported
    );
    assert_eq!(
        caps.generation().support(SupportedParam::Seed),
        ParameterSupport::Unknown
    );
    let (adapter, model) = adapter(caps).expect("adapter");
    let mut request = ModelRequest::new(
        model,
        vec![Message::system("rules"), Message::user("hello")],
    );
    request.cache_boundaries = vec![1];
    request.params.temperature = Some(0.5);
    request.params.output_schema =
        Some(serde_json::json!({"type":"object","additionalProperties":false}));
    let body = adapter.request_body(&request).expect("body");
    assert!(body["system"][0].get("cache_control").is_none());
    assert_eq!(body["temperature"], 0.5);
    assert_eq!(body["output_config"]["format"]["type"], "json_schema");
    request.extensions.insert(
        format!("{WIRE_MESSAGES}:cache_control")
            .parse()
            .expect("key"),
        serde_json::json!({"type":"ephemeral"}),
    );
    assert!(
        matches!(adapter.request_body(&request), Err(Error::Capability { feature, .. }) if feature.contains("cache_control"))
    );
}
