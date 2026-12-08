//! The generation configuration of a request: sampling parameters and the
//! thinking depth.

use norte_core::{ModelRequest, ReasoningEffort, ReasoningRequest};
use norte_http::{Quirk, Quirks};

use super::schema::gemini_schema;
use super::types::{GenerationConfig, ResponseMimeType, ThinkingConfig, ThinkingLevel};

pub(super) fn generation_config(
    request: &ModelRequest,
    reasoning: ReasoningRequest,
    quirks: &Quirks,
) -> GenerationConfig {
    let schema = request.params.output_schema.as_ref().map(gemini_schema);
    GenerationConfig {
        temperature: request.params.temperature,
        top_p: request.params.top_p,
        top_k: request.params.top_k,
        seed: (!quirks.contains(&Quirk::NoSeed))
            .then_some(request.params.seed)
            .flatten(),
        max_output_tokens: request.params.max_output_tokens,
        stop_sequences: if quirks.contains(&Quirk::NoStopSequences) {
            Vec::new()
        } else {
            request.params.stop_sequences.clone()
        },
        response_mime_type: schema.as_ref().map(|_| ResponseMimeType::Json),
        response_schema: schema,
        thinking_config: thinking_config(reasoning),
        response_logprobs: request.params.logprobs.map(|_| true),
        logprobs: request
            .params
            .logprobs
            .filter(|top| *top > 0)
            .map(u32::from),
    }
}

fn thinking_config(request: ReasoningRequest) -> Option<ThinkingConfig> {
    match request {
        ReasoningRequest::Disabled => Some(ThinkingConfig {
            thinking_budget: Some(0),
            thinking_level: None,
            include_thoughts: None,
        }),
        ReasoningRequest::Budget(budget) => Some(ThinkingConfig {
            thinking_budget: Some(i64::from(budget)),
            thinking_level: None,
            include_thoughts: Some(true),
        }),
        ReasoningRequest::Effort(effort) => Some(ThinkingConfig {
            thinking_budget: None,
            thinking_level: Some(effort_name(effort)),
            include_thoughts: Some(true),
        }),
        // `Automatic` and any future mode leave the depth to the model.
        _ => None,
    }
}

fn effort_name(effort: ReasoningEffort) -> ThinkingLevel {
    match effort {
        ReasoningEffort::Minimal => ThinkingLevel::Minimal,
        ReasoningEffort::Low => ThinkingLevel::Low,
        // Gemini has no level above `HIGH`, so the top ends use its ceiling.
        ReasoningEffort::High | ReasoningEffort::XHigh | ReasoningEffort::Max => {
            ThinkingLevel::High
        }
        // `Medium` and any future level default to the balanced depth.
        _ => ThinkingLevel::Medium,
    }
}
