use std::{env, error::Error};

use norte_core::{GenerationCapabilities, Modality, ModelId, ModelRef, ProviderId, WireFamily};
use norte_http::{AuthScheme, Endpoint, ModelBinding, ServiceBinding, VendorProfile};

#[allow(
    dead_code,
    reason = "not every isolated integration target uses this model constant"
)]
pub(super) const SAVANT: &str = "subq-savant-1.4";
pub(super) const CONTEXT_LIMIT: u64 = 4_000_000;

pub(super) fn subq_key() -> Result<String, Box<dyn Error>> {
    env::var("SUBQ_API_KEY")
        .ok()
        .filter(|key| !key.is_empty())
        .ok_or_else(|| "SUBQ_API_KEY is required for live SubQ tests".into())
}

#[allow(
    dead_code,
    reason = "each isolated live target uses only its needed wire profile"
)]
pub(crate) fn subq_profile(wire: &str) -> Result<VendorProfile, Box<dyn Error>> {
    let provider = ProviderId::new("subq")?;
    let endpoint = match wire {
        norte_openai::WIRE_CHAT => Endpoint::Inference,
        norte_openai::WIRE_RESPONSES => Endpoint::Responses,
        _ => return Err("unsupported SubQ test wire".into()),
    };
    Ok(VendorProfile::builder()
        .provider(provider)
        .wire(WireFamily::new(wire)?)
        .base_url("https://api.subq.ai/v1")
        .endpoint(
            endpoint,
            match endpoint {
                Endpoint::Inference => "chat/completions",
                Endpoint::Responses => "responses",
                _ => return Err("unsupported SubQ endpoint".into()),
            },
        )
        .endpoint(Endpoint::Files, "files")
        .auth(AuthScheme::bearer(subq_key()?))
        .build()?)
}

pub(crate) fn model_binding(
    reference: ModelRef,
    profile: VendorProfile,
) -> norte_core::Result<ModelBinding> {
    ServiceBinding::builder(profile)
        .build()?
        .bind_reference(reference)
}

#[allow(
    dead_code,
    reason = "each isolated live target uses only its needed model helper"
)]
pub(crate) fn subq_reference() -> Result<ModelRef, Box<dyn Error>> {
    Ok(ModelRef::new(
        ProviderId::new("subq")?,
        ModelId::new(SAVANT)?,
    ))
}

#[allow(
    dead_code,
    reason = "some isolated live test targets build custom modality capabilities"
)]
#[allow(
    clippy::expect_used,
    reason = "the fixed live fixture capabilities are validated constants"
)]
pub(super) fn reasoning_capabilities() -> GenerationCapabilities {
    GenerationCapabilities::builder()
        .input(Modality::Text)
        .output(Modality::Text)
        .max_context(CONTEXT_LIMIT)
        .reasoning(
            norte_core::Reasoning::builder()
                .supported(true)
                .effort(norte_core::ReasoningEffort::Low)
                .build()
                .expect("valid reasoning capabilities"),
        )
        .build()
        .expect("valid generation capabilities")
}
