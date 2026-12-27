/// Where declarations are collected and looked up by name.
#[cfg(feature = "runtime")]
pub mod registry;

use std::fmt::Debug;
#[cfg(feature = "runtime")]
use std::{collections::BTreeMap, future::Future, pin::Pin, sync::Arc};

use serde_json::Value;
#[cfg(feature = "runtime")]
use tokio::sync::mpsc;
#[cfg(feature = "runtime")]
use tokio_util::sync::CancellationToken;

use crate::capability::ToolKind;
use crate::domain::media::MediaPart;
use crate::domain::part::{Part, TextPart};
use crate::error::{Error, Result};
#[cfg(feature = "runtime")]
use crate::id::{CallId, CorrelationId};
use crate::id::{ModelRef, ToolName};

#[cfg(feature = "runtime")]
mod context;
#[cfg(feature = "schema")]
mod declare;
#[cfg(feature = "runtime")]
mod inline;
mod schema;

#[cfg(feature = "runtime")]
pub use context::{Cancellation, ProgressSink, ToolCallInfo, ToolContext, ToolSignals};
pub use schema::*;

/// What a host metadata callback answers with.
///
/// It is a boxed future and not a plain map because a host may have to write
/// something before it answers (a journal row, a trace span): the engine calls
/// it right before the executor from an async context, so the callback waits
/// without blocking the runtime.
#[cfg(feature = "runtime")]
pub type MetadataFuture = Pin<Box<dyn Future<Output = BTreeMap<String, Value>> + Send>>;

/// The host callback behind a [`ToolMetadataProvider`].
#[cfg(feature = "runtime")]
type MetadataFn = dyn Fn(&ToolCallInfo) -> MetadataFuture + Send + Sync;

/// Supplies [`ToolContext::metadata`] for each execution.
///
/// The engine calls it right before the executor runs, both on the first
/// attempt and when a parked call resumes, so host data (tenant, actor, trace
/// id, a short-lived credential) reaches the tool without being written to the
/// session, the graph or the wire (FR-TOOL-7).
#[cfg(feature = "runtime")]
#[derive(Clone)]
pub struct ToolMetadataProvider(Arc<MetadataFn>);

#[cfg(feature = "runtime")]
impl ToolMetadataProvider {
    /// Wraps a host callback.
    #[must_use]
    pub fn new(provider: impl Fn(&ToolCallInfo) -> MetadataFuture + Send + Sync + 'static) -> Self {
        Self(Arc::new(provider))
    }

    /// The metadata for one call.
    pub async fn metadata(&self, info: &ToolCallInfo) -> BTreeMap<String, Value> {
        (self.0)(info).await
    }
}

#[cfg(feature = "runtime")]
impl Debug for ToolMetadataProvider {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ToolMetadataProvider(..)")
    }
}

/// Which output stream a progress chunk came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum ToolStream {
    /// Standard output.
    Stdout,
    /// Standard error.
    Stderr,
}

/// One progress chunk from a running tool.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ToolProgress {
    /// The stream the bytes came from.
    pub stream: ToolStream,
    /// The bytes themselves.
    #[serde(with = "crate::codec::bytes_base64")]
    pub bytes: Vec<u8>,
    /// Whether the chunk ends that stream.
    pub last: bool,
}

/// What a tool gives back. The engine packs it into the single Tool message the
/// next model turn sees.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ToolOutput {
    /// The result's content.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub parts: Vec<Part>,
    /// The result's structured value, where it has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub structured: Option<Value>,
    /// Whether the tool reported an error.
    #[serde(default)]
    pub is_error: bool,
}

impl ToolOutput {
    /// A result carrying one text part.
    #[must_use]
    pub fn text(text: impl Into<String>) -> Self {
        Self {
            parts: vec![Part::Text(TextPart::new(text))],
            structured: None,
            is_error: false,
        }
    }

    /// A result carrying a structured value.
    #[must_use]
    pub fn json(value: Value) -> Self {
        Self {
            parts: Vec::new(),
            structured: Some(value),
            is_error: false,
        }
    }

