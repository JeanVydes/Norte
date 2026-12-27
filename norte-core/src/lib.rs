#![forbid(unsafe_code)]
#![doc = "`Norte` core: the domain model, the streaming pipeline, capabilities, and the contracts a provider or an adapter implements."]

pub mod assessment;
pub mod audio_inference;
pub mod batch;
pub mod classification;
pub mod decision;
pub mod image_inference;
pub mod moderation;
pub mod realtime;
pub mod speech;
pub mod token_count;
pub mod video;

extern crate self as norte_core;

/// The blob port: content-addressed bytes for media.
pub mod blob;
/// What a model declares it can do, and the typed features the engine checks.
pub mod capability;
/// Canonical byte encodings shared by persistence and the wire.
pub mod codec;
/// The value types a conversation is made of.
pub mod domain;
/// The embedding port and the request and answer types it moves.
pub mod embedding;
/// The error type and its variants.
pub mod error;
/// The provider-file capability: remote files managed by a provider's API.
pub mod files;
/// Typed identifiers, digests and wire families.
pub mod id;
/// The layer trait that wraps one model call.
pub mod layer;
/// The provider-file seam for media parts.
pub mod media_adapter;
/// Image preprocessing: resize and re-encode images before a model sees them.
#[cfg(feature = "media")]
pub mod media_image;
/// The model port and the request it receives.
pub mod model;
/// What a vendor says about its models, for discovery.
pub mod model_catalog;
/// A continuity for a wire that has none.
pub mod no_continuity;
/// Independent inference operations, remote jobs, and execution modes.
pub mod operation;
/// Media preprocessing before a request is built.
pub mod preprocess;
/// Native, query-relative document ranking.
pub mod rerank;
/// Stream events and the accumulator that folds them into parts.
pub mod stream;
/// Poison-tolerant mutex access for long-lived hosts.
pub mod sync;
/// Tool declarations, the registry and execution.
pub mod tool;
/// The pieces every wire body is read with: base64 and `JSON` fields.
pub mod wire;

pub use blob::BlobStore;
pub use capability::{
    CacheMechanism, Feature, GenerationCapabilities, GenerationCapabilitiesBuilder, Modality,
    ModalityCapabilities, ModalityCapabilitiesBuilder, ModalityLimits, ModalityLimitsBuilder,
    Reasoning, ReasoningBuilder, ReasoningEffort, ReasoningRequest, StreamingGranularity,
    StructuredOutputMode, ToolKind,
};
pub use domain::continuity::{
    ContinuityFragment, ContinuityScope, ContinuitySemantics, ContinuityToken, ReplayDecision,
};
pub use domain::logprob::{LogprobAlternative, LogprobValue, TokenLogprob};
pub use domain::media::{MediaFile, MediaKind, MediaMetadata, MediaPart, MediaSource, MimeType};
pub use domain::message::{
    CacheClass, FinishReason, Message, MessageOrigin, MessageStatus, Usage, VendorUsage,
};
pub use domain::moderation::SafetyRating;
pub use domain::part::{
    Citation, CitationSource, ExtensionPart, Part, ProviderTool, ProviderToolCallPart,
    ProviderToolResultPart, ReasoningPart, ReasoningVisibility, RefusalPart, TextPart,
    ToolCallPart, ToolResultPart,
};
pub use domain::role::Role;
pub use embedding::{
    Embedding, EmbeddingCapabilities, EmbeddingCapabilitiesBuilder, EmbeddingInput, EmbeddingModel,
    EmbeddingRequest, EmbeddingResponse, EmbeddingUsage, EncodingFormat,
};
pub use error::{Error, ProviderError, ProviderErrorKind, Result};
pub use files::PartReader;
pub use files::port::ProviderFiles;
pub use files::{
    ChecksumAlgorithm, FileCapabilities, FileCapabilitiesBuilder, FileChecksum, FileCursor,
    FileDeleteResult, FileDownload, FileExpiration, FileListRequest, FileMetadata, FileOperation,
    FileOrigin, FilePage, FileSource, FileState, FileUploadRequest, ProviderFileRef, UploadMode,
    reported_digest,
};
pub use id::{
    BlobId, CacheKey, CallId, CorrelationId, Digest, GenerationId, MAX_CACHE_KEY_LEN, ModelId,
    ModelRef, NodeId, ProviderId, ToolName, VendorExtensionKey, WireFamily,
};
pub use layer::{
    Continuation, Layer, LayerContext, LayerStack, ModelContinuation, ShortCircuitReason,
    synthetic_stream,
};
pub use media_adapter::MediaAdapter;
#[cfg(feature = "media")]
pub use media_image::{ImageOutput, ImagePreprocessor};
pub use model::{
    ContinuityAdapter, GenerationParams, MAX_TOP_LOGPROBS, Model, ModelRequest, ModelStream,
    PARTIAL_TOOLS_KEY, StreamLimits, TURN_OPTIONS_KEY, ToolChoice, TurnOptions,
    splice_vendor_extensions,
};
pub use norte_macros::tool;
pub use norte_types::{
    AuthRequirement, GenerationSupport, GenerationSupportBuilder, ParameterSupport, SupportedParam,
};
pub use operation::{
    ExecutionMode, InferenceOperation, JobAction, JobPhase, JobRef, OperationCapabilities,
    OperationCapabilitiesBuilder, OperationRequirements, OperationSupport, OperationTransport,
};
pub use preprocess::{MediaPayload, MediaPreprocessor};
pub use stream::{Accumulated, StreamAccumulator, StreamEvent};
#[cfg(feature = "runtime")]
pub use tool::registry::ToolRegistry;
#[cfg(feature = "runtime")]
pub use tool::{
    AnyFunction, Cancellation, MetadataFuture, ProgressSink, ToolCallInfo, ToolContext,
    ToolMetadataProvider, ToolSignals,
};
#[cfg(feature = "schema")]
pub use tool::{
    FnDeclarator, FnExecutor, FunctionDeclaration, ToolArgs, ToolDeclaration, ToolDeclarator,
    registry::FnTool,
};
pub use tool::{ToolMetadata, ToolOutput, ToolProgress, ToolSpec, ToolStream};
