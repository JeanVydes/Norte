//! Compare native batch rows with the same adapter's actual POST on a loopback socket.
use std::{num::NonZeroUsize, sync::Arc};

use norte_core::{
    EmbeddingCapabilities, EmbeddingModel, EmbeddingRequest, Error, GenerationCapabilities,
    Message, Modality, ModalityLimits, Model, ModelRef, ModelRequest, Part, Result,
    batch::{BatchItem, ItemId},
    moderation::{ModerationInput, ModerationPart, Moderator},
};
use norte_http::{
    Endpoint, HttpClient, ServiceBinding, VendorProfile, ported::binding::JsonBinding,
};
use norte_openai::{
    OpenAiChat, OpenAiEmbeddings,
    batch::{
        chat_manifest, chat_manifest_with_limit, embeddings_manifest, moderation_manifest,
        moderation_manifest_with_limit,
    },
    moderation::OpenAiModerator,
    presets::{chat, embeddings},
};
use norte_testing::files_server::{Answer, Server};
use serde_json::{Value, json};

fn item<R>(id: &str, request: R) -> Result<BatchItem<R>> {
    Ok(BatchItem {
        id: ItemId::new(id)?,
        request,
    })
}

fn host_model(profile: &VendorProfile) -> Result<ModelRef> {
    Ok(ModelRef::new(
        profile.provider().clone(),
        "host-selected".parse()?,
    ))
}

fn chat_profile() -> Result<VendorProfile> {
    VendorProfile::builder()
        .preset(chat()?)
        .auth(norte_http::AuthScheme::bearer("test"))
        .build()
}

fn embeddings_profile() -> Result<VendorProfile> {
    VendorProfile::builder()
        .preset(embeddings()?)
        .auth(norte_http::AuthScheme::bearer("test"))
        .build()
}

fn row(bytes: &[u8], selector: &str) -> Result<Value> {
    #[derive(serde::Deserialize)]
    struct ObservedRow {
        custom_id: String,
        method: String,
        url: String,
        body: Value,
    }
    let payload = bytes
        .strip_suffix(b"\n")
        .ok_or_else(|| Error::Codec("missing JSONL newline".into()))?;
    assert!(!payload.contains(&b'\n'));
    let line: ObservedRow = serde_json::from_slice(payload)?;
    assert_eq!(line.custom_id, "row");
    assert_eq!(line.method, "POST");
    assert_eq!(line.url, selector);
    Ok(line.body)
}

#[tokio::test]
async fn chat_matches_the_real_post_except_for_stream_controls() -> Result<()> {
    let mut answer = Answer::status("200 OK").with_header("content-type", "text/event-stream");
    answer.body = b"data: [DONE]\n\n".to_vec();
    let server = Server::start(vec![answer]);
    let profile = chat_profile()?
        .into_builder()
        .endpoint(Endpoint::Inference, "custom/chat")
        .base_url(&server.base)
        .build()?;
    let binding = ServiceBinding::builder(profile)
        .build()?
        .bind_model("host-selected")?;
    let model = binding.reference().clone();
    let chat = OpenAiChat::new(binding, GenerationCapabilities::default())?;
    let mut request = ModelRequest::new(model, vec![Message::user("a\nb")]);
    request
        .extensions
        .insert("openai.chat:gateway.flag".parse()?, json!(false));
    request
        .extensions
        .insert("another.wire:stream".parse()?, json!(true));
    // This explicit annotation is source compatibility for the pre-generic envelope.
    let entry: BatchItem = item("row", request.clone())?;
    let body = row(&chat_manifest(&chat, vec![entry])?, "/v1/chat/completions")?;
    drop(chat.stream(request).await?);
    let actual = server.one();
    assert_eq!(actual.path(), "/custom/chat");
    let mut posted: serde_json::Map<String, Value> = serde_json::from_slice(&actual.body)?;
    assert_eq!(posted.remove("stream"), Some(json!(true)));
    assert_eq!(
        posted.remove("stream_options"),
        Some(json!({"include_usage":true}))
    );
    assert_eq!(body, Value::Object(posted));
    assert_eq!(body["gateway"]["flag"], false);
    Ok(())
}

