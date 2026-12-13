<p align="center">
  <img src="https://raw.githubusercontent.com/JeanVydes/Norte/main/assets/banner.jpg" alt="Norte" width="100%">
</p>

# Norte

<p align="center">
  <a href="https://github.com/JeanVydes/Norte/actions/workflows/rust.yml"><img src="https://github.com/JeanVydes/Norte/actions/workflows/rust.yml/badge.svg?branch=main" alt="CI"></a>
  <a href="https://github.com/JeanVydes/Norte/blob/main/LICENSE"><img src="https://img.shields.io/badge/license-MIT-blue.svg" alt="License: MIT"></a>
  <img src="https://img.shields.io/badge/MSRV-1.85-blue.svg" alt="MSRV: 1.85">
  <img src="https://img.shields.io/badge/edition-2024-blue.svg" alt="Edition: 2024">
</p>

**A multimodal, multiprotocol inference SDK for Rust.** Norte gives applications
typed operation contracts and native provider adapters. Use the same
application-facing port across compatible implementations while preserving
native behavior for each protocol.

A provider is the service or deployment identity; a wire is the protocol it
speaks; a model ID and its capabilities are supplied by the host. These are
separate choices. For example, `OpenAiResponses` encodes the Responses wire,
while `VendorProfile` supplies the provider identity, origin, route and
authentication. A compatible deployment can use that adapter without being
identified as OpenAI. Norte does not select a model or infer capabilities from
its name.

## Choose an operation

- Generate text and tool calls, stream output, count prompt tokens, embed inputs,
  or rerank documents.
- Generate and edit images, transcribe or synthesize speech, compose audio,
  and submit video jobs.
- Manage provider files and uploads, run native Batch inference, build Realtime
  sessions, and use provider classifications, moderation, or decisions.

