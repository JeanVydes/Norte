//! Public binding composition contract: custom transports are reused without
//! constructing adapters or performing I/O during binding.

use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

use norte_core::{Error, ModelRef, ProviderId, Result};
use norte_http::{
    Endpoint, HttpRequest, HttpTransport, ServiceBinding, VendorProfile, port::TransportFuture,
};

#[derive(Default)]
struct RecordingTransport(AtomicUsize);

impl HttpTransport for RecordingTransport {
    fn send(&self, _: HttpRequest) -> TransportFuture<'_> {
        self.0.fetch_add(1, Ordering::Relaxed);
        Box::pin(async { Err(Error::Cancelled) })
    }
}

fn profile() -> Result<VendorProfile> {
    VendorProfile::builder()
        .provider("fixture")
        .wire("fixture.chat")
        .base_url("https://fixture.invalid/v1")
        .endpoint(Endpoint::Inference, "chat")
        .build()
}

#[test]
fn custom_transport_is_selected_once_and_model_identity_comes_from_profile() -> Result<()> {
    let transport = Arc::new(RecordingTransport::default());
    let erased: Arc<dyn HttpTransport> = transport.clone();
    let service = ServiceBinding::builder(profile()?)
        .transport(erased.clone())
        .build()?;

    assert!(Arc::ptr_eq(service.transport(), &erased));
    assert_eq!(transport.0.load(Ordering::Relaxed), 0);

    let binding = service.bind_model("model-a")?;
    assert_eq!(binding.reference().provider.as_str(), "fixture");
    assert!(Arc::ptr_eq(binding.transport(), &erased));
    assert_eq!(transport.0.load(Ordering::Relaxed), 0);

    let foreign = ModelRef::new(ProviderId::new("other")?, "model-b".parse()?);
    assert!(service.bind_reference(foreign).is_err());
    Ok(())
}
