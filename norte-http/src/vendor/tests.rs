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
            .and_then(|s| s.profile(AuthScheme::None))
    };
    assert!(scoped("https://example.invalid/v1", &[route]).is_ok());
    assert!(scoped("https://example.invalid/v1", &[route, route]).is_err());
    assert!(scoped("https://example.invalid/v1", &[invalid]).is_err());
    assert!(scoped("https://user@example.invalid/v1", &[route]).is_err());
    assert!(scoped("https://example.invalid/v1?key=fixture", &[route]).is_err());
    Ok(())
}

#[test]
fn preset_header_and_credential_contracts_are_checked_at_binding() -> Result<()> {
    let custom = WirePreset::new(
        "custom".parse()?,
        "custom.native".parse()?,
        "https://service.invalid",
        &[],
    )?
    .with_public_header("X-Protocol-Version", "2026-01")?;
    assert!(
        custom
            .clone()
            .with_public_header("x-protocol-version", "later")
            .is_err()
    );
    assert!(
        custom
            .clone()
            .with_public_header("Authorization", "not-a-secret")
            .is_err()
    );
    let custom = custom.with_authentication([PresetAuth::Header("x-account")])?;
    assert!(
        custom
            .profile(AuthScheme::query("x-account", "fixture"))
            .is_err()
    );
    assert!(
        custom
            .profile(AuthScheme::header("x-account", "invalid\nvalue"))
            .is_err()
    );
    let profile = custom.profile(AuthScheme::header("X-Account", "fixture"))?;
    assert_eq!(
        profile
            .headers
            .get("X-Protocol-Version")
            .map(String::as_str),
        Some("2026-01")
    );
    assert!(!custom.default_headers().contains_key("X-Account"));
    let collision = custom.with_public_header("X-Account", "public-label")?;
    assert!(
        collision
            .profile(AuthScheme::header("x-account", "fixture"))
            .is_err()
    );
    Ok(())
}

#[test]
fn host_replaces_a_public_preset_header_before_transport_preparation() -> Result<()> {
    let surface = WirePreset::new(
        "custom".parse()?,
        "wire".parse()?,
        "https://example.invalid",
        &[],
    )?
    .with_public_header("X-Title", "preset")?;
    let bound = surface
        .profile(AuthScheme::bearer("fixture"))?
        .with_header("x-title", "host")
        .with_header("aUtHoRiZaTiOn", "not-the-bound-credential");
    let mut req = crate::HttpRequest::on(&bound, crate::HttpMethod::Get, "resource")?;
    req.headers.append("x-tag", "first")?;
    req.headers.append("X-Tag", "second")?;
    let outbound = crate::prepared::Prepared::new(req)?;
    assert_eq!(outbound.headers.get_all("X-TITLE"), &["host"]);
    assert_eq!(outbound.headers.get_all("x-tag"), &["first", "second"]);
    assert_eq!(
        outbound.headers.get_all("Authorization"),
        &["Bearer fixture"]
    );
    Ok(())
}
