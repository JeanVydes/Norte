# Public API migration

This release consolidates profile, transport and model composition. The old
constructors were removed; update every adapter call rather than adding a
compatibility wrapper.

## API inventory

| Classification | Previous surface | Current contract |
| --- | --- | --- |
| Preserve | `Model`, `EmbeddingModel`, `Reranker`, `DecisionModel`, `ProviderFiles`, `NativeBatch`, `BatchControl`, `RealtimeConnector` | Keep operation-specific ports and typed requests/results. |
| Consolidate | Separate profile, model reference and HTTP transport constructor arguments | `VendorProfileBuilder` → `ServiceBinding` → `ModelBinding` → specialized adapter. |
| Rename | Generation-only `Capabilities` | `GenerationCapabilities`; operation declarations use `OperationCapabilities` and `OperationSupport`. |
| Restructure | Preset methods that returned authenticated profiles or provider-specific client factories | Credential-free `WirePreset` descriptors consumed by `VendorProfile::builder().preset(...)`. |
| Remove | `VendorProfile::new`, profile `with_*` setters, adapter `.with_transport(...)`, `ModelBinding::into_adapter_parts`, generic `WireAdapter`, and duplicate `Capabilities` alias | Use the single builders and operation contracts in this guide. |

The naming change is deliberately breaking. A source search should find no
remaining public constructor or adapter setter from the removed column.

## Profiles by wire family

Build profiles for the codec and wire-family pairs your application uses. A
shared host or origin does not imply a shared protocol: configure separate
Chat, Files, Batch, Decisions, Moderation, Media and Realtime profiles when
those endpoints use different wire families. Each profile carries the
matching family and its own relative routes and authentication setup. Profiles
may use the same base URL. A reusable codec can serve more than one family
when its `supports_wire_family` contract explicitly permits them. Services
that truly share one family, routes and transport can share a `ServiceBinding`.

## Profiles and service bindings

Replace `VendorProfile::new(...)` and the profile fluent setters with one
validated builder. Routes are relative to the base URL, and credentials remain
explicit host inputs:

```rust,no_run
use std::error::Error;

use norte::{GenerationCapabilities, Modality};
use norte::http::{AuthScheme, Endpoint, ServiceBinding, VendorProfile};
use norte::openai::{OpenAiResponses, WIRE_RESPONSES};

fn main() -> Result<(), Box<dyn Error>> {
    let capabilities = GenerationCapabilities::builder()
        .input(Modality::Text)
        .output(Modality::Text)
        .build()?;
    let profile = VendorProfile::builder()
        .provider("my-deployment")
        .wire(WIRE_RESPONSES)
        .base_url("https://inference.example/v1")
        .endpoint(Endpoint::Responses, "responses")
        .auth(AuthScheme::bearer(std::env::var("INFERENCE_API_KEY")?))
        .build()?;
    let model = ServiceBinding::builder(profile)
        .build()?
        .bind_model("deployment-model")?;
    let _adapter = OpenAiResponses::new(model, capabilities)?;
    Ok(())
}
```

When a `WirePreset` applies, pass it to `.preset(...)` before supplying host
authentication. Presets never load credentials or create a profile. Use
`ServiceBindingBuilder::transport` to choose an injected client once; adapter
transport replacement methods have been removed. Share one `ServiceBinding`
between model bindings when they use the same service and transport.

File adapters require their resource routes in the profile. Configure
`Endpoint::Files` for each provider Files adapter and `Endpoint::Uploads` for
OpenAI multipart uploads or Gemini resumable uploads. The corresponding
credential-free service descriptors are `norte_openai::presets::files`,
`norte_anthropic::presets::files`, and `norte_gemini::presets::files`.
Gemini's upload route is resolved from the service origin because its upload
plane sits beside the `/v1beta` API path. File and upload IDs are encoded as
single path segments by the adapters.

## Adapter constructors

Generation adapters now take a provider-scoped `ModelBinding` and the
operation-specific descriptor:

