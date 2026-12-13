//! Credential-free native and compatible service surfaces.
//!
//! Each function returns a [`WirePreset`](norte_http::vendor::WirePreset) for
//! composition through [`VendorProfile::builder`](norte_http::VendorProfile::builder).

mod surfaces;

pub use surfaces::{
    all, batch, chat, decision, embeddings, files, media, moderation, openrouter_chat, realtime,
    responses,
};
