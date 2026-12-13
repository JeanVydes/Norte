//! Typed wire rendering options shared by generation and both native edit bodies.
use super::{MediaFeature, OpenAiMediaInference, text};
use norte_core::{
    Error, Result,
    image_inference::{ImageBackground, ImageRendering, RasterEncoding, RenderQuality},
};
use norte_http::MultipartField;
use serde::Serialize;

#[derive(Serialize)]
pub(super) struct Rendering {
    pub(super) output_format: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    quality: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    background: Option<&'static str>,
}
impl Rendering {
    pub(super) fn parts(&self) -> impl Iterator<Item = MultipartField> {
        [
            ("output_format", Some(self.output_format)),
            ("quality", self.quality),
            ("background", self.background),
        ]
        .into_iter()
        .filter_map(|(k, v)| Some(text(k, v?.into())))
    }
}
impl OpenAiMediaInference {
    pub(super) fn rendering(&self, options: ImageRendering) -> Result<Rendering> {
        if options.seed.is_some() {
            return Err(Error::Capability {
                model: self.binding.reference().clone(),
                feature: "native image seed".into(),
            });
        }
        if options.encoding != RasterEncoding::Png {
            self.require(MediaFeature::AlternativeImageFormats)?;
        }
        if options.quality.is_some() {
            self.require(MediaFeature::ImageQuality)?;
        }
        if options.background.is_some() {
            self.require(MediaFeature::ImageBackground)?;
        }
        if matches!(
            (options.encoding, options.background),
            (RasterEncoding::Jpeg, Some(ImageBackground::Transparent))
        ) {
            return Err(Error::InvalidInput(
                "JPEG cannot encode a transparent background".into(),
            ));
        }
        Ok(Rendering {
            output_format: options.encoding.extension(),
            quality: options.quality.map(|q| match q {
                RenderQuality::Low => "low",
                RenderQuality::Medium => "medium",
                RenderQuality::High => "high",
            }),
            background: options.background.map(|b| match b {
                ImageBackground::Opaque => "opaque",
                ImageBackground::Transparent => "transparent",
            }),
        })
    }
}
