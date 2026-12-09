use norte_core::{
    EncodingFormat, MediaPart, MediaSource, MimeType, Modality, ModalityLimits, Part, TextPart,
};

use super::*;
use crate::WIRE_GENERATE;

fn model() -> ModelRef {
    ModelRef::new(
        norte_core::ProviderId::new("google").expect("provider"),
        norte_core::ModelId::new("gemini-embedding-001").expect("model"),
    )
}

fn profile() -> VendorProfile {
    VendorProfile::new(
        norte_core::ProviderId::new("google").expect("provider"),
        norte_core::WireFamily::new(WIRE_GENERATE).expect("wire"),
        "https://generativelanguage.googleapis.com/v1beta",
    )
    .expect("profile")
}

fn capabilities() -> EmbeddingCapabilities {
    let mut capabilities = EmbeddingCapabilities::default();
    capabilities.supports_dimensions = true;
    capabilities
        .modalities
        .allow_input(Modality::Text, ModalityLimits::default());
    capabilities
        .modalities
        .allow_input(Modality::Image, ModalityLimits::default());
    capabilities
}

fn adapter() -> GeminiEmbeddings {
    <GeminiEmbeddings as WireAdapter>::new(model(), profile(), capabilities()).expect("adapter")
}

fn request(texts: &[&str]) -> EmbeddingRequest {
    EmbeddingRequest::new(
        model(),
        texts
            .iter()
            .map(|text| vec![Part::Text(TextPart::new(*text))])
            .collect(),
    )
}

#[test]
fn one_input_is_the_single_method_and_several_are_the_batch() {
    let (body, method) = adapter().request_body(&request(&["hello"])).expect("body");
    assert_eq!(method, Method::Single);
    assert_eq!(body["model"], "models/gemini-embedding-001");
    assert_eq!(body["content"]["parts"][0]["text"], "hello");

    let (body, method) = adapter().request_body(&request(&["a", "b"])).expect("body");
    assert_eq!(method, Method::Batch);
    assert_eq!(body["requests"].as_array().map(Vec::len), Some(2));
    assert_eq!(body["requests"][1]["content"]["parts"][0]["text"], "b");
    assert_eq!(body["requests"][0]["model"], "models/gemini-embedding-001");
}

#[test]
fn a_requested_width_is_written_per_entry() {
    let (body, _) = adapter()
        .request_body(&request(&["a", "b"]).with_dimensions(768))
        .expect("body");
    assert_eq!(body["requests"][0]["outputDimensionality"], 768);
    assert_eq!(body["requests"][1]["outputDimensionality"], 768);
}

#[test]
fn base64_is_refused_because_this_wire_has_no_encoding_format() {
    let error = adapter()
        .request_body(&request(&["x"]).with_encoding_format(EncodingFormat::Base64))
        .expect_err("no base64 on this wire");
    assert!(matches!(error, Error::Capability { .. }), "{error}");
}

#[test]
fn inline_media_is_sent_as_inline_data() {
    let media = Part::Media(MediaPart::new(
        norte_core::MediaKind::Image,
        MediaSource::Inline(vec![1, 2, 3]),
        MimeType::new("image/png").expect("mime"),
    ));
    let (body, _) = adapter()
        .request_body(&EmbeddingRequest::new(model(), vec![vec![media]]))
        .expect("body");
    assert_eq!(
        body["content"]["parts"][0]["inlineData"]["mimeType"],
        "image/png"
    );
    assert_eq!(body["content"]["parts"][0]["inlineData"]["data"], "AQID");
}

#[test]
fn a_stored_blob_is_refused_until_a_media_adapter_resolves_it() {
    let media = Part::Media(MediaPart::new(
        norte_core::MediaKind::Image,
        MediaSource::Blob(norte_core::BlobId::of(b"x")),
        MimeType::new("image/png").expect("mime"),
    ));
    let error = adapter()
        .request_body(&EmbeddingRequest::new(model(), vec![vec![media]]))
        .expect_err("unresolved");
    assert!(matches!(error, Error::InvalidInput(_)), "{error}");
}

#[test]
fn both_answer_shapes_decode_to_neutral_vectors() {
    let single = json!({
        "embedding": { "values": [0.5, -0.25] },
        "usageMetadata": { "promptTokenCount": 4, "totalTokenCount": 4 }
    });
    let answer = adapter()
        .decode_response(&single, Method::Single)
        .expect("decode");
    assert_eq!(answer.embeddings[0].index, 0);
    assert_eq!(answer.embeddings[0].vector, vec![0.5, -0.25]);
    assert_eq!(answer.usage.input_tokens, Some(4));
    assert_eq!(answer.usage.vendor.get("totalTokenCount"), Some(&json!(4)));

    let batch = json!({ "embeddings": [{ "values": [1.0] }, { "values": [2.0] }] });
    let answer = adapter()
        .decode_response(&batch, Method::Batch)
        .expect("decode");
    let indices: Vec<u32> = answer.embeddings.iter().map(|entry| entry.index).collect();
    assert_eq!(indices, vec![0, 1]);
}

#[test]
fn an_empty_answer_is_a_codec_error() {
    let error = adapter()
        .decode_response(&json!({}), Method::Batch)
        .expect_err("empty");
    assert!(matches!(error, Error::Codec(_)), "{error}");
}
