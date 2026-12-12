//! Strict JSON Schema response conformance through `SubQ` Chat.

use std::error::Error;

use norte_core::{Message, Role};
use serde_json::{Value, json};

#[path = "support/subq_tools.rs"]
mod subq_tools;

use subq_tools::{chat_model, collect, request};

#[tokio::test]
#[ignore = "authorized live SubQ structured output request"]
async fn subq_chat_strict_json_schema_matches_requested_shape() -> Result<(), Box<dyn Error>> {
    let model = chat_model(false)?;
    let schema = json!({
        "type": "object",
        "properties": {
            "decision": {"type": "string", "enum": ["approve"]},
            "score": {"type": "integer", "minimum": 42, "maximum": 42}
        },
        "required": ["decision", "score"],
        "additionalProperties": false
    });
    let mut request = request(
        &model,
        vec![Message::user(
            "Given the synthetic record PASS, return the required decision and score.",
        )],
        Vec::new(),
    );
    request.params.output_schema = Some(schema);
    request.params.max_output_tokens = Some(256);
    let response = collect(&model, request).await?;
    let text = Message::new(Role::Assistant, response.parts).text();
    let value: Value = serde_json::from_str(&text)?;
    if value.as_object().is_none_or(|object| object.len() != 2)
        || value.get("decision").and_then(Value::as_str) != Some("approve")
        || value.get("score").and_then(Value::as_i64) != Some(42)
    {
        return Err("SubQ structured output did not match the requested schema values".into());
    }
    println!(
        "SUBQ_EVIDENCE {{\"experiment\":\"strict_json_schema\",\"input_tokens\":{},\"output_tokens\":{},\"json_bytes\":{},\"schema_values_verified\":true,\"classification\":\"verified\"}}",
        response.usage.input_tokens.unwrap_or_default(),
        response.usage.output_tokens.unwrap_or_default(),
        text.len(),
    );
    Ok(())
}
