# Choosing an inference operation

Bind a model, a host-supplied profile and a narrow executable **port** at the application boundary. Application code asks for a port such as `&dyn Reranker`, `&dyn DecisionModel` or `&dyn TokenCounter`; it does not branch on provider names. A protocol is a wire contract, not a service identity. One compatible deployment can use another deployment's wire format with its own origin, credential and model ID. New implementations of the core traits do not require registration in Norte.

## Choosing and executing a capability

`Capabilities::check_operation` checks the requested input and output modalities, execution mode, transport and job actions against **one** declared option. Missing support is not permission. Model-specific settings (for example transcription timestamps or transparent image backgrounds) are validated by the bound port; protocol compatibility does not prove a particular account or model enables a parameter. A capability description does not open a network connection, install a port or discover credentials. List-model results and call-time authorization are separate.

For example, bind a `VendorProfile` with `Endpoint::Rerank` and its route, then supply an `IndexedRanking` codec with supported document and truncation controls to `HttpReranker::new(model, profile, protocol, limits, transport)`. This does not require a provider ID named “cohere”. The same caller accepts a compatible Jina endpoint, an AWS paginated wire, or a local implementation of the core port. Original document indices and optional host IDs, provider order and raw scores are preserved. Scores from different models are not calibrated against each other.

The indexed ranking wire reads its field-name and accounting differences from typed `VendorProfile` quirks (`RankingResultsEnvelope`, `RankingMeteredMetadata`). Agent Runtime uses a separate implementation in the Bedrock crate because the contract and pagination genuinely differ. Similarly the Realtime GA and Live codecs live in the existing OpenAI and Gemini crates: only bounded socket ownership and framing are shared. File-based batch implementations live with their native wire, not in a central provider selector.

The existing wire owner owns each native codec. Voyage’s file rows contain a row ID and body; shared inference parameters and model are supplied once on the job (12-hour window). OpenAI’s JSONL rows include the method, URL and model-bearing body (24-hour window). Both reuse streams and scoped file resources, not a single encoder. Mistral's compatible Chat route can use the OpenAI Chat wire; its native batch jobs and named-target classifiers are different protocols. System One hosted gateways and SubQ Snap share one `norte_systemone::decision::SystemOneDecision`: the host injects `JsonBinding` and `DecisionLimits`; it does not select a brand, model catalog, or model default. SubQ Savant generation stays on compatible OpenAI wires.

