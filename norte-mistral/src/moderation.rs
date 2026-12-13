//! Native moderation for the configured model.
mod codec;
use codec::assess;
use norte_core::{
    ModelRef, Result,
    moderation::{ModerationInput, ModerationResponse, Moderator},
};
use norte_http::Endpoint;
use norte_http::ported::binding::JsonBinding;
/// Host-bound native moderation adapter.
pub struct ChatModerator(JsonBinding);
impl ChatModerator {
    /// Bind a moderation route.
    /// # Errors
    /// Fails if the profile lacks a supported route.
    pub fn new(binding: JsonBinding) -> Result<Self> {
        binding.check_wire_family(&[crate::WIRE_MODERATION])?;
        binding.check(Endpoint::ChatModeration)?;
        Ok(Self(binding))
    }
}
#[async_trait::async_trait]
impl Moderator for ChatModerator {
    fn reference(&self) -> &ModelRef {
        self.0.reference()
    }
    async fn moderate(&self, req: ModerationInput) -> Result<ModerationResponse> {
        let ModerationInput::Chats(chats) = req else {
            return Err(self.0.unsupported("chat moderation requires conversations"));
        };
        let input = crate::assessment_chat::messages(&self.0, &chats)?;
        assess(&self.0, Endpoint::ChatModeration, input, chats.len()).await
    }
}
