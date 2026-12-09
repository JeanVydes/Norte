//! External protocol and session implementations that only implement the
//! original required methods still work through the opt-in detailed reader.
use super::{Cmd, Error, Event, ModelRef, RealtimeConfig, Result};
use norte::http::duplex::session::{SocketProtocol, framing::HandshakeStage};
use norte::realtime::{RealtimeFrame, RealtimeSender, RealtimeSession, TurnDetection};
use std::sync::Arc;

struct LegacyWire;
impl SocketProtocol for LegacyWire {
    fn acknowledged(&self, _: &str, _: HandshakeStage) -> bool {
        true
    }
    fn setup(&self, _: &ModelRef, _: &RealtimeConfig, _: usize) -> Result<String> {
        Ok("{}".into())
    }
    fn command(&self, _: &ModelRef, _: TurnDetection, _: Cmd, _: usize) -> Result<String> {
        Err(Error::Cancelled)
    }
    fn frame(&self, _: &str, _: &ModelRef, _: Option<&str>) -> Result<RealtimeFrame> {
        Ok(RealtimeFrame {
            event_id: Some("native-event".into()),
            response_id: None,
            item_id: None,
            output_index: None,
            content_index: None,
            events: vec![Event::Audio(vec![1, 2])],
        })
    }
}
struct ClosedSender;
impl RealtimeSender for ClosedSender {
    fn try_send(&self, _: Cmd) -> Result<()> {
        Err(Error::Cancelled)
    }
}
struct LegacySession(Option<RealtimeFrame>);
#[async_trait::async_trait]
impl RealtimeSession for LegacySession {
    fn sender(&self) -> Arc<dyn RealtimeSender> {
        Arc::new(ClosedSender)
    }
    async fn receive(&mut self) -> Result<Option<RealtimeFrame>> {
        Ok(self.0.take())
    }
    async fn shutdown(&mut self) {
        self.0 = None;
    }
}
#[tokio::test]
async fn external_legacy_implementors_default_to_no_format_and_one_read() -> Result<()> {
    let model = ModelRef::new("host".parse()?, "fixture".parse()?);
    let wire: &dyn SocketProtocol = &LegacyWire;
    let decoded = wire.frame_detailed("{}", &model, None)?;
    assert!(decoded.audio_format(0).is_none());
    let mut session = LegacySession(Some(decoded.into_frame()));
    let port: &mut dyn RealtimeSession = &mut session;
    let observed = port.receive_detailed().await?.expect("one original frame");
    assert_eq!(observed.frame().event_id.as_deref(), Some("native-event"));
    assert!(matches!(&observed.frame().events[..], [Event::Audio(b)] if b == &[1,2]));
    assert!(observed.audio_format(0).is_none());
    assert!(port.receive().await?.is_none());
    Ok(())
}
