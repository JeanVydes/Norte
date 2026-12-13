use norte_core::{
    EncodingFormat, MediaPart, MediaSource, MimeType, Modality, ModalityLimits, Part, TextPart,
};

use super::*;
use crate::WIRE_EMBEDDINGS;

fn model() -> ModelRef {
    ModelRef::new(
        norte_core::ProviderId::new("google").expect("provider"),
        norte_core::ModelId::new("gemini-embedding-001").expect("model"),
    )
}

fn profile() -> VendorProfile {
    VendorProfile::builder()
        .provider(norte_core::ProviderId::new("google").expect("provider"))
        .wire(norte_core::WireFamily::new(WIRE_EMBEDDINGS).expect("wire"))
        .base_url("https://generativelanguage.googleapis.com/v1beta")
        .build()
        .expect("profile")
}

fn capabilities() -> EmbeddingCapabilities {
    EmbeddingCapabilities::builder()
        .input(Modality::Text)
        .input_limits(Modality::Image, ModalityLimits::default())
        .supports_dimensions(true)
        .build()
        .expect("capabilities")
}

fn adapter() -> GeminiEmbeddings {
    let service = norte_http::ServiceBinding::builder(profile())
        .build()
        .expect("service");
    GeminiEmbeddings::new(
        service.bind_reference(model()).expect("model binding"),
        capabilities(),
    )
    .expect("adapter")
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
    let single_request = request(&["single"]);
    let answer = adapter()
        .decode_response(&single_request, &single, Method::Single)
        .expect("decode");
    assert_eq!(answer.embeddings[0].index, 0);
    assert_eq!(answer.embeddings[0].vector, vec![0.5, -0.25]);
    assert_eq!(answer.usage.input_tokens, Some(4));
    assert_eq!(answer.usage.vendor.get("totalTokenCount"), Some(&json!(4)));

    let batch = json!({ "embeddings": [{ "values": [1.0] }, { "values": [2.0] }] });
    let batch_request = request(&["a", "b"]);
    let answer = adapter()
        .decode_response(&batch_request, &batch, Method::Batch)
        .expect("decode");
    let indices: Vec<u32> = answer.embeddings.iter().map(|entry| entry.index).collect();
    assert_eq!(indices, vec![0, 1]);
}

#[test]
fn an_empty_answer_is_a_codec_error() {
    let error = adapter()
        .decode_response(&request(&["a", "b"]), &json!({}), Method::Batch)
        .expect_err("empty");
    assert!(matches!(error, Error::Codec(_)), "{error}");
}

#[test]
fn malformed_vectors_and_wrong_response_cardinality_are_rejected() {
    for malformed in [
        json!({ "embedding": { "values": [] } }),
        json!({ "embedding": { "values": [1.0, "bad"] } }),
        json!({ "embedding": { "values": [1.0e100] } }),
        json!({ "embedding": {} }),
        json!({ "embeddings": [{ "values": [1.0] }] }),
    ] {
        let request = if malformed.get("embeddings").is_some() {
            request(&["a", "b"])
        } else {
            request(&["a"])
        };
        assert!(
            matches!(
                adapter().decode_response(
                    &request,
                    &malformed,
                    if request.inputs.len() == 1 {
                        Method::Single
                    } else {
                        Method::Batch
                    }
                ),
                Err(Error::Codec(_))
            ),
            "accepted malformed vector response: {malformed}"
        );
    }
}

#[test]
fn response_vector_width_must_match_the_requested_width() {
    let request = request(&["a"]).with_dimensions(3);
    let body = json!({ "embedding": { "values": [1.0, 2.0] } });
    assert!(matches!(
        adapter().decode_response(&request, &body, Method::Single),
        Err(Error::Codec(_))
    ));
}
