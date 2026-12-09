//! Run a local ranking fixture through the real WASI Preview 2 HTTP transport.
//! The host must explicitly provide an HTTP origin and permit network access.
#[cfg(all(
    target_arch = "wasm32",
    target_os = "wasi",
    target_env = "p2",
    feature = "wasi-http"
))]
fn main() -> norte_core::Result<()> {
    use norte_core::{
        Error, ModelRef,
        rerank::{RankDocument, RankInput, RankLimits, RerankRequest, Reranker},
    };
    use norte_http::{
        Endpoint, VendorProfile, ported::ranking::HttpReranker,
        transports::wasi_http::WasiHttpTransport,
    };
    use norte_voyage::rerank::{Documents, IndexedRanking, Truncation};
    use std::{num::NonZeroUsize, sync::Arc};
    let origin = std::env::args()
        .nth(1)
        .ok_or_else(|| Error::InvalidInput("provide a loopback fixture origin".into()))?;
    let url = url::Url::parse(&origin)
        .map_err(|_| Error::InvalidInput("invalid fixture origin".into()))?;
    if url.scheme() != "http" || url.host_str() != Some("127.0.0.1") {
        return Err(Error::InvalidInput("test fixture must be local".into()));
    }
    let reference: ModelRef = "local-fixture/host-chosen".parse()?;
    let profile = VendorProfile::new(reference.provider.clone(), "indexed".parse()?, &origin)?
        .with_endpoint(Endpoint::Rerank, "rank-fixture");
    let port = HttpReranker::new(
        reference,
        profile,
        IndexedRanking {
            documents: Documents::Text,
            truncation: Truncation::Unavailable,
        },
        RankLimits {
            documents: NonZeroUsize::MIN,
            input_bytes: NonZeroUsize::new(128)
                .ok_or_else(|| Error::InvalidInput("invalid budget".into()))?,
        },
        Arc::new(WasiHttpTransport::new()),
    )?;
    let response = futures_executor::block_on(port.rerank(RerankRequest {
        query: RankInput::Text("green".into()),
        documents: vec![RankDocument {
            id: Some("source".into()),
            content: RankInput::Text("tree".into()),
        }],
        top_k: None,
        truncation: None,
    }))?;
    if !response.results.first().is_some_and(|r| {
        r.id.as_deref() == Some("source") && r.score.to_bits() == 0.75_f64.to_bits()
    }) {
        return Err(Error::Codec("unexpected fixture response".into()));
    }
    println!("WASI HTTP indexed ranking fixture passed");
    Ok(())
}
#[cfg(not(all(
    target_arch = "wasm32",
    target_os = "wasi",
    target_env = "p2",
    feature = "wasi-http"
)))]
fn main() {
    println!("Use --target wasm32-wasip2 --features wasi-http.");
}