Availability depends on the selected wire and runtime. Consult the
[operation and runtime matrix](https://github.com/JeanVydes/Norte/blob/main/guide/src/reference/inference.md) for locally
verified coverage and provider limitations.

## Make a request

Install Norte 0.1 and add the runtime used by this example.

```toml
[dependencies]
norte = { version = "0.1.0", default-features = false, features = ["openai"] }
futures-util = "0.3"
tokio = { version = "1", features = ["macros", "rt-multi-thread"] }
```

Set `OPENAI_MODEL` to the model your application has selected and
`OPENAI_API_KEY` to the credential supplied by your environment. This example
shows manual profile configuration; the provider presets are documented below.

<!-- BEGIN GENERATED: responses-quickstart -->
```rust
//! OpenAI Responses with an explicitly configured service profile.
//!
//! Set `OPENAI_API_KEY` and `OPENAI_MODEL`, then run:
//!
//! ```sh
//! cargo run --manifest-path examples/cookbook/Cargo.toml --example responses
//! ```

use std::{env, error::Error};

use norte::http::{AuthScheme, Endpoint, ServiceBinding, VendorProfile};
use norte::openai::{OpenAiResponses, WIRE_RESPONSES};
use norte::stream::collect;
use norte::{GenerationCapabilities, Message, Modality, Model, ModelRequest};

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error>> {
    let profile = VendorProfile::builder()
        .provider("openai")
        .wire(WIRE_RESPONSES)
        .base_url("https://api.openai.com/v1")
        .endpoint(Endpoint::Responses, "responses")
        .auth(AuthScheme::bearer(env::var("OPENAI_API_KEY")?))
        .build()?;
    let model = OpenAiResponses::new(
        ServiceBinding::builder(profile)
            .build()?
            .bind_model(env::var("OPENAI_MODEL")?)?,
        GenerationCapabilities::builder()
            .input(Modality::Text)
            .output(Modality::Text)
            .build()?,
    )?;
    let _response = collect(
        &model,
        ModelRequest::new(
            model.reference().clone(),
            vec![Message::user("Explain a prompt cache in one sentence.")],
        ),
    )
    .await?;
    Ok(())
}
```
<!-- END GENERATED: responses-quickstart -->

See the [cookbook](https://github.com/JeanVydes/Norte/blob/main/examples/cookbook/README.md) for 44 compiled recipes covering
native embeddings, multimodal input and output, tools, and deterministic tests
with a scripted model.

The same Responses adapter can bind to a compatible service with its own
provider identity, origin, credential and model. This second, compiled recipe
uses the Responses wire with SubQ's service configuration:

<!-- BEGIN GENERATED: subq-responses-quickstart -->
```rust
//! SubQ Responses continuation through the OpenAI Responses wire.
//!
//! Set `SUBQ_API_KEY` and `SUBQ_MODEL`, then run:
//!
//! ```sh
//! cargo run --manifest-path examples/cookbook/Cargo.toml --example subq_responses
//! ```
//!
//! The request leaves `store` false, but that alone is not a promise that the
//! provider keeps no conversation resource. This recipe records each safe
//! conversation id returned by the provider and deletes it after the turns.

use std::{env, error::Error};

use futures_util::StreamExt;
use norte::http::{AuthScheme, Endpoint, HttpMethod, HttpRequest, ServiceBinding, VendorProfile};
use norte::openai::{OpenAiResponses, ResponsesContinuation, ResponsesOptions, WIRE_RESPONSES};
use norte::{
    GenerationCapabilities, Message, Modality, Model, ModelRequest, StreamAccumulator, StreamEvent,
    StreamLimits,
};

const BASE_URL: &str = "https://api.subq.ai/v1";

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error>> {
    let profile = VendorProfile::builder()
        .provider("subq")
        .wire(WIRE_RESPONSES)
        .base_url(BASE_URL)
        .endpoint(Endpoint::Responses, "responses")
        .auth(AuthScheme::bearer(env::var("SUBQ_API_KEY")?))
        .build()?;
    let model = OpenAiResponses::new(
        ServiceBinding::builder(profile)
            .build()?
            .bind_model(env::var("SUBQ_MODEL")?)?,
        GenerationCapabilities::builder()
            .input(Modality::Text)
            .output(Modality::Text)
            .build()?,
    )?;

    let mut conversations = Vec::new();
    let first = run_turn(
        &model,
        "Remember the synthetic code word LILAC.",
        None,
        &mut conversations,
    )
    .await;
    let second = match &first {
        Ok(response_id) => {
            run_turn(
                &model,
                "What was the synthetic code word? Reply with only the word.",
                Some(response_id),
                &mut conversations,
            )
            .await
        }
        Err(_) => Err("first Responses turn failed".into()),
    };
    let cleanup = delete_conversations(&model, &conversations).await;

    let generation = match (first, second) {
        (Ok(_), Ok(_)) => Ok(()),
        (Err(error), _) => Err(error),
        (_, Err(error)) => Err(error),
    };
    match (generation, cleanup) {
        (Ok(()), Ok(())) => Ok(()),
        (Err(error), Ok(())) => Err(error),
        (Ok(()), Err(_)) => Err("SubQ generation completed but conversation cleanup failed".into()),
        (Err(_), Err(_)) => Err("SubQ generation and conversation cleanup failed".into()),
    }
}

async fn run_turn(
    model: &OpenAiResponses,
    prompt: &str,
    previous_response_id: Option<&str>,
    conversations: &mut Vec<String>,
) -> std::result::Result<String, Box<dyn Error>> {
    let request = ModelRequest::new(model.reference().clone(), vec![Message::user(prompt)]);
    let options = ResponsesOptions {
        store: false,
        continuation: previous_response_id.map(ResponsesContinuation::PreviousResponseId),
        ..ResponsesOptions::default()
    };
    let mut stream = model.stream_with_options(request, options).await?;
    let mut accumulator = StreamAccumulator::new(StreamLimits::default());
    let mut response_id = None;
    let mut unsafe_conversation_id = false;

    while let Some(event) = stream.next().await {
        let event = event?;
        if let StreamEvent::ResponseMetadata {
            provider_response_id,
            provider_conversation_id,
            ..
        } = &event
        {
            if provider_response_id.is_some() {
                response_id.clone_from(provider_response_id);
            }
            if let Some(id) = provider_conversation_id {
                if safe_conversation_id(id) {
                    if !conversations.iter().any(|seen| seen == id) {
                        conversations.push(id.clone());
                    }
                } else {
                    unsafe_conversation_id = true;
                }
            }
        }
        if let StreamEvent::TextDelta { text, .. } = &event {
            print!("{text}");
        }
        match event {
            StreamEvent::Continuity { index, fragment } => {
                accumulator.merge_continuity(index, fragment, model.continuity())?;
            }
            other => {
                accumulator.apply(other)?;
            }
        }
    }

    if unsafe_conversation_id {
        return Err("provider returned a conversation id unsafe for cleanup routing".into());
    }
    let answer = accumulator.finish()?;
    let finish_reason = answer
        .finish_reason
        .as_ref()
        .ok_or("Responses stream ended without a Finish event")?;
    println!(
        "\nfinish reason: {finish_reason:?}; usage: {:?}; parts: {}",
        answer.usage,
        answer.parts.len()
    );
    let response_id = response_id.ok_or("provider omitted the response id needed to continue")?;
    Ok(response_id)
}

fn safe_conversation_id(id: &str) -> bool {
    id.starts_with("conv_")
        && id.len() < 160
        && id
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || character == '_')
}

