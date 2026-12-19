//! A bounded consumer-owned tool loop over multiple user messages.
//!
//! The example uses a deterministic model, but the history, tool execution,
//! retry limit and cancellation policy belong to the application. A tool's
//! external effects cannot be rolled back when another tool fails.
//!
//! ```sh
//! cargo run --manifest-path examples/cookbook/Cargo.toml --example chat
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

const MAX_MODEL_ROUNDS_PER_TURN: usize = 8;

/// Runs one user turn, committing only complete assistant/tool message groups.
async fn run_turn(
    model: &dyn Model,
    registry: &ToolRegistry,
    history: &mut Vec<Message>,
) -> Result<String, Box<dyn Error>> {
    for round in 0..MAX_MODEL_ROUNDS_PER_TURN {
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
                    accumulator.apply(event)?;
                }
            }
        }
        let finished = accumulator.finish()?;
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
            match reason {
                FinishReason::ToolCalls => {
                    return Err("model finished with ToolCalls but returned no calls".into());
                }
                FinishReason::Cancelled => return Err("model turn was cancelled".into()),
                FinishReason::Length => return Err("model turn was truncated".into()),
                _ => {
                    let text = assistant.text();
                    history.push(assistant);
                    return Ok(text);
                }
            }
        }

        if matches!(reason, FinishReason::Cancelled | FinishReason::Length) {
            return Err("incomplete model output cannot be used for tool execution".into());
        }
        if round + 1 == MAX_MODEL_ROUNDS_PER_TURN {
            return Err("tool loop reached its model-round limit".into());
        }

        let mut results = Vec::with_capacity(calls.len());
        for call in calls {
            let output = match weather_tool::execute(
                registry,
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

        // The model message and one result per call are appended together. A
        // successful tool may already have changed an external system if a
        // later tool fails; the host must use idempotency where retries matter.
        history.push(assistant);
        history.extend(results);
    }

    Err("tool loop ended without a final assistant answer".into())
}

fn tool_call(index: u32, call_id: CallId, city: &str) -> Vec<StreamEvent> {
    let arguments = json!({ "city": city });
    vec![
        StreamEvent::ToolCallStart {
            index,
            call_id,
            name: "weather".to_owned(),
        },
        StreamEvent::ToolCallDelta {
            index,
            call_id,
            name: None,
            arguments: arguments.to_string(),
        },
    ]
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error>> {
    let mut registry = ToolRegistry::new();
    registry.register_tool_declaration(weather_tool::Weather::declaration())?;

    // The first response has both visible text and two pending tool calls.
    let mut first_round = vec![StreamEvent::TextDelta {
        index: 0,
        text: "I will check both cities. ".to_owned(),
    }];
    first_round.extend(tool_call(1, CallId::new(), "Lisbon"));
    first_round.extend(tool_call(2, CallId::new(), "Porto"));
    first_round.push(StreamEvent::Finish(FinishReason::ToolCalls));
    let model = ScriptedModel::new(norte::testing::model("cookbook", "scripted"))
        .turn(first_round)
        .turn_text("Lisbon is clear at 22°C; Porto is clear at 22°C.")
        .turn_text("The forecast is unchanged.");

    let mut history = vec![Message::system(
        "Answer weather questions with the weather tool.",
    )];
    for question in [
        "What is the weather in Lisbon and Porto?",
        "Is the forecast unchanged?",
    ] {
        history.push(Message::user(question));
        let answer = run_turn(&model, &registry, &mut history).await?;
        println!("assistant: {answer}");
    }

    println!("--- {} model request(s)", model.request_count());
    Ok(())
}
