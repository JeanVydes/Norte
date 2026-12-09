//! Native moderation for the configured model.
use norte_core::domain::media::UrlSource;
mod codec;
use codec::assess;
use norte_core::{Error, moderation::ModerationPart};
use norte_core::{
    ModelRef, Result,
    moderation::{ModerationInput, ModerationResponse, Moderator},
};
use norte_http::Endpoint;
use norte_http::ported::binding::JsonBinding;
use serde::Serialize;
#[derive(Serialize)]
#[serde(untagged)]
enum Input {
    Texts(Vec<String>),
    Parts(Vec<Part>),
}
#[derive(Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum Part {
    Text { text: String },
    ImageUrl { image_url: Image },
}
#[derive(Serialize)]
struct Image {
    url: String,
}
/// Host-bound native moderation adapter.
pub struct OpenAiModerator(JsonBinding, bool);
impl OpenAiModerator {
    /// Bind a moderation route.
    /// # Errors
    /// Fails if the profile lacks a supported route.
    pub fn new(binding: JsonBinding) -> Result<Self> {
        Self::with_images(binding, true)
    }
    /// Bind a compatible text-only endpoint without implicitly enabling images.
    /// # Errors
    /// Rejects unsupported quirks or a missing route.
    pub fn text_only(binding: JsonBinding) -> Result<Self> {
        Self::with_images(binding, false)
    }
    fn with_images(binding: JsonBinding, images: bool) -> Result<Self> {
        binding.check_with(Endpoint::Moderation, |q| {
            matches!(q, norte_http::Quirk::ModerationCategoryVerdictsOnly)
        })?;
        Ok(Self(binding, images))
    }
}
#[async_trait::async_trait]
impl Moderator for OpenAiModerator {
    fn reference(&self) -> &ModelRef {
        self.0.reference()
    }
    async fn moderate(&self, req: ModerationInput) -> Result<ModerationResponse> {
        if !self.1 && matches!(req, ModerationInput::Multimodal(_)) {
            return Err(self.0.unsupported("multimodal moderation"));
        }
        let (ep, input, n) = multimodal_input(&self.0, req)?;
        assess(&self.0, ep, input, n).await
    }
}
fn multimodal_input(
    binding: &JsonBinding,
    req: ModerationInput,
) -> Result<(Endpoint, Input, usize)> {
    match req {
        ModerationInput::Chats(_) => Err(binding.unsupported("chat moderation")),
        ModerationInput::Texts(values) => {
            binding.bound(norte_core::assessment::text_sample_bytes(&values)?)?;
            let n = values.len();
            Ok((Endpoint::Moderation, Input::Texts(values), n))
        }
        ModerationInput::Multimodal(parts) => {
            if parts.is_empty() {
                return Err(Error::InvalidInput("empty moderation evidence".into()));
            }
            let mut size = parts.len();
            let mut values = Vec::new();
            for part in parts {
                let encoded = match part {
                    ModerationPart::Text(text) => {
                        size = size.saturating_add(text.len());
                        binding.bound(size)?;
                        Part::Text { text }
                    }
                    ModerationPart::Image(img) => {
                        let url = binding.reference_url(
                            UrlSource::image(&img, &binding.reference().provider)?,
                            size,
                        )?;
                        size = size.saturating_add(url.len());
                        Part::ImageUrl {
                            image_url: Image { url },
                        }
                    }
                };
                values.push(encoded);
            }
            Ok((Endpoint::Moderation, Input::Parts(values), 1))
        }
    }
}
