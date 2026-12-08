use super::*;
use crate::id::{CallId, ModelId, ProviderId};
use serde_json::Value;

#[test]
fn text_is_the_concatenation_of_text_parts() {
    let message = Message::new(
        Role::Assistant,
        vec![Part::text("hello "), Part::text("world")],
    );
    assert_eq!(message.text(), "hello world");
}

#[test]
fn tool_message_keeps_call_order() {
    let first = CallId::new();
    let second = CallId::new();
    let message = Message::tool(vec![
        ToolResultPart::text(first, "a"),
        ToolResultPart::text(second, "b"),
    ]);
    let results = message.tool_results();
    assert_eq!(results.len(), 2);
    assert_eq!(results[0].call_id, first);
    assert_eq!(results[1].call_id, second);
}

#[test]
fn a_claimed_counter_leaves_the_rest_of_the_payload_alone() {
    // The payload is one Relace answered with: the neutral counters are
    // claimed, and the price and the flags — which the neutral vocabulary
    // does not name — survive instead of dying at the parser.
    let payload = serde_json::json!({
        "prompt_tokens": 86,
        "completion_tokens": 8,
        "total_tokens": 94,
        "cost": 0.000_004_339_6,
        "is_byok": false,
        "prompt_tokens_details": {
            "cached_tokens": 0,
            "cache_write_tokens": 0,
            "audio_tokens": 0,
            "video_tokens": 0
        },
        "cost_details": { "upstream_inference_cost": 0.000_004_339_6 },
        "completion_tokens_details": { "reasoning_tokens": 8, "image_tokens": 0 }
    });
    let mut vendor = VendorUsage::new(&payload);
    let usage = Usage {
        input_tokens: vendor.take(&["prompt_tokens"]),
        output_tokens: vendor.take(&["completion_tokens"]),
        reasoning_tokens: vendor.take(&["completion_tokens_details", "reasoning_tokens"]),
        cache_read_tokens: vendor.take(&["prompt_tokens_details", "cached_tokens"]),
        cache_write_tokens: vendor.take(&["prompt_tokens_details", "cache_write_tokens"]),
        audio_input_tokens: vendor.take(&["prompt_tokens_details", "audio_tokens"]),
        vendor: vendor.remainder(),
        ..Usage::default()
    };

    assert_eq!(usage.input_tokens, Some(86));
    assert_eq!(usage.output_tokens, Some(8));
    assert_eq!(usage.reasoning_tokens, Some(8));
    assert_eq!(usage.cache_read_tokens, Some(0));
    assert_eq!(usage.cache_write_tokens, Some(0));
    assert_eq!(usage.audio_input_tokens, Some(0));
    // Claimed fields are not duplicated, and a details object is pruned only
    // where every one of its fields was claimed.
    assert!(!usage.vendor.contains_key("prompt_tokens"));
    assert_eq!(
        usage.vendor.get("cost").and_then(Value::as_f64),
        Some(0.000_004_339_6)
    );
    assert_eq!(
        usage.vendor.get("is_byok").and_then(Value::as_bool),
        Some(false)
    );
    assert_eq!(
        usage.vendor.get("total_tokens").and_then(Value::as_u64),
        Some(94)
    );
    assert!(usage.vendor.contains_key("cost_details"));
    // `prompt_tokens_details` keeps the `video_tokens` no field claims, and
    // the completion side keeps `image_tokens`, so both objects stay.
    assert_eq!(
        usage
            .vendor
            .get("prompt_tokens_details")
            .and_then(|details| details.get("video_tokens"))
            .and_then(Value::as_u64),
        Some(0)
    );
    assert!(usage.vendor.contains_key("completion_tokens_details"));
}

#[test]
fn a_fully_claimed_payload_leaves_no_vendor_map() {
    let payload = serde_json::json!({
        "prompt_tokens": 3,
        "prompt_tokens_details": { "cached_tokens": 1 }
    });
    let mut vendor = VendorUsage::new(&payload);
    let usage = Usage {
        input_tokens: vendor.take(&["prompt_tokens"]),
        cache_read_tokens: vendor.take(&["prompt_tokens_details", "cached_tokens"]),
        vendor: vendor.remainder(),
        ..Usage::default()
    };
    assert!(usage.vendor.is_empty());
    assert_eq!(
        usage,
        Usage {
            input_tokens: Some(3),
            cache_read_tokens: Some(1),
            ..Usage::default()
        }
    );
}

#[test]
fn a_counter_that_is_not_a_number_is_not_coerced_away() {
    let payload = serde_json::json!({ "prompt_tokens": "86" });
    let mut vendor = VendorUsage::new(&payload);
    let usage = Usage {
        input_tokens: vendor.take(&["prompt_tokens"]),
        vendor: vendor.remainder(),
        ..Usage::default()
    };
    assert_eq!(usage.input_tokens, None);
    assert_eq!(
        usage.vendor.get("prompt_tokens").and_then(Value::as_str),
        Some("86")
    );
}

#[test]
fn usage_round_trips_with_its_vendor_payload() {
    let payload = serde_json::json!({ "cost": 0.000_004_339_6, "is_byok": true });
    let usage = Usage {
        vendor: VendorUsage::new(&payload).remainder(),
        ..Usage::default()
    };
    let json = serde_json::to_string(&usage).expect("serialize");
    let decoded: Usage = serde_json::from_str(&json).expect("deserialize");
    assert_eq!(decoded, usage);
    // And an empty map adds no bytes at all.
    let empty = serde_json::to_string(&Usage::default()).expect("serialize");
    assert_eq!(empty, "{}");
}

#[test]
fn origin_round_trips_through_serde() {
    let origin = MessageOrigin {
        model: ModelRef::new(
            ProviderId::new("openai").expect("provider"),
            ModelId::new("gpt-5").expect("model"),
        ),
        generation: GenerationId::new(),
        finish_reason: FinishReason::ToolCalls,
        usage: Usage::default(),
        status: MessageStatus::Complete,
        request_digest: None,
    };
    let message = Message::assistant("x").with_origin(origin);
    let json = serde_json::to_string(&message).expect("serialize");
    let decoded: Message = serde_json::from_str(&json).expect("deserialize");
    assert_eq!(decoded, message);
}

#[test]
fn total_tokens_saturates_instead_of_overflowing() {
    let usage = Usage {
        input_tokens: Some(u64::MAX),
        output_tokens: Some(1),
        ..Usage::default()
    };
    assert_eq!(usage.total_tokens(), u64::MAX);
}
