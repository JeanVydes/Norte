# Norte cookbook

These compact, runnable recipes show the public API as an application uses
it. They depend on the `norte` facade rather than naming workspace crates
directly. A recipe may import core contracts from `norte` and a wire owner
from its feature-gated facade module, such as `norte::openai` or
`norte::anthropic`.

The cookbook intentionally shares a small fixture helper for the weather
tool used by the tool-loop examples. Other recipes keep the important service,
wire, model, capability, transport and authentication choices in the example
itself. Provider presets are described separately below and are not used to
hide configuration in the main recipes.

## Run a recipe

Run commands from the Norte repository root. Set each recipe's documented
credential and model environment variables in the process environment; the
examples do not read workstation-specific secret files or print credentials.
Recipes that call a remote service can consume provider quota.

```sh
cargo run --manifest-path examples/cookbook/Cargo.toml --example responses
```

For an offline tool-only example, no provider credential is needed:

```sh
cargo run --manifest-path examples/cookbook/Cargo.toml --example tools
```

The cookbook is an independent workspace because it compiles its recipes as
one consumer crate with an explicitly selected facade feature set. CI checks
that crate separately from the SDK workspace.

## Recipes

<!-- BEGIN GENERATED: cookbook-examples -->
| Example | What it demonstrates |
| --- | --- |
| `anthropic_continuity` | Anthropic Messages cache boundaries and assistant-history replay. |
| `anthropic_messages` | Anthropic Messages with explicit route, API key header, and version header. |
| `assessments` | Native classification and moderation remain separate provider operations. |
| `batch_anthropic` | Native Messages Batch submission, bounded status checks and streaming results. |
| `batch_bedrock` | Bedrock native batch from a manually signed regional control-plane profile. |
| `batch_gemini` | Gemini Developer API Batch with an inline, caller-correlated request. |
| `batch_mistral` | Submit and inspect a Mistral native file batch with a host-preuploaded JSONL file. |
| `batch_openai` | Submit, inspect and read one small OpenAI native batch. |
| `batch_voyage` | Submit and inspect a Voyage native rerank batch with a host-preuploaded JSONL file. |
| `bedrock_converse` | Amazon Bedrock ConverseStream with host-resolved AWS credentials. |
| `chat` | A bounded consumer-owned tool loop over multiple user messages. |
| `chat_logprobs` | OpenAI Chat Completions with token log probabilities. |
| `custom_chat` | A host-defined deployment that speaks the OpenAI Chat Completions wire. |
| `decisions` | Reuse the native System One decision wire with System One or SubQ Snap. |
| `deepseek_chat` | DeepSeek through the OpenAI Chat Completions wire. |
| `embeddings` | Embeddings: turning content into vectors, with no conversation at all. |
| `embeddings_gemini` | Multi-input native Gemini embeddings; usage is shown only when returned. |
| `files` | Provider Files through one neutral port, with each service configured by the host. |
| `gemini_generate` | Gemini `generateContent` streaming with explicit service configuration. |
| `generation_advanced` | OpenAI Responses reasoning, strict structured output, and parallel tools. |
| `image_in` | A picture in: bytes on the wire, with no engine and no session. |
| `image_operations` | Native OpenAI Images generation followed by an inline image edit. |
| `image_out` | Image generation through the explicit Images API media adapter. |
| `layer` | A layer: wrapping one model call, with no engine and no session. |
| `model` | A provider-blind request through the `Model` contract. |
| `openai_chat` | OpenAI Chat Completions with an explicit service profile. |
| `openrouter_chat` | OpenRouter through the OpenAI Chat Completions wire. |
| `otel_provider` | Host-configured OpenTelemetry SDK providers with local in-memory exporters. |
| `realtime_gemini` | One Gemini Live WebSocket session with an API key kept in the host environment. |
| `realtime_openai` | One OpenAI Realtime WebSocket session using the neutral session owner. |
| `rerank_bedrock` | Native Bedrock Agent Runtime reranking, including SigV4 session credentials. |
| `rerank_custom` | A host-defined indexed ranking protocol plugged into Norte's HTTP port. |
| `rerank_voyage` | Native indexed reranking through Voyage's `data` envelope. |
| `responses` | OpenAI Responses with an explicitly configured service profile. |
| `speech` | OpenAI speech synthesis and recognition using one manually configured media port. |
| `stability_inpaint` | Stability's native Core image edit with an explicit white-region mask. |
| `subq_chat` | SubQ Chat Completions through the OpenAI Chat wire. |
| `subq_responses` | SubQ Responses continuation through the OpenAI Responses wire. |
| `token_count` | Count the request input through the bound model's native Responses endpoint. |
| `tool_loop` | A bounded consumer-owned tool loop over the provider-neutral `Model` port. |
| `tools` | Declaring tools: three shapes, and the schema the model receives. |
| `filesystem` | Share one filesystem across Read, Write, Edit and Search. The host selects the search root. |
| `transport_policy` | A manually selected HTTP client policy on a live OpenAI Responses call. |
| `turn` | The engine's turn loop, reduced to its bones. |
| `video` | Cloud Veo submits an asynchronous job whose output remains in host-owned GCS. |
<!-- END GENERATED: cookbook-examples -->

## Presets

A preset is an optional, credential-free descriptor for a service plane. It
can describe provider and wire identity, base URL, relative routes, public
headers, authentication requirements, supporting resources and typed wire
quirks. It does not choose an adapter or model, declare model capabilities,
install a transport, supply credentials or authorize an operation.

Inspect a preset's `provider()`, `wire()`, `base_url()`, `routes()`,
`authentication()`, `default_headers()` and `quirks()` values. Customize it
with `VendorProfile::builder().preset(...)` and host-supplied authentication,
transport or deployment overrides. To reproduce it manually, copy the
inspected base URL, routes, headers and quirks into `VendorProfile::builder()`
and choose the authentication and transport explicitly. A preset and a manual
profile use the same service and model binding steps.

The preset APIs are convenience metadata. Every main cookbook recipe exposes
the configuration needed to understand and review the actual request path.
