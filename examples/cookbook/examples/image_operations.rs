//! Native OpenAI Images generation followed by an inline image edit.
//!
//! ```sh
//! OPENAI_API_KEY=... OPENAI_IMAGE_MODEL=... \
//! IMAGE_GENERATED_PATH=generated.png IMAGE_EDITED_PATH=edited.png \
//! cargo run --manifest-path examples/cookbook/Cargo.toml --example image_operations
//! ```
//!
//! The generated image becomes the next operation's input. This is a real
//! Images API path, distinct from multimodal chat generation.

use std::{error::Error, fs};

use norte::http::{AuthScheme, Endpoint, ServiceBinding, VendorProfile};
use norte::image_inference::{ImageEdit, ImageEditor, ImageGenerator, ImagePrompt};
use norte::{MediaPart, MediaSource, ModelId, ModelRef, ProviderId};

fn save_inline(part: &MediaPart, path: &str) -> Result<(), Box<dyn Error>> {
    match &part.source {
        MediaSource::Inline(bytes) => fs::write(path, bytes)?,
        other => return Err(format!("expected inline image bytes, got {other:?}").into()),
    }
    Ok(())
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error>> {
    let model = ModelRef::new(
        ProviderId::new("openai")?,
        ModelId::new(std::env::var("OPENAI_IMAGE_MODEL")?)?,
    );
    let profile = VendorProfile::builder()
        .provider(model.provider.clone())
        .wire("openai.media")
        .base_url("https://api.openai.com/v1")
        .endpoint(Endpoint::ImageGeneration, "images/generations")
        .endpoint(Endpoint::ImageEditing, "images/edits")
        .auth(AuthScheme::bearer(std::env::var("OPENAI_API_KEY")?))
        .build()?;
    let service = ServiceBinding::builder(profile).build()?;
    let media = norte::openai::media_inference::OpenAiMediaInference::new(
        service.bind_reference(model.clone())?,
        None,
    )?;
    let generated = media
        .generate_image(ImagePrompt::new(
            model.clone(),
            "A simple synthetic red paper kite on a plain cream background.",
        ))
        .await?;
    println!("generation usage: {:?}", generated.usage);
    let original = generated
        .images
        .into_iter()
        .next()
        .ok_or("image generation returned no items")?
        .media;
    let generated_path = std::env::var("IMAGE_GENERATED_PATH")?;
    save_inline(&original, &generated_path)?;
    println!("saved generated image to {generated_path}");

    let edited = media
        .edit_image(ImageEdit::new(
            ImagePrompt::new(
                model,
                "Change the paper kite to blue; keep the background plain.",
            ),
            original,
        ))
        .await?;
    println!("edit usage: {:?}", edited.usage);
    let output = edited
        .images
        .into_iter()
        .next()
        .ok_or("image editing returned no items")?
        .media;
    let edited_path = std::env::var("IMAGE_EDITED_PATH")?;
    save_inline(&output, &edited_path)?;
    println!("saved edited image to {edited_path}");
    Ok(())
}
