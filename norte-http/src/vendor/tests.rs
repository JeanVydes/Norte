//! Vendor profile URL and wire identity contracts.
use std::str::FromStr;

use super::*;

fn profile(base: &str) -> VendorProfile {
    VendorProfile::new(
        ProviderId::new("acme").expect("provider"),
        WireFamily::new("openai-chat").expect("wire"),
        base,
    )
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
        WirePreset::new(vendor.clone(), wire.clone(), base, routes)
            .map(|s| s.profile(AuthScheme::None))
    };
    assert!(scoped("https://example.invalid/v1", &[route]).is_ok());
    assert!(scoped("https://example.invalid/v1", &[route, route]).is_err());
    assert!(scoped("https://example.invalid/v1", &[invalid]).is_err());
    assert!(scoped("https://user@example.invalid/v1", &[route]).is_err());
    assert!(scoped("https://example.invalid/v1?key=fixture", &[route]).is_err());
    Ok(())
}
