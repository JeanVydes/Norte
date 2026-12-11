//! Stability's multipart [Core and inpaint protocols](https://platform.stability.ai/docs/api-reference/).
//! Native routes choose the model: the bound model is a host label for the deployment,
//! not a string silently inserted into a wire without a model field.
#![forbid(unsafe_code)]
use norte_core::{
    Error, MediaKind, MediaPart, MediaSource, MimeType, ModelRef, Result,
    image_inference::{
        GeneratedImage, ImageEdit, ImageEditor, ImageGenerator, ImageOutput, ImagePrompt, MaskMode,
    },
};
use norte_http::{
    AuthRequirement, Body, Endpoint, HttpMethod, HttpRequest, HttpTransport, MultipartField,
    VendorProfile,
    ported::{check_status, read_bounded},
    vendor::{PresetRoute, WirePreset},
};
use std::sync::Arc;

/// The official origin and routes, not a discovered model catalog.
///
/// # Errors
/// Returns a profile construction error.
pub fn profile(api_key: impl Into<String>) -> Result<VendorProfile> {
    preset()?.profile_with_key(api_key)
}

/// Inspect public routes and authentication for the native service.
///
/// # Errors
/// Returns an error if the built-in surface is invalid.
pub fn preset() -> Result<WirePreset<'static>> {
    use norte_core::operation::InferenceOperation as Op;
    const ROUTES: &[PresetRoute<'static>] = &[
        PresetRoute::new(
            Endpoint::ImageGeneration,
            "stable-image/generate/core",
            Some(Op::ImageGeneration),
        ),
        PresetRoute::new(
            Endpoint::ImageEditing,
            "stable-image/edit/inpaint",
            Some(Op::ImageEditing),
        ),
    ];
    Ok(WirePreset::new(
        "stability".parse()?,
        "stability.image".parse()?,
        "https://api.stability.ai/v2beta",
        ROUTES,
    )?
    .with_auth_requirement(AuthRequirement::Bearer))
}

/// A native Core generation and mask inpainting adapter, tied to a host model reference.
pub struct StabilityImages {
    model: ModelRef,
    profile: VendorProfile,
    transport: Arc<dyn HttpTransport>,
}
fn field(name: &str, value: impl Into<String>) -> MultipartField {
    MultipartField::Text {
        name: name.into(),
        value: value.into(),
    }
}
impl StabilityImages {
    /// Bind a model and explicitly configured operation routes.
    ///
    /// # Errors
    /// Rejects a model from another provider.
    pub fn new(
        model: ModelRef,
        profile: VendorProfile,
        transport: Arc<dyn HttpTransport>,
    ) -> Result<Self> {
        profile.validate_quirks(|_| false)?;
        if model.provider != profile.provider {
            return Err(Error::InvalidInput(
                "Stability model/provider mismatch".into(),
            ));
        }
        Ok(Self {
            model,
            profile,
            transport,
        })
    }
    fn unsupported(&self, feature: &str) -> Error {
        Error::Capability {
            model: self.model.clone(),
            feature: feature.into(),
        }
    }
    fn upload(&self, name: &str, media: MediaPart) -> Result<MultipartField> {
        if media.kind != MediaKind::Image {
            return Err(Error::InvalidInput("inpainting requires images".into()));
        }
        let ext = match media.mime.as_str() {
            "image/png" => "png",
            "image/jpeg" => "jpg",
            "image/webp" => "webp",
            _ => return Err(self.unsupported("input image encoding")),
        };
        let MediaSource::Inline(bytes) = media.source else {
            return Err(self.unsupported("Stability inpaint requires inline file uploads"));
        };
        if bytes.is_empty() {
            return Err(Error::InvalidInput("empty inpaint image".into()));
        }
        if bytes.len() > 10 * 1024 * 1024 {
            return Err(Error::LimitExceeded {
                what: "inpaint upload bytes".into(),
                limit: 10 * 1024 * 1024,
            });
        }
        Ok(MultipartField::File {
            name: name.into(),
            filename: format!("{name}.{ext}"),
            mime: media.mime.to_string(),
            bytes,
        })
    }
    async fn run(
        &self,
        input: ImagePrompt,
        endpoint: Endpoint,
        mut fields: Vec<MultipartField>,
    ) -> Result<ImageOutput> {
        if self.model != input.model || input.prompt.trim().is_empty() {
            return Err(Error::InvalidInput("invalid image prompt or model".into()));
        }
        if input.prompt.chars().count() > 10000 {
            return Err(Error::LimitExceeded {
                what: "image prompt characters".into(),
                limit: 10000,
            });
        }
        if input.size.is_some()
            || input.count.get() != 1
            || input.rendering.quality.is_some()
            || input.rendering.background.is_some()
        {
            return Err(self.unsupported(
                "exact dimensions, multiple results, quality or background override",
            ));
        }
        let enc = input.rendering.encoding;
        fields.extend([
            field("prompt", input.prompt),
            field("output_format", enc.extension()),
        ]);
        if let Some(seed) = input.rendering.seed {
            fields.push(field("seed", seed.to_string()));
        }
        let path = self.profile.endpoint_for(&input.model, endpoint)?;
        let mut request = HttpRequest::on(&self.profile, HttpMethod::Post, &path)?
            .with_body(Body::Multipart(fields));
        "image/*".clone_into(&mut request.accept);
        let response = check_status(self.transport.send(request).await?).await?;
        if response.head.status != 200 {
            return Err(Error::Codec(
                "expected complete media response with HTTP 200".into(),
            ));
        }
        let seed = response
            .head
            .header("seed")
            .map(|s| {
                s.parse::<u32>()
                    .map_err(|_| Error::Codec("invalid returned image seed".into()))
            })
            .transpose()?;
        let finish_reason = response.head.header("finish-reason").map(str::to_owned);
        let bytes = read_bounded(response).await?;
        let mime = enc.checked_mime(&bytes)?;
        Ok(ImageOutput {
            images: vec![GeneratedImage {
                media: MediaPart::new(
                    MediaKind::Image,
                    MediaSource::Inline(bytes),
                    MimeType::new(mime)?,
                ),
                revised_prompt: None,
                seed,
                finish_reason,
            }],
            usage: None,
        })
    }
}
#[async_trait::async_trait]
impl ImageGenerator for StabilityImages {
    async fn generate_image(&self, input: ImagePrompt) -> Result<ImageOutput> {
        self.run(input, Endpoint::ImageGeneration, Vec::new()).await
    }
}
#[async_trait::async_trait]
impl ImageEditor for StabilityImages {
    async fn edit_image(&self, input: ImageEdit) -> Result<ImageOutput> {
        if !input.references.is_empty() {
            return Err(self.unsupported("multiple inpainting reference images"));
        }
        let mask = input.mask.ok_or_else(|| {
            self.unsupported("an explicit white-region inpainting mask is required")
        })?;
        if mask.mode != MaskMode::White {
            return Err(self.unsupported("white-region inpainting mask"));
        }
        let fields = vec![
            self.upload("image", input.image)?,
            self.upload("mask", mask.media)?,
        ];
        self.run(input.instructions, Endpoint::ImageEditing, fields)
            .await
    }
}
