//! The `Responses` request mapping, by domain: the body it builds, the
//! messages it maps, the media it sends, the tools and the vendor extras.
//!
//! They exercise the public surface: `OpenAiResponses::request_body` and
//! `request_body_with_quirks` through the helpers below.

mod shared;

mod cache;
mod instructions;
mod params;
mod reasoning;
mod tools;
