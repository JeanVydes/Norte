//! Native moderation for the configured model.
use norte_core::domain::media::UrlSource;
mod codec;
use crate::assessment_rows::Request;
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
        binding.check_wire_family(&[crate::WIRE_MODERATION])?;
        binding.check_with(Endpoint::Moderation, |q| {
            matches!(q, norte_http::Quirk::ModerationCategoryVerdictsOnly)
        })?;
        Ok(Self(binding, images))
    }
    pub(crate) fn batch_request(
        &self,
        req: ModerationInput,
        limit: usize,
    ) -> Result<impl Serialize + '_> {
        let (body, _) = self.prepare(req, limit)?;
        // Keep the bound configured for the online moderation surface even if
        // the caller's aggregate batch budget is larger.
        let bounded = norte_core::batch::BatchBody::new(self.0.byte_limit());
        bounded.check_item(&body)?;
        Ok(body)
    }

    fn prepare(&self, req: ModerationInput, limit: usize) -> Result<(Request<'_, Input>, usize)> {
        if !self.1 && matches!(req, ModerationInput::Multimodal(_)) {
            return Err(self.0.unsupported("multimodal moderation"));
        }
        let (input, n) = multimodal_input(&self.0, req, limit.min(self.0.byte_limit()))?;
        Ok((
            Request {
                model: self.0.reference().model.as_str(),
                input,
            },
            n,
        ))
    }
}
#[async_trait::async_trait]
impl Moderator for OpenAiModerator {
    fn reference(&self) -> &ModelRef {
        self.0.reference()
    }
    async fn moderate(&self, req: ModerationInput) -> Result<ModerationResponse> {
        let (body, n) = self.prepare(req, self.0.byte_limit())?;
        assess(&self.0, Endpoint::Moderation, &body, n).await
    }
}
fn multimodal_input(
    binding: &JsonBinding,
    req: ModerationInput,
    limit: usize,
) -> Result<(Input, usize)> {
    match req {
        ModerationInput::Chats(_) => Err(binding.unsupported("chat moderation")),
        ModerationInput::Texts(values) => {
            norte_http::ported::binding::bound(
                norte_core::assessment::text_sample_bytes(&values)?,
                limit,
            )?;
            let n = values.len();
            Ok((Input::Texts(values), n))
        }
        ModerationInput::Multimodal(parts) => {
            if parts.is_empty() {
                return Err(Error::InvalidInput("empty moderation evidence".into()));
            }
            // Reserve the part of the binding budget not available to this manifest.
            let mut size = binding
                .byte_limit()
                .saturating_sub(limit)
                .saturating_add(parts.len());
            binding.bound(size)?;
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
            Ok((Input::Parts(values), 1))
        }
    }
}
