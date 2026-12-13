use super::*;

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
