use super::*;

#[test]
fn entity_ids_round_trip() {
    let id = NodeId::new();
    assert_eq!(NodeId::from_str(&id.to_string()).ok(), Some(id));
}

#[test]
fn model_ref_round_trips() {
    let value: ModelRef = "anthropic/claude-sonnet-4-5".parse().expect("valid ref");
    assert_eq!(value.provider.as_str(), "anthropic");
    assert_eq!(value.model.as_str(), "claude-sonnet-4-5");
    assert_eq!(value.to_string(), "anthropic/claude-sonnet-4-5");
}

#[test]
fn model_ref_rejects_missing_provider() {
    assert!(ModelRef::from_str("claude").is_err());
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
