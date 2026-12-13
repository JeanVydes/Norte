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

## Choose an operation

- Generate text and tool calls, stream output, count prompt tokens, embed inputs,
  or rerank documents.
- Generate and edit images, transcribe or synthesize speech, compose audio,
  and submit video jobs.
- Run native Batch inference, build Realtime sessions, and use provider
  classifications, moderation, or decisions.

Availability depends on the selected wire and runtime. Consult the
[operation and runtime matrix](guide/src/reference/inference.md) for locally
verified coverage and provider limitations.

## Make a request

Add the SDK and the runtime used by this example.

```toml
[dependencies]
norte = { git = "https://github.com/JeanVydes/Norte", branch = "main", default-features = false, features = ["openai"] }
futures-util = "0.3"
tokio = { version = "1", features = ["macros", "rt-multi-thread"] }
```

Set `OPENAI_MODEL` to the model your application has selected and
`OPENAI_API_KEY` to the credential supplied by your environment. This example
shows manual profile configuration; the provider presets are documented below.

<!-- BEGIN GENERATED: responses-quickstart -->
```rust
use std::{env, error::Error};

use futures_util::StreamExt;
use norte::{GenerationCapabilities, Message, Modality, Model, ModelRequest, StreamEvent};
use norte::http::{AuthScheme, Endpoint, ServiceBinding, VendorProfile};
use norte::openai::{OpenAiResponses, WIRE_RESPONSES};

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error>> {
    let capabilities = GenerationCapabilities::builder()
        .input(Modality::Text)
        .output(Modality::Text)
        .build()?;
    let profile = VendorProfile::builder()
        .provider("openai")
        .wire(WIRE_RESPONSES)
        .base_url("https://api.openai.com/v1")
        .endpoint(Endpoint::Responses, "responses")
        .endpoint(Endpoint::CountTokens, "responses/input_tokens")
        .auth(AuthScheme::bearer(env::var("OPENAI_API_KEY")?))
        .build()?;
    let model = OpenAiResponses::new(
        ServiceBinding::builder(profile)
            .build()?
            .bind_model(env::var("OPENAI_MODEL")?)?,
        capabilities,
    )?;
    let mut stream = model
        .stream(ModelRequest::new(
            model.reference().clone(),
            vec![Message::user("Explain a prompt cache in one sentence.")],
        ))
        .await?;

    while let Some(event) = stream.next().await {
        if let StreamEvent::TextDelta { text, .. } = event? {
            print!("{text}");
        }
    }
    println!();
    Ok(())
}
```
<!-- END GENERATED: responses-quickstart -->

See the [cookbook](examples/cookbook/README.md) for native embeddings,
multimodal input and output, tools, and tests with a scripted model.

## Bind a wire and transport

Choose a model and declare its capabilities. Inspect a preset to discover a
service's public routes, authentication requirements, and protocol quirks.
Attach credentials at runtime. A compatible deployment can supply its own
profile and transport through the same public interfaces.

The application owns credentials, model choice, conversation storage,
authorization for tools, and scheduling. Norte owns request encoding, stream
framing, response decoding, and the native operations exposed by its ports.

Enable `schema` for Schemars descriptions of public contracts and automatic
typed tool declarations. Serde support and tool execution with an explicit
JSON schema are available independently. See the
[generated feature reference](norte/src/lib.rs) for adapters and integrations.

## Crates

<!-- BEGIN GENERATED: crates -->
| Crate | Purpose |
| --- | --- |
| [`norte`](norte/) | Facade for multimodal inference, native protocol adapters, and optional integrations. |
| [`norte-macros`](norte-macros/) | Attribute macros that turn plain Rust functions into typed, schema-described tools. |
| [`norte-core`](norte-core/) | Norte core: model requests, typed conversation data, streaming, tools, and adapter contracts. |
| [`norte-types`](norte-types/) | Shared types for Norte model capabilities and wire deviations. |
| [`norte-http`](norte-http/) | HTTP transport for AI provider clients: vendor profiles, auth schemes, retry policy and SSE decoding. |
| [`norte-anthropic`](norte-anthropic/) | Anthropic client: the Messages API with streaming, tool use, citations and prompt caching. |
| [`norte-openai`](norte-openai/) | OpenAI client: the Responses and Chat Completions APIs with streaming, tool calls and reasoning. |
| [`norte-gemini`](norte-gemini/) | Google Gemini client: generateContent with streaming, function calls, safety ratings and cached content. |
| [`norte-bedrock`](norte-bedrock/) | Amazon Bedrock client: Converse and ConverseStream with AWS EventStream framing, SigV4 and reasoning continuity. |
| [`norte-mistral`](norte-mistral/) | Native file jobs, classification and moderation on Mistral-compatible wires. |
| [`norte-voyage`](norte-voyage/) | Native file batches on Voyage-compatible wires. |
| [`norte-systemone`](norte-systemone/) | System One decision snapshots over a host-configured HTTP wire. |
| [`norte-stability`](norte-stability/) | Native Stability image generation and inpainting over Norte HTTP. |
| [`norte-elevenlabs`](norte-elevenlabs/) | Native sound effects and music generation over Norte HTTP. |
| [`norte-otel`](norte-otel/) | Optional OpenTelemetry instrumentation for Norte: GenAI and HTTP spans and metrics over the existing ports. |
| [`norte-tools`](norte-tools/) | The host tools an agent needs on disk: read, write, edit and run commands, bounded and audited. |
| [`norte-mcp`](norte-mcp/) | Model Context Protocol client and server: remote tools, resources and prompts as first-class tools. |
| [`norte-testing`](norte-testing/) | Scripted models, fixture replay and conformance suites for testing AI agent code. |
<!-- END GENERATED: crates -->

## Documentation

- [Inference capability and runtime matrix](guide/src/reference/inference.md)
- [Public API migration guide](guide/src/reference/public-api-migration.md)
- [User guide](https://jeanvydes.github.io/Norte/)
- [API reference](https://docs.rs/norte/)
- [Contributing](CONTRIBUTING.md)
- [Changelog](CHANGELOG.md)
- [Cookbook](examples/cookbook/README.md)
- [Benchmarks](benchmarks/README.md)

Run the workspace checks with `cargo fmt --all -- --check`,
`cargo clippy --workspace --all-targets -- -D warnings`, and
`cargo test --workspace`.

## License

MIT. See [LICENSE](LICENSE).
