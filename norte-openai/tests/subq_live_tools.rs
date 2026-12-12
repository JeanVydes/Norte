//! Sequential `SubQ` Chat tool round trips using local synthetic results.
//!
//! Run with `cargo test -p norte-openai --test subq_live_tools -- --ignored --nocapture`.

use std::error::Error;

use norte_core::{Message, Part, Role, ToolChoice, ToolName, ToolResultPart};
use serde_json::{Value, json};

#[path = "support/subq_tools.rs"]
mod subq_tools;

use subq_tools::{chat_model, collect, function_tool, request, tool_calls};

#[tokio::test]
#[ignore = "authorized live SubQ tool round trips; uses synthetic local results"]
async fn subq_chat_executes_sequential_function_tool_round_trips() -> Result<(), Box<dyn Error>> {
    let model = chat_model(false)?;
    let tool = function_tool(
        "lookup_value",
        "Look up one synthetic value by key A or B.",
        json!({
            "type": "object",
            "properties": {"key": {"type": "string", "enum": ["A", "B"]}},
            "required": ["key"],
            "additionalProperties": false
        }),
    )?;
    let tools = vec![tool];
    let mut history = vec![Message::user(
        "Call lookup_value exactly once for key A. Do not answer the question yet.",
    )];
    let mut total_input = 0_u64;
    let mut total_output = 0_u64;
    let mut completed_calls = 0;

    for key in ["A", "B"] {
        if key == "B" {
            history.push(Message::user(
                "Now call lookup_value exactly once for key B. Do not answer yet.",
            ));
        }
        let mut request = request(&model, history.clone(), tools.clone());
        request.params.tool_choice = Some(ToolChoice::Tool(ToolName::new("lookup_value")?));
        let response = collect(&model, request).await?;
        total_input += response.usage.input_tokens.unwrap_or_default();
        total_output += response.usage.output_tokens.unwrap_or_default();
        let calls = tool_calls(response.parts);
        if calls.len() != 1
            || calls[0].name.as_str() != "lookup_value"
            || calls[0].arguments.get("key").and_then(Value::as_str) != Some(key)
        {
            return Err("SubQ did not return the forced synthetic lookup call".into());
        }
        let call = calls
            .into_iter()
            .next()
            .ok_or("missing synthetic tool call")?;
        let value = match key {
            "A" => 17,
            _ => 25,
        };
        history.push(Message::new(
            Role::Assistant,
            vec![Part::ToolCall(call.clone())],
        ));
        history.push(Message::new(
            Role::Tool,
            vec![Part::ToolResult(ToolResultPart::text(
                call.call_id,
                value.to_string(),
            ))],
        ));
        completed_calls += 1;
    }

    history.push(Message::user(
        "Add the two synthetic lookup results and reply with exactly 42.",
    ));
    let mut final_request = request(&model, history, Vec::new());
    final_request.params.tool_choice = Some(ToolChoice::None);
    final_request.params.max_output_tokens = Some(256);
    let final_result = collect(&model, final_request).await?;
    total_input += final_result.usage.input_tokens.unwrap_or_default();
    total_output += final_result.usage.output_tokens.unwrap_or_default();
    let final_text = Message::new(Role::Assistant, final_result.parts).text();
    if !final_text.contains("42") {
        return Err("SubQ did not finish the sequential tool round trip".into());
    }
    println!(
        "SUBQ_EVIDENCE {{\"experiment\":\"sequential_tools\",\"round_trips\":{completed_calls},\"input_tokens\":{total_input},\"output_tokens\":{total_output},\"final_answer_bytes\":{},\"classification\":\"verified\"}}",
        final_text.len(),
    );
    Ok(())
}
