//! The user-facing session entry point against deterministic WebSocket peers.
#![cfg(not(target_arch = "wasm32"))]
use futures_util::{SinkExt, StreamExt};
use norte::http::duplex::session::{SessionLimits, SocketConnector};
use norte::http::{AuthScheme, Endpoint, VendorProfile};
use norte::realtime::RealtimeConnector;
use norte::{
    Error, ModelRef, Result,
    realtime::{
        LiveOutput, RealtimeCommand as Cmd, RealtimeConfig, RealtimeEvent as Event, Resumption,
    },
};
use serde_json::{Value, json};
use std::time::Duration;
use tokio::net::{TcpListener, TcpStream};
use tokio_tungstenite::{WebSocketStream, accept_async, tungstenite::Message};
async fn start(
    port: &dyn RealtimeConnector,
    config: &RealtimeConfig,
) -> Result<Box<dyn norte::realtime::RealtimeSession>> {
    port.open(config).await
}
async fn fixture() -> Result<(TcpListener, VendorProfile, ModelRef)> {
    let server = TcpListener::bind("127.0.0.1:0").await?;
    let model = ModelRef::new("fixture".parse()?, "test".parse()?);
    let profile = VendorProfile::new(
        model.provider.clone(),
        "fixture".parse()?,
        &format!("http://{}", server.local_addr()?),
    )?
    .with_endpoint(Endpoint::Realtime, "live")
    .with_auth(AuthScheme::bearer("local-fixture"));
    Ok((server, profile, model))
}
type Socket = WebSocketStream<TcpStream>;
async fn send(s: &mut Socket, v: Value) -> Result<()> {
    s.send(Message::Text(v.to_string().into()))
        .await
        .map_err(|e| Error::Other(e.to_string()))
}
async fn read(s: &mut Socket) -> Result<Value> {
    let frame = s
        .next()
        .await
        .ok_or_else(|| Error::Codec("fixture ended".into()))?
        .map_err(|e| Error::Other(e.to_string()))?;
    Ok(serde_json::from_slice(&frame.into_data())?)
}
async fn peer(listener: TcpListener) -> Result<Socket> {
    let (stream, _) = listener.accept().await?;
    accept_async(stream)
        .await
        .map_err(|e| Error::Other(e.to_string()))
}
async fn init(s: &mut Socket) -> Result<()> {
    send(s, json!({"type":"session.created","session":{"id":"sid"}})).await?;
    assert_eq!(
        read(s).await?.get("type").and_then(Value::as_str),
        Some("session.update")
    );
    send(s, json!({"type":"session.updated","session":{"id":"sid"}})).await
}
#[tokio::test]
async fn openai_uses_a_real_duplex_session_and_wakes_retained_senders() -> Result<()> {
    let (listener, profile, model) = fixture().await?;
    let peer = tokio::spawn(async move {
        let mut s = peer(listener).await.expect("fixture peer");
        init(&mut s).await.expect("fixture peer");
        let user = read(&mut s).await.expect("fixture peer");
        assert_eq!(user["item"]["content"][0]["text"], "hello");
        assert_eq!(
            read(&mut s).await.expect("fixture peer")["type"],
            "response.create"
        );
        send(&mut s,json!({"type":"response.output_text.delta","event_id":"e1","response_id":"r1","item_id":"i1","output_index":0,"content_index":0,"delta":"hi"})).await.expect("fixture peer");
        send(&mut s,json!({"type":"response.done","response":{"id":"r1","status":"incomplete","status_details":{"reason":"max_output_tokens"},"usage":{"input_tokens":3,"output_tokens":1}}})).await.expect("fixture peer");
        assert!(matches!(s.next().await, Some(Ok(Message::Close(_)))));
    });
    let mut session = start(
        &SocketConnector::new(
            norte::openai::realtime::SessionEvents,
            profile.clone(),
            model.clone(),
            SessionLimits::default(),
        ),
        &RealtimeConfig::new(LiveOutput::Text),
    )
    .await?;
    let configured = session.receive().await?.expect("negotiated");
    assert!(matches!(&configured.events[0],Event::Native(v) if v["session"]["id"]=="sid"));
    let sender = session.sender();
    assert!(matches!(
        sender.try_send(Cmd::ActivityStart),
        Err(Error::Unsupported { .. })
    ));
    sender.try_send(Cmd::Text("hello".into()))?;
    sender.try_send(Cmd::Respond)?;
    let frame = session.receive().await?.expect("text");
    assert_eq!(frame.item_id.as_deref(), Some("i1"));
    assert!(matches!(&frame.events[0],Event::Text(text) if text=="hi"));
    let done = session.receive().await?.expect("done");
    assert!(
        done.events
            .iter()
            .any(|e| matches!(e,Event::Usage(u) if u.input_tokens==Some(3)))
    );
    assert!(done.events.iter().any(
        |e| matches!(e,Event::Native(v) if v["status_details"]["reason"]=="max_output_tokens")
    ));
    session.shutdown().await;
    assert!(sender.try_send(Cmd::Respond).is_err());
    assert!(session.receive().await?.is_none());
    peer.await.expect("peer");
    Ok(())
}
#[tokio::test]
async fn gemini_negotiates_resumption_and_decodes_compound_turns() -> Result<()> {
    let (listener, profile, model) = fixture().await?;
    let peer = tokio::spawn(async move {
        let mut s = peer(listener).await.expect("fixture peer");
        let setup = read(&mut s).await.expect("fixture peer");
        assert_eq!(setup["setup"]["sessionResumption"]["handle"], "old");
        assert_eq!(setup["setup"]["model"], "models/test");
        send(&mut s, json!({"setupComplete":{}}))
            .await
            .expect("fixture peer");
        let audio = read(&mut s).await.expect("fixture peer");
        assert_eq!(
            audio["realtimeInput"]["audio"]["mimeType"],
            "audio/pcm;rate=16000"
        );
        send(&mut s,json!({"serverContent":{"modelTurn":{"parts":[{"thought":true,"text":"internal annotation"},{"inlineData":{"mimeType":"audio/pcm;rate=24000","data":"AAE="}}]},"turnComplete":true},"usageMetadata":{"promptTokenCount":2,"responseTokenCount":1}})).await.expect("fixture peer");
        send(
            &mut s,
            json!({"sessionResumptionUpdate":{"resumable":true,"newHandle":"next"}}),
        )
        .await
        .expect("fixture peer");
        s.close(None).await.expect("close");
    });
    let mut cfg = RealtimeConfig::new(LiveOutput::Audio);
    cfg.resume = Resumption::Handle(norte::realtime::ResumeHandle::new(
        model.clone(),
        None,
        "old".into(),
    )?);
    let mut session = start(
        &SocketConnector::new(
            norte::gemini::realtime::BidiContent,
            profile.clone(),
            model.clone(),
            SessionLimits::default(),
        ),
        &cfg,
    )
    .await?;
    let _ = session.receive().await?;
    session.sender().try_send(Cmd::Audio {
        pcm: vec![0, 1],
        rate: 16000,
    })?;
    let frame = session.receive().await?.expect("turn");
    assert!(!frame.events.iter().any(|e| matches!(e, Event::Text(_))));
    assert!(
        frame
            .events
            .iter()
            .any(|e| matches!(e,Event::Native(v) if v["thought"]==true))
    );
    assert!(
        frame
            .events
            .iter()
            .any(|e| matches!(e,Event::Audio(b) if b==&[0,1]))
    );
    assert!(
        matches!(&session.receive().await?.expect("resume").events[0],Event::Resume(Some(h)) if h.for_owner(&model,None).is_ok_and(|v|v=="next"))
    );
    assert!(session.receive().await?.is_none());
    peer.await.expect("peer");
    Ok(())
}
#[tokio::test]
async fn queue_overflow_is_reported_once_and_close_releases_all_handles() -> Result<()> {
    let (listener, profile, model) = fixture().await?;
    let (full, written) = tokio::sync::oneshot::channel();
    let peer = tokio::spawn(async move {
        let mut s = peer(listener).await.expect("fixture peer");
        init(&mut s).await.expect("fixture peer");
        for _ in 0..3 {
            send(&mut s, json!({"type":"item.unknown"}))
                .await
                .expect("fixture peer");
        }
        let _ = s.next().await;
        let _ = full.send(());
    });
    let mut session = SocketConnector::new(
        norte::openai::realtime::SessionEvents,
        profile.clone(),
        model.clone(),
        SessionLimits::new(1024, 1, Duration::from_secs(2))?,
    )
    .open(&RealtimeConfig::new(LiveOutput::Text))
    .await?;
    let sender = session.sender();
    tokio::time::timeout(Duration::from_secs(3), written)
        .await
        .expect("overflow stopped socket")
        .expect("peer");
    let _ = session.receive().await?;
    let _ = session.receive().await?;
    assert!(matches!(
        session.receive().await,
        Err(Error::LimitExceeded { limit: 1, .. })
    ));
    assert!(session.receive().await?.is_none());
    assert!(sender.try_send(Cmd::Respond).is_err());
    peer.await.expect("peer");
    Ok(())
}

#[test]
fn codec_keeps_unknown_events_but_rejects_malformed_recognized_fields() -> Result<()> {
    use norte::http::duplex::session::SocketProtocol;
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
    use norte::http::duplex::session::SocketProtocol;
    use norte::realtime::TurnDetection;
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
