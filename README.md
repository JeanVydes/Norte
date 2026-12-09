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

**Provider-neutral model and tool APIs for Rust.** Norte gives applications a
shared message model, typed capabilities, provider adapters, and streaming
events. It also offers optional tool, media, and MCP integrations. Your
application controls conversation history, tool loops, sessions, and storage.

## Features

- Stream model responses through one provider-neutral API.
- Use OpenAI, Anthropic, and Google adapters, or connect OpenAI-compatible
  endpoints through the OpenAI adapter.
- Declare model capabilities and supported parameters explicitly.
- Add tools, image input and output, and MCP support through opt-in features.
- Keep runtime policy and conversation persistence in your application.

Norte does not include a model catalogue. Applications supply model IDs and
capabilities from their own configuration or trusted catalogue.

## Install

Add Norte to your `Cargo.toml`:

```toml
[dependencies]
norte = { git = "https://github.com/JeanVydes/Norte", branch = "main", features = ["openai"] }
futures-util = "0.3"
tokio = { version = "1", features = ["macros", "rt-multi-thread"] }
```

The `openai` feature is enabled by default. Add `anthropic` or `gemini` for
those providers. Optional integrations include `tools`, `media`, and `mcp`.
The `full` feature enables all provider and integration features.

## Make a request

This program spells out the vendor it talks to, sends one request, and
prints the stream events. Create a binary crate, add the dependencies above to
its `Cargo.toml`, save the complete program as `src/main.rs` and run
`cargo run`. Nothing is read from the environment: the endpoint, the model and
the key are constants, so replace `API_KEY` with a real key.

```rust
use std::error::Error;

use futures_util::StreamExt;
use norte::http::{AuthScheme, VendorProfile};
use norte::openai::{OpenAiResponses, WIRE_RESPONSES, openai_endpoints};
use norte::{Capabilities, Message, Modality, Model, ModelRequest};

const ENDPOINT: &str = "https://api.openai.com/v1";
const MODEL: &str = "gpt-6.2-sol";
const API_KEY: &str = "sk-REPLACE_ME";

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error>> {
    let capabilities = Capabilities::builder()
        .input(Modality::Text)
        .output(Modality::Text)
        .build();
    // The vendor is data: where to send requests, which path each operation
    // lives at, how to authenticate them and which wire to speak. Any
    // OpenAI-compatible endpoint is these values.
    let profile = VendorProfile::new("openai".parse()?, WIRE_RESPONSES.parse()?, ENDPOINT)?
        .with_endpoints(openai_endpoints())
        .with_auth(AuthScheme::bearer(API_KEY));
    let model = OpenAiResponses::new(
        format!("openai/{MODEL}").parse()?,
        profile,
        capabilities,
    )?;
    let request = ModelRequest::new(
        model.reference().clone(),
        vec![Message::user("What is a prompt cache?")],
    );

    let mut stream = model.stream(request).await?;
    while let Some(event) = stream.next().await {
        println!("{:?}", event?);
    }

    Ok(())
}
```

The [model example](examples/cookbook/examples/model.rs) shows the same flow
with an explicit endpoint profile. The [cookbook](examples/cookbook/README.md)
also includes tool loops, chat history, image input and output, and scripted
models for tests.

## Crates

<!-- BEGIN GENERATED: crates -->
| Crate | Purpose |
| --- | --- |
| [`norte`](norte/) | The Norte facade: provider adapters, streaming model requests, and optional tool integrations. |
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
