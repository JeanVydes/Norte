//! A local HTTP model binding with an explicit byte budget.
use norte_core::{ModelRef, Result};
use norte_http::ported::binding::JsonBinding;
use norte_http::{Endpoint, HttpClient, ServiceBinding, VendorProfile};
use norte_testing::files_server::Server;
use std::{num::NonZeroUsize, sync::Arc};

pub fn bind(server: &Server, ep: Endpoint, path: &str, limit: usize) -> Result<JsonBinding> {
    bind_wire(server, ep, path, limit, "fixture")
}
pub fn bind_wire(
    server: &Server,
    ep: Endpoint,
    path: &str,
    limit: usize,
    wire: &str,
) -> Result<JsonBinding> {
    bind_profile_wire(server, ep, path, limit, None, wire)
}
pub fn bind_profile_wire(
    server: &Server,
    ep: Endpoint,
    path: &str,
    limit: usize,
    quirk: Option<norte_http::Quirk>,
    wire: &str,
) -> Result<JsonBinding> {
    let model = ModelRef::new("fixture".parse()?, "user-model".parse()?);
    let mut builder = VendorProfile::builder()
        .provider(model.provider.clone())
        .wire(wire)
        .base_url(&server.base)
        .endpoint(ep, path);
    if let Some(quirk) = quirk {
        builder = builder.quirk(quirk);
    }
    let profile = builder.build()?;
    Ok(JsonBinding::new(
        ServiceBinding::builder(profile)
            .transport(Arc::new(HttpClient::new()?))
            .build()?
            .bind_reference(model)?,
        NonZeroUsize::new(limit)
            .ok_or_else(|| norte_core::Error::InvalidInput("fixture limit".into()))?,
    ))
}

pub fn decision_limits() -> norte_systemone::decision::DecisionLimits {
    use norte_systemone::decision::{DecisionLimits, ImageLimits};
    DecisionLimits {
        questions: 256,
        name_chars: 100,
        choices: 2..=2500,
        levels: 10,
        images: Some(ImageLimits {
            count: 16,
            each: 4 * 1024 * 1024,
            total: 23 * 1024 * 1024,
        }),
        strict_names: false,
    }
}
