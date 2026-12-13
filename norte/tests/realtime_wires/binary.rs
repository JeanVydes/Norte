//! A non-JSON injected wire chooses what each socket opcode means.
use super::{
    Cmd, Error, Event, LiveOutput, Message, ModelRef, RealtimeConfig, Result, SessionLimits,
    SocketConnector, fixture, model_binding, peer,
};
use futures_util::{SinkExt, StreamExt};
use norte::http::duplex::{
    SocketMessage,
    session::{SocketProtocol, framing::HandshakeStage},
};
use norte::realtime::{RealtimeConnector, RealtimeFrame, TurnDetection};

struct MixedWire;
impl SocketProtocol for MixedWire {
    fn acknowledged(&self, msg: &SocketMessage, _: HandshakeStage) -> bool {
        matches!(msg, SocketMessage::Text(s) if s == "ready")
    }
    fn setup(&self, _: &ModelRef, _: &RealtimeConfig, _: usize) -> Result<SocketMessage> {
        Ok(SocketMessage::Binary(vec![0xff].into()))
    }
    fn command(&self, _: &ModelRef, _: TurnDetection, cmd: Cmd, _: usize) -> Result<SocketMessage> {
        match cmd {
            Cmd::Text(s) => Ok(SocketMessage::Text(s)),
            Cmd::Audio { pcm, .. } => Ok(SocketMessage::Binary(pcm.into())),
            _ => Err(Error::InvalidInput("unexpected fixture command".into())),
        }
    }
    fn frame(&self, msg: &SocketMessage, _: &ModelRef, _: Option<&str>) -> Result<RealtimeFrame> {
        let event = match msg {
            SocketMessage::Text(text) => Event::Text(text.clone()),
            SocketMessage::Binary(data) => Event::Audio {
                bytes: data.to_vec(),
                format: None,
            },
        };
        Ok(RealtimeFrame {
            events: vec![event],
            ..Default::default()
        })
    }
}

#[tokio::test]
async fn independent_wire_preserves_text_and_binary_in_both_directions() -> Result<()> {
    let (listener, profile, model) = fixture("fixture").await?;
    let task = tokio::spawn(async move {
        let mut socket = peer(listener).await.expect("fixture peer");
        assert!(matches!(socket.next().await, Some(Ok(Message::Binary(b))) if b[..] == [0xff]));
        socket
            .send(Message::Text("ready".into()))
            .await
            .expect("ack");
        for expected in [
            Message::Text("ok".into()),
            Message::Binary(b"ok".to_vec().into()),
            Message::Binary(vec![0xff, 0xfe].into()),
        ] {
            let actual = socket.next().await.expect("message").expect("read");
            assert_eq!(actual, expected);
            socket.send(actual).await.expect("echo");
        }
        socket.close(None).await.expect("close");
    });
    let mut session = SocketConnector::new(
        MixedWire,
        model_binding(profile, model)?,
        SessionLimits::new(256, 8, std::time::Duration::from_secs(2))?,
    )
    .open(&RealtimeConfig::new(LiveOutput::Audio))
    .await?;
    assert!(
        matches!(&session.receive().await?.expect("ack").events[..], [Event::Text(s)] if s=="ready")
    );
    // Even an injected codec that ignores its bound cannot enqueue a large frame.
    assert!(matches!(
        session.sender().try_send(Cmd::Audio {
            pcm: vec![0; 258],
            rate: std::num::NonZeroU32::MIN
        }),
        Err(Error::LimitExceeded { limit: 256, .. })
    ));
    session.sender().try_send(Cmd::Text("ok".into()))?;
    for bytes in [b"ok".to_vec(), vec![0xff, 0xfe]] {
        session.sender().try_send(Cmd::Audio {
            pcm: bytes,
            rate: std::num::NonZeroU32::MIN,
        })?;
    }
    assert!(
        matches!(&session.receive().await?.expect("text").events[..], [Event::Text(s)] if s=="ok")
    );
    for bytes in [&b"ok"[..], &[0xff, 0xfe]] {
        assert!(
            matches!(&session.receive().await?.expect("binary").events[..], [Event::Audio{ bytes: b,format:None }] if b==bytes)
        );
    }
    assert!(session.receive().await?.is_none());
    task.await.expect("peer");
    Ok(())
}
