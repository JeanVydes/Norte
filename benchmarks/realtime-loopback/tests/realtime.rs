use std::{error::Error, time::Duration};

use futures_util::{SinkExt, StreamExt};
use norte_core::{
    ModelRef,
    realtime::{LiveOutput, RealtimeCommand, RealtimeConnector, RealtimeEvent, RealtimeSession},
};
use norte_http::{
    Endpoint, HttpMethod, HttpRequest, ServiceBinding, VendorProfile,
    duplex::{
        NativeSocket, SocketMessage,
        session::{SessionLimits, SocketConnector},
    },
};
use norte_openai::realtime::SessionEvents;
use serde_json::{Value, json};
use tokio::{net::TcpListener, time::timeout};
use tokio_tungstenite::{accept_async, tungstenite::Message};

type TestError = Box<dyn Error + Send + Sync>;

#[tokio::test]
async fn production_realtime_session_roundtrips_text_audio_usage_and_closes()
-> Result<(), TestError> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let address = listener.local_addr()?;
    let peer = tokio::spawn(async move {
        let (stream, _) = listener.accept().await?;
        let mut socket = accept_async(stream).await?;
        socket
            .send(text(
                r#"{"type":"session.created","session":{"id":"fixture"}}"#,
            ))
            .await?;

        let setup = receive_text(&mut socket).await?;
        let setup: Value = serde_json::from_str(&setup)?;
        assert_eq!(setup["type"], "session.update");
        assert_eq!(setup["session"]["output_modalities"][0], "text");
        socket
            .send(text(
                r#"{"type":"session.updated","session":{"id":"fixture"}}"#,
            ))
            .await?;

        let command: Value = serde_json::from_str(&receive_text(&mut socket).await?)?;
        assert_eq!(command["type"], "conversation.item.create");
        assert_eq!(command["item"]["content"][0]["text"], "synthetic prompt");
        for event in [
            json!({"type":"response.output_text.delta","event_id":"evt-text","response_id":"resp-1","delta":"hello"}),
            json!({"type":"response.output_audio.delta","event_id":"evt-audio","response_id":"resp-1","delta":"AQID"}),
            json!({"type":"response.done","response":{"id":"resp-1","status":"completed","usage":{"input_tokens":7,"output_tokens":3}}}),
        ] {
            socket.send(text(&event.to_string())).await?;
        }
        while let Some(message) = socket.next().await {
            if matches!(message?, Message::Close(_)) {
                break;
            }
        }
        Ok::<_, TestError>(())
    });

    let connector = connector(&format!("http://{address}"), SessionLimits::default())?;
    let mut session = timeout(
        Duration::from_secs(3),
        connector.open(&norte_core::realtime::RealtimeConfig::new(LiveOutput::Text)),
    )
    .await??;
    let _configuration = session
        .receive()
        .await?
        .ok_or("missing config acknowledgement")?;
    let sender = session.sender();
    sender.try_send(RealtimeCommand::Text("synthetic prompt".into()))?;

    let text_frame = receive_frame(&mut session).await?;
    assert!(matches!(text_frame.events.as_slice(), [RealtimeEvent::Text(text)] if text == "hello"));
    let audio_frame = receive_frame(&mut session).await?;
    assert!(
        matches!(audio_frame.events.as_slice(), [RealtimeEvent::Audio { bytes, format: None }] if bytes == &[1, 2, 3])
    );
    let done_frame = receive_frame(&mut session).await?;
    assert!(done_frame.events.iter().any(
        |event| matches!(event, RealtimeEvent::ResponseEnded(Some(status)) if status == "completed")
    ));
    assert!(
        done_frame
            .events
            .iter()
            .any(|event| matches!(event, RealtimeEvent::Usage(_)))
    );
    session.shutdown().await;
    assert!(sender.try_send(RealtimeCommand::Respond).is_err());
    timeout(Duration::from_secs(3), peer).await???;
    Ok(())
}

