# Changelog

All notable changes to Norte are recorded here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and the project follows
[semantic versioning](https://semver.org/spec/v2.0.0.html).

Every crate in the workspace shares the version in `[workspace.package]`, so one
entry describes the whole set.

## [0.0.2] - Unreleased

Draft. Not published.

### Changed

- The public construction path is consolidated: build profiles with
  `VendorProfile::builder()`, select transports in `ServiceBinding`, bind
  provider-scoped model IDs with `bind_model`, and pass `ModelBinding` to
  model-specific adapters. Presets are credential-free descriptors consumed
  by the same profile builder. `Capabilities` is replaced by
  `GenerationCapabilities`; operation declarations use
  `OperationCapabilities`.

- `ShellLimits::allow_indefinite` is on by default, so a `shell` request with
  `timeout_ms: 0` runs without a bound unless the host turns the flag off. The
  tool schema now says so, and a host that needs every call bounded can refuse
  the request and apply its default timeout.

- Realtime audio includes wire-reported format on each event. Session owners
  read one stream through `receive`. Native socket codecs receive distinct text
  and binary messages.
- Construct generation, Batch and other operations with the preset for the
  selected surface. OpenAI route lookup is available through each preset's
  `endpoints` method.
- Batch lifecycle operations now use `BatchControl`, asynchronous submission
  uses `NativeBatch`, and typed outcomes are available through `BatchResults`.
- Third-party tools supply a borrowed JSON value for
  `AnyFunction::parameters_schema`. Core builds can enable the `schema`
  feature to derive tool schemas from Rust argument types.

### Added
- Responses `ResponseMetadata` now exposes the optional provider-managed
  `provider_conversation_id`, enabling hosts to continue or delete a resource
  surfaced by a wire. The SubQ Savant 1.4 live probe found persisted
  conversations even when `store` was `false`; the ID is surfaced for host
  ownership and cleanup.
- Optional Schemars support for public identifiers, capability descriptors and
  the credential-free authentication contract.
- Native OpenAI Responses storage and continuation under caller control.
  Stateful input can carry only the new turn, including replies to previously
  emitted tool calls.

### Migration notes
- Exhaustive patterns matching `StreamEvent::ResponseMetadata` must account
  for `provider_conversation_id` or add `..`; its serde field defaults to
  absent when reading older serialized events. Do not interpret `store: false`
  as a provider-wide no-retention guarantee.
- Realtime audio is now `RealtimeEvent::Audio { bytes, format }`. Read frames
  from `RealtimeSession::receive`; `DetailedRealtimeFrame` and
  `receive_detailed` have been removed. The format is attached to the audio
  event, so callers no longer need a second metadata lookup by event index.
- `openai_endpoints()` has been removed. Select the named preset for the
  operation and read its routes with `preset.endpoints()`; a compatible custom
  route can still be added to the resulting profile.
- Typed tool declarations (`ToolArgs`, `FnExecutor`, `FnDeclarator`,
  `ToolDeclarator`, `FunctionDeclaration`, and their registry helpers) require
  the `schema` feature. Enable `norte-core/schema` or the facade's `schema`
  feature to keep deriving schemas from Rust argument types. Dynamic tools can
  implement `AnyFunction::parameters_schema()` and return a borrowed JSON
  value without Schemars.
- `Quirks` is a `BTreeSet<Quirk>` alias: use set operations directly, pass
  `&Quirk` to `contains`, and expect iteration to yield references.
- `SseDecoder::push` returns `Vec<Result<SseEvent>>`; handle each frame result
  and call `finish()` at EOF to validate an unterminated remainder.
- Batch lifecycle control, native submission and typed results are separate
  ports. Move lifecycle calls to `BatchControl`, submission to `NativeBatch`,
  and result retrieval to `BatchResults`; do not treat submission as a
  lifecycle operation.


- `norte-bedrock`, an adapter for Amazon Bedrock's `Converse` and
  `ConverseStream` APIs. Bedrock serves many models behind one wire, so the
  crate ships no model table: the host supplies the capabilities, the model
  reference and a profile. The streaming response is an AWS `EventStream`, a
  binary framing of headers and a JSON payload, not SSE, so `norte-http` now
  decodes that framing as its own protocol while generation codecs retain
  operation-specific request and stream inspection hooks.
- AWS Signature Version 4 in `norte-http`, as an authentication scheme a
  profile carries. It covers the method, path, query, headers and body hash, so
  every transport signs the request it is about to send, after the URL and the
  headers are final; a retry signs again. Credentials are the host's, and their
  secrets never reach `Debug`.
- The browser element list reports what a control is, not only what it says. Each
  entry gains `href` for a link, and `disabled` and `checked` when they are
  true — a link's text says what it offers and not where it leads, so a model
  without the destination either guesses or clicks to find out, and a click that
  was a question navigates away from the page it was asking about; a disabled
  button looks like any other and does nothing, which is a failure the model
  cannot explain from what it was shown. The three are left out when absent or
  false: the list exists because a page has hundreds of controls, and a field
  that is usually absent must not be written on every row. The `filter` matches
  a link by its destination too, since finding one by where it goes is the search
  a model actually has.
- `ToolContext::progress()` hands back the sink the engine installed, which is
  what a host that wraps a tool call needs to keep passing progress on. The
  context already returned the cancellation and detach tokens its setters took;
  this is the same thing for the sink. A wrapper that replaces the sink to file
  output elsewhere can forward to the engine's while the call is still its to
  report.
- A shell request can ask to be detached before it starts. `detach: true` makes
  the call answer as soon as the process starts and leave it running, which is
  the same path a host takes when it detaches a call from outside — the process
  is handed on either way. The flag is a field rather than a second tool because
  a request with unknown fields is rejected, so a host cannot offer it without
  the executor knowing the name.
- The browser tool works with the tabs a browser already has, instead of a page
  it picked for itself. `list_tabs` reports every open tab with the one being
  driven marked, `switch_tab` moves to a tab that is already open — by id or by
  a URL or title substring — `open_tab` opens one on purpose, and `close_tab`
  closes one. Driving a tab brings it to the front, so the person and the model
  look at the same page: a click the model makes is one the person can watch,
  and what the person does next is what the model reads. The tool also remembers
  the tab it is on, where before every reconnection drove whichever page the
  endpoint listed first.
- What the browser tool sends back is bounded, and says when it was cut. A page
  has hundreds of interactive elements and each one is a line of JSON in the
  context on every navigation; `extract_dom` and `navigate` returned all of them,
  at up to a hundred characters each, so a busy page cost thousands of tokens a
  call. The list is now capped (`BrowserLimits::max_elements`, eighty by default,
  overridable per request with `max_elements`, where `0` returns none) and
  filterable by a case-insensitive substring of an element's label or
  placeholder (`filter`), and the answer carries `elements_matched` when the cap
  hid any. A bounded list that does not say it is bounded reads as the whole
  page, which is worse than a shorter one that admits it.
- A shell call can ask for no time bound. `timeout_ms: 0` means "no bound" rather
  than zero milliseconds — a value that would kill every process before it
  started — and a host grants it only when it sets `ShellLimits::allow_indefinite`,
  which is off by default. The case it exists for is a background call that starts
  something long-lived, such as a browser with a debug port open for the rest of
  the session. The process is still the host's to kill: the group guard, the
  cancellation token and the detach token all reach an unbounded call exactly as
  they reach a bounded one, so `Ctrl-C` and a dropped future end it as before.

### Changed

- `Quirks` is now a `BTreeSet<Quirk>` alias rather than a collection wrapper.
  `contains` takes `&Quirk`, iteration yields references, and insertion returns
  whether the set changed. Serialized quirk names and ordering are unchanged.
- `SseDecoder::push` now returns `Vec<Result<SseEvent>>`. Callers must handle
  malformed or oversized input; frames are bounded to 8 MiB, without a panic or
  silent truncation. Complete events preceding a bad frame are delivered before
  its terminal error, regardless of HTTP chunk boundaries. `finish` validates
  the remaining buffer at EOF.
- Model-call layers traverse the configured slice by reference instead of
  allocating a boxed continuation chain and cloning layer references per call.
- Provider streams share one decoding pipeline that preserves trailing usage
  and drops the source immediately after its first error.
- The facade smoke package is part of workspace validation again, exercising
  the current facade and macros rather than the removed harness API.

- The browser tool's answer to the model is a table, not a JSON object. The
  object repeated every key on every element, and on a page of ordinary links the
  keys were half the bytes: eighty elements were 7 096 bytes against 4 313 in
  this form, 40% less for the same fields, on the answer a real page makes the
  largest. One line per element with fixed columns — `id|tag|text|href|flags` —
  with a `|` in a label escaped so it cannot shift the columns after it. The
  `structured` value is unchanged, so the host, the tests and the telemetry read
  what they always did; only what the model sees is smaller. `text` is left
  uncompressed although it is the largest field: it is what the model reads to
  decide, and a list of prefixes is a list nobody can act on.

### Fixed

- SSE requests apply `request_timeout` to opening through successful headers,
  including connection retries, not to the lifetime of an active response.
  `stream_idle_timeout` bounds the subsequent wait between events. Non-streaming
  requests remain bounded through their response body, and timeouts are not
  automatically replayed as connection failures.
- Provider adapters and `collect` reject EOF without a `Finish` event instead
  of reporting an incomplete generation as successful. The accumulator can still
  recover partial content when a host cancels intentionally.
- Continuity tokens arriving after a part closes are retained in the final
  accumulated part. Restarting an open index or overwriting a completed index
  fails without discarding the earlier content; tool argument parsing is shared
  between explicit closure and final accumulation.
- Explicit request fields rejected by a vendor quirk fail with a capability
  error instead of silently disappearing. Validation also covers vendor
  extensions; automatic usage/cache hints may still be omitted.
- Dependency validation no longer references the removed `norte-harness` crate.
  Current facade, layer and stream documentation distinguishes library contracts
  from host-owned turn execution, persistence and cancellation.

- Cancelling a turn no longer leaves a tool call unanswered. A cancel that
  landed after the model streamed a call — or while tools ran — committed the
  assistant message and stopped, and the session went idle with a `tool_call`
  it would never run: the loop was closed for nobody, so the next turn appended
  below an open call, and a replay across models refused to drop a continuity
  token while a result was pending, which is a session that can no longer switch
  model or compact. The engine now commits a cancelled error result for every
  call it did not answer, in the same commit as the message, so an interrupted
  turn leaves the session idle and the tool loop closed.

- The host's element cap is a ceiling, not a default. A request could ask for
  more and get it: `max_elements: 5000` on a page of twelve hundred links
  returned all twelve hundred — 107 KB, about thirty thousand tokens, a third of
  a context window — for a number typed without knowing how big the page was. A
  bound the caller can raise is not a bound, and this one is the tool's only
  defence against a page whose controls are unbounded. A request may ask for
  fewer, and for none; asking for more is clamped, and the answer keeps saying
  what the cap left out.
- The browser tool's `max_elements` and `filter` reach it. They were siblings of
  `action`, so the `extract_dom` branch of the schema declared `{type}` and
  nothing else: a model reading the branch it was about to call had no way to
  know either field existed, and the answer came back whole while the call
  looked like it had asked for a bound. Moving them into `action` was the other
  half of the trap — `deny_unknown_fields` does not apply to an internally
  tagged enum, so serde dropped them without an error and the bound was silently
  the host's. They live in the variant that uses them now, which is both where
  the schema shows them and where a model writes them.
- A media part survives being stored. `MediaSource` was internally tagged —
  `#[serde(tag = "source")]` — which serde supports only for variants whose
  payload is a map, and three of the four are a string or the bytes themselves.
  Serializing any of them failed with "cannot serialize tagged newtype variant
  MediaSource::Blob containing a string", so a session holding an image could not
  be committed at all: the image failed at the store, before the provider was
  ever asked. The enum is adjacently tagged (`content = "value"`) now, which is
  the shape serde writes and reads for a newtype variant, and a round-trip test
  covers all four sources and a `Message` carrying one.
- An `edit` that would change nothing is a failure, not a success. `search` and
  `replace` being the same text used to be accepted — reported as "applied,
  nothing changed", which reads as done — so a model that heard it never
  retried, and the mistake stood. A whitespace-tolerant match was worse: it
  could rewrite a file's indentation while reporting that nothing happened.
  Identical text is now invalid input, an edit whose replacement is already in
  the file fails as `unchanged`, and a batch carrying a no-op fails whole rather
  than writing the edits before it. The tool's description says both rules.
- A detached process is still the host's to end. `Detached::hold` kept the
  process alive and nothing else, so a call that had stopped waiting also stopped
  being bounded and stopped answering its cancellation token: the timeout it had
  asked for no longer applied, and a host that reported the process as stopped
  had no way to stop it. The holder now waits on the bound the request asked for
  and on the cancellation token, and kills the group with the same grace and
  SIGKILL a waited call gets when either fires.
- OpenAI Responses now honors the host's `no_prompt_cache_key` quirk. It sent
  the session-derived field unconditionally, so a host could not disable it for
  a gateway that rejects unknown fields.
- OpenAI Chat now joins the leading system and developer messages into one
  system message. The neutral conversation may carry several instructions, but
  local chat templates, including Qwen's, accept only one at position 0 and
  reject the request with "System message must be at the beginning".
- Anthropic stream errors now keep their kind. An `overloaded_error` or
  `api_error` arriving as an event is transient like the same HTTP status, so
  the retry loop handles it; a `model_context_window_exceeded` stop is reported
  as truncation instead of a normal finish. The old decoder called every
  in-stream failure `other`, so a mid-stream overload was not retried.
- Anthropic thinking now follows the model generation. Claude 4.6 and later
  turn an effort request into `thinking: {type: adaptive}` plus
  `output_config.effort`, while Claude 4.5 keeps the manual
  `thinking: {type: enabled, budget_tokens}` shape. The adapter sends
  `display: summarized` when thinking is requested, so a CLI can show it;
  `off` now sends `thinking: {type: disabled}` instead of leaving the
  provider's default on. A budget is checked against the 1024-token minimum
  and the request's `max_tokens`, and `output_tokens_details.thinking_tokens`
  is reported as `Usage::reasoning_tokens`. Cache boundaries no longer land on
  thinking blocks, which the API rejects as cache targets.
- A shell `command` no longer has to name its interpreter, and a `write` no
  longer has to send `overwrite`: they default to `sh` and `false`. Both were
  required only by the schema, so the natural call failed and models guessed.
- An Anthropic request that asks for a reasoning token budget now sends
  `thinking: {type: enabled, budget_tokens}`. The adapter only sent the
  current `output_config.effort` levels, so a model that advertises a budget
  (Claude Haiku 4.5) ran without the requested thinking.
- Anthropic's `input_tokens` now includes the tokens served from and written
  to the prompt cache, as the other wires already did. A cache share cannot
  exceed 100%, and the prompt total the engine records matches what the
  provider billed.
- A provider that puts its retry delay in the error body instead of a
  `Retry-After` header is now honored. Gemini's `google.rpc.RetryInfo` detail
  sets `retry_after`, so a host waits for the quota window to reopen instead of
  exhausting its attempts against a closed one. The streaming decoder reads the
  same detail when the error arrives as an event.
- Tool calls on Gemini no longer fail with `Invalid JSON payload`: the adapter
  rewrites every schema into the OpenAPI subset the API accepts. It turns
  `type: [T, "null"]` into `nullable`, `oneOf` into `anyOf`, `const` into an
  `enum`, `examples` into `example`, and drops `$schema`,
  `additionalProperties` and the other JSON Schema keywords Gemini does not
  know. Structured output's `responseSchema` goes through the same rewrite.
- The digest the engine records described the request as it was reconstructed,
  but a layer may alter the request before the model sees it, so the audit
  trail did not match the wire. The engine now digests the request that reached
  the model, and the `RequestReconstructed` event reports that digest
  (FR-ENG-4).
- A turn that started without an input never drained the steering queue: the
  queue is drained when a turn appends an input, so a message queued while the
  session rested waited for the next turn that had one. The engine now drains
  it when the session is idle, which is the only moment the head owes no tool
  result; a parked session keeps waiting, because the messages must not come
  between a tool call and its result.

### Removed

- Human approval, in every part it had grown: `ApprovalRecord`, its audit trail,
  grants and their scopes, `Policy` and `PolicySet` with its five decisions, the
  store's approval methods, `AwaitingApproval`, the three approval events and
  `ToolDeclaration::with_approval`. Approval was the second way to say what a
  tool call may do, and it was the larger half of the harness: it needed a
  ledger, a phase of its own, a resume path, expiry, revocation and an argument
  digest to bind a grant to the arguments it was issued for — and every one of
  those existed only because a turn could stop and wait for a person. Nothing
  else needed it, and the cost was that the engine had two seams where a host
  decides, one of which could park a turn in the middle of its own tool loop.

  What is left is one seam and one rule. A decision about the conversation — this
  session has spent too much, do not start that — is a `TurnInterceptor`,
  consulted at the safe points of a running turn, which may inject messages,
  stop the turn, or step aside. A decision about one tool call is asked at the
  same seam, once the call's name and arguments are known: an interceptor
  returns `Interception::RefuseCall`, and the engine answers that call with an
  error result the model reads exactly like a failure and adapts to. A tool's
  own declaration can still refuse an argument where the types are known;
  `norte-tools` ships the executors and no policy, so confining them remains the
  host's job.

  Reaching it: `HarnessBuilder::policies` and `HarnessConfig::approval_ttl` and
  `auto_execute_tools` are gone with it. `auto_execute_tools` defaulted to
  `true`, so removing it changes nothing for a host that never set it: the turn
  runs its calls and keeps going, and the one place it was read — a park that
  never came back — is gone with approval.

- The steering queue of the session. `Session::queue`, `Commit::queue` and the
  `queue` of the exported envelope are gone, and so is `Engine::steer`. A
  message written to the session while a turn runs could not be committed
  without racing that turn, so it would have had to wait for the next turn
  instead of reaching the request already in flight. Steering now goes through
  the turn interceptor, which the engine consults before the turn's input,
  before every model request and before the turn ends (FR-ENG-3, FR-ENG-10).

### Added

- Turn interceptors. A host may register an interceptor the engine consults at
  the safe points of a running turn: before the turn's input, before every
  model request, before a tool call runs, and before the turn ends. The
  interceptor decides whether the turn goes on, adds messages to the session's
  history, or stops with a reason; the messages it adds are chained onto the
  session's head and committed by the engine, so they are durable, part of the
  request digest, visible to the policies and free of a version race. The
  steering queue cannot do this: it is a session field, so a message written to
  it while a turn runs cannot be committed without racing that turn
  (FR-ENG-3, FR-ENG-10). At the tool-call point it can also refuse the call:
  the model is answered with an error result carrying the reason, so it adapts
  instead of guessing again, and the call is reported started and finished as a
  failure so a host's live view shows what never ran.
- Reasoning efforts `XHigh` and `Max`, matching the levels OpenAI and Anthropic
  now document. The OpenAI Responses and Chat adapters serialize them as
  `xhigh` and `max`, and the Anthropic adapter sends `output_config.effort`.
  Gemini, whose ceiling is `HIGH`, maps both to `HIGH`.
- Turn cancellation. `EngineStream::cancel()` asks the turn to stop, and dropping
  the stream cancels it. The token reaches every running tool through
  `ToolContext` (`cancellation()`, `cancelled()`, `is_cancelled()`), including a
  call started early. Completed parts are committed, the assistant message is
  `Interrupted`, and the session stays resumable. A turn cancelled while tools
  run commits no tool result and stays `AwaitingTool` (FR-STREAM-3).
- Host context for a tool call: `ToolMetadataProvider` and
  `ToolContext::metadata` let the host attach tenant, actor or trace data to a
  call. The provider is consulted immediately before each execution — the first
  attempt and a resumed park alike — and nothing is written to the graph or the
  wire (FR-TOOL-7).
- Media inside a tool result on every wire that can express it; a wire whose
  tool-result field is text-only refuses the media with a typed capability error
  instead of dropping it (FR-TOOL-3).
- Provider file stores: `OpenAiFiles`, `AnthropicFiles` and `GeminiFiles`
  implement the host-wired `ProviderFiles` port — upload bytes, download them
  back — so an expired `ProviderFile` reference is revived from its blob rather
  than dropped. `norte-http` gains multipart request support and
  `HttpMedia::with_provider_files` (FR-PART-4, FR-PART-5, FR-ADP-4).
- Nine benchmarks under `benchmarks/` — `agent-cost`, `cache-hit`, `latency`,
  `long-context`, `roundtrip-fidelity`, `schema-friction`, `token-counting`,
  `tool-loop` and `transport-retry` — on a shared `norte-bench-support` crate that
  writes a markdown report, a JSONL trail, CSV tables and a run manifest per run.
  Live benchmarks wait `BENCH_PAUSE_MS` (2 s by default) before each request so an
  asynchronous provider prefix cache can publish.

### Changed

- A layer that refuses a request now reports it as `Error::ShortCircuited`,
  carrying the layer's name and a typed `ShortCircuitReason`. The harness
  recognises it and emits `EngineEvent::LayerShortCircuited` before propagating
  the error, so the audit trail keeps the entry it had. `LayerContext` lost its
  `EventSink` and its lifetime: a layer wraps one model call, and recording the
  refusal is the loop's business rather than the layer's.
- **The cookbook is organised by what a recipe needs, not by a prefix.** The
  crate root holds the ones that use `norte-core` alone, and each one is named
  for its subject: `model`, `turn`, `tools`, `layer`, `image_in`, `image_out`.
  The former `direct_*` names are gone — a recipe that drives the port directly
  is the default way to do it, so saying `direct` said nothing.
- Two recipes were removed rather than renamed. `executors` did not demonstrate
  anything a library offers — it called the shipped executors by hand — and
  `idempotent_tool` was a host-side pattern with no Norte API in it. Neither
  belonged in a cookbook of the library's surface.
- Three recipes were added for things the crate could do and no example showed:
  `layer` (a cache that never reaches the model), `image_in` and `image_out`
  (media in both directions), and `observer` under `harness/`.
- **The agent runtime is now its own crate.** `norte-core` no longer commits to
  a turn loop: the engine — and with it the session store, its in-memory
  implementation, the tool-call policy and the approval record — moved to the
  new `norte-harness`, exposed as `norte::harness` behind a `harness` feature.
  The type is `Harness` rather than `Engine`.
  `norte-core` keeps what a provider serialises and what an adapter implements:
  the domain model, the ports, and the capabilities. Nothing in it knows there is
  a loop, so a host that wants a different turn policy depends on the core alone.
- `MessageOrigin` gained `new` and `with_digest`. It was `#[non_exhaustive]` with
  no constructor, so it could not be built from outside the core at all.
- `BlobStore` stayed in the core (as `norte_core::blob`) because `MediaAdapter`
  names it and `norte-http::HttpMedia` implements that port; moving it would have
  pointed an adapter at the harness.
- Provider tools stay untyped: `ToolSpec::declaration` is an opaque  `serde_json::Value`, re-emitted verbatim.
- Retries and rate limiting are host policy. The engine does not retry; a
  transient error reaches the host with `Retry-After` and `is_transient`. Unary
  `stream: false` and the Realtime API are recorded as out of scope.
- `cache-hit` is a benchmark, not a cookbook recipe; the cookbook's rate-limit
  example is the retry-policy recipe.
- Examples use `deepseek/deepseek-v4.1-flash-1017`; the provider is chosen by the
  router unless the run pins one.

### Documentation

- The effect boundary between the engine and the host is stated in the guide,
  with a host-side idempotency recipe in
  `examples/cookbook/examples/idempotent_tool.rs`.

### Fixed

- `read` and `edit` refuse a FIFO, socket or device instead of opening it. A
  FIFO with no writer blocked `File::open` forever, and the blocking read was
  not cancellable, so one tool call could wedge the whole turn.
- Policy precedence no longer depends on registration order. A `Transform`
  after a `RequireApproval` used to replace the approval and run the call
  without a human; approval now wins in either order, carries the last rewritten
  arguments, and the engine runs exactly those. `ApprovalRecord::arguments`
  stores them for the host to display and for restart-resume.
- A denial with an empty reason now reports the plain "the operator denied this
  call" message instead of a dangling colon.
- An `edit` failure now names the most common escaping mistake: a search that
  contains a literal `\n`, `\r` or `\t` while the file has the real character,
  or the reverse, gets a hint in the report. An ambiguous exact match also
  reports occurrences rather than "places", saying that same-line and
  overlapping hits count separately, so the count cannot be mistaken for a line
  count (FR-TOOL-EDIT-4).

## [0.0.1]

First release.

- `norte-core` — the neutral domain model, the streaming engine, policies,
  approval, layers, observers, capabilities, usage and the port traits (`Store`,
  `BlobStore`), with in-memory implementations of both.
- `norte-http` — shared transport: `VendorProfile`, auth schemes, transport
  policy, SSE decoding and provider-file media.
- `norte-openai` — the `Responses` and `Chat Completions` wires, and the
  `openai` preset.
- `norte-anthropic` — the `Messages` wire, and the `anthropic` preset.
- `norte-gemini` — `generateContent` with explicit cached content, and the
  `gemini` preset.
- `norte-tools` — `read`, `write`, `edit` and `command`, the default host tools.
- `norte-media` — image preprocessing (`ImagePreprocessor`, `ImageOutput`).
- `norte-mcp` — Model Context Protocol client and server, with remote tools as
  `AnyFunction`s.
- `norte-testing` — scripted models, fixture replay, request probes and
  conformance suites, for tests only.
- `norte-macros` — `#[tool]`, `declare_function!` and `declare_tool!`.
- `norte` — the facade: one dependency, everything re-exported.
- Token-level log probabilities (`logprobs`): opt-in per turn, gated on
  `Feature::Logprobs`, mapped on the OpenAI Chat, OpenAI Responses and Gemini
  wires, and delivered as an informational `Logprobs` delta the host may keep.
  The library never persists them.

Each adapter covers roughly 95 % of its wire's documented surface; what is
missing is named in the README. There is no model catalogue, no price table and
no agent loop: capabilities are declared by the host, usage is reported by the
provider, and the loop is application code.
