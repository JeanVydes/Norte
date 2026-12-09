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

**A protocol-agnostic, multimodal AI inference SDK for Rust.** Use a typed
operation in your application and choose the wire that implements it at the
boundary. Norte doesn't require a model catalog, a gateway, or an agent runtime.
You supply the deployment, model, capabilities, and execution policy.

## What can I run?

| If you need to… | Use… |
| --- | --- |
| Generate or stream a response | Typed messages and events, structured outputs, tool calls, and reasoning continuity where the wire supports them. |
| Search, rank, or assess | Embeddings for representation, reranking for ordering, and separate ports for classification, moderation, or native decisions such as System One. |
| Prepare or run work asynchronously | Native token counting where available; native Batch for submit, status, and results. The host decides when to poll and where to store artifacts. |
| Work with media | Image generation and edits; speech transcription, translation, and synthesis; sound effects and music; Cloud Veo video generation and clip extension. |
| Interact in realtime | A native duplex session for OpenAI Realtime or Gemini Live. Receive audio with the format the wire actually reports, if any. |

A deployment that speaks Chat Completions does **not** automatically support
Batch, decisions, or embeddings. The [operation and runtime matrix](guide/src/reference/inference.md)
names individual wires, links the fixtures, and calls out unsupported cases.

## First request

From a checkout, run the [Chat Completions recipe](examples/cookbook/examples/model.rs).
Set `NORTE_BASE_URL` to a trusted compatible API base (including its version
prefix, not the full operation URL), `NORTE_MODEL` to a model ID your deployment
serves, and `NORTE_API_KEY` through your shell or secret manager. These are
inputs to the **example**, not a credential-discovery convention in Norte.

```sh
cargo run --manifest-path examples/cookbook/Cargo.toml --example model
```

It sends one streaming text request and prints the answer or refusal. A real
endpoint needs access and may bill the call. To try a local example without a
model, run the same command with `--example tools` instead.
See [getting started](guide/src/getting-started.md) to select Cargo features.

## Connect a deployment

A **vendor** is the deployment your application addresses. A **wire** is the
protocol it speaks. Several vendors can speak Chat Completions; one vendor
can expose Chat Completions and Responses as distinct wires. A
`VendorProfile` binds identity and wire to an origin, routes, authentication,
and typed deviations from the standard wire. Named presets are optional.

A **model** is identified by a host-supplied `ModelRef`. Its declared
capabilities say what it can accept. An **operation** is the contract your
code calls: for example, a ranker returns the ordering of input documents,
not generated text that the caller must parse. Use a profile override for a
different route or a supported quirk; implement the appropriate port for a
genuinely different protocol. See the [custom deployment fixture](norte-openai/tests/preset_surfaces.rs)
and [wire conventions](guide/src/reference/wire-conventions.md).

## Runtime and integrations

Native HTTP, browser Fetch, and WASI Preview 2 HTTP are different transports.
The browser ranking fixture supplies a local Fetch response; the Wasmtime
ranking fixture sends HTTP to a loopback server. Neither built-in port
supports multipart requests or duplex inference. Native WebSocket is opt-in.
Browser CORS and WASI network permissions still apply; don't ship service
credentials in a browser client.

The host owns tool authorization, conversation state, storage, and cancellation
policy. Pass scoped Files references or media to operations that accept them.
Use MCP for interoperable tools, resources, and prompts. Optional
[OpenTelemetry](norte-otel/) instruments logical operations and HTTP activity;
provider usage is reported when supplied, not estimated from text.

## Learn and verify

- [Guide](guide/src/index.md) · [Cookbook](examples/cookbook/README.md) · [Architecture and ownership](guide/src/architecture.md)
- [Contract checks and their limits](guide/src/reference/inference-conformance.md) · [Local benchmarks](benchmarks/README.md)
- [Published API reference](https://docs.rs/norte/) · Build rustdoc for this checkout with `cargo doc -p norte --all-features --no-deps`.
- [Contributing](CONTRIBUTING.md) · [Changelog](CHANGELOG.md)

A native fixture checks encoding and decoding; a loopback runtime test also
exercises the transport. Neither establishes live service entitlement or current
provider behavior. See the [CI workflow](.github/workflows/rust.yml) for the
toolchains and gates that run on a change.

## Workspace

The facade selects features. Shared vocabulary lives in `norte-types`, public
ports in `norte-core`, and transport and framing in `norte-http`. The native
wire crates own their protocol types and codecs; integrations are opt-in.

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

## License

MIT. See [LICENSE](LICENSE).