#[tokio::test]
async fn native_socket_preserves_binary_websocket_messages() -> Result<(), TestError> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let address = listener.local_addr()?;
    let peer = tokio::spawn(async move {
        let (stream, _) = listener.accept().await?;
        let mut socket = accept_async(stream).await?;
        let incoming = socket.next().await.ok_or("client closed early")??;
        assert!(matches!(incoming, Message::Binary(bytes) if bytes.as_ref() == [0, 255, 1]));
        socket.send(Message::Binary(vec![9, 0, 8].into())).await?;
        socket.close(None).await?;
        Ok::<_, TestError>(())
    });
    let profile = profile(&format!("http://{address}"))?;
    let request = HttpRequest::on(&profile, HttpMethod::Get, "v1/realtime")?;
    let mut socket = NativeSocket::connect(request, 1024).await?;
    socket
        .send(SocketMessage::Binary(vec![0, 255, 1].into()))
        .await?;
    assert!(
        matches!(socket.receive().await?, Some(SocketMessage::Binary(bytes)) if bytes.as_ref() == [9, 0, 8])
    );
    socket.close().await?;
    timeout(Duration::from_secs(3), peer).await???;
    Ok(())
}

#[tokio::test]
async fn realtime_session_rejects_an_oversized_server_message() -> Result<(), TestError> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let address = listener.local_addr()?;
    let peer = tokio::spawn(async move {
        let (stream, _) = listener.accept().await?;
        let mut socket = accept_async(stream).await?;
        socket
            .send(text(
                r#"{"type":"session.created","session":{"id":"fixture"}}"#,
            ))
            .await?;
        let _setup = receive_text(&mut socket).await?;
        socket
            .send(text(
                r#"{"type":"session.updated","session":{"id":"fixture"}}"#,
            ))
            .await?;
        let oversized = json!({
            "type": "response.output_text.delta",
            "delta": "x".repeat(512)
        });
        socket.send(text(&oversized.to_string())).await?;
        while socket.next().await.is_some() {}
        Ok::<_, TestError>(())
    });

    let limits = SessionLimits::new(256, 2, Duration::from_secs(3))?;
    let connector = connector(&format!("http://{address}"), limits)?;
    let mut session = connector
        .open(&norte_core::realtime::RealtimeConfig::new(LiveOutput::Text))
        .await?;
    let _configuration = session
        .receive()
        .await?
        .ok_or("missing config acknowledgement")?;
    let result = timeout(Duration::from_secs(3), session.receive()).await?;
    assert!(
        result.is_err(),
        "oversized frame should terminate the receive path"
    );
    session.shutdown().await;
    timeout(Duration::from_secs(3), peer).await???;
    Ok(())
}

fn connector(base: &str, limits: SessionLimits) -> Result<SocketConnector, TestError> {
    let profile = profile(base)?;
    let model = ModelRef::new(profile.provider.clone(), "gpt-realtime-fixture".parse()?);
    let binding = ServiceBinding::builder(profile)
        .build()?
        .bind_reference(model)?;
    Ok(SocketConnector::new(SessionEvents, binding, limits))
}

fn profile(base: &str) -> Result<VendorProfile, TestError> {
    Ok(VendorProfile::builder()
        .provider("openai")
        .wire("openai.realtime")
        .base_url(base)
        .endpoint(Endpoint::Realtime, "v1/realtime")
        .build()?)
}

async fn receive_text<S>(
    socket: &mut tokio_tungstenite::WebSocketStream<S>,
) -> Result<String, TestError>
where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin,
{
    let message = timeout(Duration::from_secs(3), socket.next())
        .await?
        .ok_or("socket closed")??;
    match message {
        Message::Text(text) => Ok(text.to_string()),
        other => Err(format!("expected websocket text, got {other:?}").into()),
    }
}

fn text(value: &str) -> Message {
    Message::Text(value.to_owned().into())
}

async fn receive_frame(
    session: &mut Box<dyn RealtimeSession>,
) -> Result<norte_core::realtime::RealtimeFrame, TestError> {
    timeout(Duration::from_secs(3), session.receive())
        .await??
        .ok_or_else(|| "realtime session ended unexpectedly".into())
}
