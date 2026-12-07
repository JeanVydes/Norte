//! The neutral model catalog, read from each vendor's own shape.
//!
//! One struct with `serde` aliases is the whole decoder: each vendor's object
//! is deserialized as it comes, and the fields this vocabulary does not model
//! stay in `vendor` instead of being dropped.

use norte_core::model_catalog::{ModelInfo, ModelPage};

/// `OpenAI`'s `GET /models`: an envelope whose `data` is the list.
const OPENAI: &str = r#"{
    "object": "list",
    "data": [
        { "id": "gpt-4o", "created": 1715367049, "object": "model", "owned_by": "openai" }
    ]
}"#;

/// `Anthropic`'s `GET /v1/models`: a cursor page of `ModelInfo`.
const ANTHROPIC: &str = r#"{
    "data": [
        { "type": "model", "id": "claude-sonnet-4-6", "display_name": "Claude Sonnet 4.6", "created_at": "2026-02-01T00:00:00Z" }
    ],
    "has_more": true,
    "first_id": "claude-sonnet-4-6",
    "last_id": "claude-sonnet-4-6"
}"#;

/// `Gemini`'s `GET /v1beta/models`: `models`, with two ids, `name` (the resource)
/// and `baseModelId` (what a generation request takes).
const GEMINI: &str = r#"{
    "models": [
        {
            "name": "models/gemini-3.8-flash",
            "baseModelId": "gemini-3.8-flash",
            "displayName": "Gemini 3.8 Flash",
            "inputTokenLimit": 1048576,
            "outputTokenLimit": 65536,
            "supportedGenerationMethods": ["generateContent", "streamGenerateContent", "embedContent"]
        }
    ]
}"#;

/// `OpenRouter`'s `GET /models`: `data`, with a canonical slug and a display name.
const OPENROUTER: &str = r#"{
    "data": [
        {
            "id": "qwen/qwen4-35b-a3b",
            "canonical_slug": "qwen/qwen4-35b-a3b-20261203",
            "name": "Qwen: Qwen4 35B A3B",
            "context_length": 1048576
        }
    ]
}"#;

#[test]
fn openai_names_its_list_data_and_keeps_the_owner() {
    let page: ModelPage =
        ModelPage::from_value(&serde_json::from_str(OPENAI).expect("json")).expect("openai");
    assert_eq!(page.models.len(), 1);
    assert_eq!(page.models[0].id.as_str(), "gpt-4o");
    assert_eq!(page.models[0].display_name, None);
    assert_eq!(
        page.models[0].get("owned_by"),
        Some(&serde_json::json!("openai"))
    );
}

#[test]
fn anthropic_names_the_display_name_and_the_cursor() {
    let page: ModelPage =
        ModelPage::from_value(&serde_json::from_str(ANTHROPIC).expect("json")).expect("anthropic");
    assert_eq!(page.models[0].id.as_str(), "claude-sonnet-4-6");
    assert_eq!(
        page.models[0].display_name.as_deref(),
        Some("Claude Sonnet 4.6")
    );
    assert_eq!(page.next_cursor.as_deref(), Some("claude-sonnet-4-6"));
}

#[test]
fn gemini_has_two_ids_and_the_limits_stay_vendor_fields() {
    // The vendor object is read as it comes; a vendor with two ids renames one
    // in its own decoder, which is why core declares neither.
    let value: serde_json::Value = serde_json::from_str(GEMINI).expect("json");
    let mut entry = value["models"][0].clone();
    // The decoder names the model by its canonical id, not the resource path.
    entry["id"] = serde_json::json!(entry["baseModelId"].as_str().unwrap_or_default());
    let page: ModelPage =
        ModelPage::from_value(&serde_json::json!({ "models": [entry] })).expect("gemini");
    let model = &page.models[0];
    assert_eq!(model.id.as_str(), "gemini-3.8-flash");
    assert_eq!(
        model.get("baseModelId"),
        Some(&serde_json::json!("gemini-3.8-flash")),
        "the id a generation takes is a vendor field, not the resource name"
    );
    assert_eq!(model.display_name.as_deref(), Some("Gemini 3.8 Flash"));
    assert_eq!(
        model.get("inputTokenLimit"),
        Some(&serde_json::json!(1_048_576))
    );
    let methods = model
        .get("supportedGenerationMethods")
        .and_then(|value| value.as_array())
        .map(|methods| {
            methods
                .iter()
                .filter_map(|m| m.as_str())
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    assert!(
        methods.contains(&"embedContent"),
        "the vendor says it embeds"
    );
}

#[test]
fn openrouter_has_an_id_and_a_name_so_its_decoder_renames_one() {
    // `id` and `name` are both present and mean different things, so the
    // decoder moves the display name into place before deserializing.
    let value: serde_json::Value = serde_json::from_str(OPENROUTER).expect("json");
    let mut entry = value["data"][0].clone();
    entry["display_name"] = entry["name"].clone();
    let page: ModelPage =
        ModelPage::from_value(&serde_json::json!({ "data": [entry] })).expect("openrouter");
    let model = &page.models[0];
    assert_eq!(model.id.as_str(), "qwen/qwen4-35b-a3b");
    assert_eq!(model.display_name.as_deref(), Some("Qwen: Qwen4 35B A3B"));
    assert_eq!(
        model.get("canonical_slug"),
        Some(&serde_json::json!("qwen/qwen4-35b-a3b-20261203"))
    );
}

#[test]
fn a_model_with_only_an_id_is_still_readable() {
    let info = ModelInfo::new("gpt-4o".parse().expect("id"));
    assert_eq!(info.id.as_str(), "gpt-4o");
    assert!(info.vendor.is_empty());
}
