use super::shared::*;
use serde_json::json;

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
    let narrow = EmbeddingCapabilities::builder()
        .input(norte_core::Modality::Text)
        .max_batch(4)
        .build()
        .expect("capabilities");
    let reference = model().expect("model");
    let service = ServiceBinding::builder(profile().expect("profile"))
        .build()
        .expect("service");
    let adapter =
        OpenAiEmbeddings::new(service.bind_reference(reference).expect("binding"), narrow)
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
    let wide = EmbeddingCapabilities::builder()
        .input(norte_core::Modality::Text)
        .input(norte_core::Modality::Image)
        .max_batch(4)
        .supports_dimensions(true)
        .encoding_format(EncodingFormat::Base64)
        .build()
        .expect("capabilities");
    let reference = model().expect("model");
    let service = ServiceBinding::builder(profile().expect("profile"))
        .build()
        .expect("service");
    let adapter = OpenAiEmbeddings::new(service.bind_reference(reference).expect("binding"), wide)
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
