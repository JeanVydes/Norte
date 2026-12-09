//! Supervised full-duplex connections with an injected session codec.
//! Browsers and WASI do not get a native TCP or WebRTC transport from this crate.
#[cfg(not(target_arch = "wasm32"))]
#[path = "codec/mod.rs"]
pub mod framing;
#[cfg(not(target_arch = "wasm32"))]
mod native;
#[cfg(not(target_arch = "wasm32"))]
pub use native::SessionLimits;
#[cfg(not(target_arch = "wasm32"))]
mod binding;
#[cfg(not(target_arch = "wasm32"))]
pub use binding::SocketConnector;

#[cfg(not(target_arch = "wasm32"))]
pub use framing::SocketProtocol;
