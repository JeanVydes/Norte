+# Crates

<!-- BEGIN GENERATED: crates -->
| Crate | Responsibility |
| --- | --- |
| `norte` | The Norte facade: provider adapters, streaming model requests, and optional tool integrations |
| `norte-macros` | Attribute macros that turn plain Rust functions into typed, schema-described tools |
| `norte-core` | Norte core: model requests, typed conversation data, streaming, tools, and adapter contracts |
| `norte-types` | Shared types for Norte model capabilities and wire deviations |
| `norte-http` | HTTP transport for AI provider clients: vendor profiles, auth schemes, retry policy and SSE decoding |
| `norte-anthropic` | Anthropic client: the Messages API with streaming, tool use, citations and prompt caching |
| `norte-openai` | OpenAI client: the Responses and Chat Completions APIs with streaming, tool calls and reasoning |
| `norte-gemini` | Google Gemini client: generateContent with streaming, function calls, safety ratings and cached content |
| `norte-bedrock` | Amazon Bedrock client: Converse and ConverseStream with AWS EventStream framing, SigV4 and reasoning continuity |
| `norte-mistral` | Native file jobs, classification and moderation on Mistral-compatible wires |
| `norte-voyage` | Native file batches on Voyage-compatible wires |
| `norte-systemone` | System One decision snapshots over a host-configured HTTP wire |
| `norte-stability` | Native Stability image generation and inpainting over Norte HTTP |
| `norte-elevenlabs` | Native sound effects and music generation over Norte HTTP |
| `norte-otel` | Optional OpenTelemetry instrumentation for Norte: GenAI and HTTP spans and metrics over the existing ports |
| `norte-tools` | The host tools an agent needs on disk: read, write, edit and run commands, bounded and audited |
| `norte-mcp` | Model Context Protocol client and server: remote tools, resources and prompts as first-class tools |
| `norte-testing` | Scripted models, fixture replay and conformance suites for testing AI agent code |
<!-- END GENERATED: crates -->

## Runtime boundary

Norte is a library of model-call and tool primitives. It does not provide a
session store, turn loop, commit protocol, or conversation persistence layer.
Applications own interaction history, tool policy, retries, cancellation, and
persistence. `BlobStore` remains a separate media-bytes port in core; it does
not store sessions or conversations.
