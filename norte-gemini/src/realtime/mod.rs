//! Bidirectional GenerateContent Live wire and handshake.
use norte_http::duplex::session::SocketProtocol;
mod receive;
mod transmit;
use norte_core::{
    ModelRef, Result,
    realtime::{
        DetailedRealtimeFrame, RealtimeCommand as Cmd, RealtimeConfig, RealtimeFrame, TurnDetection,
    },
};
/// Bidirectional content wire accepting setup, serverContent and toolResponse.
pub struct BidiContent;
impl SocketProtocol for BidiContent {
    fn acknowledged(
        &self,
        v: &str,
        _: norte_http::duplex::session::framing::HandshakeStage,
    ) -> bool {
        receive::acknowledged(v)
    }
    fn frame(&self, v: &str, model: &ModelRef, scope: Option<&str>) -> Result<RealtimeFrame> {
        self.frame_detailed(v, model, scope)
            .map(DetailedRealtimeFrame::into_frame)
    }
    fn frame_detailed(
        &self,
        v: &str,
        model: &ModelRef,
        scope: Option<&str>,
    ) -> Result<DetailedRealtimeFrame> {
        receive::gemini(v, model, scope)
    }
    fn setup(&self, model: &ModelRef, config: &RealtimeConfig, max: usize) -> Result<String> {
        transmit::setup(model, config, max)
    }
    fn command(
        &self,
        model: &ModelRef,
        detection: TurnDetection,
        cmd: Cmd,
        max: usize,
    ) -> Result<String> {
        transmit::command(model, detection, cmd, max)
    }
}
