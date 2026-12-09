//! The old core import path and lightweight types crate are the same types, not parallel schemas.
use norte_core::{
    Modality,
    operation::{ExecutionMode, InferenceOperation, JobAction, JobPhase, OperationTransport},
};
use std::collections::BTreeSet;
#[test]
fn public_wire_vocabulary_reexports_preserve_configuration() -> norte_core::Result<()> {
    let operation: norte_types::InferenceOperation = InferenceOperation::Decision;
    let job: norte_types::ExecutionMode = ExecutionMode::Job(BTreeSet::from([JobAction::Cancel]));
    let transport: norte_types::OperationTransport = OperationTransport::Http;
    let modality: norte_types::Modality = Modality::Text;
    let phase: norte_types::JobPhase = JobPhase::Other("deferred".into());
    assert_eq!(serde_json::to_string(&operation)?, r#""decision""#);
    assert_eq!(
        serde_json::to_string(&job)?,
        r#"{"mode":"job","actions":["cancel"]}"#
    );
    assert_eq!(serde_json::to_string(&transport)?, r#""http""#);
    assert_eq!(serde_json::to_string(&modality)?, r#""text""#);
    assert_eq!(phase.is_terminal(), None);
    Ok(())
}
