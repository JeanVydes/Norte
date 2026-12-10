# Choosing an inference operation

Bind a model, a host-supplied profile and a narrow executable **port** at the application boundary. Application code asks for a port such as `&dyn Reranker`, `&dyn DecisionModel` or `&dyn TokenCounter`; it does not branch on provider names. A protocol is a wire contract, not a service identity. One compatible deployment can use another deployment's wire format with its own origin, credential and model ID. New implementations of the core traits do not require registration in Norte.

## Choosing and executing a capability

`Capabilities::check_operation` checks the requested input and output modalities, execution mode, transport and job actions against **one** declared option. Missing support is not permission. Model-specific settings (for example transcription timestamps or transparent image backgrounds) are validated by the bound port; protocol compatibility does not prove a particular account or model enables a parameter. A capability description does not open a network connection, install a port or discover credentials. List-model results and call-time authorization are separate.

For example, bind a `VendorProfile` with `Endpoint::Rerank` and its route, then supply an `IndexedRanking` codec with supported document and truncation controls to `HttpReranker::new(model, profile, protocol, limits, transport)`. This does not require a provider ID named “cohere”. The same caller accepts a compatible Jina endpoint, an AWS paginated wire, or a local implementation of the core port. Original document indices and optional host IDs, provider order and raw scores are preserved. Scores from different models are not calibrated against each other.

The indexed ranking wire reads its field-name and accounting differences from typed `VendorProfile` quirks (`RankingResultsEnvelope`, `RankingMeteredMetadata`). Agent Runtime uses a separate implementation in the Bedrock crate because the contract and pagination genuinely differ. Similarly the Realtime GA and Live codecs live in the existing OpenAI and Gemini crates: only bounded socket ownership and framing are shared. File-based batch implementations live with their native wire, not in a central provider selector.

The existing wire owner owns each native codec. Voyage’s file rows contain a row ID and body; shared inference parameters and model are supplied once on the job (12-hour window). OpenAI’s JSONL rows include the method, URL and model-bearing body (24-hour window). Both reuse streams and scoped file resources, not a single encoder. Mistral's compatible Chat route can use the OpenAI Chat wire; its native batch jobs and named-target classifiers are different protocols. System One hosted gateways and SubQ Snap share one `norte_systemone::decision::SystemOneDecision`: the host injects `JsonBinding` and `DecisionLimits`; it does not select a brand, model catalog, or model default. SubQ Savant generation stays on compatible OpenAI wires.

A host can expose `&dyn NativeBatch<Input = Vec<BatchItem>>` over both inline Messages and an explicitly named Gemini submission by binding its name once with `bind_batch_input`. Use `&dyn BatchControl` to manage stored refs across all job inputs; S3 storage roles and file materialization are never synthesized. See [the compiled integration examples](../../../norte/tests/) for exact provider-blind calls.

## Protocol coverage

Each row links to the actual local contract tests. These are **not** cloud certification, service availability, credential checks or a list of supported commercial models. See the [inference contract checks](inference-conformance.md) for exact caller-visible guarantees, measurements and intentionally unverified behavior. Crate docs describe individual protocol restrictions.

