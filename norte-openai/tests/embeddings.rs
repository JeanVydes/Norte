//! The `OpenAI` embeddings wire: the body it builds, the vectors it decodes
//! and the errors a malformed answer produces.

use norte_core::{
    EmbeddingCapabilities, EmbeddingRequest, EncodingFormat, Error, MediaKind, MediaPart,
    MediaSource, MimeType, ModelId, ModelRef, Part, ProviderId, TextPart, WireFamily,
};
use norte_http::{VendorProfile, WireAdapter};
use norte_openai::{OpenAiEmbeddings, WIRE_EMBEDDINGS};
use serde_json::json;

fn model() -> norte_core::Result<ModelRef> {
    Ok(ModelRef::new(
        ProviderId::new("openai")?,
        ModelId::new("text-embedding-3-small")?,
    ))
}

fn profile() -> norte_core::Result<VendorProfile> {
    VendorProfile::new(
        ProviderId::new("openai")?,
        WireFamily::new(WIRE_EMBEDDINGS)?,
        "https://api.openai.com/v1",
    )
}

fn capabilities() -> EmbeddingCapabilities {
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

fn adapter() -> norte_core::Result<OpenAiEmbeddings> {
    <OpenAiEmbeddings as WireAdapter>::new(model()?, profile()?, capabilities())
}

fn text_request(texts: &[&str]) -> norte_core::Result<EmbeddingRequest> {
    Ok(EmbeddingRequest::new(
        model()?,
        texts
            .iter()
            .map(|text| vec![Part::Text(TextPart::new(*text))])
            .collect(),
    ))
}

#[test]
fn one_input_is_a_string_and_several_are_an_array() {
    let body = adapter()
        .expect("adapter")
        .request_body(&text_request(&["hello"]).expect("request"))
        .expect("body");
    assert_eq!(body["input"], json!("hello"));
    assert_eq!(body["model"], "text-embedding-3-small");
    assert!(
        body.get("encoding_format").is_none(),
        "float is the default and is not written"
    );

    let body = adapter()
        .expect("adapter")
        .request_body(&text_request(&["a", "b"]).expect("request"))
        .expect("body");
    assert_eq!(body["input"], json!(["a", "b"]));
}

#[test]
fn encoding_and_dimensions_are_written_when_asked() {
    let request = text_request(&["x"])
        .expect("request")
        .with_dimensions(256)
        .with_encoding_format(EncodingFormat::Base64);
    let body = adapter()
        .expect("adapter")
        .request_body(&request)
        .expect("body");
    assert_eq!(body["dimensions"], 256);
    assert_eq!(body["encoding_format"], "base64");
}

#[test]
fn a_capability_the_model_does_not_declare_is_a_typed_error() {
    let mut narrow = capabilities();
    narrow.supports_dimensions = false;
    narrow.encoding_formats.clear();
    let adapter = <OpenAiEmbeddings as WireAdapter>::new(
        model().expect("model"),
        profile().expect("profile"),
        narrow,
    )
    .expect("adapter");
    let error = adapter
        .request_body(&text_request(&["x"]).expect("request").with_dimensions(10))
        .expect_err("dimensions");
    assert!(matches!(error, Error::Capability { .. }));
    let error = adapter
        .request_body(
            &text_request(&["x"])
                .expect("request")
                .with_encoding_format(EncodingFormat::Base64),
        )
        .expect_err("base64");
    assert!(matches!(error, Error::Capability { .. }));
}

#[test]
fn media_is_refused_because_this_wire_is_text_only() {
    let media = Part::Media(MediaPart::new(
        MediaKind::Image,
        MediaSource::Inline(vec![1, 2, 3]),
        MimeType::new("image/png").expect("mime"),
    ));
    let request = EmbeddingRequest::new(model().expect("model"), vec![vec![media]]);
    // The capability check runs first: a model that does not declare
    // image input refuses it before the wire does.
    let error = adapter()
        .expect("adapter")
        .request_body(&request)
        .expect_err("text only");
    assert!(matches!(error, Error::Capability { .. }), "{error}");

    // And one that declares images still cannot put them on this wire.
    let mut wide = capabilities();
    wide.modalities.allow_input(
        norte_core::Modality::Image,
        norte_core::ModalityLimits::default(),
    );
    let adapter = <OpenAiEmbeddings as WireAdapter>::new(
        model().expect("model"),
        profile().expect("profile"),
        wide,
    )
    .expect("adapter");
    let error = adapter.request_body(&request).expect_err("text only");
    assert!(matches!(error, Error::InvalidInput(_)), "{error}");
}

#[test]
fn an_empty_input_is_refused() {
    let request = EmbeddingRequest::new(model().expect("model"), vec![Vec::new()]);
    let error = adapter()
        .expect("adapter")
        .request_body(&request)
        .expect_err("empty");
    assert!(matches!(error, Error::InvalidInput(_)));
}

#[test]
fn vendor_extras_are_spliced_into_the_body() {
    let mut request = text_request(&["x"]).expect("request");
    request.extensions.insert(
        "openai.embeddings:user".parse().expect("extension key"),
        json!("tenant-1"),
    );
    let body = adapter()
        .expect("adapter")
        .request_body(&request)
        .expect("body");
    assert_eq!(body["user"], "tenant-1");
}

#[test]
fn floats_are_decoded_in_input_order() {
    // The wire answers the second input first.
    let body = json!({
        "object": "list",
        "model": "text-embedding-3-small-2024",
        "data": [
            { "object": "embedding", "index": 1, "embedding": [3.0, 4.0] },
            { "object": "embedding", "index": 0, "embedding": [1.0, 2.0] }
        ],
        "usage": { "prompt_tokens": 5, "total_tokens": 5 }
    });
    let answer = adapter()
        .expect("adapter")
        .decode_response(&body)
        .expect("decode");
    assert_eq!(answer.embeddings[0].index, 0);
    assert_eq!(answer.embeddings[0].vector, vec![1.0, 2.0]);
    assert_eq!(answer.embeddings[1].index, 1);
    assert_eq!(answer.get(1).expect("second").vector, vec![3.0, 4.0]);
    assert_eq!(answer.usage.input_tokens, Some(5));
    assert_eq!(
        answer.usage.vendor.get("total_tokens"),
        Some(&json!(5)),
        "what the neutral field does not name survives"
    );
    assert_eq!(answer.model.model.as_str(), "text-embedding-3-small-2024");
    assert_eq!(answer.model.provider.as_str(), "openai");
}

#[test]
fn a_base64_vector_is_decoded_to_floats() {
    let floats: Vec<f32> = vec![1.5, -2.25];
    let bytes: Vec<u8> = floats
        .iter()
        .flat_map(|value| value.to_le_bytes())
        .collect();
    let encoded = {
        use base64::Engine as _;
        base64::engine::general_purpose::STANDARD.encode(&bytes)
    };
    let body = json!({
        "data": [{ "index": 0, "embedding": encoded }],
    });
    let answer = adapter()
        .expect("adapter")
        .decode_response(&body)
        .expect("decode");
    assert_eq!(answer.embeddings[0].vector, floats);
    assert_eq!(answer.usage.input_tokens, None);
}

#[test]
fn a_malformed_answer_is_a_codec_error() {
    for body in [
        json!({}),
        json!({ "data": [{ "embedding": [1.0] }] }),
        json!({ "data": [{ "index": 0 }] }),
        json!({ "data": [{ "index": 0, "embedding": "not base64!" }] }),
    ] {
        let error = adapter()
            .expect("adapter")
            .decode_response(&body)
            .expect_err("malformed");
        assert!(matches!(error, Error::Codec(_)), "{error}");
    }
}

#[test]
fn repeated_or_skipped_indices_are_a_codec_error() {
    for body in [
        json!({ "data": [
            { "index": 0, "embedding": [1.0] },
            { "index": 0, "embedding": [2.0] },
        ] }),
        json!({ "data": [{ "index": 1, "embedding": [1.0] }] }),
        json!({ "data": [
            { "index": 0, "embedding": [1.0] },
            { "index": 2, "embedding": [2.0] },
        ] }),
    ] {
        let error = adapter()
            .expect("adapter")
            .decode_response(&body)
            .expect_err("indices");
        assert!(matches!(error, Error::Codec(_)), "{error}");
    }
}

#[test]
fn an_answer_with_a_vector_per_input_is_accepted_and_a_short_one_is_not() {
    let request = text_request(&["a", "b"]).expect("request");
    let adapter = adapter().expect("adapter");
    let full = json!({ "data": [
        { "index": 1, "embedding": [2.0] },
        { "index": 0, "embedding": [1.0] },
    ] });
    let answer = adapter.response_for(&request, &full).expect("complete");
    assert_eq!(answer.embeddings[0].vector, vec![1.0]);
    assert_eq!(answer.embeddings[1].vector, vec![2.0]);

    let short = json!({ "data": [{ "index": 0, "embedding": [1.0] }] });
    let error = adapter.response_for(&request, &short).expect_err("short");
    assert!(matches!(error, Error::Codec(_)), "{error}");
}

#[test]
fn a_vector_that_is_not_a_finite_float_is_refused() {
    let overflowed = json!({ "data": [{ "index": 0, "embedding": [1e300] }] });
    let error = adapter()
        .expect("adapter")
        .decode_response(&overflowed)
        .expect_err("infinite");
    assert!(matches!(error, Error::Codec(_)), "{error}");

    let nan = {
        use base64::Engine as _;
        let bytes = f32::NAN.to_le_bytes();
        base64::engine::general_purpose::STANDARD.encode(bytes)
    };
    let body = json!({ "data": [{ "index": 0, "embedding": nan }] });
    let error = adapter()
        .expect("adapter")
        .decode_response(&body)
        .expect_err("nan");
    assert!(matches!(error, Error::Codec(_)), "{error}");
}

#[test]
fn a_request_for_another_model_is_refused_by_the_builder() {
    let other = ModelRef::new(
        ProviderId::new("openai").expect("provider"),
        ModelId::new("text-embedding-3-large").expect("model"),
    );
    let request = EmbeddingRequest::new(other, vec![vec![Part::Text(TextPart::new("x"))]]);
    let error = adapter()
        .expect("adapter")
        .request_body(&request)
        .expect_err("another model");
    assert!(matches!(error, Error::InvalidInput(_)), "{error}");
}

#[test]
fn a_width_of_zero_is_refused() {
    let request = text_request(&["x"]).expect("request").with_dimensions(0);
    let error = adapter()
        .expect("adapter")
        .request_body(&request)
        .expect_err("zero width");
    assert!(matches!(error, Error::Capability { .. }), "{error}");
}

#[test]
fn a_model_that_does_not_declare_text_input_is_refused() {
    let mut textless = capabilities();
    textless.modalities = norte_core::ModalityCapabilities::default();
    let adapter = <OpenAiEmbeddings as WireAdapter>::new(
        model().expect("model"),
        profile().expect("profile"),
        textless,
    )
    .expect("adapter");
    let error = adapter
        .request_body(&text_request(&["x"]).expect("request"))
        .expect_err("text");
    assert!(matches!(error, Error::Capability { .. }), "{error}");
}
