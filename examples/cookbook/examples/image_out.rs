//! Image generation through the explicit Images API media adapter.
//!
//! ```sh
//! OPENAI_API_KEY=... OPENAI_IMAGE_MODEL=... \
//! cargo run --manifest-path examples/cookbook/Cargo.toml --example image-out
//! ```
//!
//! The adapter returns owned image bytes. This recipe writes them below
//! `NORTE_OUTPUT_DIR`, or below the operating system temporary directory when
//! no output directory is configured.

use std::{error::Error, fs, path::PathBuf};

use norte::http::{AuthScheme, Endpoint, ServiceBinding, VendorProfile};
use norte::image_inference::{ImageGenerator, ImagePrompt};
use norte::openai::media_inference::OpenAiMediaInference;
use norte::{MediaSource, ModelId, ModelRef, ProviderId};

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error>> {
    let model = ModelRef::new(
        ProviderId::new("openai")?,
        ModelId::new(std::env::var("OPENAI_IMAGE_MODEL")?)?,
    );
    let endpoint =
        std::env::var("OPENAI_BASE_URL").unwrap_or_else(|_| "https://api.openai.com/v1".into());
    let profile = VendorProfile::builder()
        .provider(model.provider.clone())
        .wire("openai.media")
        .base_url(endpoint)
        .endpoint(Endpoint::ImageGeneration, "images/generations")
        .auth(AuthScheme::bearer(std::env::var("OPENAI_API_KEY")?))
        .build()?;
    let binding = ServiceBinding::builder(profile)
        .build()?
        .bind_reference(model.clone())?;
    let media = OpenAiMediaInference::new(binding, None)?;

    let output = media
        .generate_image(ImagePrompt::new(
            model,
            "Draw a 64 by 64 image: a red circle on a white background.",
        ))
        .await?;
    let output_dir = std::env::var_os("NORTE_OUTPUT_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| std::env::temp_dir().join("norte-cookbook-image-out"));
    fs::create_dir_all(&output_dir)?;

    for (index, image) in output.images.iter().enumerate() {
        let MediaSource::Inline(bytes) = &image.media.source else {
            return Err("the Images API returned a non-inline image source".into());
        };
        let extension = match image.media.mime.as_str() {
            "image/png" => "png",
            "image/jpeg" => "jpg",
            "image/webp" => "webp",
            other => return Err(format!("unsupported returned image type: {other}").into()),
        };
        let path = output_dir.join(format!("image-{index}.{extension}"));
        fs::write(&path, bytes)?;
        println!("wrote {} ({} bytes)", path.display(), bytes.len());
        if let Some(prompt) = &image.revised_prompt {
            println!("revised prompt: {prompt}");
        }
    }
    println!("provider-reported usage: {:?}", output.usage);
    Ok(())
}