<!-- BEGIN GENERATED: inference -->
| Operation | Checked native scope | Fixture source |
| --- | --- | --- |
| Native batch + structured input count | Responses file jobs; Messages inline jobs; Gemini Developer inline/file jobs; Bedrock S3 control plane + Converse count | [norte-openai:native_batch](../../../norte-openai/tests/native_batch.rs), [norte-anthropic:native_batch](../../../norte-anthropic/tests/native_batch.rs), [norte-gemini:native_batch](../../../norte-gemini/tests/native_batch.rs), [norte-bedrock:native_batch](../../../norte-bedrock/tests/native_batch.rs) |
| Batch manifests and results | OpenAI Responses, Chat, Embeddings and Moderations rows; correlated Items vs pending or external-snapshot results through a single consumer | [norte-openai:native_count](../../../norte-openai/tests/native_count.rs), [norte-openai:batch_manifest](../../../norte-openai/tests/batch_manifest.rs), [norte:batch_results](../../../norte/tests/injected_ports/batch_results.rs) |
| Native file batch | Mistral jobs; Voyage batch for embeddings, contextualized embeddings and rerank; not a generic compatible wire | [norte:batch_wires](../../../norte/tests/batch_wires.rs) |
| Reranking | Cohere v2; Voyage; Jina text/visual document; Bedrock Agent Runtime text/JSON, including paged results | [norte:ranking_wires](../../../norte/tests/ranking_wires.rs) |
| Classification and moderation | Mistral text or chat; OpenAI text/image moderation; no implicit allow/block policy | [norte:wires](../../../norte/tests/assessment/wires.rs), [norte:chat](../../../norte/tests/assessment/chat.rs) |
| Decisions | System One (hosted and Snap-compatible), OpenAI Decisions and Gemini Decisions; distinct native schemas and refusal semantics | [norte:wires](../../../norte/tests/assessment/wires.rs), [norte:gemini](../../../norte/tests/assessment/gemini.rs), [norte:cancellation](../../../norte/tests/assessment/cancellation.rs), [norte:ports](../../../norte/tests/assessment/ports.rs) |
| Image inference | OpenAI generation/referenced or multipart edits and masks; Stability Core generation and mask inpainting | [norte-openai:media_inference](../../../norte-openai/tests/media_inference.rs), [norte-stability:inference](../../../norte-stability/tests/inference.rs) |
| Speech | OpenAI transcription, native English translation, optional word/segment timing and bounded speech synthesis | [norte-openai:media_inference](../../../norte-openai/tests/media_inference.rs) |
| Sound and music | ElevenLabs sound effects and music composition; no text-to-speech emulation | [norte-elevenlabs:audio](../../../norte-elevenlabs/tests/audio.rs) |
| Video | Google Cloud Veo long-running creation and clip extension using host-configured cloud model/storage; no Developer API/Sora claim | [norte-gemini:video](../../../norte-gemini/tests/video.rs) |
| Realtime | OpenAI GA Realtime and Gemini Developer Live, distinct full-duplex native WebSocket protocols | [norte:realtime_wires](../../../norte/tests/realtime_wires.rs), [norte:binary](../../../norte/tests/realtime_wires/binary.rs) |
| Logical telemetry | Explicit operation stages, local drop and provider job facts; redacted by default | [norte-otel:operation](../../../norte-otel/tests/operation.rs) |
| Interchangeable ports | Same application functions on two count/inline-batch wires and on two image generation wires, under host-defined model and provider names | [norte:injected_ports](../../../norte/tests/injected_ports.rs) |
| Responses continuation | Host-selected storage, incremental input, token count and native tool-call replay | [norte-openai:responses_continuation](../../../norte-openai/tests/responses_continuation.rs) |
| Fragmented generation streams | Native Responses and Messages streams with fragmentation, termination and provider metadata | [norte-testing:stream_contract](../../../norte-testing/tests/stream_contract.rs) |
| Batch result replay | Inline results projected to messages, bounded continuity and collection identity | [norte:generation_edges](../../../norte/tests/injected_ports/generation_edges.rs), [norte:batch_scope](../../../norte/tests/injected_ports/batch_scope.rs) |
<!-- END GENERATED: inference -->

Generation, streaming generation, discovery, embeddings and Files remain independent of the operations above. A lone generation endpoint does not imply Batch, count, rerank or Decisions. The SDK does not substitute concurrent generation for a batch, similarity for a rank, character counts for tokens, or a generated number for calibrated confidence. [Assessment semantics](assessments.md) distinguish classifications, moderation verdicts, explicit refusals, and a native decision.

### Authoritative protocol descriptions

