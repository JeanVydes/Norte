//! # Norte
//!
//! Native inference in Rust across provider protocols and modalities.
//!
//! The facade exposes typed operation contracts and feature-selected wire
//! adapters. Provider identity, wire protocol, model identity, model
//! capabilities, transport and authentication are separate host choices.
//! Applications own model selection, credentials and conversation state.
//!
//! This example configures the Responses wire manually. Its credential and
//! model come from the process environment; the `no_run` fence type-checks
//! the complete request path without making a network call.
//!
//! ```rust,no_run
//! use std::{env, error::Error};
//!
//! use futures_util::StreamExt;
//! use norte::http::{AuthScheme, Endpoint, ServiceBinding, VendorProfile};
//! use norte::openai::{OpenAiResponses, WIRE_RESPONSES};
//! use norte::{GenerationCapabilities, Message, Modality, Model, ModelRequest, StreamEvent};
//!
//! #[tokio::main]
//! async fn main() -> Result<(), Box<dyn Error>> {
//!     let profile = VendorProfile::builder()
//!         .provider("openai")
//!         .wire(WIRE_RESPONSES)
//!         .base_url("https://api.openai.com/v1")
//!         .endpoint(Endpoint::Responses, "responses")
//!         .auth(AuthScheme::bearer(env::var("OPENAI_API_KEY")?))
//!         .build()?;
//!     let model = OpenAiResponses::new(
//!         ServiceBinding::builder(profile)
//!             .build()?
//!             .bind_model(env::var("OPENAI_MODEL")?)?,
//!         GenerationCapabilities::builder()
//!             .input(Modality::Text)
//!             .output(Modality::Text)
//!             .build()?,
//!     )?;
//!     let mut stream = model
//!         .stream(ModelRequest::new(
//!             model.reference().clone(),
//!             vec![Message::user("Explain provider and wire identity in one sentence.")],
//!         ))
//!         .await?;
//!     while let Some(event) = stream.next().await {
//!         if let StreamEvent::TextDelta { text, .. } = event? {
//!             print!("{text}");
//!         }
//!     }
//!     Ok(())
//! }
//! ```
//!
//! # Features
//!
//! <!-- BEGIN GENERATED: features -->
//! | Feature | Adds |
//! | --- | --- |
//! | `default` | openai, schema |
//! | `schema` | norte-core/schema |
//! | `http` | norte-http |
//! | `systemone` | norte-systemone, http |
//! | `voyage` | norte-voyage, http |
//! | `mistral` | norte-mistral, http |
//! | `openai` | norte-openai, http |
//! | `anthropic` | norte-anthropic, http |
//! | `gemini` | norte-gemini, http |
//! | `bedrock` | norte-bedrock, http |
//! | `realtime` | norte-http/websocket, norte-openai?/realtime, norte-gemini?/realtime, http |
//! | `elevenlabs` | norte-elevenlabs, http |
//! | `stability` | norte-stability, http |
//! | `otel` | norte-otel, http |
//! | `google` | gemini |
//! | `tools` | norte-tools, schema |
//! | `media` | norte-core/media |
//! | `mcp` | norte-mcp |
//! | `testing` | norte-testing |
//! | `full` | schema, systemone, voyage, mistral, openai, anthropic, gemini, realtime, elevenlabs, stability, bedrock, otel, tools, media, mcp |
//! <!-- END GENERATED: features -->

#![forbid(unsafe_code)]

pub use norte_core::*;

/// The reference blob store, available without reaching into `norte_core::blob`.
pub use norte_core::blob::InMemoryBlobStore;

/// The `#[tool]` attribute, with `ToolMetadata` resolved through this crate.
pub use norte_macros::tool_via_facade as tool;

#[cfg(feature = "http")]
pub use norte_http as http;

#[cfg(feature = "anthropic")]
pub use norte_anthropic as anthropic;
#[cfg(feature = "bedrock")]
pub use norte_bedrock as bedrock;
#[cfg(feature = "media")]
pub use norte_core::media_image as media;
#[cfg(feature = "elevenlabs")]
pub use norte_elevenlabs as elevenlabs;
#[cfg(feature = "gemini")]
pub use norte_gemini as gemini;
#[cfg(feature = "mcp")]
pub use norte_mcp as mcp;
#[cfg(feature = "openai")]
pub use norte_openai as openai;
#[cfg(feature = "otel")]
pub use norte_otel as otel;
#[cfg(feature = "stability")]
pub use norte_stability as stability;
#[cfg(feature = "testing")]
pub use norte_testing as testing;
#[cfg(feature = "tools")]
pub use norte_tools as tools;

/// Built-in credential-free service descriptors, grouped by provider.
/// The host materializes them through [`http::VendorProfile::builder`], then
/// binds credentials, transport, model identity, and the operation adapter.
pub mod presets {
    #[cfg(feature = "anthropic")]
    pub use norte_anthropic::presets as anthropic;
    #[cfg(feature = "bedrock")]
    pub use norte_bedrock::presets as bedrock;
    #[cfg(feature = "elevenlabs")]
    pub use norte_elevenlabs::presets as elevenlabs;
    #[cfg(feature = "gemini")]
    pub use norte_gemini::presets as gemini;
    #[cfg(feature = "mistral")]
    pub use norte_mistral::presets as mistral;
    #[cfg(feature = "openai")]
    pub use norte_openai::presets as openai;
    #[cfg(feature = "stability")]
    pub use norte_stability::presets as stability;
    #[cfg(feature = "systemone")]
    pub use norte_systemone::presets as systemone;
    #[cfg(feature = "systemone")]
    pub use norte_systemone::presets::subq;
    #[cfg(feature = "voyage")]
    pub use norte_voyage::presets as voyage;
}

/// The types an application imports once.
///
/// `Result` stays out: `norte_core::Result<T>` takes one type parameter and would
/// shadow the standard `Result` of `fn main() -> Result<(), Box<dyn Error>>`.
/// Import `norte::Result` where that alias is what you want, as a tool
/// implementation does.
pub mod prelude {
    #[cfg(feature = "schema")]
    pub use norte_core::FnExecutor;
    pub use norte_core::blob::InMemoryBlobStore;
    pub use norte_core::{
        Error, GenerationCapabilities, Layer, Message, Modality, Model, ModelRef, Part, Role,
        ToolOutput, ToolRegistry, TurnOptions, Usage,
    };

    // The host tool suite needs a native target: it runs processes and touches
    // the filesystem, neither of which wasm32 has.
    #[cfg(all(feature = "tools", not(target_arch = "wasm32")))]
    pub use norte_tools::{EditTool, ReadTool, ShellTool, WriteTool};
}

/// Native mistral wire implementations.
#[cfg(feature = "mistral")]
pub use norte_mistral as mistral;

/// Native voyage wire implementations.
#[cfg(feature = "voyage")]
pub use norte_voyage as voyage;

/// The System One decision wire.
#[cfg(feature = "systemone")]
pub use norte_systemone as systemone;

#[cfg(test)]
mod tests {

    use super::*;

    #[test]
    fn the_root_is_the_core() {
        let reference = ModelRef::new(
            ProviderId::new("openai").expect("a provider"),
            ModelId::new("my-model").expect("a model"),
        );
        assert_eq!(reference.provider.as_str(), "openai");
        assert_eq!(reference.model.as_str(), "my-model");
    }
}
