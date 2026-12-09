//! Native service descriptors; no model or credential is selected here.
use norte_core::{Result, operation::InferenceOperation as Op};
use norte_http::{
    Endpoint,
    vendor::{PresetAuth, PresetRoute as R, WirePreset},
};
const BATCH: &[R<'static>] = &[R::new(Endpoint::BatchJobs, "batches", Some(Op::Batch))];
/// The batch transport surface.
/// # Errors
/// Rejects an invalid built-in transport configuration.
pub fn batch_preset() -> Result<WirePreset<'static>> {
    WirePreset::new(
        "voyage".parse()?,
        "voyage.batch".parse()?,
        "https://api.voyageai.com/v1",
        BATCH,
    )?
    .with_authentication([PresetAuth::Bearer])
}
const RERANK: &[R<'static>] = &[R::new(Endpoint::Rerank, "rerank", Some(Op::Rerank))];
/// The rerank transport surface.
/// # Errors
/// Rejects an invalid built-in transport configuration.
pub fn rerank_preset() -> Result<WirePreset<'static>> {
    indexed("voyage", "https://api.voyageai.com/v1")
}

fn indexed(provider: &str, base: &str) -> Result<WirePreset<'static>> {
    WirePreset::new(provider.parse()?, "voyage.rerank".parse()?, base, RERANK)?
        .with_authentication([PresetAuth::Bearer])
}
/// A [Cohere v2](https://docs.cohere.com/reference/rerank) deployment of indexed
/// ranking with a results envelope and native metering. The host still supplies
/// the supported document/truncation controls when constructing its codec.
/// # Errors
/// Rejects an invalid built-in configuration.
pub fn cohere_rerank_preset() -> Result<WirePreset<'static>> {
    Ok(indexed("cohere", "https://api.cohere.com/v2")?
        .with_quirk(norte_http::Quirk::RankingResultsEnvelope)
        .with_quirk(norte_http::Quirk::RankingMeteredMetadata))
}
/// A [Jina](https://jina.ai/reranker/) deployment of the same indexed contract.
/// The supported text/image and truncation controls belong to the codec and host.
/// # Errors
/// Rejects an invalid built-in configuration.
pub fn jina_rerank_preset() -> Result<WirePreset<'static>> {
    Ok(indexed("jina", "https://api.jina.ai/v1")?
        .with_quirk(norte_http::Quirk::RankingResultsEnvelope))
}
