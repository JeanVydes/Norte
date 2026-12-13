//! Bidirectional GenerateContent Live wire and handshake.
use norte_http::duplex::{SocketMessage, session::SocketProtocol};
mod receive;
mod transmit;
use norte_core::{
    ModelRef, Result,
    realtime::{RealtimeCommand as Cmd, RealtimeConfig, RealtimeFrame, TurnDetection},
};
/// Bidirectional content wire accepting setup, serverContent and toolResponse.
pub struct BidiContent;
impl SocketProtocol for BidiContent {
    fn supports_wire_family(&self, family: &norte_core::WireFamily) -> bool {
        family.matches_any(&[crate::WIRE_REALTIME])
    }
    fn acknowledged(
        &self,
        v: &SocketMessage,
        _: norte_http::duplex::session::framing::HandshakeStage,
    ) -> bool {
        v.utf8().is_ok_and(receive::acknowledged)
    }
    fn frame(
        &self,
        v: &SocketMessage,
        model: &ModelRef,
        scope: Option<&str>,
    ) -> Result<RealtimeFrame> {
        receive::gemini(v.utf8()?, model, scope)
    }
    fn setup(
        &self,
        model: &ModelRef,
        config: &RealtimeConfig,
        max: usize,
    ) -> Result<SocketMessage> {
        transmit::setup(model, config, max).map(SocketMessage::Text)
    }
    fn command(
        &self,
        model: &ModelRef,
        detection: TurnDetection,
        cmd: Cmd,
        max: usize,
    ) -> Result<SocketMessage> {
        transmit::command(model, detection, cmd, max).map(SocketMessage::Text)
    }
}
