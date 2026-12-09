//! Application entry points see only executable core ports; protocol-specific
//! configuration is bound once outside the application functions.
#![cfg(not(target_arch = "wasm32"))]
use norte::{
    Capabilities, Message, ModelRef, ModelRequest, Result,
    batch::{BatchItem, BatchJob, ItemId, NativeBatch, bind_batch_input},
    http::{HttpClient, WireAdapter},
    image_inference::{ImageGenerator, ImagePrompt, ImageRendering},
    testing::files_server::{Answer, Server},
    token_count::TokenCounter,
};
use std::{num::NonZeroU32, sync::Arc};
async fn count_then_submit(
    count: &dyn TokenCounter,
    submit: &dyn NativeBatch<Input = Vec<BatchItem>>,
    model: &ModelRef,
) -> Result<(u64, BatchJob)> {
    let request = ModelRequest::new(model.clone(), vec![Message::user("one")]);
    let tokens = count.count_input_tokens(&request).await?;
    let job = submit
        .submit(vec![BatchItem {
            id: ItemId::new("record")?,
            request,
        }])
        .await?;
    Ok((tokens, job))
}
async fn draw(port: &dyn ImageGenerator, model: &ModelRef) -> Result<usize> {
    let result = port
        .generate_image(ImagePrompt {
            model: model.clone(),
            prompt: "a tree".into(),
            size: None,
            count: NonZeroU32::MIN,
            rendering: ImageRendering::default(),
        })
        .await?;
    Ok(result.images.len())
}

#[tokio::test]
async fn one_caller_counts_and_submits_inline_items_through_distinct_wires() -> Result<()> {
    use norte::anthropic::{
        AnthropicMessages, batch::AnthropicBatch, presets::anthropic_batch_preset,
    };
    use norte::gemini::{
        GeminiGenerate,
        batch::{GeminiBatch, GeminiBatchInput, GeminiSubmission},
        presets::gemini_batch_preset,
    };
    let model: ModelRef = "arbitrary-deployment/selected".parse()?;
    let messages = Server::start(vec![
        Answer::json(r#"{"input_tokens":7}"#),
        Answer::json(
            r#"{"id":"m1","processing_status":"in_progress","request_counts":{"processing":1,"succeeded":0,"errored":0,"canceled":0,"expired":0}}"#,
        ),
    ]);
    // This host binds exactly the two operations its application uses.
    let mut profile = anthropic_batch_preset()?
        .profile(norte::http::AuthScheme::header("x-api-key", "fixture"))?
        .with_endpoint(norte::http::Endpoint::CountTokens, "messages/count_tokens");
    profile.provider = model.provider.clone();
    profile.base_url = messages.base.parse().expect("local URL");
    let m = AnthropicMessages::new(model.clone(), profile, Capabilities::default())?;
    let (tokens, job) =
        count_then_submit(&m, &AnthropicBatch::new(m.clone(), None), &model).await?;
    assert_eq!((tokens, job.reference.id()), (7, "m1"));
    let generate = Server::start(vec![
        Answer::json(r#"{"totalTokens":13}"#),
        Answer::json(r#"{"name":"batches/g1","metadata":{"state":"BATCH_STATE_PENDING"}}"#),
    ]);
    let mut profile = gemini_batch_preset()?
        .profile(norte::http::AuthScheme::header("x-goog-api-key", "fixture"))?
        .with_endpoint(
            norte::http::Endpoint::CountTokens,
            "models/{model}:countTokens",
        );
    profile.provider = model.provider.clone();
    profile.base_url = generate.base.parse().expect("local URL");
    let g = GeminiGenerate::new(model.clone(), profile, Capabilities::default())?;
    let inline = bind_batch_input(GeminiBatch::new(g.clone(), None), |items| {
        Ok(GeminiSubmission {
            display_name: "fixture job".into(),
            input: GeminiBatchInput::Inline(items),
        })
    });
    let (tokens, job) = count_then_submit(&g, &inline, &model).await?;
    assert_eq!((tokens, job.reference.id()), (13, "batches/g1"));
    assert_eq!(messages.recorded().len(), 2);
    assert_eq!(generate.recorded().len(), 2);
    Ok(())
}

#[tokio::test]
async fn one_caller_generates_an_image_on_json_and_multipart_wires() -> Result<()> {
    use norte::openai::{media_inference::OpenAiMediaInference, presets::openai_images_preset};
    use norte::stability::{StabilityImages, profile};
    let model: ModelRef = "my-deployment/image-model".parse()?;
    let a = Server::start(vec![Answer::json(
        r#"{"data":[{"b64_json":"iVBORw0KGgo="}]}"#,
    )]);
    let b = Server::start(vec![Answer::bytes(b"\x89PNG\r\n\x1a\n")]);
    let mut json = openai_images_preset()?.profile(norte::http::AuthScheme::bearer("fixture"))?;
    json.provider = model.provider.clone();
    json.base_url = a.base.parse().expect("fixture");
    let mut multipart = profile("fixture")?;
    multipart.provider = model.provider.clone();
    multipart.base_url = b.base.parse().expect("fixture");
    let http = Arc::new(HttpClient::new()?);
    let x = OpenAiMediaInference::new(model.clone(), json, http.clone(), None)?;
    let y = StabilityImages::new(model.clone(), multipart, http)?;
    for port in [&x as &dyn ImageGenerator, &y] {
        assert_eq!(draw(port, &model).await?, 1);
    }
    assert!(a.one().body_text().contains("prompt"));
    assert!(b.one().body_text().contains("name=\"prompt\""));
    Ok(())
}

#[path = "injected_ports/batch_results.rs"]
mod batch_results;

#[path = "injected_ports/generation_edges.rs"]
mod generation_edges;

#[path = "injected_ports/batch_scope.rs"]
mod batch_scope;
