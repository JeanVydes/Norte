//! Local completion, remote state and billing observations are distinct.
#[path = "support/metrics.rs"]
mod metrics;
#[path = "support/sdk.rs"]
mod sdk;
use norte_core::operation::{InferenceOperation, JobAction, JobPhase};
use norte_core::{ProviderId, Result};
use norte_otel::{
    OtelConfig,
    operation::{OperationFacts, OperationStage},
};
#[tokio::test]
async fn inspect_and_drop_report_only_what_is_known() -> Result<()> {
    let sdk = sdk::TestTelemetry::new(OtelConfig::new());
    let provider = ProviderId::new("custom")?;
    sdk.telemetry
        .observe_operation(
            InferenceOperation::Batch,
            OperationStage::Job(JobAction::Retrieve),
            &provider,
            async { Ok(JobPhase::Other("PRIVATE-WIRE-STATE".into())) },
            |phase| OperationFacts {
                usage: None,
                job_phase: Some(phase),
            },
        )
        .await?;
    let mut never = Box::pin(sdk.telemetry.observe_operation(
        InferenceOperation::Batch,
        OperationStage::Submit,
        &provider,
        std::future::pending::<Result<()>>(),
        |()| OperationFacts::default(),
    ));
    assert!(futures_util::poll!(&mut never).is_pending());
    drop(never);
    let spans = sdk.spans();
    assert_eq!(spans.len(), 2);
    let attrs = |idx: usize| {
        spans[idx]
            .attributes
            .iter()
            .map(|pair| (pair.key.to_string(), pair.value.to_string()))
            .collect::<std::collections::BTreeMap<_, _>>()
    };
    assert_eq!(attrs(0)["norte.job.phase"], "unknown");
    assert_eq!(attrs(0)["norte.outcome"], "completed");
    assert_eq!(attrs(1)["norte.outcome"], "local_dropped");
    assert!(!attrs(1).contains_key("norte.job.phase"));
    assert!(!format!("{spans:?}").contains("PRIVATE-WIRE-STATE"));
    let metrics = sdk.metrics();
    assert_eq!(
        metrics
            .iter()
            .filter(|m| m.name == "norte.operation.duration")
            .count(),
        1
    );
    assert!(!metrics.iter().any(|m| m.name.contains("tokens")));
    Ok(())
}
