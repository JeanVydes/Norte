//! Native loopback stream contract; the peer scripts wire bytes, not model events.
#![cfg(not(target_arch = "wasm32"))]

use futures_util::StreamExt;
use norte::{
    anthropic::{AnthropicMessages, WIRE_MESSAGES},
    http::{AuthScheme, Endpoint, GenerationWire, ServiceBinding, SseDecoder, VendorProfile},
    openai::{OpenAiChat, OpenAiResponses, WIRE_CHAT, presets::responses},
    testing::{
        files_server::{Answer, Server},
        text_capabilities,
    },
};
use norte_core::{
    FinishReason, GenerationCapabilities, Message, Model, ModelRef, ModelRequest,
    ProviderErrorKind, Result, StreamEvent,
};
use serde::Serialize;
use std::{error::Error, time::Duration};

const TEXT: &str = "café";

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "snake_case")]
enum Ending {
    NativeStop,
    EofBeforeStop,
}

// The same caller checks the actual model event stream on both wire adapters.
async fn assert_contract(model: &dyn Model, ending: Ending) -> Result<()> {
    let mut request =
        ModelRequest::new(model.reference().clone(), vec![Message::user("Say café.")]);
    request.params.max_output_tokens = Some(16);
    let mut stream = model.stream(request).await?;
    let mut terminal = Vec::new();
    let mut text = String::new();
    while let Some(event) = stream.next().await {
        match event {
            Ok(StreamEvent::TextDelta { text: delta, .. }) => {
                assert!(terminal.is_empty(), "text after a terminal outcome");
                text.push_str(&delta);
            }
            Ok(StreamEvent::Finish(reason)) => terminal.push(Ok(reason)),
            Err(error) => terminal.push(Err(error.provider_kind())),
            _ => {}
        }
    }
    assert_eq!(text, TEXT);
    match ending {
        Ending::NativeStop => assert_eq!(terminal, [Ok(FinishReason::Stop)]),
        Ending::EofBeforeStop => assert_eq!(terminal, [Err(Some(ProviderErrorKind::Decode))]),
    }
    Ok(())
}

#[derive(Serialize)]
struct PassedCase<'a> {
    wire: &'a str,
    ending: Ending,
    split_at: &'a str,
}

async fn check_wire<'a, M, F>(
    wire: &'a str,
    route: &str,
    initial: &[&str],
    final_events: &[&str],
    build: F,
) -> std::result::Result<Vec<PassedCase<'a>>, Box<dyn Error>>
where
    M: GenerationWire + Model,
    F: Fn(norte::http::ModelBinding, GenerationCapabilities) -> Result<M>,
{
    let mut passed = Vec::new();
    for ending in [Ending::NativeStop, Ending::EofBeforeStop] {
        let events = initial.iter().chain(match ending {
            Ending::NativeStop => final_events.iter(),
            Ending::EofBeforeStop => [].iter(),
        });
        let mut body = String::new();
        for value in events.clone() {
            body.push_str("data: ");
            body.push_str(value);
            body.push_str("\r\n\r\n");
        }
        for (split_at, byte) in [
            (
                "inside_utf8",
                body.find('é')
                    .ok_or("fixture has no accented text")?
                    .saturating_add(1),
            ),
            (
                "inside_crlf",
                body.find("\r\n")
                    .ok_or("fixture has no CRLF")?
                    .saturating_add(1),
            ),
        ] {
            // TCP can coalesce writes: also control the exact chunk boundary at
            // the public framer, separately from the end-to-end socket request.
            let (first, second) = body.as_bytes().split_at(byte);
            let mut decoder = SseDecoder::new();
            let payloads = decoder
                .push(first)
                .into_iter()
                .chain(decoder.push(second))
                .map(|event| event.map(|frame| frame.data))
                .collect::<Result<Vec<_>>>()?;
            assert_eq!(payloads, events.clone().copied().collect::<Vec<_>>());
            let mut answer = Answer::bytes(body.as_bytes());
            answer.headers = vec![("content-type".into(), "text/event-stream".into())];
            let peer = Server::start(vec![answer.split_at(byte)]);
            let model: ModelRef = ModelRef::new("fixture".parse()?, "stream-contract".parse()?);
            let profile = VendorProfile::builder()
                .provider(model.provider.clone())
                .wire(wire)
                .base_url(&peer.base)
                .endpoint(Endpoint::Inference, route)
                .build()?;
            let service = ServiceBinding::builder(profile).build()?;
            let adapter = build(service.bind_reference(model)?, text_capabilities())?;
            tokio::time::timeout(Duration::from_secs(5), assert_contract(&adapter, ending))
                .await??;
            assert_eq!(peer.one().path(), format!("/{route}"));
            passed.push(PassedCase {
                wire,
                ending,
                split_at,
            });
        }
    }
    Ok(passed)
}

