//! # Norte
//!
//! Native inference in Rust across provider protocols and modalities.
//!
//! The facade exposes the core operation contracts and feature-selected native
//! adapters, transports and integration helpers. Applications choose models,
//! credentials, capabilities and state. Bind the port for the operation you
//! need, such as generation, embeddings, media, Batch or Realtime.
//!
//! ```
//! # #[cfg(feature = "openai")]
//! # {
//! # use norte::{Capabilities, Modality};
//! let capabilities = Capabilities::builder()
//!     .input(Modality::Text)
//!     .output(Modality::Text)
//!     .build();
//! let model = norte::presets::openai_responses("my-model", "sk-test", capabilities)?;
//! # }
//! # Ok::<(), norte::Error>(())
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

#[cfg(feature = "anthropic")]
pub use norte_anthropic::AnthropicMessages;
#[cfg(feature = "gemini")]
pub use norte_gemini::GeminiGenerate;
#[cfg(feature = "openai")]
pub use norte_openai::{OpenAiChat, OpenAiEmbeddings, OpenAiResponses};

/// The vendor presets, side by side: one function per provider and wire, each
/// returning a ready adapter for a model id, an API key and a [`Capabilities`]
/// declaration.
///
/// ```
/// # #[cfg(feature = "openai")]
/// # {
/// # use norte::{Capabilities, Modality};
/// # let capabilities = Capabilities::builder().input(Modality::Text).build();
/// // The Responses wire, the primary surface...
/// let model = norte::presets::openai_responses("my-model", "sk-test", capabilities.clone())?;
/// // ...or Chat Completions, the wire most compatible vendors speak.
/// let model = norte::presets::openai_chat("my-model", "sk-test", capabilities)?;
/// # }
/// # Ok::<(), norte::Error>(())
/// ```
pub mod presets {
    #[cfg(feature = "anthropic")]
    pub use norte_anthropic::presets::{
        anthropic, anthropic_batch_preset, anthropic_preset, anthropic_profile,
    };
    #[cfg(feature = "bedrock")]
    pub use norte_bedrock::presets::{
        bedrock_converse, bedrock_converse_profile, bedrock_converse_profile_with_api_key,
        bedrock_presets, bedrock_rerank_preset,
    };
    #[cfg(feature = "gemini")]
    pub use norte_gemini::presets::{
        gemini, gemini_batch_preset, gemini_decisions_preset, gemini_embeddings_preset,
        gemini_preset, gemini_profile,
    };
    #[cfg(feature = "openai")]
    pub use norte_openai::presets::{
        openai_batch_preset, openai_chat, openai_chat_preset, openai_chat_profile,
        openai_embeddings, openai_embeddings_preset, openai_embeddings_profile,
        openai_media_preset, openai_presets, openai_responses, openai_responses_preset,
        openai_responses_profile, openrouter_preset,
    };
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
        Capabilities, Error, Layer, Message, Modality, Model, ModelRef, Part, Role, ToolOutput,
        ToolRegistry, TurnOptions, Usage,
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
        assert_eq!(reference.to_string(), "openai/my-model");
    }
}