A host can expose `&dyn NativeBatch<Input = Vec<BatchItem>>` over both inline Messages and an explicitly named Gemini submission by binding its name once with `bind_batch_input`. Use `&dyn BatchControl` to manage stored refs across all job inputs; S3 storage roles and file materialization are never synthesized. See [the compiled integration examples](https://github.com/JeanVydes/Norte/tree/main/norte/tests/) for exact provider-blind calls.

## Which API should the caller receive?

Choose the operation by the result the application actually needs. The table below is an API guide, not another provider matrix: the [protocol fixtures](#protocol-coverage) show where particular wires implement each contract.

| Task | Input → output | What not to assume |
| --- | --- | --- |
| Generate or continue a turn | `Model::stream`: a structured `ModelRequest` → stream of typed events | Text deltas, tool requests, refusals and usage are different events. A tool request does not execute anything. |
| Embed or rerank | `EmbeddingModel`: inputs → indexed vectors. `Reranker`: query + candidates → ranked original indices and native scores | A vector is not a rank; neither port chooses the host's retrieval policy. |
| Count input tokens | `TokenCounter`: the structured request for its bound model → native input count | Not output tokens, usage from a generated answer, a bill, or a tokenizer estimate. Preserve prompt conditioning when counting. |
| Classify, moderate or decide | `Classifier`: text/chat samples → native target scores. `Moderator`: samples or joint parts → assessments. `DecisionModel`: evidence + named questions → answers or blocked outcome | A missing overall moderation verdict is not `false`. A classifier score is not necessarily a probability or a policy action. |
| Generate or edit images | `ImageGenerator`: prompt + rendering options → images. `ImageEditor`: source image(s), edit instructions and optional mask → images | Accepting text-to-image does not establish edit or mask support, or make every media source acceptable. |
| Recognize or synthesize speech | `SpeechRecognizer`: audio → transcript; optional translation/timings depend on the wire. `SpeechSynthesizer` or `SpeechStream`: text + voice → complete artifact or bounded byte stream | Original audio, translated text and synthesized speech are different outputs; missing word timings are not zero-length timings. |
| Generate sounds or music | `SoundGenerator` or `MusicGenerator`: sound prompt or music request → generated audio | These are not speech synthesis and do not imply live playback. |
| Generate or extend a video | `VideoJobs`: prompt + text, first-frame or extension conditioning → job snapshot; retrieve later | Editing here means a supported clip extension, not arbitrary video editing. |
| Submit native batch work | `NativeBatch`: wire-appropriate materialized input → job; `BatchControl`: scoped job reference → status or lifecycle action | No SDK polling loop is implied. An individual row can fail even when the job finishes. |
| Hold a duplex session | `RealtimeConnector`: bounded session config → one receiving owner plus a sending capability | A successful local send is not a delivery receipt. No built-in browser WebRTC fallback. |

Discovery and Files are supporting APIs, not inference models. `WireAdapter::list_models` returns a page of provider-reported model information, not proof a model supports a particular operation. `ProviderFiles` uploads, lists, retrieves, downloads or deletes only the file resources and actions its implementation supports; a remote reference is neither its bytes nor permission to read them.

### Run two real requests without a provider account

From the checkout root, use the standalone cookbook manifest (it is not a root workspace member):

```sh
NORTE_MODEL=demo-id cargo run --offline --manifest-path examples/cookbook/Cargo.toml --example token_count
NORTE_MODEL=demo-id cargo run --offline --manifest-path examples/cookbook/Cargo.toml --example moderation
```

Both recipes start their own loopback peer, and both accept the host's model ID. The [count recipe](https://github.com/JeanVydes/Norte/blob/main/examples/cookbook/examples/token_count.rs) sends a system message and a user message, then prints the count supplied by the fixture (27). The [moderation recipe](https://github.com/JeanVydes/Norte/blob/main/examples/cookbook/examples/moderation.rs) uses a category-only compatible wire: the category verdict is `false`, while the overall verdict is absent. These are real HTTP exchanges with scripted responses, not measurements of a provider. `--offline` requires a pre-populated Cargo dependency cache.

## Protocol coverage

Each row links to the actual local contract tests. These are **not** cloud certification, service availability, credential checks or a list of supported commercial models. See the [inference contract checks](inference-conformance.md) for exact caller-visible guarantees, measurements and intentionally unverified behavior. Crate docs describe individual protocol restrictions.

<!-- BEGIN GENERATED: inference -->
| Operation | Checked native scope | Fixture source |
| --- | --- | --- |
| Native batch + structured input count | Responses file jobs; Messages inline jobs; Gemini Developer inline/file jobs; Bedrock S3 control plane + Converse count | [norte-openai:native_batch](https://github.com/JeanVydes/Norte/blob/main/norte-openai/tests/native_batch.rs), [norte-anthropic:native_batch](https://github.com/JeanVydes/Norte/blob/main/norte-anthropic/tests/native_batch.rs), [norte-gemini:native_batch](https://github.com/JeanVydes/Norte/blob/main/norte-gemini/tests/native_batch.rs), [norte-bedrock:native_batch](https://github.com/JeanVydes/Norte/blob/main/norte-bedrock/tests/native_batch.rs) |
| Batch manifests and results | OpenAI Responses, Chat, Embeddings and Moderations rows; correlated Items vs pending or external-snapshot results through a single consumer | [norte-openai:native_count](https://github.com/JeanVydes/Norte/blob/main/norte-openai/tests/native_count.rs), [norte-openai:batch_manifest](https://github.com/JeanVydes/Norte/blob/main/norte-openai/tests/batch_manifest.rs), [norte:batch_results](https://github.com/JeanVydes/Norte/blob/main/norte/tests/injected_ports/batch_results.rs) |
| Native file batch | Mistral jobs; Voyage batch for embeddings, contextualized embeddings and rerank; not a generic compatible wire | [norte:batch_wires](https://github.com/JeanVydes/Norte/blob/main/norte/tests/batch_wires.rs) |
| Reranking | Cohere v2; Voyage; Jina text/visual document; Bedrock Agent Runtime text/JSON, including paged results | [norte:ranking_wires](https://github.com/JeanVydes/Norte/blob/main/norte/tests/ranking_wires.rs) |
| Classification and moderation | Mistral text or chat; OpenAI text/image moderation; no implicit allow/block policy | [norte:wires](https://github.com/JeanVydes/Norte/blob/main/norte/tests/assessment/wires.rs), [norte:chat](https://github.com/JeanVydes/Norte/blob/main/norte/tests/assessment/chat.rs) |
| Decisions | System One (hosted and Snap-compatible), OpenAI Decisions and Gemini Decisions; distinct native schemas and refusal semantics | [norte:wires](https://github.com/JeanVydes/Norte/blob/main/norte/tests/assessment/wires.rs), [norte:gemini](https://github.com/JeanVydes/Norte/blob/main/norte/tests/assessment/gemini.rs), [norte:cancellation](https://github.com/JeanVydes/Norte/blob/main/norte/tests/assessment/cancellation.rs), [norte:ports](https://github.com/JeanVydes/Norte/blob/main/norte/tests/assessment/ports.rs) |
| Image inference | OpenAI generation/referenced or multipart edits and masks; Stability Core generation and mask inpainting | [norte-openai:media_inference](https://github.com/JeanVydes/Norte/blob/main/norte-openai/tests/media_inference.rs), [norte-stability:inference](https://github.com/JeanVydes/Norte/blob/main/norte-stability/tests/inference.rs) |
| Speech | OpenAI transcription, native English translation, optional word/segment timing and bounded speech synthesis | [norte-openai:media_inference](https://github.com/JeanVydes/Norte/blob/main/norte-openai/tests/media_inference.rs) |
| Sound and music | ElevenLabs sound effects and music composition; no text-to-speech emulation | [norte-elevenlabs:audio](https://github.com/JeanVydes/Norte/blob/main/norte-elevenlabs/tests/audio.rs) |
| Video | Google Cloud Veo long-running creation and clip extension using host-configured cloud model/storage; no Developer API/Sora claim | [norte-gemini:video](https://github.com/JeanVydes/Norte/blob/main/norte-gemini/tests/video.rs) |
| Realtime | OpenAI GA Realtime and Gemini Developer Live, distinct full-duplex native WebSocket protocols | [norte:realtime_wires](https://github.com/JeanVydes/Norte/blob/main/norte/tests/realtime_wires.rs) |
| Logical telemetry | Explicit operation stages, local drop and provider job facts; redacted by default | [norte-otel:operation](https://github.com/JeanVydes/Norte/blob/main/norte-otel/tests/operation.rs) |
| Interchangeable ports | Same application functions on two count/inline-batch wires and on two image generation wires, under host-defined model and provider names | [norte:injected_ports](https://github.com/JeanVydes/Norte/blob/main/norte/tests/injected_ports.rs) |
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

**What actually runs:** [the Chrome transport test](https://github.com/JeanVydes/Norte/blob/main/norte-http/tests/fetch_transport.rs) streams a real HTTP GET from the loopback test runner, then uses instrumented browser responses for fault and cancellation cases. The separate [Chrome ranking test](https://github.com/JeanVydes/Norte/blob/main/norte-voyage/tests/browser.rs) replaces one `window.fetch` route and checks the actual browser Request and Response; it does **not** send that ranking POST over the network. [The WASI ranking fixture](https://github.com/JeanVydes/Norte/blob/main/scripts/check-wasi-ranking.py) runs a Wasmtime component with outgoing HTTP to an actual loopback server and checks the received path and JSON. None certifies production CORS, credentials, provider inference, or a different operation.

To reproduce the runtime probes, run `bash scripts/check-wasm.sh` (Chrome/Chromedriver; the script may install missing toolchain components) and `python3 scripts/check-wasi-ranking.py` (Wasmtime, the Preview 2 target and cached Cargo dependencies). A successful cross-target build alone is not a runtime test. Do not embed host secrets in browser clients. Browser Fetch does not implement per-call transport deadlines; use host cancellation.

## Migration

Replace the coarse generation feature `Feature::Batch` with an explicit `InferenceOperation::Batch` option and its supported `ExecutionMode::Job` actions. Applications that only use generation do not need to install any of the new optional adapter crates. The facade's default remains the OpenAI family; `default-features = false` builds the lightweight neutral contracts without provider clients. Enable the wire actually needed: for example `voyage` for indexed ranking, `systemone` for compatible decision snapshots, or `mistral` for native classifiers. Add `realtime` to a selected OpenAI/Gemini wire only for native duplex. No operation-only crates are required. Core traits contain no provider registry. Model catalog maintenance, policy thresholds and application routing remain outside this SDK.

If you implement or consume the earlier Batch and Realtime ports:

* **Batch implementors:** move `retrieve`, `cancel`, and `list` from your
  `impl NativeBatch` into an explicit `impl BatchControl`. Keep the associated
  `Input` and `submit` in `NativeBatch`. A lifecycle-only consumer can take
  `&dyn BatchControl`; stored `JobRef` values do not change.
* **Batch consumers:** Anthropic and Gemini job readers now expose
  `BatchResults<Source = JobRef, Output = Message>`. To read **native**
  records, use `AnthropicBatch::results_stream` or `GeminiBatch::native_results`.
  Use the native Gemini reader when you need several ordered candidates and
  the one usage total for the whole response. Signed Gemini parts replay only
  on the reported model revision under the same provider and wire, not on an
  arbitrary alias used to look up the job. OpenAI Files retains its
  endpoint-specific decoder; downloading a file is still an explicit step.
* **Realtime consumers:** replace `receive_detailed` and `DetailedRealtimeFrame`
  with `receive` and `RealtimeFrame`. Match `RealtimeEvent::Audio { bytes, format }`
  instead of `Audio(bytes)`; missing format is `None`, not a session default.
* **Realtime wire implementors:** move `SocketProtocol::frame_detailed` decoding to
  `frame(&SocketMessage, …) -> Result<RealtimeFrame>`. Native socket send/receive
  now carry `SocketMessage::Text` or `SocketMessage::Binary` instead of strings;
  preserve that distinction and emit audio format on the event itself.

## Integration review

Independent workstream review changed behavior, not just naming. Inline batch submissions serialize into a bounded writer; a success record must be a valid native object, not JSON null. Structured token counts include provider-supported conditioning rather than quietly omitting it. Snapshot and lifecycle routes come from the actual host profile, not the vendor's default administrative URL. A Gemini Live thought-marked annotation is not assistant text, and an incomplete Realtime response retains its native reason. Rank billing units stay distinct from actual token counters. Cross-wire fixtures use host-defined provider IDs so a hidden provider-name dispatch fails the test.
