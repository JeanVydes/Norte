//! The native default transport and target-specific absence of one.

use std::sync::Arc;

use norte_core::Result;

/// Builds the native HTTP client used when a service binding has no custom transport.
///
/// # Errors
/// Returns the native client construction error.
#[cfg(not(target_arch = "wasm32"))]
pub fn default_transport() -> Result<Arc<dyn crate::HttpTransport>> {
    Ok(Arc::new(crate::HttpClient::new()?))
}

/// Reports that the host must provide networking on wasm targets.
///
/// # Errors
/// Always returns an input error because browser and WASI hosts own their transport.
#[cfg(target_arch = "wasm32")]
pub fn default_transport() -> Result<Arc<dyn crate::HttpTransport>> {
    Err(norte_core::Error::InvalidInput(
        "this target requires a transport supplied by the host".into(),
    ))
}
