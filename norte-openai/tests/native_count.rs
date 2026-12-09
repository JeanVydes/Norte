//! `CountTokens` shares its prompt with Responses, not Chat's tool wrapper or generation controls.
use norte_core::{
    Capabilities, Message, ModelRef, ModelRequest, Result, ToolKind, ToolSpec,
    token_count::TokenCounter,
};
use norte_http::{Endpoint, WireAdapter};
use norte_openai::{OpenAiChat, OpenAiResponses, openai_chat_profile, openai_responses_profile};
use norte_testing::files_server::{Answer, Server};
use serde_json::{Value, json};

#[tokio::test]
async fn responses_count_sends_the_shared_prompt_but_not_generation_settings() -> Result<()> {
    let server = Server::start(vec![Answer::json(r#"{"input_tokens":27}"#)]);
    let mut profile =
        openai_responses_profile("test")?.with_endpoint(Endpoint::CountTokens, "private/count");
    profile.base_url = server
        .base
        .parse()
        .map_err(|e| norte_core::Error::InvalidInput(format!("fixture URL: {e}")))?;
    let model = ModelRef::new(profile.provider.clone(), "caller-choice".parse()?);
    let caps = Capabilities::builder()
        .tool_kind(ToolKind::Function)
        .build();
    let port = OpenAiResponses::new(model.clone(), profile, caps.clone())?;
    let chat = OpenAiChat::new(model.clone(), openai_chat_profile("unused")?, caps)?;
    let mut req = ModelRequest::new(model, vec![Message::system("rules"), Message::user("look")]);
    req.params.max_output_tokens = Some(5);
    let schema = json!({"type":"object","required":["id"],"properties":{"id":{"type":"string"}}});
    req.tools.push(ToolSpec {
        name: "lookup".parse()?,
        description: "Find one".into(),
        kind: ToolKind::Function,
        parameters: schema.clone(),
        declaration: None,
    });
    req.extensions.insert(
        "openai.responses:conversation.id".parse()?,
        json!("conv_fixture"),
    );
    req.extensions
        .insert("openai.responses:metadata.team".parse()?, json!("test"));
    let generation = port.request_body(&req)?;
    assert_eq!(port.count_input_tokens(&req).await?, 27);
    let seen = server.one();
    assert_eq!(seen.path(), "/private/count");
    assert_eq!(seen.header("authorization"), Some("Bearer test"));
    let count: Value = serde_json::from_slice(&seen.body)?;
    let expected_tool =
        json!({"name":"lookup","description":"Find one","parameters":schema,"strict":false});
    assert_eq!(
        chat.request_body(&req)?["tools"][0],
        json!({"type":"function","function":expected_tool})
    );
    assert_eq!(
        count,
        json!({
            "model":"caller-choice","instructions":"rules",
            "input":[{"type":"message","role":"user","content":[{"type":"input_text","text":"look"}]}],
            "tools":[{"type":"function","name":"lookup","description":"Find one","parameters":schema,"strict":false}],
            "conversation":{"id":"conv_fixture"}
        })
    );
    assert_eq!(generation["tools"], count["tools"]);
    assert_eq!(generation["metadata"]["team"], "test");
    assert_eq!(generation["max_output_tokens"], 5);
    assert_eq!(generation["stream"], true);
    let manifest = |request: &ModelRequest| {
        norte_openai::batch::responses_manifest(
            &port,
            vec![norte_core::batch::BatchItem {
                id: norte_core::batch::ItemId::new("row1")?,
                request: request.clone(),
            }],
        )
    };
    let row = upload_manifest(&port, manifest(&req)?).await?;
    assert_eq!(row["body"]["tools"], count["tools"]);
    assert_eq!(row["body"]["conversation"], count["conversation"]);
    assert_eq!(row["body"]["max_output_tokens"], 5);
    assert_eq!(row["body"]["metadata"], generation["metadata"]);
    assert!(row["body"].get("stream").is_none() && row["body"].get("stream_options").is_none());
    for field in ["stream", "stream_options.include_usage"] {
        let mut invalid = req.clone();
        invalid
            .extensions
            .insert(format!("openai.responses:{field}").parse()?, json!(true));
        assert!(manifest(&invalid).is_err());
    }
    // Shape errors or extension collisions fail before a second network call.
    req.extensions.insert(
        "openai.responses:parallel_tool_calls".parse()?,
        json!("yes"),
    );
    assert!(port.count_input_tokens(&req).await.is_err());
    req.extensions
        .remove(&"openai.responses:parallel_tool_calls".parse()?);
    req.extensions
        .insert("openai.responses:stream".parse()?, json!(false));
    assert!(port.count_input_tokens(&req).await.is_err());
    req.extensions.clear();
    req.messages.push(Message::new(
        norte_core::Role::User,
        vec![norte_core::Part::Extension(norte_core::ExtensionPart {
            namespace: "openai".into(),
            data: json!(42),
        })],
    ));
    assert!(port.count_input_tokens(&req).await.is_err());
    assert_eq!(server.recorded().len(), 1);
    Ok(())
}

/// Assert on the JSONL row actually received inside the Files multipart upload.
async fn upload_manifest(port: &OpenAiResponses, bytes: Vec<u8>) -> Result<Value> {
    use norte_core::{FileSource, FileUploadRequest, MimeType, ProviderFiles};
    use norte_http::HttpClient;
    use norte_openai::OpenAiFiles;
    use std::sync::Arc;

    let server = Server::start(vec![Answer::json(
        r#"{"id":"file-fixture","purpose":"batch"}"#,
    )]);
    let mut profile = port.profile().clone();
    profile.base_url = server
        .base
        .parse()
        .map_err(|e| norte_core::Error::InvalidInput(format!("fixture URL: {e}")))?;
    let file = OpenAiFiles::new(profile, Arc::new(HttpClient::new()?))
        .upload(
            FileUploadRequest::new(
                "batch.jsonl",
                MimeType::new("application/jsonl")?,
                FileSource::Bytes(bytes.into()),
            )
            .with_purpose("batch"),
        )
        .await?;
    assert_eq!(file.reference.id, "file-fixture");
    let sent = server.one();
    assert_eq!(sent.path(), "/files");
    let multipart = sent.body_text();
    let rows = multipart
        .lines()
        .filter(|line| line.starts_with('{'))
        .collect::<Vec<_>>();
    let [row] = rows.as_slice() else {
        return Err(norte_core::Error::Codec(
            "expected exactly one JSONL row in multipart".into(),
        ));
    };
    Ok(serde_json::from_str(row)?)
}
