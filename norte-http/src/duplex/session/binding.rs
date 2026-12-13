//! Bind a native handshake once, before handing the host a neutral connector.
use super::{
    framing::SocketProtocol,
    native::{SessionLimits, connect},
};
use crate::ModelBinding;
use norte_core::{
    ModelRef, Result,
    realtime::{RealtimeConfig, RealtimeConnector, RealtimeSession},
};
use std::sync::Arc;

/// A native WebSocket connector. Use a compatible wire constructor, not a
/// commercial provider identity; both accept arbitrary host-supplied profiles.
pub struct SocketConnector {
    wire: Arc<dyn SocketProtocol>,
    binding: ModelBinding,
    limits: SessionLimits,
}
impl SocketConnector {
    /// Bind an independent protocol implementation to canonical HTTP preparation and the socket owner.
    #[must_use]
    pub fn new(
        wire: impl SocketProtocol + 'static,
        binding: ModelBinding,
        limits: SessionLimits,
    ) -> Self {
        Self {
            wire: Arc::new(wire),
            binding,
            limits,
        }
    }
}
#[async_trait::async_trait]
impl RealtimeConnector for SocketConnector {
    fn model(&self) -> &ModelRef {
        self.binding.reference()
    }
    async fn open(&self, config: &RealtimeConfig) -> Result<Box<dyn RealtimeSession>> {
        connect(
            self.wire.clone(),
            self.binding.profile(),
            self.binding.reference(),
            config,
            self.limits,
        )
        .await
    }
}
