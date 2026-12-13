use super::*;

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
