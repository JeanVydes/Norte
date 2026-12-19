//! Public surface metadata stays independent of model selection and profile overrides.
use norte_core::{
    GenerationCapabilities, Model, ModelRef, Result, operation::InferenceOperation as Op,
};
use norte_http::{
    AuthScheme, Endpoint, Quirk, ServiceBinding, VendorProfile,
    vendor::{PresetRoute, WirePreset},
};
use norte_openai::{OpenAiChat, WIRE_CHAT, WIRE_RESPONSES, presets};

#[test]
fn two_surfaces_offer_generation_without_confusing_routes_with_model_capabilities() -> Result<()> {
    let surfaces = presets::all()?;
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
    let profile = VendorProfile::builder()
        .preset(responses.clone())
        .allow_unlisted_auth()
        .auth(AuthScheme::None)
        .build()?;
    let model = ModelRef::new("openai".parse()?, "host-supplied".parse()?);
    assert_eq!(
        profile.endpoint_for(&model, Endpoint::CountTokens)?,
        "responses/input_tokens"
    );
    assert!(profile.endpoint_for(&model, Endpoint::BatchJobs).is_err());
    assert_eq!(
        presets::responses()?.endpoints(),
        profile.endpoints().clone()
    );
    assert_eq!(
        responses.authentication(),
        &[norte_http::AuthRequirement::Bearer]
    );
    let batch = VendorProfile::builder()
        .preset(presets::batch()?)
        .auth(AuthScheme::bearer("fixture"))
        .build()?;
    assert_eq!(batch.collection_route(Endpoint::BatchJobs)?, "batches");
    let files = VendorProfile::builder()
        .preset(presets::files()?)
        .auth(AuthScheme::bearer("fixture"))
        .build()?;
    assert_eq!(files.collection_route(Endpoint::Files)?, "files");
    assert_eq!(files.collection_route(Endpoint::Uploads)?, "uploads");
    let router = presets::openrouter_chat()?;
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
    let model = ModelRef::new("fixture-host".parse()?, "user-choice".parse()?);
    let profile = VendorProfile::builder()
        .preset(custom.clone())
        .auth(AuthScheme::None)
        .build()?;
    assert!(custom.quirks().contains(&Quirk::NoStreamUsage));
    assert_eq!(
        profile.endpoint_for(&model, Endpoint::Inference)?,
        "gateway/chat"
    );
    let profile = profile
        .into_builder()
        .endpoint(Endpoint::Inference, "other/chat")
        .build()?;
    assert_eq!(
        profile.endpoint_for(&model, Endpoint::Inference)?,
        "other/chat"
    );
    assert_eq!(custom.routes()[0].path, "gateway/chat");
    let adapter = OpenAiChat::new(
        ServiceBinding::builder(profile)
            .build()?
            .bind_reference(model.clone())?,
        GenerationCapabilities::default(),
    )?;
    assert_eq!(adapter.reference(), &model);
    Ok(())
}
