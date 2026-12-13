//! Stability's native Core image edit with an explicit white-region mask.
//!
//! ```sh
//! STABILITY_API_KEY=... STABILITY_MODEL=... \
//! STABILITY_IMAGE_PATH=/path/to/input.png STABILITY_MASK_PATH=/path/to/mask.png \
//! STABILITY_OUTPUT_PATH=edited.png \
//! cargo run --manifest-path examples/cookbook/Cargo.toml --example stability_inpaint
//! ```
//!
//! Supply a synthetic PNG image and a same-sized PNG mask; white mask pixels
//! mark the region to change. The host chooses paths and keeps local files.

use std::{error::Error, fs};

use norte::http::{AuthScheme, Endpoint, ServiceBinding, VendorProfile};
use norte::image_inference::{ImageEdit, ImageEditor, ImageMask, ImagePrompt, MaskMode};
use norte::{MediaKind, MediaPart, MediaSource, MimeType, ModelId, ModelRef, ProviderId};

fn png(path: &str) -> Result<MediaPart, Box<dyn Error>> {
    Ok(MediaPart::new(
        MediaKind::Image,
        MediaSource::Inline(fs::read(path)?),
        MimeType::new("image/png")?,
    ))
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error>> {
    let model = ModelRef::new(
        ProviderId::new("stability")?,
        ModelId::new(std::env::var("STABILITY_MODEL")?)?,
    );
    let profile = VendorProfile::builder()
        .provider(model.provider.clone())
        .wire("stability.image")
        .base_url("https://api.stability.ai/v2beta")
        .endpoint(Endpoint::ImageGeneration, "stable-image/generate/core")
        .endpoint(Endpoint::ImageEditing, "stable-image/edit/inpaint")
        .auth(AuthScheme::bearer(std::env::var("STABILITY_API_KEY")?))
        .build()?;
    let service = ServiceBinding::builder(profile).build()?;
    let editor = norte::stability::StabilityImages::new(service.bind_reference(model.clone())?)?;
    let result = editor
        .edit_image(
            ImageEdit::new(
                ImagePrompt::new(
                    model,
                    "Replace the masked object with a small blue paper kite.",
                ),
                png(&std::env::var("STABILITY_IMAGE_PATH")?)?,
            )
            .with_mask(ImageMask {
                media: png(&std::env::var("STABILITY_MASK_PATH")?)?,
                mode: MaskMode::White,
            }),
        )
        .await?;
    println!("provider usage: {:?}", result.usage);
    let image = result
        .images
        .into_iter()
        .next()
        .ok_or("image edit returned no items")?;
    let MediaSource::Inline(bytes) = image.media.source else {
        return Err("expected inline image output".into());
    };
    let output = std::env::var("STABILITY_OUTPUT_PATH")?;
    fs::write(&output, bytes)?;
    println!(
        "saved edited image to {output}; finish={:?}",
        image.finish_reason
    );
    Ok(())
}
