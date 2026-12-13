use super::*;

#[test]
fn profile_builder_rejects_distinct_payloads_for_one_quirk_variant() {
    let result = VendorProfile::builder()
        .provider("bedrock")
        .wire("bedrock.converse")
        .base_url("https://bedrock-runtime.us-east-1.amazonaws.com")
        .quirk(Quirk::MaxTokensField(crate::MaxTokensField::MaxTokens))
        .quirk(Quirk::MaxTokensField(
            crate::MaxTokensField::MaxCompletionTokens,
        ))
        .build();
    assert!(matches!(result, Err(Error::InvalidInput(_))));

    let host_result = VendorProfile::builder()
        .provider("bedrock")
        .wire("bedrock.converse")
        .base_url("https://bedrock-runtime.us-east-1.amazonaws.com")
        .quirk(Quirk::host("proxy-a"))
        .quirk(Quirk::host("proxy-b"))
        .build();
    assert!(matches!(host_result, Err(Error::InvalidInput(_))));
}

#[test]
fn preset_rejects_distinct_payloads_for_one_quirk_variant() -> Result<()> {
    let routes = [PresetRoute::new(
        Endpoint::Inference,
        "model/{model}/converse",
        None,
    )];
    let preset = WirePreset::new(
        ProviderId::new("bedrock")?,
        WireFamily::new("bedrock.converse")?,
        "https://bedrock-runtime.us-east-1.amazonaws.com",
        &routes,
    )?
    .with_quirk(Quirk::MaxTokensField(crate::MaxTokensField::MaxTokens))
    .with_quirk(Quirk::MaxTokensField(
        crate::MaxTokensField::MaxCompletionTokens,
    ));
    let result = VendorProfile::builder().preset(preset).build();
    assert!(matches!(result, Err(Error::InvalidInput(_))));

    let host_preset = WirePreset::new(
        ProviderId::new("bedrock")?,
        WireFamily::new("bedrock.converse")?,
        "https://bedrock-runtime.us-east-1.amazonaws.com",
        &routes,
    )?
    .with_quirk(Quirk::host("proxy-a"))
    .with_quirk(Quirk::host("proxy-b"));
    assert!(
        VendorProfile::builder()
            .preset(host_preset)
            .build()
            .is_err()
    );
    Ok(())
}
