//! A native browser Request/Response is used by the real Fetch adapter. No remote provider is queried.
#![cfg(all(target_arch = "wasm32", target_os = "unknown"))]
use norte_core::{
    ModelRef,
    rerank::{RankDocument, RankInput, RankLimits, RerankRequest, Reranker},
};
use norte_http::ported::ranking::HttpReranker;
use norte_http::{Endpoint, VendorProfile, transports::fetch::FetchTransport};
use norte_voyage::rerank::{Documents, IndexedRanking, Truncation};
use std::{num::NonZeroUsize, sync::Arc};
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
    let model: ModelRef = "fixture-origin/fixture".parse().expect("model");
    let profile = VendorProfile::new(
        model.provider.clone(),
        "indexed".parse().expect("wire"),
        &host,
    )
    .expect("origin")
    .with_endpoint(Endpoint::Rerank, "rank-fixture");
    let port = HttpReranker::new(
        model,
        profile,
        IndexedRanking {
            truncation: Truncation::Unavailable,
            documents: Documents::Text,
        },
        RankLimits {
            documents: NonZeroUsize::MIN,
            input_bytes: NonZeroUsize::new(128).expect("cap"),
        },
        Arc::new(FetchTransport::new()),
    )
    .expect("bind");
    let result = port
        .rerank(RerankRequest {
            query: RankInput::Text("green".into()),
            documents: vec![RankDocument {
                id: Some("original".into()),
                content: RankInput::Text("tree".into()),
            }],
            top_k: None,
            truncation: None,
        })
        .await;
    restore();
    let result = result.expect("Fetch");
    assert_eq!(result.results[0].id.as_deref(), Some("original"));
    assert_eq!(result.results[0].score.to_bits(), 0.75_f64.to_bits());
}
