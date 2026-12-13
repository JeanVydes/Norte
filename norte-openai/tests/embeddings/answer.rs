use super::shared::*;
use serde_json::json;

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
    let reference = model().expect("model");
    let service = norte_http::ServiceBinding::builder(profile().expect("profile"))
        .build()
        .expect("service");
    let adapter = OpenAiEmbeddings::new(
        service.bind_reference(reference).expect("binding"),
        EmbeddingCapabilities::builder()
            .build()
            .expect("capabilities"),
    )
    .expect("adapter");
    let error = adapter
        .request_body(&text_request(&["x"]).expect("request"))
        .expect_err("text");
    assert!(matches!(error, Error::Capability { .. }), "{error}");
}
