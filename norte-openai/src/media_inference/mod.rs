//! Native Images and Audio calls over the host's configured HTTP transport.
//! Speech synthesis supports owned byte streaming. Image previews, diarization and realtime are not emulated.
//! Wire contracts: [Images](https://developers.openai.com/api/reference/resources/images/methods/edit),
//! [transcription](https://developers.openai.com/api/reference/resources/audio/subresources/transcriptions/methods/create)
//! and [speech](https://developers.openai.com/api/reference/resources/audio/subresources/speech/methods/create).
//! Inline edits use multipart. JSON edits accept HTTPS and same-scope Files references;
//! mixed uploads and references are refused. PNG is the default; no seed, preview stream or variations endpoint is implied.
use norte_core::{Error, MediaKind, MediaPart, MediaSource, ModelRef, Result};
use norte_http::port::MultipartField;
use norte_http::ported::PortedClient;
use norte_http::{Endpoint, HttpRequest, HttpTransport, VendorProfile};
mod usage;
use std::sync::Arc;
use usage::MediaUsage;

mod images;
mod references;
mod rendering;
mod speech;
mod transcribe;

/// A media adapter bound to one model and provider profile.
/// The profile must declare the endpoint of every operation it exposes.
pub struct OpenAiMediaInference {
    model: ModelRef,
    profile: VendorProfile,
    client: PortedClient,
    scope: Option<String>,
    features: std::collections::BTreeSet<MediaFeature>,
}

impl OpenAiMediaInference {
    /// Bind a model to an HTTP port, without contacting or discovering a provider.
    ///
    /// # Errors
    /// A model belonging to another provider is refused.
    pub fn new(
        model: ModelRef,
        profile: VendorProfile,
        transport: Arc<dyn HttpTransport>,
        scope: Option<String>,
    ) -> Result<Self> {
        profile.validate_quirks(|_| false)?;
        if profile.provider != model.provider {
            return Err(Error::InvalidInput(
                "media inference provider mismatch".into(),
            ));
        }
        Ok(Self {
            model,
            profile,
            client: PortedClient::new(transport),
            scope,
            features: std::collections::BTreeSet::new(),
        })
    }

    /// Declare optional wire behaviors verified for this deployment and model.
    #[must_use]
    pub fn with_features(mut self, features: impl IntoIterator<Item = MediaFeature>) -> Self {
        self.features.extend(features);
        self
    }

    fn require(&self, feature: MediaFeature) -> Result<()> {
        if self.features.contains(&feature) {
            Ok(())
        } else {
            Err(Error::Capability {
                model: self.model.clone(),
                feature: format!("{feature:?}"),
            })
        }
    }

    fn path(&self, model: &ModelRef, endpoint: Endpoint) -> Result<String> {
        if &self.model != model {
            return Err(Error::InvalidInput("media inference model mismatch".into()));
        }
        self.profile.endpoint_for(model, endpoint)
    }

    fn post(
        &self,
        model: &ModelRef,
        endpoint: Endpoint,
        payload: &impl serde::Serialize,
    ) -> Result<HttpRequest> {
        HttpRequest::post_json(&self.profile, &self.path(model, endpoint)?, payload)
    }
}

fn text(name: &str, value: String) -> MultipartField {
    MultipartField::Text {
        name: name.into(),
        value,
    }
}

fn input_text(value: &str) -> Result<()> {
    if value.trim().is_empty() {
        return Err(Error::InvalidInput(
            "empty media inference text field".into(),
        ));
    }
    if value.len() > 128 * 1024 {
        return Err(Error::LimitExceeded {
            what: "media inference text bytes".into(),
            limit: 128 * 1024,
        });
    }
    Ok(())
}

fn file(
    model: &ModelRef,
    name: &str,
    part: MediaPart,
    kind: MediaKind,
    limit: usize,
) -> Result<(MultipartField, usize)> {
    if part.kind != kind {
        return Err(Error::InvalidInput("incorrect media input kind".into()));
    }
    let ext = match (&kind, part.mime.as_str()) {
        (MediaKind::Image, "image/png") => "png",
        (MediaKind::Image, "image/jpeg") => "jpg",
        (MediaKind::Image, "image/webp") => "webp",
        (MediaKind::Audio, "audio/mpeg") => "mp3",
        (MediaKind::Audio, "audio/wav" | "audio/x-wav") => "wav",
        (MediaKind::Audio, "audio/webm") => "webm",
        (MediaKind::Audio, "audio/mp4") => "mp4",
        _ => {
            return Err(Error::Capability {
                model: model.clone(),
                feature: "this upload media type".into(),
            });
        }
    };
    let MediaSource::Inline(bytes) = part.source else {
        return Err(Error::Capability {
            model: model.clone(),
            feature: "multipart inference requires materialized inline input".into(),
        });
    };
    let len = bytes.len();
    if len == 0 {
        return Err(Error::InvalidInput("empty inference upload".into()));
    }
    if len > limit {
        return Err(Error::LimitExceeded {
            what: "media inference upload bytes".into(),
            limit,
        });
    }
    Ok((
        MultipartField::File {
            name: name.into(),
            filename: format!("input.{ext}"),
            mime: part.mime.to_string(),
            bytes,
        },
        len,
    ))
}

/// Native model-specific controls to opt into independently of endpoint availability.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum MediaFeature {
    /// JPEG or WebP image output.
    AlternativeImageFormats,
    /// Native low, medium or high rendering quality.
    ImageQuality,
    /// Request transparent or explicitly opaque output.
    ImageBackground,
    /// Word or segment timestamp output from verbose transcription.
    TranscriptTimestamps,
    /// Native audio-to-English translation, independent of transcription.
    EnglishTranslation,
    /// Native speech style instructions.
    SpeechInstructions,
}
