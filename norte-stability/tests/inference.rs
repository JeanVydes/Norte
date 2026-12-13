//! Native multipart Stability fixtures with real loopback transport only.
use norte_core::{
    Error, MediaKind, MediaPart, MediaSource, MimeType, ModelRef, Result,
    image_inference::{
        ImageEdit, ImageEditor, ImageGenerator, ImageMask, ImagePrompt, ImageRendering, MaskMode,
    },
};
use norte_http::{AuthScheme, HttpClient, ServiceBinding, VendorProfile};
use norte_stability::{StabilityImages, presets};
use norte_testing::files_server::{Answer, Server};
use std::sync::Arc;

#[test]
fn image_adapter_rejects_another_wire_before_http() -> Result<()> {
    let server = Server::start(vec![]);
    let profile = VendorProfile::builder()
        .provider("host")
        .wire("elevenlabs.audio")
        .base_url(&server.base)
        .endpoint(norte_http::Endpoint::ImageGeneration, "generate")
        .endpoint(norte_http::Endpoint::ImageEditing, "inpaint")
        .build()?;
    let model = ModelRef::new(profile.provider().clone(), "deployment".parse()?);
    let binding = ServiceBinding::builder(profile)
        .build()?
        .bind_reference(model)?;
    assert!(StabilityImages::new(binding).is_err());
    assert!(server.recorded().is_empty());
    Ok(())
}

#[tokio::test]
async fn generation_and_white_mask_inpainting_preserve_seeds_and_filter_results() -> Result<()> {
    let png = b"\x89PNG\r\n\x1a\n";
    let server = Server::start(vec![
        Answer::bytes(png)
            .with_header("seed", "47")
            .with_header("finish-reason", "CONTENT_FILTERED"),
        Answer::bytes(png),
        Answer::status("422 Unprocessable Entity"),
    ]);
    let p = VendorProfile::builder()
        .preset(presets::images()?)
        .auth(AuthScheme::bearer("fixture"))
        .base_url(&server.base)
        .build()?;
    let model = ModelRef::new(p.provider().clone(), "deployment".parse()?);
    let binding = ServiceBinding::builder(p)
        .transport(Arc::new(HttpClient::new()?))
        .build()?
        .bind_reference(model.clone())?;
    let api = StabilityImages::new(binding)?;
    let prompt = || {
        ImagePrompt::new(model.clone(), "tree").with_rendering(ImageRendering {
            seed: std::num::NonZeroU32::new(47),
            ..ImageRendering::default()
        })
    };
    let image = || -> Result<_> {
        Ok(MediaPart::new(
            MediaKind::Image,
            MediaSource::Inline(png.to_vec()),
            MimeType::new("image/png")?,
        ))
    };
    let edit = |mode| -> Result<_> {
        Ok(ImageEdit::new(prompt(), image()?).with_mask(ImageMask {
            media: image()?,
            mode,
        }))
    };
    assert!(matches!(
        api.edit_image(edit(MaskMode::Transparent)?).await,
        Err(Error::Capability { .. })
    ));
    let result = api.generate_image(prompt()).await?;
    assert_eq!(result.images[0].seed, Some(47));
    assert_eq!(
        result.images[0].finish_reason.as_deref(),
        Some("CONTENT_FILTERED")
    );
    api.edit_image(edit(MaskMode::White)?).await?;
    assert!(api.generate_image(prompt()).await.is_err());
    let r = server.recorded.lock().expect("recorder");
    assert_eq!(r.len(), 3);
    assert_eq!(r[0].path(), "/stable-image/generate/core");
    assert_eq!(r[0].header("accept"), Some("image/*"));
    assert!(r[0].body_text().contains("name=\"seed\""));
    assert_eq!(r[1].path(), "/stable-image/edit/inpaint");
    assert!(r[1].body_text().contains("name=\"mask\""));
    Ok(())
}
