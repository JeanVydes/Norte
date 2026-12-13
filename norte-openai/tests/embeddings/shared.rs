//! The harness the embedding cases share: real adapters and the helpers that drive them.

pub(super) use norte_core::{
    EmbeddingCapabilities, EmbeddingRequest, EncodingFormat, Error, MediaKind, MediaPart,
    MediaSource, MimeType, ModelId, ModelRef, Part, ProviderId, TextPart, WireFamily,
};
pub(super) use norte_http::{ServiceBinding, VendorProfile};
pub(super) use norte_openai::{OpenAiEmbeddings, WIRE_EMBEDDINGS};

pub(super) fn model() -> norte_core::Result<ModelRef> {
    Ok(ModelRef::new(
        ProviderId::new("openai")?,
        ModelId::new("text-embedding-3-small")?,
    ))
}

pub(super) fn profile() -> norte_core::Result<VendorProfile> {
    VendorProfile::builder()
        .provider(ProviderId::new("openai")?)
        .wire(WireFamily::new(WIRE_EMBEDDINGS)?)
        .base_url("https://api.openai.com/v1")
        .build()
}

#[allow(
    clippy::expect_used,
    reason = "the fixed embedding fixture capabilities are valid"
)]
pub(super) fn capabilities() -> EmbeddingCapabilities {
    EmbeddingCapabilities::builder()
        .input(norte_core::Modality::Text)
        .max_batch(4)
        .supports_dimensions(true)
        .encoding_format(EncodingFormat::Base64)
        .build()
        .expect("capabilities")
}

pub(super) fn adapter() -> norte_core::Result<OpenAiEmbeddings> {
    let reference = model()?;
    let service = ServiceBinding::builder(profile()?).build()?;
    OpenAiEmbeddings::new(service.bind_reference(reference)?, capabilities())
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
