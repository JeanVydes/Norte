//! Credential-free descriptions of Bedrock service planes.

use norte_core::{ProviderId, Result, WireFamily, operation::InferenceOperation as Op};
use norte_http::{
    AuthRequirement, Endpoint,
    vendor::{PresetResource, PresetRoute, WirePreset},
};

use crate::{WIRE_BATCH, WIRE_CONVERSE};

/// Provider id of `Amazon Bedrock`.
const BEDROCK_PROVIDER: &str = "bedrock";
/// The signing service of the Bedrock runtime.
const SIGNING_SERVICE: &str = "bedrock";
/// Default region for examples that explicitly choose it.
pub const DEFAULT_REGION: &str = "us-east-1";

const CONVERSE_STREAM: &str = "model/{model}/converse-stream";
const CONVERSE: &str = "model/{model}/converse";
const RUNTIME: &[PresetRoute<'static>] = &[
    PresetRoute::new(Endpoint::Inference, CONVERSE_STREAM, Some(Op::Generation)),
    PresetRoute::new(Endpoint::InferenceBlocking, CONVERSE, Some(Op::Generation)),
    PresetRoute::new(
        Endpoint::CountTokens,
        "model/{model}/count-tokens",
        Some(Op::CountTokens),
    ),
];
const INVOCATIONS: &str = "model-invocation-job";
const CONTROL: &[PresetRoute<'static>] = &[
    PresetRoute::new(Endpoint::BatchSubmit, INVOCATIONS, Some(Op::Batch))
        .with_resources(&[PresetResource::ObjectStorage]),
    PresetRoute::new(Endpoint::BatchJobs, INVOCATIONS, Some(Op::Batch)),
    PresetRoute::new(
        Endpoint::BatchList,
        "model-invocation-jobs",
        Some(Op::Batch),
    ),
];
const RERANK: &[PresetRoute<'static>] = &[PresetRoute::new(
    Endpoint::Rerank,
    "rerank",
    Some(Op::Rerank),
)];

/// The region's Bedrock runtime origin.
#[must_use]
pub fn bedrock_base_url(region: &str) -> String {
    format!("https://bedrock-runtime.{region}.amazonaws.com")
}

fn regional(
    region: &str,
    family: &str,
    base: &str,
    routes: &'static [PresetRoute<'static>],
) -> Result<WirePreset<'static>> {
    if region.is_empty()
        || !region
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
    {
        return Err(norte_core::Error::InvalidInput(
            "invalid Bedrock region label".into(),
        ));
    }
    WirePreset::new(
        ProviderId::new(BEDROCK_PROVIDER)?,
        WireFamily::new(family)?,
        base,
        routes,
    )
}

fn signing(region: &str) -> AuthRequirement {
    AuthRequirement::AwsSigV4 {
        service: SIGNING_SERVICE.into(),
        region: region.into(),
    }
}

/// The regional Converse runtime surface, including Converse and token count.
///
/// # Errors
/// Rejects an invalid region or service origin.
pub fn converse(region: &str) -> Result<WirePreset<'static>> {
    Ok(
        regional(region, WIRE_CONVERSE, &bedrock_base_url(region), RUNTIME)?
            .with_auth_requirement(signing(region))
            .with_auth_requirement(AuthRequirement::Bearer),
    )
}

/// The regional control plane for native batch jobs.
///
/// # Errors
/// Rejects an invalid region or service origin.
pub fn batch(region: &str) -> Result<WirePreset<'static>> {
    Ok(regional(
        region,
        WIRE_BATCH,
        &format!("https://bedrock.{region}.amazonaws.com"),
        CONTROL,
    )?
    .with_auth_requirement(signing(region))
    .with_auth_requirement(AuthRequirement::Bearer))
}

/// The regional Bedrock Agent Runtime reranking surface.
///
/// # Errors
/// Rejects an invalid region or service origin.
pub fn rerank(region: &str) -> Result<WirePreset<'static>> {
    Ok(regional(
        region,
        "bedrock.rerank",
        &format!("https://bedrock-agent-runtime.{region}.amazonaws.com"),
        RERANK,
    )?
    .with_auth_requirement(signing(region)))
}

/// All service planes Norte describes for one Bedrock region.
///
/// # Errors
/// Rejects an invalid region or service origin.
pub fn all(region: &str) -> Result<[WirePreset<'static>; 3]> {
    Ok([converse(region)?, batch(region)?, rerank(region)?])
}
