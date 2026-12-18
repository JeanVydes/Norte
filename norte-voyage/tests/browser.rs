//! A native browser Request/Response is used by the real Fetch adapter. No remote provider is queried.
#![cfg(all(target_arch = "wasm32", target_os = "unknown"))]
use norte_core::{
    ModelRef,
    rerank::{RankDocument, RankInput, RankLimits, RerankRequest, Reranker},
};
use norte_http::ported::ranking::HttpReranker;
use norte_http::{Endpoint, ServiceBinding, VendorProfile, transports::fetch::FetchTransport};
use norte_voyage::rerank::{Documents, IndexedRanking, Truncation};
use std::sync::Arc;
wasm_bindgen_test::wasm_bindgen_test_configure!(run_in_browser);
#[wasm_bindgen::prelude::wasm_bindgen(inline_js = r#"
let old;
export function serveRank() {
  old = window.fetch;
  window.fetch = async function(request, ...args) {
    if (new URL(request.url || request, location.href).pathname !== "/rank-fixture") return old.call(this, request, ...args);
    const input = await request.json();
    return input.model === "fixture" && input.documents[0] === "tree"
      ? Response.json({data:[{index:0,relevance_score:0.75}]}) : new Response(null,{status:422});
  };
  return location.origin;
}
export function restoreRank() { window.fetch=old; }
"#)]
extern "C" {
    #[wasm_bindgen::prelude::wasm_bindgen(js_name = serveRank)]
    fn serve() -> String;
    #[wasm_bindgen::prelude::wasm_bindgen(js_name = restoreRank)]
    fn restore();
}
#[wasm_bindgen_test::wasm_bindgen_test]
async fn browser_executes_a_provider_blind_buffered_ranking_request() {
    let host = serve();
    let model: ModelRef = ModelRef::new(
        "fixture-origin".parse().expect("provider"),
        "fixture".parse().expect("model"),
    );
    let profile = VendorProfile::builder()
        .provider(model.provider.clone())
        .wire("indexed")
        .base_url(&host)
        .endpoint(Endpoint::Rerank, "rank-fixture")
        .build()
        .expect("origin");
    let binding = ServiceBinding::builder(profile)
        .transport(Arc::new(FetchTransport::new()))
        .build()
        .expect("service")
        .bind_reference(model)
        .expect("model binding");
    let port = HttpReranker::new(
        binding,
        IndexedRanking {
            truncation: Truncation::Unavailable,
            documents: Documents::Text,
        },
        RankLimits::builder()
            .documents(1)
            .input_bytes(128)
            .build()
            .expect("limits"),
    )
    .expect("bind");
    let result = port
        .rerank(RerankRequest::new(
            RankInput::text("green"),
            vec![RankDocument::new(RankInput::text("tree")).with_id("original")],
        ))
        .await;
    restore();
    let result = result.expect("Fetch");
    assert_eq!(result.results[0].id.as_deref(), Some("original"));
    assert_eq!(result.results[0].score.to_bits(), 0.75_f64.to_bits());
}
