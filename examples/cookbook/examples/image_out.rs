//! Generate one PNG through the native Images API, not the Chat stream.
//! Pass a new output path in an existing writable directory after `--`.

use std::{env, error::Error, fs::File, io::Write, num::NonZeroU32, path::PathBuf, sync::Arc};

use norte::http::{AuthScheme, Endpoint, HttpClient, VendorProfile};
use norte::image_inference::{ImageGenerator, ImagePrompt};
use norte::openai::media_inference::OpenAiMediaInference;
use norte::{MediaSource, ModelRef};

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error>> {
    let output = PathBuf::from(
        env::args_os()
            .nth(1)
            .ok_or("pass a new PNG output path after --")?,
    );
    if output.try_exists()? {
        return Err("output already exists; choose a new path".into());
    }
    let model = ModelRef::new("deployment".parse()?, env::var("NORTE_MODEL")?.parse()?);
    let profile = VendorProfile::new(
        model.provider.clone(),
        "images".parse()?,
        &env::var("NORTE_BASE_URL")?,
    )?
    .with_endpoint(Endpoint::ImageGeneration, "images/generations")
    .with_auth(AuthScheme::bearer(env::var("NORTE_API_KEY")?));
    let adapter =
        OpenAiMediaInference::new(model.clone(), profile, Arc::new(HttpClient::new()?), None)?;
    let result = adapter
        .generate_image(ImagePrompt {
            model,
            prompt: "A red circle on a white background.".into(),
            count: NonZeroU32::MIN,
            rendering: Default::default(),
            size: None,
        })
        .await?;
    let image = result
        .images
        .first()
        .ok_or("the service returned no image")?;
    let MediaSource::Inline(bytes) = &image.media.source else {
        return Err("expected inline PNG; no external reference was fetched".into());
    };
    File::create_new(&output)?.write_all(bytes)?;
    println!(
        "Wrote {} bytes ({}) to {}",
        bytes.len(),
        image.media.mime,
        output.display()
    );
    Ok(())
}