    /// An error result carrying one text part.
    #[must_use]
    pub fn error(text: impl Into<String>) -> Self {
        Self {
            is_error: true,
            ..Self::text(text)
        }
    }

    /// Adds a media part to the result.
    #[must_use]
    pub fn with_media(mut self, media: MediaPart) -> Self {
        self.parts.push(Part::Media(media));
        self
    }
}

/// A typed tool argument type: JSON-schema describable, serializable and usable
/// as a call payload.
#[cfg(feature = "schema")]
pub trait ToolArgs: schemars::JsonSchema + serde::Serialize + Send + Sync + 'static {}

#[cfg(feature = "schema")]
impl<T> ToolArgs for T where T: schemars::JsonSchema + serde::Serialize + Send + Sync + 'static {}

/// The original `Norte` tool shape: a typed call from `A` to `R`.
#[cfg(feature = "schema")]
#[async_trait::async_trait]
pub trait FnExecutor<A, R>: Send + Sync
where
    A: ToolArgs,
    R: serde::Serialize + Send + Sync + 'static,
{
    /// Runs the tool with parsed arguments.
    async fn call(&self, args: A) -> Result<R>;

    /// Context-aware entry point. The default keeps existing tools untouched.
    async fn call_with_context(&self, _context: &ToolContext, args: A) -> Result<R> {
        self.call(args).await
    }
}

/// Static name and description for a tool type.
///
/// The `#[tool(...)]` attribute macro implements this trait for a struct, but it
/// can also be written by hand. Two registrations build on it:
///
/// - `FnDeclarator` for plain tools, whose executor returns a serializable
///   result;
/// - `ToolDeclarator` for rich tools, whose executor returns [`ToolOutput`].
///
/// Both are implemented for any type that combines `FnExecutor` with this trait
/// and `Clone`, so a registration never restates the argument and result types.
pub trait ToolMetadata {
    /// Registered tool name, as sent to the model.
    const NAME: &'static str;

    /// Human-readable description shown to the model.
    const DESCRIPTION: &'static str;
}

/// Declares a plain tool from its metadata and executor.
#[cfg(feature = "schema")]
pub trait FnDeclarator<A, R>: Send + Sync
where
    A: ToolArgs,
    R: serde::Serialize + Send + Sync + 'static,
{
    /// The declaration: name, description and the schema generated from `A`.
    fn declare(&self) -> FunctionDeclaration<A, R>;
}

#[cfg(feature = "schema")]
impl<A, R, T> FnDeclarator<A, R> for T
where
    A: ToolArgs + serde::de::DeserializeOwned + Debug + 'static,
    R: serde::Serialize + Send + Sync + 'static,
    T: FnExecutor<A, R> + ToolMetadata + Clone + Send + Sync + 'static,
{
    fn declare(&self) -> FunctionDeclaration<A, R> {
        FunctionDeclaration::new(T::NAME, T::DESCRIPTION, Arc::new(self.clone()))
    }
}

/// A typed rich-tool registration: like [`FnDeclarator`], but for a tool whose
/// executor returns the [`ToolOutput`] envelope directly, so text parts, media
/// and the error flag reach the model untouched.
#[cfg(feature = "schema")]
pub trait ToolDeclarator<A>: Send + Sync
where
    A: ToolArgs,
{
    /// The declaration: name, description and the schema generated from `A`.
    fn declare_tool(&self) -> ToolDeclaration<A>;
}

#[cfg(feature = "schema")]
impl<A, T> ToolDeclarator<A> for T
where
    A: ToolArgs + serde::de::DeserializeOwned + Debug + 'static,
    T: FnExecutor<A, ToolOutput> + ToolMetadata + Clone + Send + Sync + 'static,
{
    fn declare_tool(&self) -> ToolDeclaration<A> {
        ToolDeclaration::new(T::NAME, T::DESCRIPTION, Arc::new(self.clone()))
    }
}

#[cfg(all(test, feature = "schema"))]
#[path = "../../tests/unit/tool/tests.rs"]
mod tests;
