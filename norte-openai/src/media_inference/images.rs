//! Completed Images API results; GPT Image output is requested as PNG.
use super::{MediaUsage, OpenAiMediaInference, file, input_text, text};
use norte_core::image_inference::{
    GeneratedImage, ImageEdit, ImageEditor, ImageGenerator, ImageOutput, ImagePrompt,
    RasterEncoding,
};
use norte_core::{Error, MediaKind, MediaPart, MediaSource, MimeType, Result};
use norte_http::{Endpoint, HttpMethod, HttpRequest, port::Body};
use serde::{Deserialize, Serialize};

fn validate(input: &ImagePrompt) -> Result<()> {
    input_text(&input.prompt)?;
    if input.count.get() > 10 {
        return Err(Error::LimitExceeded {
            what: "images per request".into(),
            limit: 10,
        });
    }
    Ok(())
}

#[derive(Deserialize)]
struct Item {
    b64_json: String,
    revised_prompt: Option<String>,
}

#[derive(Deserialize)]
pub(super) struct Generated {
    data: Vec<Item>,
    usage: Option<MediaUsage>,
}
#[derive(Serialize)]
struct Generation<'a> {
    model: &'a str,
    prompt: &'a str,
    n: u32,
    #[serde(flatten)]
    rendering: super::rendering::Rendering,
    #[serde(skip_serializing_if = "Option::is_none")]
    size: Option<String>,
}
fn decode(raw: Generated, count: u32, encoding: RasterEncoding) -> Result<ImageOutput> {
    if usize::try_from(count).ok() != Some(raw.data.len()) {
        return Err(Error::Codec("wrong image result count".into()));
    }
    let images = raw
        .data
        .into_iter()
        .map(
            |Item {
                 b64_json,
                 revised_prompt,
             }| {
                let bytes = norte_core::wire::base64_decode("image", &b64_json)?;
                let mime = encoding.checked_mime(&bytes)?;
                Ok(GeneratedImage {
                    media: MediaPart::new(
                        MediaKind::Image,
                        MediaSource::Inline(bytes),
                        MimeType::new(mime)?,
                    ),
                    revised_prompt,
                    seed: None,
                    finish_reason: None,
                })
            },
        )
        .collect::<Result<_>>()?;
    Ok(ImageOutput {
        images,
        usage: raw.usage.map(Into::into),
    })
}

#[async_trait::async_trait]
impl ImageGenerator for OpenAiMediaInference {
    async fn generate_image(&self, input: ImagePrompt) -> Result<ImageOutput> {
        validate(&input)?;
        let body = Generation {
            model: input.model.model.as_str(),
            prompt: &input.prompt,
            n: input.count.get(),
            rendering: self.rendering(input.rendering)?,
            size: input.size.map(|s| format!("{}x{}", s.width, s.height)),
        };
        let request = self.post(&input.model, Endpoint::ImageGeneration, &body)?;
        decode(
            self.client.send_dto(request).await?,
            input.count.get(),
            input.rendering.encoding,
        )
    }
}

#[async_trait::async_trait]
impl ImageEditor for OpenAiMediaInference {
    async fn edit_image(&self, input: ImageEdit) -> Result<ImageOutput> {
        validate(&input.instructions)?;
        let path = self.path(&input.instructions.model, Endpoint::ImageEditing)?;
        if input.references.len() >= 16 {
            return Err(Error::LimitExceeded {
                what: "image edit inputs".into(),
                limit: 16,
            });
        }
        if input
            .mask
            .as_ref()
            .is_some_and(|m| m.mode != norte_core::image_inference::MaskMode::Transparent)
        {
            return Err(Error::Capability {
                model: self.binding.reference().clone(),
                feature: "image edits require transparent-region masks".into(),
            });
        }
        if std::iter::once(&input.image)
            .chain(&input.references)
            .chain(input.mask.as_ref().map(|m| &m.media))
            .any(|p| !matches!(p.source, MediaSource::Inline(_)))
        {
            let count = input.instructions.count.get();
            let encoding = input.instructions.rendering.encoding;
            return decode(self.edit_references(input).await?, count, encoding);
        }
        let prompt = input.instructions;
        let mut fields = vec![
            text("model", prompt.model.model.to_string()),
            text("prompt", prompt.prompt),
            text("n", prompt.count.to_string()),
        ];
        fields.extend(self.rendering(prompt.rendering)?.parts());
        if let Some(size) = prompt.size {
            fields.push(text("size", format!("{}x{}", size.width, size.height)));
        }
        let limit = 50 * 1024 * 1024;
        let mut total = 0usize;
        let name = if input.references.is_empty() {
            "image"
        } else {
            "image[]"
        };
        for image in std::iter::once(input.image).chain(input.references) {
            let (field, len) = file(&prompt.model, name, image, MediaKind::Image, limit)?;
            total = total.saturating_add(len);
            fields.push(field);
        }
        if let Some(mask) = input.mask.map(|m| m.media) {
            if mask.mime.as_str() != "image/png" {
                return Err(Error::InvalidInput("mask must be PNG".into()));
            }
            let (field, len) = file(
                &prompt.model,
                "mask",
                mask,
                MediaKind::Image,
                4 * 1024 * 1024,
            )?;
            total = total.saturating_add(len);
            fields.push(field);
        }
        if total > limit {
            return Err(Error::LimitExceeded {
                what: "image edit aggregate bytes".into(),
                limit,
            });
        }
        let request = HttpRequest::on(self.binding.profile(), HttpMethod::Post, &path)?
            .with_body(Body::Multipart(fields));
        decode(
            self.client.send_dto(request).await?,
            prompt.count.get(),
            prompt.rendering.encoding,
        )
    }
}
