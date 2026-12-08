//! The harness the embedding cases share: real adapters and the helpers that drive them.

pub(super) use norte_core::{
    EmbeddingCapabilities, EmbeddingRequest, EncodingFormat, Error, MediaKind, MediaPart,
    MediaSource, MimeType, ModelId, ModelRef, Part, ProviderId, TextPart, WireFamily,
};
pub(super) use norte_http::{VendorProfile, WireAdapter};
pub(super) use norte_openai::{OpenAiEmbeddings, WIRE_EMBEDDINGS};

pub(super) fn model() -> norte_core::Result<ModelRef> {
    Ok(ModelRef::new(
        ProviderId::new("openai")?,
        ModelId::new("text-embedding-3-small")?,
    ))
}

pub(super) fn profile() -> norte_core::Result<VendorProfile> {
    VendorProfile::new(
        ProviderId::new("openai")?,
        WireFamily::new(WIRE_EMBEDDINGS)?,
        "https://api.openai.com/v1",
    )
}

pub(super) fn capabilities() -> EmbeddingCapabilities {
    let mut capabilities = EmbeddingCapabilities::default();
    capabilities.supports_dimensions = true;
    capabilities.max_batch = Some(4);
    capabilities.modalities.allow_input(
        norte_core::Modality::Text,
        norte_core::ModalityLimits::default(),
    );
    capabilities.encoding_formats.insert(EncodingFormat::Base64);
    capabilities
}

pub(super) fn adapter() -> norte_core::Result<OpenAiEmbeddings> {
    <OpenAiEmbeddings as WireAdapter>::new(model()?, profile()?, capabilities())
}

pub(super) fn text_request(texts: &[&str]) -> norte_core::Result<EmbeddingRequest> {
    Ok(EmbeddingRequest::new(
        model()?,
        texts
            .iter()
            .map(|text| vec![Part::Text(TextPart::new(*text))])
            .collect(),
    ))
}
