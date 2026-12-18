use super::*;

#[test]
fn entity_ids_round_trip() {
    let id = NodeId::new();
    assert_eq!(NodeId::from_str(&id.to_string()).ok(), Some(id));
}

#[test]
fn model_ref_keeps_its_parts() {
    let value = ModelRef::new(
        "anthropic".parse().expect("provider"),
        "claude-sonnet-4-5".parse().expect("model"),
    );
    assert_eq!(value.provider.as_str(), "anthropic");
    assert_eq!(value.model.as_str(), "claude-sonnet-4-5");
}

#[test]
fn model_ref_keeps_provider_and_model_independent() {
    // Both halves admit '/', so neither can be recovered by splitting one.
    let provider = ProviderId::new("gateway/regional").expect("provider");
    let model = ModelId::new("org/model/v2").expect("model");
    let reference = ModelRef::new(provider.clone(), model.clone());
    assert_eq!(reference.provider, provider);
    assert_eq!(reference.model, model);
}

#[test]
fn provider_ids_can_use_namespaced_slashes() {
    let provider = ProviderId::new("models-dev/nvidia").expect("provider");
    assert_eq!(provider.as_str(), "models-dev/nvidia");
}

#[test]
fn blob_id_is_stable() {
    assert_eq!(BlobId::of(b"abc"), BlobId::of(b"abc"));
    assert_ne!(BlobId::of(b"abc"), BlobId::of(b"abd"));
    let id = BlobId::of(b"abc");
    assert_eq!(BlobId::from_str(&id.to_string()).ok(), Some(id));
}

#[test]
fn invalid_tool_names_are_rejected() {
    assert!(ToolName::new("read_file").is_ok());
    assert!(ToolName::new("read file").is_err());
    assert!(ToolName::new("").is_err());
}
