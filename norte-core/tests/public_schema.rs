//! Shared contracts have the same shape through Serde and the optional schema API.
#![cfg(feature = "schema")]

use norte_core::{
    Capabilities, Digest, ModelId, ModelRef, ProviderId, WireFamily, operation::OperationSupport,
};
use schemars::{JsonSchema, generate::SchemaSettings, schema_for};
use serde_json::{Value, json};

fn name_schema<T: JsonSchema>() -> Value {
    let schema = schema_for!(T).to_value();
    assert_eq!(schema.get("type").and_then(Value::as_str), Some("string"));
    assert_eq!(schema.get("minLength").and_then(Value::as_u64), Some(1));
    assert_eq!(schema.get("maxLength").and_then(Value::as_u64), Some(128));
    assert!(schema.get("pattern").and_then(Value::as_str).is_some());
    schema
}

#[test]
fn identifier_schemas_and_serde_preserve_validation() {
    assert_ne!(
        name_schema::<ProviderId>()["pattern"],
        name_schema::<ModelId>()["pattern"]
    );
    name_schema::<WireFamily>();
    let reference = schema_for!(ModelRef).to_value();
    assert!(reference["properties"].get("provider").is_some());
    assert!(serde_json::from_value::<ProviderId>(json!("UPPER")).is_err());
    assert!(serde_json::from_value::<ModelId>(json!("a".repeat(129))).is_err());
    assert!(serde_json::from_value::<WireFamily>(json!("chat/v1")).is_err());

    let upper = "AF".repeat(32);
    let digest: Digest = serde_json::from_value(json!(upper)).expect("accepted hex");
    assert_eq!(
        serde_json::to_value(digest).expect("digest"),
        "af".repeat(32)
    );
    let input = schema_for!(Digest).to_value();
    let output = SchemaSettings::default()
        .for_serialize()
        .into_generator()
        .into_root_schema_for::<Digest>()
        .to_value();
    assert_eq!(input["minLength"], 64);
    assert_eq!(input["maxLength"], 64);
    assert_eq!(input["pattern"], "^[0-9A-Fa-f]{64}$");
    assert_eq!(output["pattern"], "^[0-9a-f]{64}$");
}

#[test]
fn execution_and_generation_descriptors_compose_in_a_capability_schema() {
    let option = json!({
        "execution": {"mode": "job", "actions": ["retrieve", "results"]},
        "transport": "http",
        "modalities": {"input": {"image": {"mime_types": ["image/png"]}}}
    });
    let support: OperationSupport = serde_json::from_value(option.clone()).expect("support");
    assert_eq!(serde_json::to_value(support).expect("encoded"), option);
    let capabilities = schema_for!(Capabilities).to_value();
    for name in [
        "GenerationSupport",
        "OperationSupport",
        "ExecutionMode",
        "MimeType",
    ] {
        assert!(capabilities["$defs"].get(name).is_some(), "missing {name}");
    }
    assert_eq!(
        serde_json::to_value(norte_core::ParameterSupport::Unknown).expect("support"),
        "unknown"
    );
}

#[test]
fn authentication_description_has_only_public_metadata() {
    use norte_types::AuthRequirement;
    let json = json!({"scheme": "header", "name": "X-Facility-Key"});
    let requirement: AuthRequirement = serde_json::from_value(json).expect("header descriptor");
    assert_eq!(
        serde_json::to_value(requirement).expect("credential-free description"),
        json!({"scheme": "header", "name": "x-facility-key"})
    );
    assert!(
        serde_json::from_value::<AuthRequirement>(
            json!({"scheme": "header", "name": "bad header"})
        )
        .is_err()
    );
    let schema = schema_for!(AuthRequirement).to_value();
    assert!(schema["$defs"].get("HeaderName").is_some());
}
