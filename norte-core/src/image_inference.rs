//! Synchronous text-to-image generation and image-to-image editing.
use crate::{MediaPart, ModelRef, Result, domain::usage::Usage};
use std::num::NonZeroU32;

/// A requested raster size in pixels.
#[derive(Clone, Copy)]
pub struct RasterSize {
    /// Width in pixels.
    pub width: NonZeroU32,
    /// Height in pixels.
    pub height: NonZeroU32,
}

impl RasterSize {
    /// Creates a raster size from positive pixel dimensions.
    ///
    /// # Errors
    ///
    /// Returns an error if either dimension is zero.
    pub fn new(width: u32, height: u32) -> Result<Self> {
        let width = NonZeroU32::new(width)
            .ok_or_else(|| crate::Error::InvalidInput("image width must be positive".into()))?;
        let height = NonZeroU32::new(height)
            .ok_or_else(|| crate::Error::InvalidInput("image height must be positive".into()))?;
        Ok(Self { width, height })
    }
}

/// Shared generation parameters; omitted parameters retain the model's defaults.
pub struct ImagePrompt {
    /// Provider-scoped model to run.
    pub model: ModelRef,
    /// Description of the output or the edit.
    pub prompt: String,
    /// Exact raster dimensions, if requested.
    pub size: Option<RasterSize>,
    /// Native output and background controls.
    pub rendering: ImageRendering,
    /// Number of images; never zero.
    pub count: NonZeroU32,
}

/// Editing has a required first image, optional further references and an optional mask.
pub struct ImageEdit {
    /// Instructions and output controls.
    pub instructions: ImagePrompt,
    /// Required base image.
    pub image: MediaPart,
    /// Additional input images in caller-specified order.
    pub references: Vec<MediaPart>,
    /// Optional mask on the first image, including which pixels should change.
    pub mask: Option<ImageMask>,
}

impl ImagePrompt {
    /// Creates a prompt with one result and provider-default rendering.
    #[must_use]
    pub fn new(model: ModelRef, prompt: impl Into<String>) -> Self {
        Self {
            model,
            prompt: prompt.into(),
            size: None,
            rendering: ImageRendering::default(),
            count: NonZeroU32::MIN,
        }
    }

    /// Requests exact positive output dimensions in pixels.
    ///
    /// # Errors
    ///
    /// Returns an error if either dimension is zero.
    pub fn with_size(mut self, width: u32, height: u32) -> Result<Self> {
        self.size = Some(RasterSize::new(width, height)?);
        Ok(self)
    }

    /// Requests a positive number of images.
    ///
    /// # Errors
    ///
    /// Returns an error if `count` is zero.
    pub fn with_count(mut self, count: u32) -> Result<Self> {
        self.count = NonZeroU32::new(count)
            .ok_or_else(|| crate::Error::InvalidInput("image count must be positive".into()))?;
        Ok(self)
    }

    /// Sets provider-native rendering controls.
    #[must_use]
    pub fn with_rendering(mut self, rendering: ImageRendering) -> Self {
        self.rendering = rendering;
        self
    }
}

impl ImageEdit {
    /// Creates an edit with a required base image and no extra references or mask.
    #[must_use]
    pub fn new(instructions: ImagePrompt, image: MediaPart) -> Self {
        Self {
            instructions,
            image,
            references: Vec::new(),
            mask: None,
        }
    }

    /// Adds reference images in caller-specified order.
    #[must_use]
    pub fn with_references(mut self, references: impl IntoIterator<Item = MediaPart>) -> Self {
        self.references.extend(references);
        self
    }

    /// Sets the edit mask and its native pixel convention.
    #[must_use]
    pub fn with_mask(mut self, mask: ImageMask) -> Self {
        self.mask = Some(mask);
        self
    }
}

