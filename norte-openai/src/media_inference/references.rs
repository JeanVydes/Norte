//! JSON image edits reference provider-held files or HTTPS images instead of reuploading them.
use super::OpenAiMediaInference;
use super::images::Generated;
use norte_core::{Error, MediaKind, MediaPart, MediaSource, Result, image_inference::ImageEdit};
use norte_http::Endpoint;
use serde::Serialize;

#[derive(Serialize)]
#[serde(untagged)]
enum Reference {
    File { file_id: String },
    Url { image_url: String },
}
#[derive(Serialize)]
struct Edit<'a> {
    model: &'a str,
    prompt: String,
    n: u32,
    #[serde(flatten)]
    rendering: super::rendering::Rendering,
    images: Vec<Reference>,
    #[serde(skip_serializing_if = "Option::is_none")]
    size: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    mask: Option<Reference>,
}
impl OpenAiMediaInference {
    fn image_reference(&self, image: MediaPart) -> Result<Reference> {
        if image.kind != MediaKind::Image
            || !matches!(
                image.mime.as_str(),
                "image/png" | "image/jpeg" | "image/webp"
            )
        {
            return Err(Error::InvalidInput("invalid referenced image type".into()));
        }
        match image.source {
            MediaSource::ProviderFile(file) => {
                file.reference
                    .validate_owner(&self.binding.reference().provider, self.scope.as_deref())?;
                if file.is_expired(jiff::Timestamp::now()) {
                    return Err(Error::InvalidInput("expired image file reference".into()));
                }
                if file.reference.id.is_empty()
                    || file.reference.id.len() > 1024
                    || file.reference.id.chars().any(char::is_control)
                {
                    return Err(Error::InvalidInput("invalid image file id".into()));
                }
                Ok(Reference::File {
                    file_id: file.reference.id,
                })
            }
            MediaSource::Url(uri) => {
                if uri.len() > 8192
                    || !uri.starts_with("https://")
                    || !self.binding.profile().base_url().join(&uri).is_ok_and(|u| {
                        u.host().is_some()
                            && u.username().is_empty()
                            && u.password().is_none()
                            && u.fragment().is_none()
                    })
                {
                    return Err(Error::InvalidInput(
                        "expected credential-free HTTPS reference".into(),
                    ));
                }
                Ok(Reference::Url { image_url: uri })
            }
            _ => Err(Error::Capability {
                model: self.binding.reference().clone(),
                feature: "image edit mixing uploads and references".into(),
            }),
        }
    }

    pub(super) async fn edit_references(&self, input: ImageEdit) -> Result<Generated> {
        let p = input.instructions;
        if input
            .mask
            .as_ref()
            .is_some_and(|m| m.media.mime.as_str() != "image/png")
        {
            return Err(Error::InvalidInput("mask must be PNG".into()));
        }
        let body = Edit {
            model: p.model.model.as_str(),
            prompt: p.prompt,
            n: p.count.get(),
            rendering: self.rendering(p.rendering)?,
            images: std::iter::once(input.image)
                .chain(input.references)
                .map(|i| self.image_reference(i))
                .collect::<Result<_>>()?,
            size: p.size.map(|s| format!("{}x{}", s.width, s.height)),
            mask: input
                .mask
                .map(|m| self.image_reference(m.media))
                .transpose()?,
        };
        self.client
            .send_dto(self.post(&p.model, Endpoint::ImageEditing, &body)?)
            .await
    }
}
