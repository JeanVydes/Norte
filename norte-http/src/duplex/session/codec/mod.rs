//! Shared bounded framing; protocol-specific JSON belongs to its own implementation.
use crate::HttpRequest;
use norte_core::realtime::{
    DetailedRealtimeFrame, LiveOutput, RealtimeCommand as Cmd, RealtimeConfig, RealtimeFrame,
    TurnDetection,
};
use norte_core::{Error, ModelRef, Result, ToolKind, ToolSpec};
mod fields;
pub use fields::reported_tokens;
/// Which provider acknowledgement gates the next bidirectional session transition.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum HandshakeStage {
    /// A protocol advertises its initial server session before receiving configuration.
    ServerHello,
    /// The provider has applied the specific setup supplied by the caller.
    Configured,
}
/// Structural behavior of one native bidirectional wire. No provider identifiers select this.
pub trait SocketProtocol: Send + Sync {
    /// Whether this wire supports the host's deviation. A third-party codec can
    /// store the interpreted configuration when the host constructs the codec.
    fn supports_quirk(&self, _: &crate::Quirk) -> bool {
        false
    }
    /// Inspect the exact profile options at bind time before opening a socket.
    /// Default implementations validate only explicitly supported deviations.
    ///
    /// # Errors
    /// Rejects unsupported or contradictory quirks before network I/O.
    fn validate_profile(&self, profile: &crate::VendorProfile) -> Result<()> {
        profile.validate_quirks(|q| self.supports_quirk(q))
    }
    /// Optionally bind protocol-specific query parameters before canonical preparation.
    ///
    /// # Errors
    /// Reports unsupported input, invalid wire data or exchange failures.
    fn upgrade(&self, request: HttpRequest, _model: &ModelRef) -> Result<HttpRequest> {
        Ok(request)
    }
    /// Does the server issue an initial acknowledgement before configuration?
    fn initial_ack(&self) -> bool {
        false
    }
    /// Recognize the required server acknowledgement.
    fn acknowledged(&self, json: &str, stage: HandshakeStage) -> bool;
    /// Encode initial session configuration within the supplied byte limit.
    ///
    /// # Errors
    /// Reports unsupported input, invalid wire data or exchange failures.
    fn setup(&self, model: &ModelRef, config: &RealtimeConfig, max: usize) -> Result<String>;
    /// Encode one ordered command without emulation or replay.
    ///
    /// # Errors
    /// Reports unsupported input, invalid wire data or exchange failures.
    fn command(
        &self,
        model: &ModelRef,
        detection: TurnDetection,
        cmd: Cmd,
        max: usize,
    ) -> Result<String>;
    /// Decode a complete JSON object after the transport has enforced its inbound frame-byte limit.
    /// Implementations parse known variants directly and preserve unknown native payloads.
    ///
    /// # Errors
    /// Reports unsupported input, invalid wire data or exchange failures.
    fn frame(&self, json: &str, model: &ModelRef, scope: Option<&str>) -> Result<RealtimeFrame>;
    /// Decode one frame with per-event metadata when the wire reports any.
    /// The default preserves existing codecs and does not infer missing data.
    ///
    /// # Errors
    /// Has the same protocol error contract as [`Self::frame`].
    fn frame_detailed(
        &self,
        json: &str,
        model: &ModelRef,
        scope: Option<&str>,
    ) -> Result<DetailedRealtimeFrame> {
        self.frame(json, model, scope).map(Into::into)
    }
}
pub(crate) fn decode(
    wire: &dyn SocketProtocol,
    data: &str,
    model: &ModelRef,
    scope: Option<&str>,
) -> Result<DetailedRealtimeFrame> {
    if !data.trim_start().starts_with('{') {
        return Err(Error::Codec("realtime frame is not an object".into()));
    }
    wire.frame_detailed(data, model, scope)
}
/// Build a capability error for a condition the selected wire cannot represent.
#[must_use]
pub fn unsupported(model: &ModelRef, what: &str) -> Error {
    Error::Unsupported {
        provider: model.provider.clone(),
        what: what.into(),
    }
}
/// Encode one JSON frame while enforcing the wire byte budget.
///
/// # Errors
/// Fails for input outside the session contract.
pub fn bound(value: &impl serde::Serialize, max: usize) -> Result<String> {
    let bytes = norte_core::wire::encode_json_bounded(value, max, "realtime JSON frame bytes")?;
    String::from_utf8(bytes).map_err(|_| Error::Codec("invalid JSON encoding".into()))
}
/// Validate and bound borrowed declarations before copying each native shape.
///
/// # Errors
/// Fails for input outside the session contract.
pub fn declarations<'a, T>(
    model: &ModelRef,
    config: &'a RealtimeConfig,
    max: usize,
    encode: impl Fn(&'a ToolSpec) -> T,
) -> Result<Vec<T>> {
    if config.voice.is_some() && config.output == LiveOutput::Text {
        return Err(Error::InvalidInput("voice requires audio output".into()));
    }
    if config.instructions.as_ref().is_some_and(|s| s.len() > max) || config.tools.len() > 128 {
        return Err(Error::InvalidInput(
            "realtime setup exceeds local budget".into(),
        ));
    }
    // Cap borrowed schemas as a group before cloning them into the wire tree.
    norte_core::wire::encode_json_bounded(&config.tools, max, "realtime tool declaration bytes")?;
    if config.voice.as_ref().is_some_and(|voice| voice.len() > max) {
        return Err(Error::LimitExceeded {
            what: "realtime voice bytes".into(),
            limit: max,
        });
    }
    let mut tools = Vec::new();
    for t in &config.tools {
        if t.kind != ToolKind::Function || t.declaration.is_some() {
            return Err(unsupported(model, "provider-executed realtime tool"));
        }
        tools.push(encode(t));
    }
    Ok(tools)
}
// Correlation is opaque; test only whether its bytes fit on a matching reply.
fn replyable(call_id: &str) -> bool {
    (1..=512).contains(&call_id.len())
}

/// Keep a provider-assigned tool call ID unchanged when a result can echo it.
///
/// # Errors
/// Returns a protocol error for an ID outside the local reply contract.
pub fn received_tool_call_id(call_id: String) -> Result<String> {
    if replyable(&call_id) {
        Ok(call_id)
    } else {
        Err(Error::Codec("invalid realtime tool call id".into()))
    }
}

/// Check media framing, tool correlation size and local input budgets.
///
/// # Errors
/// Fails for input outside the session contract.
pub fn validate(cmd: &Cmd, max: usize) -> Result<()> {
    match cmd {
        Cmd::Text(t) if t.is_empty() || t.len() > max => {
            return Err(Error::InvalidInput("invalid realtime text size".into()));
        }
        Cmd::Audio { pcm, rate }
            if pcm.is_empty() || pcm.len() % 2 != 0 || pcm.len() > max || *rate == 0 =>
        {
            return Err(Error::InvalidInput("invalid PCM16 audio chunk".into()));
        }
        Cmd::ToolResult { call_id, .. } if !replyable(call_id) => {
            return Err(Error::InvalidInput("invalid realtime tool call id".into()));
        }
        _ => {}
    }
    Ok(())
}
