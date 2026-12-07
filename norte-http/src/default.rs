//! The transport a host gets when it names none.
//!
//! An adapter never decides this: it asks for the default and holds whatever it
//! gets, so its own code is the same on every target. Only this file knows which
//! target it was compiled for.

use std::sync::Arc;

use norte_core::Result;

/// The default transport, or the error a target without one gives.
///
/// On a native target it is [`HttpClient`](crate::HttpClient), the process's own
/// sockets. On wasm there is no socket to open: the host owns the networking, so
/// it installs its transport with the adapter's `set_transport`, and this
/// default answers with a typed error until it does.
///
/// # Errors
///
/// Returns [`norte_core::Error::Provider`] when the native client cannot be
/// built.
#[cfg(not(target_arch = "wasm32"))]
pub fn default_transport() -> Result<Arc<dyn crate::HttpTransport>> {
    Ok(Arc::new(crate::HttpClient::new()?))
}

/// The default transport, or the error a target without one gives.
///
/// # Errors
///
/// Never fails on wasm: the answer is a transport that reports the missing one
/// when it is called.
#[cfg(target_arch = "wasm32")]
pub fn default_transport() -> Result<Arc<dyn crate::HttpTransport>> {
    Ok(Arc::new(NoTransport))
}

/// The transport of a wasm target that has none installed: every call says so.
#[cfg(target_arch = "wasm32")]
#[derive(Clone, Copy, Debug, Default)]
pub struct NoTransport;

#[cfg(target_arch = "wasm32")]
impl crate::HttpTransport for NoTransport {
    fn send(&self, _request: crate::port::HttpRequest) -> crate::port::TransportFuture<'_> {
        Box::pin(async {
            Err(norte_core::Error::InvalidInput(
                "no transport on this target; install one with the adapter's `set_transport`"
                    .to_owned(),
            ))
        })
    }
}
