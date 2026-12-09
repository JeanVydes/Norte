//! Tests for the generation configuration: structured output, thinking depth
//! and logprobs.

use super::super::*;
use super::fixtures::{continuity, model};
use norte_core::{ReasoningEffort, ReasoningRequest};
use serde_json::json;

#[test]
fn structured_output_schemas_are_rewritten_for_the_api() {
    let mut request = ModelRequest::new(model(), vec![Message::user("hi")]);
    request.params.output_schema = Some(json!({
        "$schema": "https://json-schema.org/draft/2020-12/schema",
        "type": "object",
        "additionalProperties": false,
        "properties": {
            "count": { "type": ["integer", "null"], "format": "uint64" }
        }
    }));
    let body = build(&model(), &continuity(), &request).expect("build");
    assert_eq!(
        body["generationConfig"]["responseSchema"],
        json!({
            "type": "object",
            "properties": {
                "count": { "type": "integer", "format": "uint64", "nullable": true }
            }
        })
    );
}

#[test]
fn structured_output_sets_response_schema() {
    let mut request = ModelRequest::new(model(), vec![Message::user("hi")]);
    request.params.output_schema = Some(serde_json::json!({ "type": "object" }));
    let body = build(&model(), &continuity(), &request).expect("build");
    assert_eq!(
        body["generationConfig"]["responseMimeType"],
        "application/json"
    );
    assert_eq!(body["generationConfig"]["responseSchema"]["type"], "object");
}

#[test]
fn thinking_config_follows_the_request() {
    let mut request = ModelRequest::new(model(), vec![Message::user("hi")]);
    request.reasoning = ReasoningRequest::Budget(1024);
    let body = build(&model(), &continuity(), &request).expect("build");
    assert_eq!(
        body["generationConfig"]["thinkingConfig"]["thinkingBudget"],
        1024
    );
    assert_eq!(
        body["generationConfig"]["thinkingConfig"]["includeThoughts"],
        true
    );
}

#[test]
fn top_efforts_use_geminies_highest_level() {
    for effort in [ReasoningEffort::XHigh, ReasoningEffort::Max] {
        let mut request = ModelRequest::new(model(), vec![Message::user("hi")]);
        request.reasoning = ReasoningRequest::Effort(effort);
        let body = build(&model(), &continuity(), &request).expect("build");
        assert_eq!(
            body["generationConfig"]["thinkingConfig"]["thinkingLevel"],
            "HIGH"
        );
    }
}

#[test]
fn logprobs_turn_on_the_result_and_the_count() {
    let mut request = ModelRequest::new(model(), vec![Message::user("hi")]);
    request.params.logprobs = Some(4);
    let body = build(&model(), &continuity(), &request).expect("build");
    assert_eq!(body["generationConfig"]["responseLogprobs"], true);
    assert_eq!(body["generationConfig"]["logprobs"], 4);
}

#[test]
fn a_zero_count_asks_for_the_chosen_token_only() {
    let mut request = ModelRequest::new(model(), vec![Message::user("hi")]);
    request.params.logprobs = Some(0);
    let body = build(&model(), &continuity(), &request).expect("build");
    assert_eq!(body["generationConfig"]["responseLogprobs"], true);
    assert!(
        body["generationConfig"].get("logprobs").is_none(),
        "a zero count needs no top list"
    );
}

#[test]
fn count_request_preserves_the_generation_body() {
    let mut request = ModelRequest::new(model(), vec![Message::user("hi")]);
    request.params.logprobs = Some(4);
    let native = build(&model(), &continuity(), &request).expect("native");
    let wrapper = count_body(&model(), native.clone()).expect("count");
    let body = &wrapper["generateContentRequest"];
    assert_eq!(body.get("generationConfig"), native.get("generationConfig"));
    assert!(
        body["generationConfig"]["responseLogprobs"] == true,
        "native count cannot silently change the generation request"
    );
}
