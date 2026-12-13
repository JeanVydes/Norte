//! Dropping a decision owns cancellation of the pending transport future.
use norte_core::{
    ModelRef, Result,
    decision::{DecisionModel, DecisionRequest, Evidence, Question},
};
use norte_http::ported::binding::JsonBinding;
use norte_http::{
    Endpoint, HttpRequest, HttpTransport, ServiceBinding, VendorProfile, port::TransportFuture,
};
use norte_systemone::decision::SystemOneDecision;
use std::{
    num::NonZeroUsize,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    task::{Context, Waker},
};
struct Pending(Arc<AtomicUsize>);
struct Held(Arc<AtomicUsize>);
impl Drop for Held {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}
impl HttpTransport for Pending {
    fn send(&self, _: HttpRequest) -> TransportFuture<'_> {
        let held = self.0.clone();
        Box::pin(async move {
            held.fetch_add(1, Ordering::SeqCst);
            let _guard = Held(held);
            std::future::pending().await
        })
    }
}
#[test]
fn dropping_an_inflight_decision_releases_the_http_operation() -> Result<()> {
    let held = Arc::new(AtomicUsize::new(0));
    let model = ModelRef::new("fixture".parse()?, "test".parse()?);
    let profile = VendorProfile::builder()
        .provider(model.provider.clone())
        .wire(norte_systemone::WIRE_DECISIONS)
        .base_url("https://invalid.example")
        .endpoint(Endpoint::Decision, "systemone")
        .build()?;
    let a = SystemOneDecision::new(
        JsonBinding::new(
            ServiceBinding::builder(profile)
                .transport(Arc::new(Pending(held.clone())))
                .build()?
                .bind_reference(model)?,
            NonZeroUsize::new(1024).expect("nonzero"),
        ),
        super::support::decision_limits(),
    )?;
    let request = DecisionRequest::new(Evidence::text("text"))
        .with_question("readable", Question::predicate("Is this text?"))
        .expect("unique question name");
    let mut response = a.decide(request);
    assert!(
        response
            .as_mut()
            .poll(&mut Context::from_waker(Waker::noop()))
            .is_pending()
    );
    assert_eq!(held.load(Ordering::SeqCst), 1);
    drop(response);
    assert_eq!(held.load(Ordering::SeqCst), 0);
    Ok(())
}
