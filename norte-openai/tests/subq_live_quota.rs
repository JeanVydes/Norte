//! Sequential quota-controlled concurrency ramp for `SubQ` Chat.
//!
//! Run with `cargo test -p norte-openai --test subq_live_quota -- --ignored --nocapture`.

use std::error::Error;
use std::sync::Arc;

use norte_http::WireAdapter;
use norte_openai::{OpenAiChat, WIRE_CHAT};

#[path = "support/subq_live.rs"]
mod subq_live_support;
#[path = "support/subq_quota_ramp.rs"]
mod subq_quota_ramp;
#[path = "support/subq_quota_request.rs"]
mod subq_quota_request;
#[path = "support/subq_quota.rs"]
mod subq_quota_support;

use subq_live_support::{reasoning_capabilities, subq_profile, subq_reference};
use subq_quota_ramp::run_batch;
use subq_quota_support::{QuotaWindow, quota_config};

#[tokio::test]
#[ignore = "authorized sequential SubQ concurrency ramp; respects documented 10-request ceiling"]
async fn subq_chat_quota_controlled_concurrency_ramp() -> Result<(), Box<dyn Error>> {
    let model = Arc::new(OpenAiChat::new(
        subq_reference()?,
        subq_profile(WIRE_CHAT)?,
        reasoning_capabilities(),
    )?);
    let config = quota_config()?;
    let mut quota = QuotaWindow::new(config.input_budget_per_minute);
    let mut campaign_failed = false;

    for concurrency in &config.concurrency_stages {
        let batch = run_batch(Arc::clone(&model), *concurrency, &config, &mut quota).await?;
        batch.emit(&config);
        match batch.classification() {
            "verified" => {}
            "provider_error_stop" => {
                return Err(format!("SubQ quota ramp stopped at concurrency {concurrency}").into());
            }
            _ => campaign_failed = true,
        }
    }
    if campaign_failed {
        return Err("SubQ quota ramp recorded at least one semantic mismatch".into());
    }
    Ok(())
}
