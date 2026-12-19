//! Provider-neutral stream consumption for runnable generation recipes.

use futures_util::StreamExt;
use norte::{
    Accumulated, Error, Model, ModelRequest, Part, Result, StreamAccumulator, StreamEvent,
    StreamLimits,
};

/// Consumes a model stream into bounded parts and reports neutral events.
pub(super) async fn consume(model: &dyn Model, request: ModelRequest) -> Result<Accumulated> {
    println!("model reference: {:?}", model.reference());
    let mut stream = model.stream(request).await?;
    let mut accumulator = StreamAccumulator::new(StreamLimits::default());

    while let Some(next) = stream.next().await {
        let event = match next {
            Ok(event) => event,
            Err(error) => return Err(recover(accumulator, error)),
        };
        report_event(&event);
        apply_event(model, &mut accumulator, event)?;
    }

    let accumulated = accumulator.finish()?;
    report_result(&accumulated)?;
    Ok(accumulated)
}

fn recover(accumulator: StreamAccumulator, error: Error) -> Error {
    let (partial, rejected) = accumulator.recover();
    eprintln!(
        "stream stopped with recoverable part(s) {:?}; {} incomplete part(s) were rejected",
        partial.parts.iter().map(part_kind).collect::<Vec<_>>(),
        rejected.len()
    );
    error
}

fn report_event(event: &StreamEvent) {
    match event {
        StreamEvent::TextDelta { text, .. } => print!("{text}"),
        StreamEvent::Citation { index, .. } => println!("\ncitation attached to part {index}"),
        StreamEvent::Logprobs { index, entries } => {
            println!("\n{} token logprob(s) for part {index}", entries.len());
        }
        StreamEvent::ResponseMetadata {
            provider_request_id,
            provider_response_id,
            provider_conversation_id,
            resolved_model,
            ..
        } => {
            print_if_present("resolved model", resolved_model.as_deref());
            print_if_present("request id", provider_request_id.as_deref());
            print_if_present("response id", provider_response_id.as_deref());
            print_if_present("conversation id", provider_conversation_id.as_deref());
        }
        _ => {}
    }
}

fn print_if_present(label: &str, value: Option<&str>) {
    if let Some(value) = value {
        println!("\n{label}: {value}");
    }
}

fn apply_event(
    model: &dyn Model,
    accumulator: &mut StreamAccumulator,
    event: StreamEvent,
) -> Result<()> {
    match event {
        StreamEvent::Continuity { index, fragment } => {
            accumulator.merge_continuity(index, fragment, model.continuity())?;
        }
        other => {
            accumulator.apply(other)?;
        }
    }
    Ok(())
}

fn report_result(accumulated: &Accumulated) -> Result<()> {
    if accumulated.finish_reason.is_none() {
        return Err(Error::Codec(
            "model stream ended without a Finish event".to_owned(),
        ));
    }
    println!("\nfinish reason: {:?}", accumulated.finish_reason);
    println!("reported usage: {:?}", accumulated.usage);
    println!(
        "assembled parts: {:?}",
        accumulated.parts.iter().map(part_kind).collect::<Vec<_>>()
    );
    Ok(())
}

fn part_kind(part: &Part) -> &'static str {
    match part {
        Part::Text(_) => "text",
        Part::Reasoning(_) => "reasoning",
        Part::ToolCall(_) => "tool call",
        Part::ToolResult(_) => "tool result",
        Part::ProviderToolCall(_) => "provider tool call",
        Part::ProviderToolResult(_) => "provider tool result",
        Part::Refusal(_) => "refusal",
        Part::Media(_) => "media",
        Part::Extension(_) => "extension",
        _ => "other",
    }
}
