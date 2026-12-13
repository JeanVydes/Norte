//! Vendor profile URL and wire identity contracts.
use std::str::FromStr;

use super::*;
use norte_core::{ModelId, ModelRef};

fn profile(base: &str) -> VendorProfile {
    VendorProfile::builder()
        .provider(ProviderId::new("acme").expect("provider"))
        .wire(WireFamily::new("openai-chat").expect("wire"))
        .base_url(base)
        .build()
        .expect("profile")
}

#[test]
fn endpoint_keeps_the_base_path_without_a_trailing_slash() {
    let url = profile("https://api.example.com/v1")
        .endpoint("/responses")
        .expect("url");
    assert_eq!(url.as_str(), "https://api.example.com/v1/responses");
}

#[test]
fn endpoint_handles_a_trailing_slash() {
    let url = profile("https://api.example.com/v1/")
        .endpoint("responses")
        .expect("url");
    assert_eq!(url.as_str(), "https://api.example.com/v1/responses");
}

#[test]
fn wire_family_round_trips() {
    let model_wire = WireFamily::from_str("anthropic-messages").expect("wire");
    assert_eq!(model_wire.as_str(), "anthropic-messages");
}

#[test]
fn host_defined_preset_rejects_ambiguous_routes_and_credential_bearing_bases() -> Result<()> {
    let route = PresetRoute::new(Endpoint::Inference, "private/{model}", None);
    let invalid = PresetRoute::new(Endpoint::Inference, "https://elsewhere.invalid/", None);
    let vendor = ProviderId::new("custom")?;
    let wire = WireFamily::new("outside.workspace")?;
    let scoped = |base: &str, routes: &[PresetRoute<'_>]| {
        WirePreset::new(vendor.clone(), wire.clone(), base, routes).and_then(|preset| {
            VendorProfile::builder()
                .preset(preset)
                .auth(AuthScheme::None)
                .build()
        })
    };
    assert!(scoped("https://example.invalid/v1", &[route]).is_ok());
    assert!(scoped("https://example.invalid/v1", &[route, route]).is_err());
    assert!(scoped("https://example.invalid/v1", &[invalid]).is_err());
    assert!(scoped("https://user@example.invalid/v1", &[route]).is_err());
    assert!(scoped("https://example.invalid/v1?key=fixture", &[route]).is_err());
    Ok(())
}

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

#[test]
fn preset_rejects_invalid_authentication_requirements_at_materialization() -> Result<()> {
    let routes = [];
    let invalid_requirements = [
        crate::AuthRequirement::Query {
            name: String::new(),
        },
        crate::AuthRequirement::Query {
            name: "api\nkey".into(),
        },
        crate::AuthRequirement::AwsSigV4 {
            service: String::new(),
            region: "us-east-1".into(),
        },
        crate::AuthRequirement::AwsSigV4 {
            service: "bedrock".into(),
            region: String::new(),
        },
    ];

    for requirement in invalid_requirements {
        let preset = WirePreset::new(
            ProviderId::new("bedrock")?,
            WireFamily::new("bedrock.converse")?,
            "https://bedrock-runtime.us-east-1.amazonaws.com",
            &routes,
        )?
        .with_auth_requirement(requirement);
        assert!(
            VendorProfile::builder().preset(preset).build().is_err(),
            "materialized an invalid authentication requirement"
        );
    }
    Ok(())
}

#[test]
fn none_auth_rejects_conventional_credential_headers() {
    for name in [
        "Authorization",
        "Proxy-Authorization",
        "api-key",
        "x-api-key",
        "x-goog-api-key",
        "x-auth-token",
        "x-access-token",
        "x-amz-security-token",
    ] {
        let result = VendorProfile::builder()
            .provider("custom")
            .wire("custom.chat")
            .base_url("https://example.invalid/v1")
            .header(name, "fixture-credential")
            .auth(AuthScheme::None)
            .build();
        assert!(result.is_err(), "accepted credential header {name}");
    }
}

#[test]
fn auth_config_rejects_invalid_scopes_and_route_query_collisions() {
    for name in ["", "bad\tkey", "bad\u{0085}key"] {
        assert!(
            VendorProfile::builder()
                .provider("google")
                .wire("google.gemini")
                .base_url("https://generativelanguage.googleapis.com/v1beta")
                .auth(AuthScheme::query(name, "fixture-secret"))
                .build()
                .is_err(),
            "accepted invalid query auth name {name:?}"
        );
    }

    for config in [
        crate::AwsSigningConfig::new("us-east-1", ""),
        crate::AwsSigningConfig::new("", "bedrock"),
    ] {
        let auth = AuthScheme::AwsSigV4(crate::AwsSigV4::new(
            crate::AwsCredentials::new("access", "secret"),
            config,
        ));
        assert!(
            VendorProfile::builder()
                .provider("bedrock")
                .wire("bedrock.converse")
                .base_url("https://bedrock-runtime.us-east-1.amazonaws.com")
                .auth(auth)
                .build()
                .is_err()
        );
    }

    let query_auth = AuthScheme::query("key", "fixture-secret");
    let result = VendorProfile::builder()
        .provider("google")
        .wire("google.gemini")
        .base_url("https://generativelanguage.googleapis.com/v1beta")
        .endpoint(
            Endpoint::Inference,
            "models/{model}:generateContent?key=route-value",
        )
        .auth(query_auth)
        .build();
    assert!(matches!(result, Err(Error::InvalidInput(_))));

    let encoded_collision = VendorProfile::builder()
        .provider("google")
        .wire("google.gemini")
        .base_url("https://generativelanguage.googleapis.com/v1beta")
        .endpoint(
            Endpoint::Inference,
            "models/{model}:generateContent?%6Bey=route-value",
        )
        .auth(AuthScheme::query("key", "fixture-secret"))
        .build();
    assert!(matches!(encoded_collision, Err(Error::InvalidInput(_))));
}

#[test]
fn profile_and_preset_share_base_url_validation() -> Result<()> {
    let routes = [];
    let provider = ProviderId::new("custom")?;
    let wire = WireFamily::new("custom.chat")?;
    for base in [
        "ftp://example.invalid/v1",
        "https://user@example.invalid/v1",
        "https://example.invalid/v1?key=fixture",
        "https://example.invalid/v1#fragment",
    ] {
        let profile_valid = VendorProfile::builder()
            .provider(provider.clone())
            .wire(wire.clone())
            .base_url(base)
            .build()
            .is_ok();
        let preset_valid = WirePreset::new(provider.clone(), wire.clone(), base, &routes).is_ok();
        assert_eq!(
            profile_valid, preset_valid,
            "base URL validation diverged: {base}"
        );
        assert!(!profile_valid, "accepted invalid service base {base}");
    }

    let base = "https://example.invalid/v1";
    let profile_valid = VendorProfile::builder()
        .provider(provider.clone())
        .wire(wire.clone())
        .base_url(base)
        .build()
        .is_ok();
    let preset_valid = WirePreset::new(provider, wire, base, &routes).is_ok();
    assert!(profile_valid && preset_valid);
    Ok(())
}
