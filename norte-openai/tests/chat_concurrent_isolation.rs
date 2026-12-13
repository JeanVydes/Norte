//! Deterministic concurrent Chat calls with deliberately reordered responses.

use std::{
    future::Future,
    pin::Pin,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};

use bytes::Bytes;
use futures_util::TryStreamExt;
use norte_core::{
    GenerationCapabilities, Message, Model, ModelId, ModelRef, ModelRequest, ProviderId, Result,
    StreamEvent,
};
use norte_http::{
    Body, BodyStream, Endpoint, HttpHead, HttpRequest, HttpResponse, HttpTransport, ServiceBinding,
    VendorProfile,
};
use norte_openai::{OpenAiChat, WIRE_CHAT};
use serde_json::{Value, json};

#[derive(Clone, Default)]
struct IsolatedResponses {
    active: Arc<AtomicUsize>,
    maximum_active: Arc<AtomicUsize>,
}

impl HttpTransport for IsolatedResponses {
    fn send(
        &self,
        request: HttpRequest,
    ) -> Pin<Box<dyn Future<Output = Result<HttpResponse>> + Send + '_>> {
        let prompt = match request.body {
            Body::Bytes { bytes, .. } => serde_json::from_slice::<Value>(&bytes)
                .map_err(|error| norte_core::Error::Codec(error.to_string()))
                .and_then(|body| {
                    body.get("messages")
                        .and_then(Value::as_array)
                        .and_then(|messages| messages.first())
                        .and_then(|message| message.get("content"))
                        .and_then(Value::as_str)
                        .map(str::to_owned)
                        .ok_or_else(|| {
                            norte_core::Error::Codec(
                                "fixture request omitted user content".to_owned(),
                            )
                        })
                }),
            _ => Err(norte_core::Error::Codec(
                "fixture expected a buffered Chat JSON body".to_owned(),
            )),
        };
        let prompt = match prompt {
            Ok(prompt) => prompt,
            Err(error) => return Box::pin(async move { Err(error) }),
        };
        let (delay, id, text, input_tokens, output_tokens) = match prompt.as_str() {
            "slow" => (Duration::from_millis(30), "resp-slow", "SLOW", 11, 2),
            "fast" => (Duration::from_millis(1), "resp-fast", "FAST", 23, 4),
            _ => {
                return Box::pin(async {
                    Err(norte_core::Error::InvalidInput(
                        "unexpected deterministic fixture prompt".to_owned(),
                    ))
                });
            }
        };
        let active = Arc::clone(&self.active);
        let maximum_active = Arc::clone(&self.maximum_active);
        Box::pin(async move {
            let current = active.fetch_add(1, Ordering::SeqCst).saturating_add(1);
            maximum_active.fetch_max(current, Ordering::SeqCst);
            tokio::time::sleep(delay).await;
            active.fetch_sub(1, Ordering::SeqCst);

            let response_body = [
                format!(
                    "data: {}\n\n",
                    json!({
                        "id": id,
                        "choices": [{
                            "index": 0,
                            "delta": {"content": text},
                            "finish_reason": "stop"
                        }]
                    })
                ),
                format!(
                    "data: {}\n\n",
                    json!({
                        "id": id,
                        "choices": [],
                        "usage": {
                            "prompt_tokens": input_tokens,
                            "completion_tokens": output_tokens
                        }
                    })
                ),
                "data: [DONE]\n\n".to_owned(),
            ]
            .concat();
            let body: BodyStream = Box::pin(futures_util::stream::once(async move {
                Ok::<_, norte_core::Error>(Bytes::from(response_body))
            }));
            Ok(HttpResponse {
                head: HttpHead {
                    status: 200,
                    ..HttpHead::default()
                },
                body,
            })
        })
    }
}

#[tokio::test]
async fn concurrent_requests_keep_text_ids_and_usage_attached_to_their_request() -> Result<()> {
    let provider = ProviderId::new("fixture")?;
    let wire = norte_core::WireFamily::new(WIRE_CHAT)?;
    let reference = ModelRef::new(provider.clone(), ModelId::new("fixture-model")?);
    let profile = VendorProfile::builder()
        .provider(provider)
        .wire(wire)
        .base_url("https://fixture.invalid/v1")
        .endpoint(Endpoint::Inference, "chat/completions")
        .build()?;
    let transport = Arc::new(IsolatedResponses::default());
    let service = ServiceBinding::builder(profile)
        .transport(transport.clone())
        .build()?;
    let model = OpenAiChat::new(
        service.bind_reference(reference.clone())?,
        GenerationCapabilities::default(),
    )?;

    let (slow_stream, fast_stream) = tokio::join!(
        model.stream(ModelRequest::new(
            reference.clone(),
            vec![Message::user("slow")]
        )),
        model.stream(ModelRequest::new(reference, vec![Message::user("fast")]))
    );
    let (slow_stream, fast_stream) = (slow_stream?, fast_stream?);
    let (slow_events, fast_events) = tokio::join!(
        slow_stream.try_collect::<Vec<_>>(),
        fast_stream.try_collect::<Vec<_>>()
    );

    assert_events(&slow_events?, "SLOW", "resp-slow", 11, 2);
    assert_events(&fast_events?, "FAST", "resp-fast", 23, 4);
    assert_eq!(transport.maximum_active.load(Ordering::SeqCst), 2);
    Ok(())
}

fn assert_events(
    events: &[StreamEvent],
    expected_text: &str,
    expected_id: &str,
    expected_input_tokens: u64,
    expected_output_tokens: u64,
) {
    let text: String = events
        .iter()
        .filter_map(|event| match event {
            StreamEvent::TextDelta { text, .. } => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(text, expected_text);
    assert!(events.iter().any(|event| matches!(
        event,
        StreamEvent::ResponseMetadata {
            provider_response_id: Some(id),
            ..
        } if id == expected_id
    )));
    let usage = events.iter().find_map(|event| match event {
        StreamEvent::Usage(usage) => Some((usage.input_tokens, usage.output_tokens)),
        _ => None,
    });
    assert_eq!(
        usage,
        Some((Some(expected_input_tokens), Some(expected_output_tokens)))
    );
}
