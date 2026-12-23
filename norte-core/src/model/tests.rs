use serde_json::json;

use super::*;
use crate::id::{VendorExtensionKey, WireFamily};

fn model() -> ModelRef {
    ModelRef::new(
        "google".parse().expect("provider"),
        "gemini-2.5-pro".parse().expect("model"),
    )
}

#[test]
fn vendor_extensions_apply_only_for_the_matching_family() {
    let mut extensions = BTreeMap::new();
    extensions.insert(
        "google.gemini:safetySettings"
            .parse()
            .expect("extension key"),
        json!([{ "category": "HARM" }]),
    );
    extensions.insert(
        "google.gemini:generationConfig.responseModalities"
            .parse()
            .expect("extension key"),
        json!(["TEXT"]),
    );
    extensions.insert(
        "openai.responses:metadata".parse().expect("extension key"),
        json!({ "k": 1 }),
    );

    let mut body = serde_json::Map::new();
    body.insert("generationConfig".to_owned(), json!({ "temperature": 0.5 }));
    let family = WireFamily::new("google.gemini").expect("wire family");
    splice_vendor_extensions(&model(), family.as_str(), &extensions, &mut body).expect("splice");

    assert_eq!(body["safetySettings"][0]["category"], "HARM");
    assert_eq!(body["generationConfig"]["responseModalities"][0], "TEXT");
    assert_eq!(body["generationConfig"]["temperature"], json!(0.5));
    assert!(!body.contains_key("metadata"));
}

#[test]
fn a_vendor_extension_may_not_override_a_request_field() {
    let mut extensions = BTreeMap::new();
    extensions.insert(
        "google.gemini:contents".parse().expect("extension key"),
        json!([]),
    );

    let mut body = serde_json::Map::new();
    body.insert("contents".to_owned(), json!([{ "role": "user" }]));
    let family = WireFamily::new("google.gemini").expect("wire family");
    let error = splice_vendor_extensions(&model(), family.as_str(), &extensions, &mut body)
        .expect_err("collision");
    assert!(matches!(error, Error::Capability { .. }));
}

#[test]
fn a_vendor_extension_may_not_descend_through_a_scalar() {
    let mut extensions = BTreeMap::new();
    extensions.insert(
        "google.gemini:model.extra".parse().expect("extension key"),
        json!(true),
    );

    let mut body = serde_json::Map::new();
    body.insert("model".to_owned(), json!("gemini-2.5-pro"));
    let family = WireFamily::new("google.gemini").expect("wire family");
    let error = splice_vendor_extensions(&model(), family.as_str(), &extensions, &mut body)
        .expect_err("scalar");
    assert!(matches!(error, Error::Capability { .. }));
}

#[test]
fn turn_options_overlay_merges_extensions_per_key() {
    let base = TurnOptions {
        extensions: BTreeMap::from([
            ("google.gemini:a".parse().expect("extension key"), json!(1)),
            (
                "google.gemini:shared".parse().expect("extension key"),
                json!("base"),
            ),
        ]),
        ..TurnOptions::default()
    };
    let over = TurnOptions {
        extensions: BTreeMap::from([
            ("google.gemini:b".parse().expect("extension key"), json!(2)),
            (
                "google.gemini:shared".parse().expect("extension key"),
                json!("over"),
            ),
        ]),
        ..TurnOptions::default()
    };
    let merged = over.over(&base);
    assert_eq!(
        merged
            .extensions
            .get(&"google.gemini:a".parse().expect("key")),
        Some(&json!(1))
    );
    assert_eq!(
        merged
            .extensions
            .get(&"google.gemini:b".parse().expect("key")),
        Some(&json!(2))
    );
    assert_eq!(
        merged
            .extensions
            .get(&"google.gemini:shared".parse().expect("key")),
        Some(&json!("over"))
    );
}

#[test]
fn extension_keys_round_trip_as_map_keys_and_validate_paths() {
    let extensions = BTreeMap::from([
        (
            "openai.chat:metadata.trace"
                .parse()
                .expect("vendor extension key"),
            json!("trace-1"),
        ),
        (
            "google.gemini:generationConfig.responseModalities"
                .parse()
                .expect("vendor extension key"),
            json!(["TEXT"]),
        ),
    ]);
    let encoded = serde_json::to_string(&extensions).expect("serialize map");
    let decoded: BTreeMap<VendorExtensionKey, Value> =
        serde_json::from_str(&encoded).expect("deserialize map");
    assert_eq!(decoded, extensions);
    assert!("session".parse::<VendorExtensionKey>().is_err());
    assert!(
        "google.gemini:generationConfig..temperature"
            .parse::<VendorExtensionKey>()
            .is_err()
    );
}

#[test]
fn a_tool_choice_round_trips_through_its_tagged_form() {
    for choice in [
        ToolChoice::Auto,
        ToolChoice::None,
        ToolChoice::Required,
        ToolChoice::Tool(ToolName::new("lookup").expect("name")),
    ] {
        let json = serde_json::to_value(&choice).expect("serialize");
        let back: ToolChoice = serde_json::from_value(json.clone()).expect("deserialize");
        assert_eq!(back, choice, "{json}");
    }
    assert_eq!(
        serde_json::to_value(ToolChoice::Tool(ToolName::new("x").expect("name")))
            .expect("serialize"),
        json!({ "mode": "tool", "tool": "x" })
    );
}

#[test]
fn generation_params_reject_non_finite_and_invalid_bounds() {
    assert!(
        GenerationParams {
            temperature: Some(f32::NAN),
            ..GenerationParams::default()
        }
        .validate()
        .is_err()
    );
    assert!(
        GenerationParams {
            top_p: Some(0.0),
            ..GenerationParams::default()
        }
        .validate()
        .is_err()
    );
    assert!(
        GenerationParams {
            top_k: Some(0),
            ..GenerationParams::default()
        }
        .validate()
        .is_err()
    );
    assert!(
        GenerationParams {
            top_p: Some(0.9),
            temperature: Some(1.0),
            ..GenerationParams::default()
        }
        .validate()
        .is_ok()
    );
}
