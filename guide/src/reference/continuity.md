# Conversation continuity

Continuity is protocol state that an application chooses to preserve. Norte
does not own an agent session, conversation history, memory, compaction or
turn scheduler. A host builds each `ModelRequest` from the history it chooses
to send and decides which returned state to retain.

## Keep the identifiers distinct

| Value | Meaning | Owner |
| --- | --- | --- |
| Consumer history | The messages and media the host sends on a turn. | Application or harness. |
| Provider response ID | The identity of one completed or in-progress response; a wire may accept it for a later continuation. | Provider; the host stores and reuses it when appropriate. |
| Provider conversation ID | A remote conversation resource whose items may persist across responses. | Provider; the host is responsible for continuation and authorized cleanup. |
| `ContinuityToken` | A Norte typed container for wire-owned state that must be replayed or merged with later events. It is scoped to its wire and model. | The adapter interprets it; the host decides whether to persist or replay it. |
| `SessionId` | A host-supplied correlation identity attached to layer and tool-call context. It is not a provider response or conversation ID. | Host; Norte does not persist the session. OpenTelemetry records it as `gen_ai.conversation.id` only when `OtelConfig::with_session_id(true)` is enabled. |
| `SESSION_EXTENSION` | A reserved model-request extension whose string value OpenAI Chat and Responses may send as `prompt_cache_key`. It is not continuity state or a provider conversation ID. | Host populates the extension explicitly; the adapter interprets the cache-key behavior. It is not automatically derived from `SessionId`. |
| Reasoning signature or opaque block | Native state with provider-specific replay rules. Equal-looking values from different wires are not interchangeable. | The wire that produced it. |

The neutral response metadata exposes provider response and conversation IDs
separately when a response envelope supplies them. A host should preserve the
exact value and model/service scope required by the relevant adapter. A missing
ID does not imply that a provider discarded state.

## Responses continuation

The OpenAI Responses adapter offers two provider-managed continuation forms
through `ResponsesOptions`:

- `PreviousResponseId` sends the new input after one response ID. It is useful
  only when that service accepts the ID and has retained the response.
- `Conversation` appends the new input and output items to a provider-owned
  conversation. The provider may persist this resource independently of the
  request's `store` setting.

These are native Responses behaviors, not a generic session API. An adapter
does not retry a rejected continuation with a fabricated history. The host
chooses between replaying its own history and relying on a provider resource,
and should persist enough information to make that choice explicitly.

## Observed SubQ behavior

The verified SubQ Responses run used the documented Responses wire and a
synthetic request. Even when the request specified `store: false`, the raw
JSON and streaming responses exposed a conversation ID; the conversation's
items were retrievable, and deletion returned HTTP 200. The SDK's default
Responses options also returned a provider conversation ID, which the live
fixture deleted. SubQ's current documentation describes Responses turns as
conversation-backed and distinguishes that behavior from stateless Chat
Completions. Its zero-data-retention option changes the provider's storage
behavior. Do not treat `store: false` by itself as proof that a SubQ Responses
call left no remote resource.

This is evidence for the tested account, model and date, not a retention
guarantee for every service configuration. The raw/SDK observations and
continuation runs are recorded in the [SubQ conformance report](https://github.com/JeanVydes/Norte/blob/main/benchmarks/subq-conformance/README.md),
the sanitized [resource probe](https://github.com/JeanVydes/Norte/blob/main/benchmarks/subq-conformance/results/2026-12-11-sanitized.jsonl)
and the [continuation run](https://github.com/JeanVydes/Norte/blob/main/benchmarks/subq-conformance/results/continuity-growing-history-2026-12-11.jsonl).
Live probes create remote resources and delete the ones they identify. If a
host cannot confirm cleanup, it should retain the resource identifier for
authorized follow-up rather than silently forgetting it.

## Reasoning replay and prompt caching

Reasoning signatures, encrypted reasoning items, and provider tool-call
identifiers can be required to continue a native exchange. Preserve them using
the continuity adapter for the same wire and model; do not convert one
provider's signature into another provider's opaque block. If a tool call is
still unanswered, replaying without its required native state may be rejected
by the provider.

Prompt caching is also distinct from remote conversation history. OpenAI Chat
and Responses may derive a cache key from the `SESSION_EXTENSION` value. The
cache itself remains a provider behavior. Cache hits, cache writes and usage
counters appear only when the provider reports them. The host still chooses
what history or prefix to send, and should not infer that a response ID,
conversation ID or `SessionId` creates a durable SDK-side cache.

`SessionId` appears as `gen_ai.conversation.id` only when the host opts in to
that high-cardinality span attribute; the default is off. That telemetry
convention does not turn the host correlation ID into a remote conversation
resource. See the [layer context](https://github.com/JeanVydes/Norte/blob/main/norte-core/src/layer.rs),
[request extension key](https://github.com/JeanVydes/Norte/blob/main/norte-core/src/model.rs)
and [OpenTelemetry configuration](https://github.com/JeanVydes/Norte/blob/main/norte-otel/src/config.rs).