* Batch and exact counts: [OpenAI Batch](https://developers.openai.com/api/docs/guides/batch/), [Claude Message Batches](https://platform.claude.com/docs/en/build-with-claude/batch-processing), [Gemini Batch](https://ai.google.dev/gemini-api/docs/batch-api), [Bedrock batch inference](https://docs.aws.amazon.com/bedrock/latest/userguide/batch-inference.html), [Mistral Batch](https://docs.mistral.ai/api/endpoint/batch), and [Voyage batch inference](https://docs.voyageai.com/docs/batch-inference).
* Ranking: [Cohere v2](https://docs.cohere.com/reference/rerank), [Voyage](https://docs.voyageai.com/reference/reranker-api), [Jina visual documents](https://jina.ai/news/jina-reranker-m0-multilingual-multimodal-document-reranker), and [Bedrock Agent Runtime](https://docs.aws.amazon.com/bedrock/latest/APIReference/API_agent-runtime_Rerank.html).
* Duplex: [Realtime events](https://developers.openai.com/api/reference/resources/realtime/server-events) and [Gemini Live](https://aistudio.google.com/api-reference/live). The [assessment guide](assessments.md) links the distinct decision and moderation protocols. Media adapter documentation links the native OpenAI, Stability, Google Cloud and ElevenLabs APIs.

## Execution and ownership

* **Batch:** submit once, persist its scoped `JobRef`, then retrieve one snapshot or list one page. Do not retry an ambiguous submission without a native idempotency mechanism. A successful job can contain failed rows; correlate by item ID, not position. Parse downloaded JSONL incrementally with limits on record size and count. A missing count is not zero. Bedrock uses an explicitly configured role and S3 objects; Norte does not provision storage, IAM, or automatically fetch from S3.
* **Multimedia:** use `MediaPart` to distinguish inline data, a provider-owned resource and an external locator. A port rejects sources it cannot consume; an HTTPS reference is not an instruction to fetch it locally. A video job returns a scoped remote identifier and provider-owned artifacts. The host owns their storage, transfer and permissions. Video extension is supported where tested; generic arbitrary clip editing, local transcoding, live diarization and automatic remote job cancellation are not provided.
* **Realtime:** capture a single session owner; clone only its send capability. A successful enqueue is local admission, not provider delivery. Consume frames to keep the bounded connection progressing. The owner closes and joins the connection. A resume token belongs to its model and host namespace; reconnect is a host decision. Provider-native frames remain available when there is no accurate neutral event. Tool calls are data, never automatically executed.
* **Observability:** wrap a logical stage with `Telemetry::observe_operation`, separately from transport instrumentation. Dropping a local operation does not mark a remote job cancelled. Record provider-reported usage on the underlying execution, not on each poll; missing or unrepresentable counters stay absent. Payloads, model input, media, resume tokens, transfer locations, and job IDs are not metric dimensions.

## Runtime matrix

| Operation family / request shape | Native | Browser Fetch | WASI Preview 2 HTTP |
| --- | --- | --- | --- |
| Ranking, counting, assessments, JSON job submission/status and image generation | Native HTTP fixtures | Buffered JSON if the host and CORS allow | Buffered JSON if the host grants outgoing HTTP |
| Results, referenced media, binary audio responses | Native bounded reads; owned audio stream where exposed | Fetch response streaming, subject to CORS and body budget | Host-provided response semantics; streaming provider audio is not runtime-certified |
| Multipart image edits, STT/translation, Stability forms, streamed uploads | Native multipart / upload support | Built-in Fetch rejects these requests | Built-in WASI port rejects these requests |
| Realtime bidirectional inference | Native WebSocket with bounded ingress/egress | No built-in browser WebSocket or WebRTC adapter | No built-in duplex transport |
| Long-running remote work | Host polls and persists handles | A page is not a durable scheduler | The host supplies lifecycle and scheduling |

Run `python3 scripts/check-wasi-ranking.py` with Wasmtime installed and `bash scripts/check-wasm.sh` with Chrome/Chromedriver. The indexed JSON ranking fixture executes through browser Fetch in Chrome and through Preview 2 wasi:http in Wasmtime against a loopback server. Those two checks are evidence for that request shape, not blanket certification. Compilation alone is not a runtime test. Local native fixtures exercise the implemented calls; a browser transport test does not certify each provider's CORS policy. Do not embed a secret in an untrusted client. Browser Fetch does not implement per-call transport deadlines; use host cancellation. Tests never provision services or send paid inference requests.

## Migration

Replace the coarse generation feature `Feature::Batch` with an explicit `InferenceOperation::Batch` option and its supported `ExecutionMode::Job` actions. Applications that only use generation do not need to install any of the new optional adapter crates. The facade's default remains the OpenAI family; `default-features = false` builds the lightweight neutral contracts without provider clients. Enable the wire actually needed: for example `voyage` for indexed ranking, `systemone` for compatible decision snapshots, or `mistral` for native classifiers. Add `realtime` to a selected OpenAI/Gemini wire only for native duplex. No operation-only crates are required. Core traits contain no provider registry. Model catalog maintenance, policy thresholds and application routing remain outside this SDK.

## Integration review

Independent workstream review changed behavior, not just naming. Inline batch submissions serialize into a bounded writer; a success record must be a valid native object, not JSON null. Structured token counts include provider-supported conditioning rather than quietly omitting it. Snapshot and lifecycle routes come from the actual host profile, not the vendor's default administrative URL. A Gemini Live thought-marked annotation is not assistant text, and an incomplete Realtime response retains its native reason. Rank billing units stay distinct from actual token counters. Cross-wire fixtures use host-defined provider IDs so a hidden provider-name dispatch fails the test.
