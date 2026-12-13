//! Realtime GA wire and handshake.
use norte_http::duplex::{SocketMessage, session::SocketProtocol};
mod receive;
mod transmit;
use norte_core::Error;
use norte_core::{
    ModelRef, Result,
    realtime::{RealtimeCommand as Cmd, RealtimeConfig, RealtimeFrame, TurnDetection},
};
use norte_http::HttpRequest;
/// JSON-based GA Realtime wire.
pub struct SessionEvents;
impl SocketProtocol for SessionEvents {
    fn supports_wire_family(&self, family: &norte_core::WireFamily) -> bool {
        family.matches_any(&[crate::WIRE_REALTIME])
    }
    fn initial_ack(&self) -> bool {
        true
    }
    fn upgrade(&self, request: HttpRequest, model: &ModelRef) -> Result<HttpRequest> {
        let mut url = request.url().clone();
        if url.query_pairs().any(|(k, _)| k == "model") {
            return Err(Error::InvalidInput(
                "model already present on realtime endpoint".into(),
            ));
        }
        url.query_pairs_mut()
            .append_pair("model", model.model.as_str());
        request.with_url(url.as_str())
    }
    fn acknowledged(
        &self,
        v: &SocketMessage,
        stage: norte_http::duplex::session::framing::HandshakeStage,
    ) -> bool {
        v.utf8()
            .is_ok_and(|text| receive::acknowledged(text, stage))
    }
    fn frame(&self, v: &SocketMessage, _: &ModelRef, _: Option<&str>) -> Result<RealtimeFrame> {
        receive::openai(v.utf8()?)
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
        _: TurnDetection,
        cmd: Cmd,
        max: usize,
    ) -> Result<SocketMessage> {
        transmit::command(model, cmd, max).map(SocketMessage::Text)
    }
}