async fn delete_conversations(
    model: &OpenAiResponses,
    ids: &[String],
) -> std::result::Result<(), Box<dyn Error>> {
    for id in ids {
        let path = format!("conversations/{id}");
        let request = HttpRequest::on(model.profile(), HttpMethod::Delete, &path)?;
        let response = model.transport().send(request).await?;
        norte::http::ported::check_status(response).await?;
    }
    Ok(())
}
```
<!-- END GENERATED: subq-responses-quickstart -->

SubQ Messages is not shown as compatible: the candidate `/v1/messages` route
returned HTTP 404 in the recorded account/origin probe. That observation does
not establish that every possible Messages-compatible deployment is
unsupported.

## Architecture and ownership

Norte separates provider identity, wire protocol, model identity, declared
capabilities, transport and authentication. A `VendorProfile` describes a
service and its routes. `ServiceBinding` selects a shared transport, and
`ModelBinding` adds the host-selected model ID for an operation adapter. The
adapter encodes and decodes its native protocol. Provider presets are optional,
credential-free descriptors; manual profile construction is complete and is
the path shown above.

Applications choose models, supply capabilities and credentials, store
conversation history and continuity, and decide whether and how to execute tool
calls. Norte does not include a model catalog, agent loop, session store,
application policy or automatic tool execution. Public ports and protocol
adapters let applications add compatible services without a Norte-owned
provider registry.

## Streams and continuity

`Model::stream` yields typed events. Consume those events when the application
needs incremental output, or use `norte::stream::collect` for a completed assistant
message. `StreamAccumulator` preserves partial content and usage when a stream
ends with an error. Continuity tokens belong to a wire and its model context;
provider response or conversation IDs are separate values. Persist them with
the host's service context and follow each adapter's documented continuation
contract. See the [continuity guide](https://github.com/JeanVydes/Norte/blob/main/guide/src/reference/continuity.md).

## Layers, quirks and observability

`Layer` and `LayerStack` compose around model calls for reusable host behavior.
Typed `Quirk` values describe known protocol deviations; an adapter validates
requests against its declared capabilities and quirks instead of inferring
support from a model name. Enable the `otel` facade feature to use the optional
OpenTelemetry crate. `OtelLayer` observes logical operations and `OtelTransport`
observes HTTP separately. The host supplies providers and exporters and owns
their flush and shutdown lifecycle.

## Portability and limits

Norte uses Rust 2024 and supports Rust 1.85 or newer. Native, browser Fetch and
WASI Preview 2 have different transport behavior. Browser and WASI builds pass
the verified target checks, while runtime tests cover selected deterministic
request shapes; neither result certifies every operation or provider. Built-in
browser and WASI transports do not support multipart or streamed uploads, and
native duplex Realtime is not available through those transports. Browser
requests also depend on deployment CORS policy. Consult the
[operation and runtime matrix](https://github.com/JeanVydes/Norte/blob/main/guide/src/reference/inference.md) for tested
surfaces and explicit limitations. Provider availability, account quotas,
model behavior and deployment-specific capabilities remain external inputs.

An optional ICR knowledge integration remains future work. Norte's manual
configuration works independently; ICR is neither a required dependency nor an
internal model catalog.

## Bind a wire and transport

Choose a model and declare its capabilities. Inspect a preset to discover a
service's public routes, authentication requirements, and protocol quirks.
Attach credentials at runtime. A compatible deployment can supply its own
profile and transport through the same public interfaces.

The application owns credentials, model choice, conversation storage,
authorization for tools, and scheduling. Norte owns request encoding, stream
framing, response decoding, and the native operations exposed by its ports.

The composition is `VendorProfile` → `ServiceBinding` → `ModelBinding` →
operation adapter when an operation is model-bound. Service-scoped operations,
such as provider Files or Batch control, use the service binding directly.
Transport and authentication are configured at the service boundary and are
shared by model bindings on that service.

Enable `schema` for Schemars descriptions of public contracts and automatic
typed tool declarations. Serde support and tool execution with an explicit
JSON schema are available independently. See the
[generated feature reference](https://github.com/JeanVydes/Norte/blob/main/norte/src/lib.rs) for adapters and integrations.

## Optional service presets

Presets are credential-free service descriptors. They report a provider and
wire, base URL, relative routes, supported authentication requirements,
public headers and typed protocol quirks. They do not provide credentials,
model IDs, per-model capabilities, transport instances or an adapter. Inspect
the descriptor before adding host authentication, then customize it through
`VendorProfile::builder()` or reproduce the same fields manually. The main
quickstart and cookbook recipes use manual configuration so those choices
remain visible.

## Crates

<!-- BEGIN GENERATED: crates -->
| Crate | Purpose |
| --- | --- |
| [`norte`](https://github.com/JeanVydes/Norte/tree/main/norte) | Facade for multimodal inference, native protocol adapters, and optional integrations. |
| [`norte-macros`](https://github.com/JeanVydes/Norte/tree/main/norte-macros) | Attribute macros that turn plain Rust functions into typed, schema-described tools. |
| [`norte-core`](https://github.com/JeanVydes/Norte/tree/main/norte-core) | Norte core: model requests, typed conversation data, streaming, tools, and adapter contracts. |
| [`norte-types`](https://github.com/JeanVydes/Norte/tree/main/norte-types) | Shared types for Norte model capabilities and wire deviations. |
| [`norte-http`](https://github.com/JeanVydes/Norte/tree/main/norte-http) | HTTP transport for AI provider clients: vendor profiles, auth schemes, retry policy and SSE decoding. |
| [`norte-anthropic`](https://github.com/JeanVydes/Norte/tree/main/norte-anthropic) | Anthropic client: the Messages API with streaming, tool use, citations and prompt caching. |
| [`norte-openai`](https://github.com/JeanVydes/Norte/tree/main/norte-openai) | OpenAI client: the Responses and Chat Completions APIs with streaming, tool calls and reasoning. |
| [`norte-gemini`](https://github.com/JeanVydes/Norte/tree/main/norte-gemini) | Google Gemini client: generateContent with streaming, function calls, safety ratings and cached content. |
| [`norte-bedrock`](https://github.com/JeanVydes/Norte/tree/main/norte-bedrock) | Amazon Bedrock client: Converse and ConverseStream with AWS EventStream framing, SigV4 and reasoning continuity. |
| [`norte-mistral`](https://github.com/JeanVydes/Norte/tree/main/norte-mistral) | Native file jobs, classification and moderation on Mistral-compatible wires. |
| [`norte-voyage`](https://github.com/JeanVydes/Norte/tree/main/norte-voyage) | Voyage-compatible reranking and native file batches. |
| [`norte-systemone`](https://github.com/JeanVydes/Norte/tree/main/norte-systemone) | System One decision snapshots over a host-configured HTTP wire. |
| [`norte-stability`](https://github.com/JeanVydes/Norte/tree/main/norte-stability) | Native Stability image generation and inpainting over Norte HTTP. |
| [`norte-elevenlabs`](https://github.com/JeanVydes/Norte/tree/main/norte-elevenlabs) | Native sound effects and music generation over Norte HTTP. |
| [`norte-otel`](https://github.com/JeanVydes/Norte/tree/main/norte-otel) | Optional OpenTelemetry instrumentation for Norte: GenAI and HTTP spans and metrics over the existing ports. |
| [`norte-tools`](https://github.com/JeanVydes/Norte/tree/main/norte-tools) | The host tools an agent needs on disk: read, write, edit and run commands, bounded and audited. |
| [`norte-mcp`](https://github.com/JeanVydes/Norte/tree/main/norte-mcp) | Model Context Protocol client and server: remote tools, resources and prompts as first-class tools. |
| [`norte-testing`](https://github.com/JeanVydes/Norte/tree/main/norte-testing) | Scripted models, fixture replay and conformance suites for testing AI agent code. |
<!-- END GENERATED: crates -->

## Documentation

- [Inference capability and runtime matrix](https://github.com/JeanVydes/Norte/blob/main/guide/src/reference/inference.md)
- [Conversation continuity and provider state](https://github.com/JeanVydes/Norte/blob/main/guide/src/reference/continuity.md)
- [Public API migration guide](https://github.com/JeanVydes/Norte/blob/main/guide/src/reference/public-api-migration.md)
- [User guide](https://jeanvydes.github.io/Norte/)
- [API reference](https://docs.rs/norte/)
- [Contributing](https://github.com/JeanVydes/Norte/blob/main/CONTRIBUTING.md)
- [Changelog](https://github.com/JeanVydes/Norte/blob/main/CHANGELOG.md)
- [Cookbook](https://github.com/JeanVydes/Norte/blob/main/examples/cookbook/README.md)
- [Benchmarks](https://github.com/JeanVydes/Norte/blob/main/benchmarks/README.md)

Run the local workspace, cookbook and guide checks with `python3 scripts/check.py`.
CI also checks the declared MSRV, stable and beta toolchains, generated-document
freshness, browser and WASI targets, transport loopbacks, fuzzing and dependency
security. Live provider checks remain separate and require credentials.

## License

MIT. See [LICENSE](https://github.com/JeanVydes/Norte/blob/main/LICENSE).
