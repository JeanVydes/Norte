//! Parallel Responses tool-call round trip through `SubQ`.

use std::{collections::BTreeSet, error::Error};

use norte_core::{
    Feature, GenerationCapabilities, Message, Modality, Model, ModelRequest, Part, Reasoning,
    ReasoningEffort, ReasoningRequest, Role, ToolChoice, ToolKind, ToolResultPart, WireFamily,
};
use norte_openai::{OpenAiContinuity, OpenAiResponses, ResponsesContinuation, WIRE_RESPONSES};

#[path = "support/subq_tools.rs"]
mod subq_tools;

use subq_tools::{
    collect_responses, delete_conversations, empty_object_schema, error_class, function_tool,
    model_binding, subq_profile, subq_reference, tool_calls,
};

#[tokio::test]
#[ignore = "authorized live SubQ tool round trip; tests parallel function calls"]
#[allow(
    clippy::too_many_lines,
    reason = "one live scenario keeps the first tool response and continuation auditable together"
)]
async fn subq_chat_returns_two_parallel_calls_and_accepts_both_results()
-> Result<(), Box<dyn Error>> {
    let capabilities = GenerationCapabilities::builder()
        .input(Modality::Text)
        .output(Modality::Text)
        .tool_kind(ToolKind::Function)
        .feature(Feature::ParallelToolCalls)
        .feature(Feature::ForcedToolChoice)
        .reasoning(
            Reasoning::builder()
                .supported(true)
                .effort(ReasoningEffort::Low)
                .build()
                .expect("valid reasoning capabilities"),
        )
        .build()
        .expect("valid generation capabilities");
    let profile = subq_profile(WIRE_RESPONSES)?;
    let model = OpenAiResponses::new(
        model_binding(subq_reference()?, profile.clone())?,
        capabilities,
    )?;
    let tools = vec![
        function_tool(
            "lookup_left",
            "Return the synthetic left value 17.",
            empty_object_schema(),
        )?,
        function_tool(
            "lookup_right",
            "Return the synthetic right value 25.",
            empty_object_schema(),
        )?,
    ];
    let mut first_request = ModelRequest::new(
        model.reference().clone(),
        vec![Message::user(
            "Call lookup_left and lookup_right in parallel in this response. Do not compute or answer yet.",
        )],
    );
    first_request.tools = tools.clone();
    first_request.params.max_output_tokens = Some(4_096);
    first_request.params.tool_choice = Some(ToolChoice::Required);
    first_request.reasoning = ReasoningRequest::Effort(ReasoningEffort::Low);
    let mut conversation_ids = Vec::new();
    let work = async {
    let first = match collect_responses(&model, first_request, None, &[], &mut conversation_ids).await {
        Ok(first) => first,
        Err(error) => {
            println!(
                "SUBQ_EVIDENCE {{\"experiment\":\"parallel_tools\",\"stage\":\"first_response\",\"error_class\":\"{}\",\"classification\":\"request_or_stream_error\"}}",
                error_class(error.as_ref()),
            );
            return Err("SubQ parallel tool request failed".into());
        }
    };
    let input_tokens = first.usage.input_tokens.unwrap_or_default();
    let output_tokens = first.usage.output_tokens.unwrap_or_default();
    let calls = tool_calls(first.parts);
    let names: BTreeSet<&str> = calls.iter().map(|call| call.name.as_str()).collect();
    if calls.len() != 2 || names != BTreeSet::from(["lookup_left", "lookup_right"]) {
        println!(
            "SUBQ_EVIDENCE {{\"experiment\":\"parallel_tools\",\"call_count\":{},\"left_observed\":{},\"right_observed\":{},\"input_tokens\":{input_tokens},\"output_tokens\":{output_tokens},\"classification\":\"required_parallel_calls_missing\"}}",
            calls.len(),
            names.contains("lookup_left"),
            names.contains("lookup_right"),
        );
        return Err("SubQ did not emit both requested calls in one parallel response".into());
    }
    let continuity = OpenAiContinuity::new(WireFamily::new(WIRE_RESPONSES)?, model.reference().clone());
    let decoded = calls
        .iter()
        .filter_map(|call| call.continuity.as_ref())
        .filter(|token| continuity.decode(token).is_ok())
        .count();
    println!(
        "SUBQ_EVIDENCE {{\"experiment\":\"parallel_tools\",\"same_response_calls\":{},\"continuity_tokens\":{},\"continuity_decoded\":{},\"response_id_observed\":{},\"classification\":\"calls_ready_for_round_trip\"}}",
        calls.len(),
        calls.iter().filter(|call| call.continuity.is_some()).count(),
        decoded,
        first.response_id.is_some(),
    );

    let assistant_call_message = Message::new(
        Role::Assistant,
        calls.iter().cloned().map(Part::ToolCall).collect(),
    );
    let mut result_parts = Vec::new();
    for call in &calls {
        let value = match call.name.as_str() {
            "lookup_left" => 17,
            "lookup_right" => 25,
            _ => return Err("SubQ returned an undeclared synthetic tool".into()),
        };
        result_parts.push(Part::ToolResult(ToolResultPart::text(
            call.call_id,
            value.to_string(),
        )));
    }
    let first_id = first.response_id.ok_or("SubQ omitted the response ID for tool outputs")?;
    let mut output_request = ModelRequest::new(
        model.reference().clone(),
        vec![
            Message::new(Role::Tool, result_parts),
            Message::user("Now use both synthetic tool results, add them, and reply with exactly 42."),
        ],
    );
    output_request.params.max_output_tokens = Some(512);
    output_request.params.tool_choice = Some(ToolChoice::None);
    output_request.reasoning = ReasoningRequest::Effort(ReasoningEffort::Low);
    let output_turn = match collect_responses(
        &model,
        output_request,
        Some(ResponsesContinuation::PreviousResponseId(&first_id)),
        std::slice::from_ref(&assistant_call_message),
        &mut conversation_ids,
    )
    .await
    {
        Ok(turn) => turn,
        Err(error) => {
            println!(
                "SUBQ_EVIDENCE {{\"experiment\":\"parallel_tools\",\"stage\":\"function_outputs\",\"error_class\":\"{}\",\"classification\":\"continuation_error\"}}",
                error_class(error.as_ref()),
            );
            return Err("SubQ function-call outputs were rejected".into());
        }
    };
    let final_text = Message::new(Role::Assistant, output_turn.parts).text();
    let final_input_tokens = output_turn.usage.input_tokens.unwrap_or_default();
    let final_output_tokens = output_turn.usage.output_tokens.unwrap_or_default();
    if !final_text.contains("42") {
        println!(
            "SUBQ_EVIDENCE {{\"experiment\":\"parallel_tools\",\"stage\":\"final_answer\",\"answer_bytes\":{},\"contains_expected_sum\":false,\"classification\":\"incomplete_final_answer\"}}",
            final_text.len(),
        );
        return Err("SubQ did not finish the parallel tool round trip".into());
    }
    println!(
        "SUBQ_EVIDENCE {{\"experiment\":\"parallel_tools\",\"same_response_calls\":{},\"input_tokens_first_turn\":{input_tokens},\"output_tokens_first_turn\":{output_tokens},\"input_tokens_output_turn\":{final_input_tokens},\"output_tokens_output_turn\":{final_output_tokens},\"final_answer_bytes\":{},\"classification\":\"verified\"}}",
        calls.len(),
        final_text.len(),
    );
    Ok::<(), Box<dyn Error>>(())
    }.await;
    let cleanup = delete_conversations(&profile, &conversation_ids).await;
    match (work, cleanup) {
        (Ok(()), Ok(())) => Ok(()),
        (Err(_), Err(_)) => {
            Err("parallel tool round trip failed and conversation cleanup failed".into())
        }
        (Err(_), Ok(())) => Err("parallel tool round trip did not verify".into()),
        (Ok(()), Err(_)) => Err("failed to delete the parallel tool conversation".into()),
    }
}
