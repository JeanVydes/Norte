//! Tests for the entry points that assemble a whole body: counting, cached
//! content and vendor extensions.

use super::super::*;
use super::fixtures::{continuity, model};
use norte_core::ReasoningRequest;

#[test]
fn count_tokens_wraps_the_exact_generation_config() {
    let mut request =
        ModelRequest::new(model(), vec![Message::system("rules"), Message::user("hi")]);
    request.params.temperature = Some(0.5);
    request.reasoning = ReasoningRequest::Budget(256);
    let native = build(&model(), &continuity(), &request).expect("native");
    let wrapper = count_body(&model(), native.clone()).expect("count");
    let body = &wrapper["generateContentRequest"];
    assert_eq!(body.get("generationConfig"), native.get("generationConfig"));
    assert_eq!(body["systemInstruction"]["parts"][0]["text"], "rules");
    assert_eq!(body["contents"][0]["parts"][0]["text"], "hi");
    assert!(body.get("generationConfig").is_some());
}

#[test]
fn cache_body_qualifies_the_model_and_carries_the_prompt() {
    let request = ModelRequest::new(model(), vec![Message::system("rules"), Message::user("hi")]);
    let body = build_cache(&model(), &continuity(), &request, "3600s").expect("build");
    assert_eq!(body["model"], "models/gemini-2.5-pro");
    assert_eq!(body["ttl"], "3600s");
    assert_eq!(body["systemInstruction"]["parts"][0]["text"], "rules");
    assert_eq!(body["contents"][0]["role"], "user");
    assert!(body.get("generationConfig").is_none());
}

#[test]
fn vendor_extras_are_spliced_into_the_body() {
    let mut request = ModelRequest::new(model(), vec![Message::user("hi")]);
    request.extensions.insert(
        "google.gemini:safetySettings"
            .parse()
            .expect("extension key"),
        serde_json::json!([
            { "category": "HARM_CATEGORY_HATE_SPEECH", "threshold": "BLOCK_NONE" }
        ]),
    );
    request.extensions.insert(
        "google.gemini:generationConfig.responseModalities"
            .parse()
            .expect("extension key"),
        serde_json::json!(["TEXT", "IMAGE"]),
    );
    request.extensions.insert(
        "openai.responses:metadata".parse().expect("extension key"),
        serde_json::json!({ "trace": "x" }),
    );
    let body = build(&model(), &continuity(), &request).expect("build");
    assert_eq!(body["safetySettings"][0]["threshold"], "BLOCK_NONE");
    assert_eq!(body["generationConfig"]["responseModalities"][1], "IMAGE");
    assert!(body.get("metadata").is_none());
}

#[test]
fn a_vendor_extra_may_not_override_adapter_state() {
    let mut request = ModelRequest::new(model(), vec![Message::user("hi")]);
    request.extensions.insert(
        "google.gemini:contents".parse().expect("extension key"),
        serde_json::json!([]),
    );
    let error = build(&model(), &continuity(), &request).expect_err("collision");
    assert!(matches!(error, Error::Capability { .. }));
}
