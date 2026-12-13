//! The user-facing session entry point against deterministic WebSocket peers.
#![cfg(not(target_arch = "wasm32"))]
use futures_util::{SinkExt, StreamExt};
use norte::http::duplex::session::{SessionLimits, SocketConnector};
use norte::http::{AuthScheme, Endpoint, ModelBinding, ServiceBinding, VendorProfile};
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
async fn fixture(wire: &str) -> Result<(TcpListener, VendorProfile, ModelRef)> {
    let server = TcpListener::bind("127.0.0.1:0").await?;
    let model = ModelRef::new("fixture".parse()?, "test".parse()?);
    let profile = VendorProfile::builder()
        .provider(model.provider.clone())
        .wire(wire)
        .base_url(format!("http://{}", server.local_addr()?))
        .endpoint(Endpoint::Realtime, "live")
        .auth(AuthScheme::bearer("local-fixture"))
        .build()?;
    Ok((server, profile, model))
}
fn model_binding(profile: VendorProfile, model: ModelRef) -> Result<ModelBinding> {
    ServiceBinding::builder(profile)
        .build()?
        .bind_reference(model)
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
    let (listener, profile, model) = fixture(norte::openai::WIRE_REALTIME).await?;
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
            model_binding(profile.clone(), model.clone())?,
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
async fn audio_session_does_not_infer_openai_output_format() -> Result<()> {
    let (listener, profile, model) = fixture(norte::openai::WIRE_REALTIME).await?;
    let task = tokio::spawn(async move {
        let mut s = peer(listener).await?;
        init(&mut s).await?;
        assert_eq!(read(&mut s).await?["type"], "response.create");
        send(
            &mut s,
            json!({"type":"response.output_audio.delta","delta":"AgM="}),
        )
        .await?;
        s.close(None).await.map_err(|e| Error::Other(e.to_string()))
    });
    let mut session = SocketConnector::new(
        norte::openai::realtime::SessionEvents,
        model_binding(profile, model)?,
        SessionLimits::default(),
    )
    .open(&RealtimeConfig::new(LiveOutput::Audio))
    .await?;
    let _ = session.receive().await?;
    session.sender().try_send(Cmd::Respond)?;
    let audio = session.receive().await?.expect("provider audio");
    assert!(
        matches!(audio.events.as_slice(), [Event::Audio { bytes, format: None }] if bytes == &[2,3])
    );
    assert!(session.receive().await?.is_none());
    task.await.expect("fixture peer")?;
    Ok(())
}
#[tokio::test]
async fn gemini_negotiates_resumption_and_decodes_compound_turns() -> Result<()> {
    let (listener, profile, model) = fixture(norte::gemini::WIRE_REALTIME).await?;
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
        send(&mut s,json!({"serverContent":{"modelTurn":{"parts":[{"thought":true,"text":"internal annotation"},{"inlineData":{"mimeType":"Audio/PCM; vendor=1; RATE = 24000","data":"AAE="}},{"inlineData":{"mimeType":"audio/pcm;rate=16000","data":"AgM="}},{"inlineData":{"mimeType":"audio/pcm;rate=32000;rate=16000","data":"BAU="}}]},"turnComplete":true},"usageMetadata":{"promptTokenCount":2,"responseTokenCount":1}})).await.expect("fixture peer");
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
            model_binding(profile.clone(), model.clone())?,
            SessionLimits::default(),
        ),
        &cfg,
    )
    .await?;
    let _ = session.receive().await?;
    session.sender().try_send(Cmd::Audio {
        pcm: vec![0, 1],
        rate: std::num::NonZeroU32::new(16000).expect("nonzero sample rate"),
    })?;
    let frame = session.receive().await?.expect("turn");
    let chunks: Vec<_> = frame
        .events
        .iter()
        .filter_map(|event| {
            if let Event::Audio { bytes, format } = event {
                let format = format.as_ref().expect("inline audio format");
                Some((
                    bytes.as_slice(),
                    format.mime().as_str(),
                    format.sample_rate_hz().map(std::num::NonZeroU32::get),
                ))
            } else {
                None
            }
        })
        .collect();
    assert_eq!(
        chunks,
        [
            (&[0, 1][..], "Audio/PCM", Some(24000)),
            (&[2, 3][..], "audio/pcm", Some(16000)),
            (&[4, 5][..], "audio/pcm", None)
        ]
    );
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
            .any(|e| matches!(e,Event::Audio{ bytes, .. } if bytes==&[0,1]))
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
    let (listener, profile, model) = fixture(norte::openai::WIRE_REALTIME).await?;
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
        model_binding(profile.clone(), model.clone())?,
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

#[path = "realtime_wires/codec.rs"]
mod codec;

#[path = "realtime_wires/binary.rs"]
mod binary;
