//! The transports, side by side: one file per runtime.
//!
//! - `native`: this host's process, over `reqwest`.
//! - `fetch`: a browser (or any `Fetch`-capable runtime), over
//!   `wasm-bindgen`.
//! - `wasi_http`: a `WASI` preview 2 runtime, over `wasi:http`.
//!
//! All three implement [`HttpTransport`](crate::HttpTransport), so an adapter
//! does not know which one it got. What differs between them is who owns the
//! sockets, the `TLS` and the DNS: the operating system, the browser, or the
//! wasm host.

#[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
pub mod fetch;
#[cfg(not(target_family = "wasm"))]
pub mod native;
#[cfg(all(
    target_arch = "wasm32",
    target_os = "wasi",
    target_env = "p2",
    feature = "wasi-http"
))]
pub mod wasi_http;
