use super::*;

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