fn embedding(profile: VendorProfile) -> Result<OpenAiEmbeddings> {
    let caps = EmbeddingCapabilities::builder()
        .input_limits(Modality::Text, ModalityLimits::default())
        .supports_dimensions(true)
        .build()?;
    let binding = ServiceBinding::builder(profile)
        .build()?
        .bind_model("host-selected")?;
    OpenAiEmbeddings::new(binding, caps)
}

#[tokio::test]
async fn embeddings_match_the_real_post_with_multiple_inputs_and_dimensions() -> Result<()> {
    let server = Server::start(vec![Answer::json(
        r#"{"data":[{"index":0,"embedding":[1.0]},{"index":1,"embedding":[0.5]}]}"#,
    )]);
    let profile = embeddings_profile()?
        .into_builder()
        .endpoint(Endpoint::Embedding, "custom/embedding")
        .base_url(&server.base)
        .build()?;
    let port = embedding(profile)?;
    let mut request = EmbeddingRequest::new(
        port.reference().clone(),
        vec![vec![Part::text("one")], vec![Part::text("two")]],
    );
    request.dimensions = Some(1);
    let body = row(
        &embeddings_manifest(&port, vec![item("row", request.clone())?])?,
        "/v1/embeddings",
    )?;
    assert_eq!(port.embed(request).await?.embeddings.len(), 2);
    let actual = server.one();
    assert_eq!(actual.path(), "/custom/embedding");
    assert_eq!(body, serde_json::from_slice::<Value>(&actual.body)?);
    assert_eq!(
        body,
        json!({"input":["one","two"],"model":"host-selected","dimensions":1})
    );
    Ok(())
}

fn binding(profile: VendorProfile, limit: usize) -> Result<JsonBinding> {
    Ok(JsonBinding::new(
        ServiceBinding::builder(profile)
            .transport(Arc::new(HttpClient::new()?))
            .build()?
            .bind_model("host-selected")?,
        NonZeroUsize::new(limit).ok_or_else(|| Error::InvalidInput("zero fixture bound".into()))?,
    ))
}

#[tokio::test]
async fn moderation_matches_the_real_post_with_joint_evidence() -> Result<()> {
    let server = Server::start(vec![Answer::json(
        r#"{"id":"assessment","model":"host-selected","results":[{"flagged":false,"categories":{},"category_scores":{}}]}"#,
    )]);
    let profile = chat_profile()?
        .into_builder()
        .endpoint(Endpoint::Moderation, "custom/moderation")
        .base_url(&server.base)
        .build()?;
    let port = OpenAiModerator::new(binding(profile, 4096)?)?;
    let request = || {
        ModerationInput::Multimodal(vec![
            ModerationPart::Text("alpha".into()),
            ModerationPart::Text("beta".into()),
        ])
    };
    let body = row(
        &moderation_manifest(&port, vec![item("row", request())?])?,
        "/v1/moderations",
    )?;
    assert_eq!(port.moderate(request()).await?.results.len(), 1);
    let actual = server.one();
    assert_eq!(actual.path(), "/custom/moderation");
    assert_eq!(body, serde_json::from_slice::<Value>(&actual.body)?);
    assert_eq!(
        body["input"],
        json!([{"type":"text","text":"alpha"},{"type":"text","text":"beta"}])
    );
    Ok(())
}