#[tokio::test]
async fn native_stream_contract() -> std::result::Result<(), Box<dyn Error>> {
    let mut passed = check_wire::<OpenAiChat, _>(
        WIRE_CHAT,
        "chat/completions",
        &[r#"{"choices":[{"index":0,"delta":{"content":"café"},"finish_reason":null}]}"#],
        &[
            r#"{"choices":[{"index":0,"delta":{},"finish_reason":"stop"}]}"#,
            "[DONE]",
        ],
        OpenAiChat::new,
    )
    .await?;
    passed.extend(check_wire::<AnthropicMessages, _>(
        WIRE_MESSAGES, "messages",
        &[r#"{"type":"message_start","message":{"role":"assistant"}}"#,
          r#"{"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}}"#,
          r#"{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"café"}}"#],
        &[r#"{"type":"content_block_stop","index":0}"#,
          r#"{"type":"message_delta","delta":{"stop_reason":"end_turn"}}"#,
          r#"{"type":"message_stop"}"#],
        AnthropicMessages::new,
    ).await?);
    let evidence = serde_json::json!({
        "schema": 1, "operation": "text_streaming", "runtime": "native",
        "transport": "http_loopback", "peer": "scripted_sse", "live_provider": false,
        "os": std::env::consts::OS, "arch": std::env::consts::ARCH,
        "passed": passed,
    });
    println!("\n{evidence}");
    Ok(())
}

/// A provider can close an HTTP stream after visible output but before its
/// terminal event. Exercise the public adapter path so this cannot be reported
/// as a successful finish merely because text was already delivered.
#[tokio::test]
async fn responses_eof_after_text_is_a_terminal_decode_failure() -> Result<()> {
    let mut answer = String::from(
        "data: {\"type\":\"response.output_text.delta\",\"output_index\":0,\"delta\":\"partial\"}\n\n",
    );
    answer.push_str("data: {\"type\":\"response.output_text.delta\",\"output_index\":0,\"delta\":\" answer\"}\n\n");
    let mut response = Answer::bytes(answer.as_bytes());
    response.headers = vec![("content-type".into(), "text/event-stream".into())];
    response.split_at = Some(23);
    let peer = Server::start(vec![response]);

    let profile = VendorProfile::builder()
        .preset(responses()?)
        .auth(AuthScheme::bearer("fixture"))
        .base_url(&peer.base)
        .build()?;
    let model: ModelRef = ModelRef::new("openai".parse()?, "stream-contract".parse()?);
    let service = ServiceBinding::builder(profile).build()?;
    let adapter = OpenAiResponses::new(
        service.bind_reference(model.clone())?,
        GenerationCapabilities::default(),
    )?;
    let mut stream = adapter
        .stream(ModelRequest::new(
            model,
            vec![Message::user("Say a short phrase.")],
        ))
        .await?;

    let mut text = String::new();
    let mut failure = None;
    while let Some(event) = stream.next().await {
        match event {
            Ok(StreamEvent::TextDelta { text: delta, .. }) => text.push_str(&delta),
            Ok(StreamEvent::Finish(_)) => {
                return Err(norte_core::Error::Other(
                    "truncated stream emitted Finish".into(),
                ));
            }
            Err(error) => {
                failure = Some(error);
                break;
            }
            Ok(_) => {}
        }
    }

    assert_eq!(text, "partial answer");
    let error = failure.ok_or(norte_core::Error::Other(
        "truncated stream had no terminal error".into(),
    ))?;
    assert_eq!(error.provider_kind(), Some(ProviderErrorKind::Decode));
    assert!(
        stream.next().await.is_none(),
        "the terminal error is emitted once"
    );
    assert_eq!(peer.one().path(), "/responses");
    Ok(())
}