Replace `OpenAiChat::new(reference, profile, capabilities)` with
`OpenAiChat::new(service.bind_model("chat-model")?, generation_capabilities)`.
For embeddings, use `OpenAiEmbeddings::new(service.bind_model("embedding-model")?,
embedding_capabilities)`. Both adapters retain the same validated service
transport.

The same pattern applies to Responses, Anthropic Messages, Gemini generation,
and Bedrock Converse. Auxiliary APIs that operate on a service rather than one
model take `ServiceBinding` (for example OpenAI Files, OpenAI Batch and
Anthropic/Gemini Files). WebSocket `SocketConnector` takes a `ModelBinding`.
Ranking takes a `ModelBinding`, a protocol codec and `RankLimits`.

### Batch construction

Prefer `OpenAiBatch::try_new` or `BedrockBatch::try_new` when assembling host
bindings. Both check the wire family at construction. OpenAI also checks the
`BatchJobs` collection route there. Bedrock checks the route for the specific
operation when invoked (`BatchSubmit`, `BatchList`, or `BatchJobs`). The
infallible `new` constructors preserve source compatibility and defer
validation. Submission, listing, retrieval, and cancellation on either adapter
validate the family and the route they use before transport I/O.

## Capabilities and presets

`norte_core::Capabilities` no longer exists. Use `GenerationCapabilities` for
generation-only declarations, `EmbeddingCapabilities` for embeddings, and
`OperationCapabilities`/`OperationSupport` for operation availability and
execution modes. Do not store batch, file or ranking permissions in a
generation descriptor.

OpenAI preset functions are `presets::chat`, `responses`, `embeddings`,
`batch`, `files`, `media`, `openrouter_chat`, and `all`. Anthropic and Gemini
also expose `files` descriptors; their `batch` descriptors include the
generation routes needed by the corresponding batch codec. Bedrock exposes
`presets::converse(region)`, `batch(region)`, `rerank(region)`, and
`all(region)`. Each descriptor is applied through the same profile builder as
manual configuration. Calls such as `surface.profile(auth)` and the previous
plural or provider-specific factory names were removed.

## Public types and serialization

Types whose invariants are validated by builders are no longer freely
constructible via public fields. Replace struct literals with the corresponding
builder and read values through getters. Serde data that has structural
constraints is validated on deserialization. Schemars support remains behind
the existing `schema` feature; it is not a required dependency.

## Downstream impact

| Responsibility | Consumer API |
| --- | --- |
| Compose services and models | Build a `VendorProfile`, inject a shared `Arc<dyn HttpTransport>` through `ServiceBinding::builder(...).transport(...)`, and call `bind_model` for model-scoped operations. Reuse the same transport across compatible service profiles. |
| Declare capabilities and execute | Give each adapter its operation-specific capability descriptor. Use `Model` and `ModelRequest` for generation, and consume `StreamEvent` or assemble it with `StreamAccumulator`. Use the matching core operation trait for other operations. |
| Apply policy and tools | Compose `Layer` implementations with `LayerStack`. The host invokes its tools with `ToolContext`, correlates results by tool-call ID, and controls authorization, cancellation, and iteration limits. |
| Manage provider resources | Use `ProviderFiles`, `NativeBatch`, and `BatchControl`. Persist `ProviderFileRef` or `JobRef` together with the host's service configuration key and resource scope. Restore the matching account, collection, routes and adapter with fresh credentials. Store a reference to credentials in host configuration. |
| Preserve continuity | Persist a `ContinuityToken` with its wire, model, and service context. Store provider response and conversation IDs separately, and use `ResponsesOptions` when the service supports continuation by ID. Keep host history, `SessionId` correlation, and any `SESSION_EXTENSION` prompt cache value separate. |
| Export telemetry | Supply the host's providers and instruments through `Telemetry`; use `OtelLayer` for operation observations and `OtelTransport` for HTTP observations. Keep exporter flush and shutdown under host control. |

This is a breaking Norte SDK change. Downstream integrations should update
their imports and constructors in one change, supply credentials through their
existing environment or secret-management layer, and rerun their public API
consumer build. No downstream repository is modified by this SDK migration.