#[test]
fn chat_limits_correlation_and_reserved_extensions_fail_closed() -> Result<()> {
    let profile = chat_profile()?;
    let model = host_model(&profile)?;
    let port = OpenAiChat::new(
        ServiceBinding::builder(profile)
            .build()?
            .bind_reference(model.clone())?,
        GenerationCapabilities::default(),
    )?;
    let base = ModelRequest::new(model, vec![Message::user("hello")]);
    assert!(chat_manifest(&port, vec![]).is_err());
    assert!(
        chat_manifest(
            &port,
            vec![item("same", base.clone())?, item("same", base.clone())?]
        )
        .is_err()
    );
    assert!(matches!(
        chat_manifest_with_limit(&port, vec![item("row", base.clone())?], 16),
        Err(Error::LimitExceeded { .. })
    ));
    for path in ["stream", "stream_options.include_usage"] {
        let mut request = base.clone();
        request
            .extensions
            .insert(format!("openai.chat:{path}").parse()?, json!(false));
        assert!(matches!(
            chat_manifest(&port, vec![item("row", request)?]),
            Err(Error::Capability { .. })
        ));
    }
    let mut wrong = base;
    wrong.model.model = "wrong".parse()?;
    assert!(matches!(
        chat_manifest(&port, vec![item("row", wrong)?]),
        Err(Error::InvalidInput(_))
    ));
    Ok(())
}

#[test]
fn embedding_cap_is_total_inputs_not_rows_and_extensions_cannot_restore_streaming() -> Result<()> {
    let port = embedding(embeddings_profile()?)?;
    let first = EmbeddingRequest::new(port.reference().clone(), vec![vec![Part::text("ok")]]);
    assert_eq!(
        row(
            &embeddings_manifest(&port, vec![item("row", first.clone())?])?,
            "/v1/embeddings"
        )?["input"],
        "ok"
    );
    // Every individual row has valid text and stays within the native per-request array width.
    let batch = |extra: bool| -> Result<Vec<BatchItem<EmbeddingRequest>>> {
        let mut items = Vec::new();
        for i in 0..50 {
            let request =
                EmbeddingRequest::new(port.reference().clone(), vec![vec![Part::text("x")]; 1000]);
            items.push(item(&format!("row-{i}"), request)?);
        }
        if extra {
            items.push(item("overflow", first.clone())?);
        }
        Ok(items)
    };
    assert!(embeddings_manifest(&port, batch(false)?).is_ok());
    assert!(matches!(
        embeddings_manifest(&port, batch(true)?),
        Err(Error::LimitExceeded { limit: 50_000, .. })
    ));
    let mut rejected = first;
    rejected.extensions.insert(
        "openai.embeddings:stream_options.include_usage".parse()?,
        json!(false),
    );
    assert!(matches!(
        embeddings_manifest(&port, vec![item("row", rejected)?]),
        Err(Error::Capability { .. })
    ));
    Ok(())
}

#[test]
fn moderation_retains_adapter_policy_and_both_size_budgets() -> Result<()> {
    let profile = chat_profile()?
        .into_builder()
        .endpoint(Endpoint::Moderation, "custom/moderation")
        .build()?;
    let port = OpenAiModerator::text_only(binding(profile, 256)?)?;
    let texts = || ModerationInput::Texts(vec!["hello".into()]);
    assert!(
        moderation_manifest(
            &port,
            vec![item(
                "row",
                ModerationInput::Multimodal(vec![ModerationPart::Text("x".into())])
            )?]
        )
        .is_err()
    );
    assert!(
        moderation_manifest(&port, vec![item("row", ModerationInput::Chats(vec![]))?]).is_err()
    );
    assert!(matches!(
        moderation_manifest(
            &port,
            vec![item("row", ModerationInput::Texts(vec!["x".repeat(257)]))?]
        ),
        Err(Error::LimitExceeded { .. })
    ));
    // The evidence itself fits; JSON escaping makes the bound adapter's POST exceed 256.
    assert!(matches!(
        moderation_manifest(
            &port,
            vec![item("row", ModerationInput::Texts(vec!["\n".repeat(150)]))?]
        ),
        Err(Error::LimitExceeded { .. })
    ));
    let exact = moderation_manifest(&port, vec![item("row", texts())?])?;
    assert_eq!(
        exact,
        moderation_manifest_with_limit(&port, vec![item("row", texts())?], exact.len())?
    );
    assert!(matches!(
        moderation_manifest_with_limit(
            &port,
            vec![item("row", texts())?],
            exact.len().saturating_sub(1)
        ),
        Err(Error::LimitExceeded { .. })
    ));
    Ok(())
}
