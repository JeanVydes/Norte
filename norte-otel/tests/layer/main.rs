//! The inference layer over the neutral contracts: the span it exports, the
//! metrics it records, and the stream it hands on unchanged.
//!
//! The cases are split by what they check: what a request and its events put on
//! the span ([`text`]), how an operation ends ([`lifecycle`]), what the host
//! configures ([`configuration`]) and how context travels ([`context`]).

mod shared;
mod support;

mod configuration;
mod context;
mod lifecycle;
mod text;
