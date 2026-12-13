use super::*;

#[test]
fn route_validation_rejects_bad_escapes_encoded_separators_and_traversal() {
    for route in [
        "files/%",
        "files/%GG",
        "files/a%2Fb",
        "files/a%5cb",
        "files/%2e%2e/secrets",
        "files/%252e%252e/secrets",
    ] {
        assert!(
            crate::vendor::builder::validate_relative_route(Endpoint::Inference, route).is_err(),
            "accepted unsafe route {route:?}"
        );
    }
    assert!(
        crate::vendor::builder::validate_relative_route(
            Endpoint::Inference,
            "models/{model}:streamGenerateContent?alt=sse"
        )
        .is_ok()
    );
}

#[test]
fn model_route_is_encoded_once_in_the_final_request_url() -> Result<()> {
    let profile = VendorProfile::builder()
        .provider("bedrock")
        .wire("bedrock.converse")
        .base_url("https://bedrock-runtime.us-east-1.amazonaws.com/v1")
        .endpoint(Endpoint::Inference, "model/{model}/converse")
        .build()?;
    let model = ModelRef::new(
        ProviderId::new("bedrock")?,
        ModelId::new("arn:aws:bedrock:us-east-1:123:inference-profile/us.anthropic.claude")?,
    );
    let path = profile.endpoint_for(&model, Endpoint::Inference)?;
    let request = crate::HttpRequest::on(&profile, crate::HttpMethod::Post, &path)?;
    assert_eq!(
        request.url().as_str(),
        "https://bedrock-runtime.us-east-1.amazonaws.com/v1/model/arn%3Aaws%3Abedrock%3Aus-east-1%3A123%3Ainference-profile%2Fus.anthropic.claude/converse"
    );

    let gemini = VendorProfile::builder()
        .provider("google")
        .wire("google.gemini")
        .base_url("https://generativelanguage.googleapis.com/v1beta")
        .endpoint(
            Endpoint::Inference,
            "models/{model}:streamGenerateContent?alt=sse",
        )
        .build()?;
    let model = ModelRef::new(ProviderId::new("google")?, ModelId::new("gemini-1")?);
    let path = gemini.endpoint_for(&model, Endpoint::Inference)?;
    let request = crate::HttpRequest::on(&gemini, crate::HttpMethod::Post, &path)?;
    assert_eq!(
        request.url().as_str(),
        "https://generativelanguage.googleapis.com/v1beta/models/gemini-1:streamGenerateContent?alt=sse"
    );
    Ok(())
}

#[test]
fn model_path_traversal_is_rejected_before_resolution() -> Result<()> {
    let profile = VendorProfile::builder()
        .provider("google")
        .wire("google.gemini")
        .base_url("https://generativelanguage.googleapis.com/v1beta")
        .endpoint(Endpoint::Inference, "models/{model}:generateContent")
        .build()?;
    let model = ModelRef::new(ProviderId::new("google")?, ModelId::new("../secrets")?);
    assert!(matches!(
        profile.endpoint_for(&model, Endpoint::Inference),
        Err(Error::InvalidInput(_))
    ));
    Ok(())
}
