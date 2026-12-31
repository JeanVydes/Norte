use super::*;
use norte_core::{MediaFile, MediaKind, MimeType, ProviderFileRef, ProviderId};

#[test]
fn an_inference_request_uses_the_reported_uri_not_the_administrative_name() -> Result<()> {
    let mut reference = ProviderFileRef::new(ProviderId::new("google")?, "files/abc");
    let part = |reference| {
        MediaPart::new(
            MediaKind::Audio,
            MediaSource::ProviderFile(MediaFile {
                reference,
                expires_at: None,
                blob: None,
            }),
            MimeType::new("audio/mpeg").expect("mime"),
        )
    };
    assert!(matches!(
        media_part(&part(reference.clone())),
        Err(Error::InvalidInput(_))
    ));
    reference.inference_uri = Some("https://media.example/document/opaque".to_owned());
    let WirePart::FileData(wire) = media_part(&part(reference))? else {
        panic!("expected fileData");
    };
    assert_eq!(
        wire.file_data.file_uri,
        "https://media.example/document/opaque"
    );
    Ok(())
}

#[test]
fn foreign_continuity_falls_back_on_text_and_tool_call_and_blocks_mid_loop() -> Result<()> {
    use norte_core::{CallId, ContinuityAdapter, ReasoningPart, ReasoningVisibility, ToolCallPart};

    let target = ModelRef::new(ProviderId::new("google")?, "gemini-2.5-pro".parse()?);
    let source = ModelRef::new(ProviderId::new("google")?, "gemini-2.5-flash".parse()?);
    let wire = norte_core::WireFamily::new(crate::WIRE_GENERATE)?;
    let target_cont = GeminiContinuity::new(wire.clone(), target.clone());
    let foreign_cont = GeminiContinuity::new(wire, source);

    let foreign_text_tok = foreign_cont.build(&serde_json::json!({
        "text": "hi", "thoughtSignature": "sig"
    }))?;
    let foreign_call_tok = foreign_cont.build(&serde_json::json!({
        "functionCall": { "name": "read", "args": {} }, "thoughtSignature": "sig2"
    }))?;
    let foreign_reason_tok = foreign_cont.build(&serde_json::json!({
        "thought": true, "text": "hmm", "thoughtSignature": "sig3"
    }))?;

    let call_id = CallId::new();
    let finished = vec![
        Message::new(
            Role::Assistant,
            vec![
                Part::Reasoning(ReasoningPart {
                    visibility: ReasoningVisibility::Summary,
                    text: "hmm".to_owned(),
                    continuity: Some(foreign_reason_tok.clone()),
                }),
                Part::Text(norte_core::TextPart {
                    text: "hi".to_owned(),
                    citations: Vec::new(),
                    continuity: Some(foreign_text_tok),
                }),
                Part::ToolCall(ToolCallPart {
                    call_id,
                    name: "read".parse()?,
                    arguments: serde_json::json!({}),
                    continuity: Some(foreign_call_tok),
                }),
            ],
        ),
        Message::tool(vec![norte_core::ToolResultPart::text(call_id, "done")]),
    ];
    let names = super::call_names(&target_cont, &finished);
    let contents = build_contents(&target, &target_cont, &names, &finished, None)?;
    assert!(matches!(contents[0].parts[0], WirePart::Text(_)));
    assert!(matches!(contents[0].parts[1], WirePart::FunctionCall(_)));

    let open = vec![Message::new(
        Role::Assistant,
        vec![
            Part::Reasoning(ReasoningPart {
                visibility: ReasoningVisibility::Summary,
                text: "hmm".to_owned(),
                continuity: Some(foreign_reason_tok),
            }),
            Part::ToolCall(ToolCallPart {
                call_id: CallId::new(),
                name: "read".parse()?,
                arguments: serde_json::json!({}),
                continuity: None,
            }),
        ],
    )];
    let err = build_contents(&target, &target_cont, &CallNames::new(), &open, None)
        .expect_err("mid-tool-loop foreign token must block");
    assert!(matches!(err, Error::ContinuityBlocked(_)));
    Ok(())
}
