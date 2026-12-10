//! Public surface metadata stays independent of model selection and profile overrides.
use norte_core::{Capabilities, Model, ModelRef, Result, operation::InferenceOperation as Op};
use norte_http::{
    AuthScheme, Endpoint, Quirk, WireAdapter,
    vendor::{PresetRoute, WirePreset},
};
use norte_openai::{
    OpenAiChat, WIRE_CHAT, WIRE_RESPONSES,
    presets::{openai_presets, openai_responses_profile, openrouter_preset},
};

#[test]
fn two_surfaces_offer_generation_without_confusing_routes_with_model_capabilities() -> Result<()> {
    let surfaces = openai_presets()?;
    let generation: Vec<_> = surfaces
        .iter()
        .filter(|s| {
            s.routes()
                .iter()
                .any(|r| r.operation == Some(Op::Generation))
        })
        .map(|s| s.wire().as_str())
        .collect();
    assert_eq!(generation, [WIRE_CHAT, WIRE_RESPONSES]);
    let responses = surfaces
        .iter()
        .find(|s| s.wire().as_str() == WIRE_RESPONSES)
        .expect("Responses");
    let profile = responses.profile(AuthScheme::None);
    let model: ModelRef = "openai/host-supplied".parse()?;
    assert_eq!(
        profile.endpoint_for(&model, Endpoint::CountTokens)?,
        "responses/input_tokens"
    );
    assert!(profile.endpoint_for(&model, Endpoint::BatchJobs).is_err());
    let named = openai_responses_profile("fixture")?;
    assert_eq!(named.endpoints, profile.endpoints);
    assert_eq!(
        responses.authentication(),
        &[norte_http::AuthRequirement::Bearer]
    );
    let batch = norte_openai::presets::openai_batch_preset()?.profile_with_key("fixture")?;
    assert_eq!(batch.collection_route(Endpoint::BatchJobs)?, "batches");
    let router = openrouter_preset()?;
    assert_eq!(router.wire().as_str(), WIRE_CHAT);
    assert!(
        !router
            .routes()
            .iter()
            .any(|r| r.operation == Some(Op::Batch) || r.operation == Some(Op::CountTokens))
    );
    Ok(())
}

#[test]
fn a_custom_deployment_reuses_chat_with_its_own_route_and_quirk() -> Result<()> {
    let routes = [PresetRoute::new(
        Endpoint::Inference,
        "gateway/chat",
        Some(Op::Generation),
    )];
    let custom = WirePreset::new(
        "fixture-host".parse()?,
        WIRE_CHAT.parse()?,
        "https://host.invalid/api",
        &routes,
    )?
    .with_quirk(Quirk::NoStreamUsage);
    let model: ModelRef = "fixture-host/user-choice".parse()?;
    let profile = custom.profile(AuthScheme::None);
    assert!(custom.quirks().contains(&Quirk::NoStreamUsage));
    assert_eq!(
        profile.endpoint_for(&model, Endpoint::Inference)?,
        "gateway/chat"
    );
    let profile = profile.with_endpoint(Endpoint::Inference, "other/chat");
    assert_eq!(
        profile.endpoint_for(&model, Endpoint::Inference)?,
        "other/chat"
    );
    assert_eq!(custom.routes()[0].path, "gateway/chat");
    let adapter = OpenAiChat::new(model.clone(), profile, Capabilities::default())?;
    assert_eq!(adapter.reference(), &model);
    Ok(())
}
