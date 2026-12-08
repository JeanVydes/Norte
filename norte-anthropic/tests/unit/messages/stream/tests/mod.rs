//! The stream decoder's tests, split by what they pin.
//!
//! `shared` is the setup every case uses; each other file is one behaviour of
//! the decoder.

mod citations;
mod continuity;
mod failures;
mod provider_tools;
mod shared;
mod text_and_usage;
