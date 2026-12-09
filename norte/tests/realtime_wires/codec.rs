//! Public wire codec contract checks without a socket.
use super::{Cmd, Error, Event, LiveOutput, ModelRef, RealtimeConfig, Result, Value, json};
use norte::http::duplex::session::SocketProtocol;
use norte::realtime::TurnDetection;

#[test]
fn codec_keeps_unknown_events_but_rejects_malformed_recognized_fields() -> Result<()> {
    let model = ModelRef::new("fixture".parse()?, "host-selected".parse()?);
    let wire = norte::openai::realtime::SessionEvents;
    let unknown = r#"{"type":"future.signal","response":{"id":"r7"},"event_id":"e4","vendor":{"flag":false}}"#;
    let event = wire.frame(unknown, &model, None)?;
    assert_eq!(event.response_id.as_deref(), Some("r7"));
    assert_eq!(event.event_id.as_deref(), Some("e4"));
    assert!(
        matches!(event.events.as_slice(),[Event::Native(raw)] if raw==&serde_json::from_str::<Value>(unknown)?)
    );
    for malformed in [
        r#"{"type":"response.output_text.delta","delta":8}"#,
        r#"{"type":"response.done","response":{"status":"completed","usage":{"input_tokens":"8"}}}"#,
        r#"{"type":"response.output_item.done","item":{"type":"function_call","status":"completed","arguments":"{}"}}"#,
    ] {
        assert!(wire.frame(malformed, &model, None).is_err(), "{malformed}");
    }
    let live = norte::gemini::realtime::BidiContent;
    assert!(!live.acknowledged(
        r#"{"setupComplete":[]}"#,
        norte::http::duplex::session::framing::HandshakeStage::Configured
    ));
    assert!(
        live.frame(
            r#"{"serverContent":{"modelTurn":{"parts":"bad"}}}"#,
            &model,
            None
        )
        .is_err()
    );
    let raw = r#"{"serverContent":{"modelTurn":{"role":"model","parts":[{"text":"done"}]}},"usageMetadata":{"promptTokenCount":0,"billable":4}}"#;
    let event = live.frame(raw, &model, None)?;
    assert!(
        event
            .events
            .iter()
            .any(|e| matches!(e,Event::Text(s) if s=="done"))
    );
    assert!(event.events.iter().any(|e| matches!(e,Event::Usage(u) if u.input_tokens==Some(0)&&u.vendor.get("billable")==Some(&json!(4)))));
    assert!(
        event
            .events
            .iter()
            .any(|e| matches!(e,Event::Native(n) if n.get("serverContent").is_some()))
    );
    Ok(())
}

#[test]
fn both_typed_setups_preserve_manual_speech_configuration_and_size_limits() -> Result<()> {
    let model = ModelRef::new("fixture".parse()?, "future-model".parse()?);
    let mut cfg = RealtimeConfig::new(LiveOutput::Audio);
    cfg.detection = TurnDetection::Manual;
    cfg.voice = Some("provider-selected-voice".into());
    cfg.instructions = Some("Read quietly".into());
    let open = norte::openai::realtime::SessionEvents;
    let body: Value = serde_json::from_str(&open.setup(&model, &cfg, 8192)?)?;
    assert_eq!(
        body["session"]["audio"],
        json!({"input":{"turn_detection":null},"output":{"voice":"provider-selected-voice"}})
    );
    let live = norte::gemini::realtime::BidiContent;
    let body: Value = serde_json::from_str(&live.setup(&model, &cfg, 8192)?)?;
    assert_eq!(
        body["setup"]["generationConfig"],
        json!({"responseModalities":["AUDIO"],"speechConfig":{"voiceConfig":{"prebuiltVoiceConfig":{"voiceName":"provider-selected-voice"}}}})
    );
    assert_eq!(
        body["setup"]["realtimeInputConfig"]["automaticActivityDetection"]["disabled"],
        true
    );
    assert!(open.setup(&model, &cfg, 16).is_err() && live.setup(&model, &cfg, 16).is_err());
    Ok(())
}

#[test]
fn both_wires_return_replyable_opaque_ids_unchanged() -> Result<()> {
    let model = ModelRef::new("fixture".parse()?, "host-selected".parse()?);
    let openai = norte::openai::realtime::SessionEvents;
    let gemini = norte::gemini::realtime::BidiContent;
    let ids = [String::new(), " ".into(), "é".repeat(256), "a".repeat(513)];
    for id in &ids {
        let open = json!({"type":"response.output_item.done","item":{"type":"function_call",
            "status":"completed","id":"item-not-call","call_id":id,"name":"lookup","arguments":"{}"}});
        let live = json!({"toolCall":{"functionCalls":[{"id":id,"name":"lookup","args":{}}]}});
        let cases: [(&dyn SocketProtocol, Value, &str); 2] = [
            (&openai, open, "/item/call_id"),
            (&gemini, live, "/toolResponse/functionResponses/0/id"),
        ];
        for (wire, notification, echoed) in cases {
            let incoming = wire.frame(&notification.to_string(), &model, None);
            let outgoing = |call_id: String| {
                wire.command(
                    &model,
                    TurnDetection::Provider,
                    Cmd::ToolResult {
                        call_id,
                        name: "lookup".parse()?,
                        result: json!({}),
                    },
                    4096,
                )
            };
            if id.is_empty() || id.len() > 512 {
                assert!(matches!(incoming, Err(Error::Codec(_))));
                assert!(matches!(outgoing(id.clone()), Err(Error::InvalidInput(_))));
            } else {
                let frame = incoming?;
                let [Event::ToolCall { call_id, .. }] = frame.events.as_slice() else {
                    panic!("expected a replyable tool call")
                };
                assert_eq!(call_id, id);
                let encoded: Value = serde_json::from_str(&outgoing(call_id.clone())?)?;
                assert_eq!(
                    encoded.pointer(echoed).and_then(Value::as_str),
                    Some(id.as_str())
                );
            }
        }
    }
    Ok(())
}
