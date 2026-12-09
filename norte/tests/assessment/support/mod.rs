//! A local HTTP model binding with an explicit byte budget.
use norte_core::{ModelRef, Result};
use norte_http::ported::binding::JsonBinding;
use norte_http::{Endpoint, HttpClient, VendorProfile};
use norte_testing::files_server::Server;
use std::{num::NonZeroUsize, sync::Arc};

pub fn bind(server: &Server, ep: Endpoint, path: &str, limit: usize) -> Result<JsonBinding> {
    bind_profile(server, ep, path, limit, None)
}
pub fn bind_profile(
    server: &Server,
    ep: Endpoint,
    path: &str,
    limit: usize,
    quirk: Option<norte_http::Quirk>,
) -> Result<JsonBinding> {
    let model = ModelRef::new("fixture".parse()?, "user-model".parse()?);
    let profile = VendorProfile::new(model.provider.clone(), "fixture".parse()?, &server.base)?
        .with_endpoint(ep, path);
    let profile = if let Some(q) = quirk {
        profile.with_quirk(q)
    } else {
        profile
    };
    JsonBinding::new(
        model,
        profile,
        Arc::new(HttpClient::new()?),
        NonZeroUsize::new(limit)
            .ok_or_else(|| norte_core::Error::InvalidInput("fixture limit".into()))?,
    )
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
