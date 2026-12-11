//! The inference layer over the neutral contracts: the span it exports, the
//! metrics it records, and the stream it hands on unchanged.
//!
//! The cases are split by what they check: what a request and its events put on
//! the span ([`text`]), how an operation ends ([`lifecycle`]), what the host
//! configures ([`configuration`]), how context travels ([`context`]), what
//! the clock measures ([`clock`]) and how a signal is labelled ([`identity`]).

mod shared;
mod support;

mod clock;
mod configuration;
mod context;
mod identity;
mod lifecycle;
mod text;
mod usage;