/// Which pixels a provider should transform; adapters never silently reinterpret masks.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum MaskMode {
    /// Fully transparent pixels designate the edit region.
    Transparent,
    /// White pixels designate the edit region, black pixels are preserved.
    White,
}

/// A mask and its native pixel convention.
pub struct ImageMask {
    /// Mask image.
    pub media: MediaPart,
    /// Meaning of the pixels.
    pub mode: MaskMode,
}

/// One completed generation or transformation.
pub struct ImageOutput {
    /// Images in the order the provider returned them.
    pub images: Vec<GeneratedImage>,
    /// Token usage, absent where the service did not report any.
    pub usage: Option<Usage>,
}

/// One provider image with its optional rewritten prompt.
pub struct GeneratedImage {
    /// Typed media, not an assumption that every result is a URL.
    pub media: MediaPart,
    /// Provider-returned random seed when reported.
    pub seed: Option<u32>,
    /// Native completion label, including a filtered or blurred output.
    pub finish_reason: Option<String>,
    /// The revised prompt when actually returned.
    pub revised_prompt: Option<String>,
}

/// Native image generation, distinct from editing.
#[async_trait::async_trait]
pub trait ImageGenerator: Send + Sync {
    /// Generate from text.
    ///
    /// # Errors
    /// Returns validation, capability, transport or wire errors.
    async fn generate_image(&self, input: ImagePrompt) -> Result<ImageOutput>;
}

/// Native transformation of one or more input images.
#[async_trait::async_trait]
pub trait ImageEditor: Send + Sync {
    /// Apply an edit without substituting ordinary text-to-image generation.
    ///
    /// # Errors
    /// Returns validation, capability, transport or wire errors.
    async fn edit_image(&self, input: ImageEdit) -> Result<ImageOutput>;
}

/// Image encoding produced by the provider (no client-side transcoding).
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum RasterEncoding {
    /// Portable Network Graphics.
    #[default]
    Png,
    /// JPEG, which cannot preserve transparency.
    Jpeg,
    /// WebP.
    Webp,
}

/// Rendering quality hint, distinct from encoding compression.
#[derive(Clone, Copy)]
pub enum RenderQuality {
    /// Lower rendering quality.
    Low,
    /// Intermediate rendering quality.
    Medium,
    /// Higher rendering quality.
    High,
}

/// Requested output background.
#[derive(Clone, Copy)]
pub enum ImageBackground {
    /// Transparent output.
    Transparent,
    /// Fully opaque output.
    Opaque,
}

/// Optional rendering controls. Defaults request PNG with native quality and background.
#[derive(Clone, Copy, Default)]
pub struct ImageRendering {
    /// Output encoding.
    pub encoding: RasterEncoding,
    /// Provider-native quality.
    pub quality: Option<RenderQuality>,
    /// Explicit seed, or native automatic selection.
    pub seed: Option<NonZeroU32>,
    /// Requested background, or the provider default.
    pub background: Option<ImageBackground>,
}

impl RasterEncoding {
    /// Lowercase canonical file encoding name.
    #[must_use]
    pub const fn extension(self) -> &'static str {
        match self {
            Self::Png => "png",
            Self::Jpeg => "jpeg",
            Self::Webp => "webp",
        }
    }
    /// Check the file signature before labeling a result with its requested MIME.
    ///
    /// # Errors
    /// Fails when the result does not begin with the expected file signature.
    pub fn checked_mime(self, bytes: &[u8]) -> Result<&'static str> {
        match self {
            RasterEncoding::Png if bytes.starts_with(b"\x89PNG\r\n\x1a\n") => Ok("image/png"),
            RasterEncoding::Jpeg if bytes.starts_with(&[0xff, 0xd8, 0xff]) => Ok("image/jpeg"),
            RasterEncoding::Webp
                if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") =>
            {
                Ok("image/webp")
            }
            _ => Err(crate::Error::Codec(
                "image bytes do not match requested encoding".into(),
            )),
        }
    }
}
