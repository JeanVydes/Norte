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

mod auth;
mod profile;
mod quirks;
mod routing;
