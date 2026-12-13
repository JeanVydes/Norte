use std::error::Error;

use futures_util::StreamExt;
use norte_anthropic::{AnthropicMessages, WIRE_MESSAGES};
use norte_core::{GenerationCapabilities, FinishReason, ModelRef, StreamEvent, Usage};
use norte_gemini::{GeminiGenerate, WIRE_GENERATE};
use norte_http::{Endpoint, ServiceBinding, SseEvent, SseStream, VendorProfile, GenerationWire};
use norte_openai::{OpenAiChat, OpenAiResponses, WIRE_CHAT, WIRE_RESPONSES};
use serde::Serialize;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
struct SemanticResult {
    text: String,
    input_tokens: Option<u64>,
    output_tokens: Option<u64>,
    finish: Option<String>,
}

#[derive(Serialize)]
struct Record {
    fixture: &'static str,
    wire: &'static str,
    expected: SemanticResult,
    actual: SemanticResult,
    passed: bool,
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), Box<dyn Error>> {
    let cases = [
        (
            "openai-responses",
            "openai",
            WIRE_RESPONSES,
            "https://api.openai.com/v1",
            "gpt-5",
            responses_events(),
            Decoder::Responses,
        ),
        (
            "openai-chat",
            "openai",
            WIRE_CHAT,
            "https://api.openai.com/v1",
            "gpt-4o",
            chat_events(),
            Decoder::Chat,
        ),
        (
            "anthropic-messages",
            "anthropic",
            WIRE_MESSAGES,
            "https://api.anthropic.com/v1",
            "claude-sonnet-4",
            anthropic_events(),
            Decoder::Anthropic,
        ),
        (
            "gemini-generate",
            "google",
            WIRE_GENERATE,
            "https://generativelanguage.googleapis.com/v1beta",
            "gemini-2.5-pro",
            gemini_events(),
            Decoder::Gemini,
        ),
    ];

    let mut failed = false;
    for (name, provider, family, base_url, model, events, decoder) in cases {
        let (endpoint, route) = match decoder {
            Decoder::Responses => (Endpoint::Responses, "responses"),
            Decoder::Chat => (Endpoint::Inference, "chat/completions"),
            Decoder::Anthropic => (Endpoint::Inference, "messages"),
            Decoder::Gemini => (
                Endpoint::Inference,
                "models/{model}:streamGenerateContent?alt=sse",
            ),
        };
        let profile = VendorProfile::builder()
            .provider(provider)
            .wire(family)
            .base_url(base_url)
            .endpoint(endpoint, route)
            .build()?;
        let binding = ServiceBinding::builder(profile).build()?.bind_model(model)?;
        let reference = binding.reference().clone();
        let stream = match decoder {
            Decoder::Responses => {
                let adapter = OpenAiResponses::new(binding, GenerationCapabilities::default())?;
                adapter.decode_stream(stream_of(events))
            }
            Decoder::Chat => {
                let adapter = OpenAiChat::new(binding, GenerationCapabilities::default())?;
                adapter.decode_stream(stream_of(events))
            }
            Decoder::Anthropic => {
                let adapter = AnthropicMessages::new(binding, GenerationCapabilities::default())?;
                adapter.decode_stream(stream_of(events))
            }
            Decoder::Gemini => {
                let adapter = GeminiGenerate::new(binding, GenerationCapabilities::default())?;
                adapter.decode_stream(stream_of(events))
            }
        };
        let actual = canonicalize(stream).await?;
        let expected = SemanticResult {
            text: "BLUE".to_owned(),
            input_tokens: Some(10),
            output_tokens: Some(2),
            finish: Some("stop".to_owned()),
        };
        let passed = actual == expected;
        failed |= !passed;
        println!(
            "{}",
            serde_json::to_string(&Record {
                fixture: "synthetic-blue-v1",
                wire: name,
                expected,
                actual,
                passed,
            })?
        );
    }

    if failed {
        return Err("one or more wire decoders differed from the shared semantic result".into());
    }
    Ok(())
}

enum Decoder {
    Responses,
    Chat,
    Anthropic,
    Gemini,
}

async fn canonicalize(
    mut stream: norte_core::ModelStream,
) -> Result<SemanticResult, Box<dyn Error>> {
    let mut result = SemanticResult {
        text: String::new(),
        input_tokens: None,
        output_tokens: None,
        finish: None,
    };
    while let Some(event) = stream.next().await {
        match event? {
            StreamEvent::TextDelta { text, .. } => result.text.push_str(&text),
            StreamEvent::Usage(Usage {
                input_tokens,
                output_tokens,
                ..
            }) => {
                result.input_tokens = input_tokens.or(result.input_tokens);
                result.output_tokens = output_tokens.or(result.output_tokens);
            }
            StreamEvent::Finish(reason) => result.finish = Some(finish_name(&reason)),
            _ => {}
        }
    }
    Ok(result)
}

fn finish_name(reason: &FinishReason) -> String {
    match reason {
        FinishReason::Stop => "stop".to_owned(),
        other => format!("other:{other:?}"),
    }
}

fn stream_of(data: &[&str]) -> SseStream {
    let events: Vec<norte_core::Result<SseEvent>> = data
        .iter()
        .map(|data| {
            Ok(SseEvent {
                data: (*data).to_owned(),
                ..SseEvent::default()
            })
        })
        .collect();
    Box::pin(futures_util::stream::iter(events))
}

fn responses_events() -> &'static [&'static str] {
    &[
        r#"{"type":"response.output_text.delta","output_index":0,"delta":"BLUE"}"#,
        r#"{"type":"response.completed","response":{"status":"completed","usage":{"input_tokens":10,"output_tokens":2}}}"#,
    ]
}

fn chat_events() -> &'static [&'static str] {
    &[
        r#"{"choices":[{"index":0,"delta":{"content":"BLUE"},"finish_reason":null}]}"#,
        r#"{"choices":[{"index":0,"delta":{},"finish_reason":"stop"}]}"#,
        r#"{"choices":[],"usage":{"prompt_tokens":10,"completion_tokens":2}}"#,
        "[DONE]",
    ]
}

fn anthropic_events() -> &'static [&'static str] {
    &[
        r#"{"type":"message_start","message":{"usage":{"input_tokens":10}}}"#,
        r#"{"type":"content_block_start","index":0,"content_block":{"type":"text"}}"#,
        r#"{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"BLUE"}}"#,
        r#"{"type":"content_block_stop","index":0}"#,
        r#"{"type":"message_delta","delta":{"stop_reason":"end_turn"},"usage":{"output_tokens":2}}"#,
        r#"{"type":"message_stop"}"#,
    ]
}

fn gemini_events() -> &'static [&'static str] {
    &[
        r#"{"candidates":[{"content":{"role":"model","parts":[{"text":"BLUE"}]},"finishReason":"STOP"}],"usageMetadata":{"promptTokenCount":10,"candidatesTokenCount":2}}"#,
    ]
}
