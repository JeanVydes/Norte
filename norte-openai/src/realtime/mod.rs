//! Realtime GA wire and handshake.
use norte_http::duplex::session::SocketProtocol;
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
        v: &str,
        stage: norte_http::duplex::session::framing::HandshakeStage,
    ) -> bool {
        receive::acknowledged(v, stage)
    }
    fn frame(&self, v: &str, _: &ModelRef, _: Option<&str>) -> Result<RealtimeFrame> {
        receive::openai(v)
    }
    fn setup(&self, model: &ModelRef, config: &RealtimeConfig, max: usize) -> Result<String> {
        transmit::setup(model, config, max)
    }
    fn command(&self, model: &ModelRef, _: TurnDetection, cmd: Cmd, max: usize) -> Result<String> {
        transmit::command(model, cmd, max)
    }
}
