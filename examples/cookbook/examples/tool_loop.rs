//! A bounded consumer-owned tool loop over the provider-neutral `Model` port.
//!
//! The model is scripted, so this recipe is deterministic and uses no key or
//! network. The host owns the history, iteration limit, tool execution, and
//! policy for irreversible effects.
//!
//! ```sh
//! cargo run --manifest-path examples/cookbook/Cargo.toml --example tool_loop
//! ```

use std::error::Error;

use futures_util::StreamExt;
use norte::testing::ScriptedModel;
use norte::{
    CallId, FinishReason, Message, Model, ModelRequest, Part, Role, StreamAccumulator, StreamEvent,
    StreamLimits, ToolOutput, ToolRegistry, ToolResultPart,
};
use norte_cookbook::weather_tool;
use serde_json::json;

const MAX_MODEL_ROUNDS: usize = 8;

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error>> {
    let mut registry = ToolRegistry::new();
    registry.register_tool_declaration(weather_tool::Weather::declaration())?;

    let model = ScriptedModel::new(norte::testing::model("cookbook", "scripted"))
        .turn_tool_call(CallId::new(), "weather", &json!({ "city": "Lisbon" }))
        .turn_text("Lisbon is 22°C and clear.");
    let mut history = vec![
        Message::system("Answer weather questions with the weather tool."),
        Message::user("What is the weather in Lisbon?"),
    ];

    for round in 0..MAX_MODEL_ROUNDS {
        let mut request = ModelRequest::new(model.reference().clone(), history.clone());
        request.tools = registry.specs();
        let mut stream = model.stream(request).await?;
        let mut accumulator = StreamAccumulator::new(StreamLimits::default());
        while let Some(event) = stream.next().await {
            match event? {
                StreamEvent::Continuity { index, fragment } => {
                    accumulator.merge_continuity(index, fragment, model.continuity())?;
                }
                event => {
                    if let StreamEvent::TextDelta { text, .. } = &event {
                        print!("{text}");
                    }
                    accumulator.apply(event)?;
                }
            }
        }
        let finished = accumulator.finish()?;
        println!();
        let reason = finished
            .finish_reason
            .ok_or("model stream ended without an explicit finish reason")?;
        let assistant = Message::new(Role::Assistant, finished.parts);
        let calls: Vec<_> = assistant
            .parts
            .iter()
            .filter_map(|part| match part {
                Part::ToolCall(call) => Some(call),
                _ => None,
            })
            .collect();

        if calls.is_empty() {
            if matches!(reason, FinishReason::ToolCalls) {
                return Err("model finished with ToolCalls but returned no calls".into());
            }
            if matches!(reason, FinishReason::Cancelled | FinishReason::Length) {
                return Err("model did not produce a complete answer".into());
            }
            history.push(assistant);
            break;
        }
        if matches!(reason, FinishReason::Cancelled | FinishReason::Length) {
            return Err("incomplete model output cannot be used for tool execution".into());
        }
        if round + 1 == MAX_MODEL_ROUNDS {
            return Err("tool loop reached its model-round limit".into());
        }

        // Collect a result for every call before appending the assistant turn.
        // External effects already completed cannot be rolled back if a later
        // call fails; applications need idempotency when retries are possible.
        let mut results = Vec::with_capacity(calls.len());
        for call in &calls {
            let output = match weather_tool::execute(
                &registry,
                call.name.as_str(),
                call.call_id,
                &call.arguments,
            )
            .await
            {
                Ok(output) => output,
                Err(_) => ToolOutput::error("Tool execution failed; no result was returned."),
            };
            results.push(Message::new(
                Role::Tool,
                vec![Part::ToolResult(ToolResultPart {
                    call_id: call.call_id,
                    parts: output.parts,
                    structured: output.structured,
                    is_error: output.is_error,
                })],
            ));
        }
        history.push(assistant);
        history.extend(results);
    }

    for request in model.requests() {
        println!("--- request: {} message(s)", request.messages.len());
    }
    Ok(())
}
