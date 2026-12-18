//! Application entry points see only executable core ports; protocol-specific
//! configuration is bound once outside the application functions.
#![cfg(not(target_arch = "wasm32"))]
use norte::{
    GenerationCapabilities, Message, ModelRef, ModelRequest, Result,
    batch::{BatchItem, BatchJob, ItemId, NativeBatch, bind_batch_input},
    http::{HttpClient, ServiceBinding},
    image_inference::{ImageGenerator, ImagePrompt},
    testing::files_server::{Answer, Server},
    token_count::TokenCounter,
};
use std::sync::Arc;

fn preset_profile(
    preset: norte::http::vendor::WirePreset<'_>,
    model: &ModelRef,
    base_url: &str,
    auth: norte::http::AuthScheme,
) -> Result<norte::http::VendorProfile> {
    norte::http::VendorProfile::builder()
        .preset(preset)
        .provider(model.provider.clone())
        .base_url(base_url)
        .auth(auth)
        .build()
}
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
        .generate_image(ImagePrompt::new(model.clone(), "a tree"))
        .await?;
    Ok(result.images.len())
}

#[tokio::test]
async fn one_caller_counts_and_submits_inline_items_through_distinct_wires() -> Result<()> {
    use norte::anthropic::{
        AnthropicMessages, batch::AnthropicBatch, presets as anthropic_presets,
    };
    use norte::gemini::{
        GeminiGenerate,
        batch::{GeminiBatch, GeminiBatchInput, GeminiSubmission},
        presets as gemini_presets,
    };
    let model: ModelRef = ModelRef::new("arbitrary-deployment".parse()?, "selected".parse()?);
    let messages = Server::start(vec![
        Answer::json(r#"{"input_tokens":7}"#),
        Answer::json(
            r#"{"id":"m1","processing_status":"in_progress","request_counts":{"processing":1,"succeeded":0,"errored":0,"canceled":0,"expired":0}}"#,
        ),
    ]);
    let profile = preset_profile(
        anthropic_presets::batch()?,
        &model,
        &messages.base,
        norte::http::AuthScheme::header("x-api-key", "fixture"),
    )?;
    let service = norte::http::ServiceBinding::builder(profile).build()?;
    let m = AnthropicMessages::new(
        service.bind_reference(model.clone())?,
        GenerationCapabilities::default(),
    )?;
    let (tokens, job) =
        count_then_submit(&m, &AnthropicBatch::new(m.clone(), None), &model).await?;
    assert_eq!((tokens, job.reference.id()), (7, "m1"));
    let generate = Server::start(vec![
        Answer::json(r#"{"totalTokens":13}"#),
        Answer::json(r#"{"name":"batches/g1","metadata":{"state":"BATCH_STATE_PENDING"}}"#),
    ]);
    let profile = preset_profile(
        gemini_presets::batch()?,
        &model,
        &generate.base,
        norte::http::AuthScheme::header("x-goog-api-key", "fixture"),
    )?;
    let service = norte::http::ServiceBinding::builder(profile).build()?;
    let g = GeminiGenerate::new(
        service.bind_reference(model.clone())?,
        GenerationCapabilities::default(),
    )?;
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
    use norte::openai::{media_inference::OpenAiMediaInference, presets as openai_presets};
    use norte::stability::StabilityImages;
    let model: ModelRef = ModelRef::new("my-deployment".parse()?, "image-model".parse()?);
    let a = Server::start(vec![Answer::json(
        r#"{"data":[{"b64_json":"iVBORw0KGgo="}]}"#,
    )]);
    let b = Server::start(vec![Answer::bytes(b"\x89PNG\r\n\x1a\n")]);
    let json = preset_profile(
        openai_presets::media()?,
        &model,
        &a.base,
        norte::http::AuthScheme::bearer("fixture"),
    )?;
    let multipart = norte::http::VendorProfile::builder()
        .preset(norte::stability::presets::images()?)
        .auth(norte::http::AuthScheme::bearer("fixture"))
        .provider(model.provider.clone())
        .base_url(&b.base)
        .build()?;
    let http = Arc::new(HttpClient::new()?);
    let x = OpenAiMediaInference::new(
        ServiceBinding::builder(json)
            .transport(http.clone())
            .build()?
            .bind_reference(model.clone())?,
        None,
    )?;
    let y = StabilityImages::new(
        ServiceBinding::builder(multipart)
            .transport(http)
            .build()?
            .bind_reference(model.clone())?,
    )?;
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
