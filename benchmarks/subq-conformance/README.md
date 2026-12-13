# SubQ live protocol observations

The baseline campaign ran on 2026-12-11; the near-maximum context and cleanup
follow-up ran on 2026-12-12. Both targeted the official `https://api.subq.ai`
origin with synthetic inputs and the pinned `subq-savant-1.4` and
`subq-snap-1.3` model IDs. Raw HTTP calls use Python `http.client` directly,
independent of Norte request encoders and decoders. The SDK checks use opt-in
ignored tests and the provider's documented OpenAI-compatible profiles. The
sanitized JSONL records classifications, token counts and cleanup outcomes;
it contains no credentials, response text beyond synthetic labels, resource
IDs or request IDs.

## Reproduce

Every live check reads its credential from the `SUBQ_API_KEY` environment
variable. Nothing in this repository reads a workstation-specific secrets file.
The scripts send only to `api.subq.ai`, validate TLS and do not follow
redirects. Do not print shell environment or authorization headers. The live
tests are ignored by normal CI because they consume quota and need a credential.

```sh
# Set SUBQ_API_KEY in the process environment before running these commands.
python3 scripts/subq_raw_probe.py
python3 scripts/subq_resource_probe.py
python3 scripts/subq_raw_differential.py
cargo test -p norte-openai --test subq_live -- --ignored --test-threads=1 --nocapture
cargo test -p norte-systemone --test subq_live -- --ignored --nocapture
cargo test -p norte-openai --test subq_live_context -- --ignored --nocapture
cargo test -p norte-openai --test subq_live_continuity -- --ignored --nocapture
cargo test -p norte-openai --test subq_live_quota -- --ignored --nocapture
cargo test -p norte-openai --test subq_live_file_inference -- --ignored --nocapture
cargo test -p norte-openai --test subq_live_multimodal -- --ignored --nocapture
cargo test -p norte-openai --test subq_live_tools -- --ignored --test-threads=1 --nocapture
cargo test -p norte-openai --test subq_live_parallel_tools -- --ignored --test-threads=1 --nocapture
cargo test -p norte-openai --test subq_live_structured -- --ignored --test-threads=1 --nocapture
cargo test -p norte-openai --test subq_live_cache -- --ignored --nocapture
```

The context harness accepts `NORTE_SUBQ_CONTEXT_STAGES` (comma-separated
input-token targets) and `NORTE_SUBQ_CONTEXT_BYTES_PER_TOKEN_MILLI` so one
already-calibrated stage can be rerun without repeating completed sizes. The
default ratio is 4,000 bytes per thousand estimated tokens, calibrated from
verified 3.5M and 3.7M runs. For a single near-maximum stage, set the stage and,
if needed, override the ratio explicitly; provide a non-existent path through
`NORTE_SUBQ_CONTEXT_CLEANUP_ID_FILE`. The harness creates that file with
owner-only permissions before deletion and removes it on success. If deletion
fails, rerun the same test with `NORTE_SUBQ_CONTEXT_CLEANUP_ONLY=1` to retry
cleanup without another inference request. The key remains only in
`SUBQ_API_KEY`.

The quota-controlled Chat ramp accepts `NORTE_SUBQ_QUOTA_CONCURRENCY_STAGES`
(strictly increasing levels from 1 through 10),
`NORTE_SUBQ_QUOTA_TARGET_TOKENS_PER_REQUEST` (default 16,000), and
`NORTE_SUBQ_QUOTA_BUDGET_TOKENS_PER_MINUTE` (default 500,000). Its sliding
window reserves the estimated input before each batch and stops on provider
errors. The 2026-12-12 scaled run used a 256-token output cap per request and
finished with 406,120 reported input tokens across 25 requests. It remained
under the configured input budget; the complete per-stage and per-request
observations are in
[`concurrency-ramp-scaled-2026-12-12.jsonl`](results/concurrency-ramp-scaled-2026-12-12.jsonl).
Earlier output-cap and provider-error attempts are retained in
[`concurrency-ramp-attempts-2026-12-12.jsonl`](results/concurrency-ramp-attempts-2026-12-12.jsonl).

The `subq_raw_probe.py` run sends small Chat and Responses requests, checks
selected invalid values and token-field behavior, tries the undocumented
Anthropic Messages candidate route, and checks non-stream and stream Responses
storage. It deletes each conversation it creates. The resource script probes
the native Decisions shape and creates, lists, retrieves and deletes one
synthetic text file. Live SDK Files and Responses continuation tests likewise
delete only the resources they create. No billing, retention or account
settings were changed.

## Findings

| Surface or behavior | Observed result | Classification and limit |
| --- | --- | --- |
| [Chat Completions](https://docs.subq.ai/endpoints/chat-completions-api/), Savant 1.4 | Native JSON `choices` and `usage`; SDK returned `BLUE`, a neutral stop, and matching counters. | Raw protocol and SDK path verified for this small text case. |
| [Responses](https://docs.subq.ai/endpoints/responses-api/), Savant 1.4 | Raw JSON and SSE completed; SDK returned `BLUE`, stop, and usage. | Raw protocol and SDK path verified for this small text case. |
| Responses `store: false` | Both raw JSON and SSE exposed a conversation ID. The Items endpoint returned two items; DELETE returned 200. | Concrete provider behavior: `store: false` did not prevent conversation persistence in this run. SDK metadata exposes `provider_conversation_id`; SDK live tests delete the resources they observe. SubQ's current [Responses documentation](https://docs.subq.ai/endpoints/responses-api/) describes conversation-backed turns and its [zero-data-retention option](https://docs.subq.ai/using-the-api/faq/) changes provider storage behavior. This does not establish a general retention policy for every account. |
| Responses `Conversation` continuation | SDK continued a host-created conversation and produced `BLUE`; it deleted that conversation afterward. | Verified provider-managed conversation continuation in one live case. The separate `previous_response_id` campaign is recorded below; expired IDs remain untested. |
| Chat `temperature: 0` | HTTP 400, `unsupported_value`. | The value is rejected for this model; do not infer all temperature values behave identically. |
| Chat and Responses reasoning `none` | HTTP 400, `unsupported_value`. | Disabling reasoning with `none` is rejected in both tested wire forms. |
| Chat `max_completion_tokens` | Accepted alone. With conflicting `max_tokens: 16` and `max_completion_tokens: 32`, reported completion usage was 32. | Alias accepted and appeared to take precedence in this probe; not a permanent precedence guarantee. |
| Chat `max_tokens: 16` | HTTP 200 with `finish_reason: length` and 16 completion tokens, all reported as reasoning tokens. | A successful response can still be incomplete when the budget is consumed by reasoning. |
| Anthropic Messages candidate `/v1/messages` | HTTP 404 `not_found_error` / `not_found`. | Candidate path was not found on this account/origin. This does not prove every possible Anthropic-compatible route is unsupported. |
| [Files](https://docs.subq.ai/endpoints/files-api/), raw and SDK | Purpose `assistants`; upload processed; list and retrieve matched; delete returned true and raw follow-up retrieve returned 404. | Verified this text-file lifecycle. No file content download or document inference was attempted. |
| [SystemOne Decisions](https://docs.subq.ai/endpoints/decisions-api/), Snap 1.3 | Raw endpoint and SDK returned the named blue/red choice, both probability keys, confidence and input usage. Output tokens were zero. | Verified one synthetic choice question; other question kinds, images and context boundaries remain unverified live. |
| Responses long context, Savant 1.4 | SDK stream requests measured 178,345; 255,965; 511,885; 999,905; 1,999,885; and 3,499,925 input tokens. Each answer recovered synthetic facts placed at the beginning, middle, and end; every response conversation was deleted. | Verified the requested 128K–2M progression and a 3.5M-token near-maximum workload against the documented 4M context. It does not test exactly 4M. Total measured input was 7,445,910 tokens across quota windows; maximum simultaneous requests was one. Latency and cache counters are in the JSONL evidence. |
| Responses near-maximum follow-up, Savant 1.4 | A 3.7M target was accepted and reported 3,699,185 input tokens, 60 output tokens, 45 reasoning tokens, and 3,699,072 cached input tokens. All three distributed synthetic facts were recovered. Request body was 14,796,550 bytes; preflight encoding 2,162ms; completion 9,808ms. | Effective input was 92.48% of the documented 4M shared input/output context. Cleanup through Norte received a code-less 403; the same resource was subsequently deleted by the documented raw DELETE route with HTTP 200. A prior 3.7M attempt's cleanup could not be classified and its ID was not retained. A 3.9M target was rejected before streaming with 403 `permission`; no provider code or usage was recorded, so it is not treated as an account or model limit. Evidence: [`large-context-near-max-2026-12-12.jsonl`](results/large-context-near-max-2026-12-12.jsonl). |
| `previous_response_id` and growing histories, Savant 1.4 | Three `previous_response_id` continuation turns and three equivalent three-turn histories through Chat stateless, Responses stateless, and Responses Conversation all recovered the synthetic facts. | Verified on SDK paths; all observed conversation IDs were deleted. The requests were sequential and small, not a quota/concurrency stress test. Usage and output sizes are in [`continuity-growing-history-2026-12-11.jsonl`](results/continuity-growing-history-2026-12-11.jsonl). This result supersedes the earlier probe note above; expired IDs remain untested. |
| Chat concurrency ramp, Savant 1.4 | Sequential batches at 1, 2, 4, 8 and 10 simultaneous requests all passed the exact synthetic-label check; observed client in-flight peak matched each level. | Verified through the documented 10-request ceiling with no rate-limit/quota rejection. Across the final 25-request campaign, usage was 1,880 input and 869 output tokens. The ramp stops on the first error; latency, first-visible-text and usage are in [`concurrency-ramp-2026-12-11.jsonl`](results/concurrency-ramp-2026-12-11.jsonl). One earlier concurrency-4 response failed literal equality and is retained in the attempts JSONL; punctuation normalization was added and all levels then passed. |
| Scaled Chat quota-controlled ramp, Savant 1.4 | The full 1/2/4/8/10 ramp passed with observed client in-flight peak matching each level. Each request targeted 16,000 estimated input tokens (63,925 prompt bytes) and allowed up to 256 output tokens. | Verified 25/25 exact synthetic labels, 406,120 input tokens, 716 output tokens, 591 reasoning tokens, and zero provider errors under a configured 500,000 input-token/minute budget. This tests the SDK's quota-controlled batching and concurrency ceiling, not SubQ's actual per-account quota threshold or sustained quota behavior. Latencies and sanitized per-request outcomes are in [`concurrency-ramp-scaled-2026-12-12.jsonl`](results/concurrency-ramp-scaled-2026-12-12.jsonl); earlier attempts, including output-budget exhaustion and one HTTP 403, are in [`concurrency-ramp-attempts-2026-12-12.jsonl`](results/concurrency-ramp-attempts-2026-12-12.jsonl). |

| SystemOne Decisions, Snap 1.3 | Sequential live suite verified named choice plus a three-question request combining two predicates and a rubric-scored answer. Question order, answer names, probability ranges and three rubric levels were checked. | Verified 2 synthetic requests and 4 questions total. Predicate confidence was omitted in this run while score/choice confidence appeared; see the machine result. This is still a small workload, not the 256-question, 2,500-choice or image/context-boundary limits. |
| Uploaded document as inference input | A 53-byte synthetic text file was uploaded, processed to `ready`, passed to Savant via Responses `input_file`, and its marker was found in the answer. | Verified actual file-backed inference and deletion of both the uploaded file and generated conversation. PDF, CSV, JSON, image uploads and size boundaries remain untested. Evidence: [`file-inference-2026-12-11.jsonl`](results/file-inference-2026-12-11.jsonl). |
| Inline image input | Responses consumed a synthetic 128×128 PNG containing a solid blue square and identified it as BLUE. | Verified inline image bytes, `image/png`, usage reporting and conversation deletion. This does not exercise uploaded image files, other image formats, multiple images, or size/quality boundaries. Evidence: [`multimodal-2026-12-11.jsonl`](results/multimodal-2026-12-11.jsonl). |
| Function tools and structured output | Chat executed two sequential forced local lookups and returned their synthetic sum. Responses emitted two distinct function calls in one response; Norte replayed both opaque call tokens, submitted both local outputs on `previous_response_id`, and returned the sum. Chat strict JSON Schema returned exactly the two required properties and values. | Verified sequential and same-response parallel round trips, tool-call continuity decoding, output continuation, and closed-schema values. The initial test harness dropped continuity events; the correction is recorded in the attempts JSONL. No external tools were executed. Machine evidence: [`tools-structured-2026-12-11.jsonl`](results/tools-structured-2026-12-11.jsonl). |
| Prompt cache accounting | Two identical Responses requests with a 65,628-byte synthetic prefix each reported 17,732 input tokens. The second request reported 17,664 cached input tokens; both answers and conversation cleanup passed. | Verified one cold-to-warm reuse pair through reported provider counters. No cache write count was reported, and behavior beyond this model/request shape remains unknown. Evidence: [`cache-accounting-2026-12-11.jsonl`](results/cache-accounting-2026-12-11.jsonl). |
| Raw protocol vs Norte SDK | Matched raw JSON and SDK SSE requests used the same 33-byte BLUE prompt on Chat and Responses. Both paths returned BLUE and 108 input tokens per wire; raw and SDK output/reasoning token counts varied under sampling. Both Responses conversations were deleted. | Verified request/answer/usage compatibility for these two small text cases; not a latency or broad payload equivalence claim. One transient SDK transport timeout without response headers was retried and passed isolated; see attempts. Evidence: [`raw-sdk-differential-2026-12-11.jsonl`](results/raw-sdk-differential-2026-12-11.jsonl). |

After moving the quota-ramp helpers into smaller support modules to satisfy
Clippy, the first complete rerun stopped at concurrency 1 on a code-less HTTP
403 before receiving usage. A later post-split cap-256 run reached every stage
but had one empty output at 8-way concurrency (all 256 output tokens were
reasoning) and one nonmatching answer at 10-way. The cap-512 replay then
stopped at concurrency 1 on another code-less HTTP 403 before usage. All
attempts are retained in the JSONL and are not counted as passes. The successful
full cap-256 ramp above was measured immediately before the helper split; the
larger output cap remains unverified against the full ramp.

The live context harness first exposed two test issues: a 64-token output cap was entirely consumed by reasoning, and the next check expected field labels instead of the requested values. Both cases were sanitized and retained in [`large-context-attempts-2026-12-11.jsonl`](results/large-context-attempts-2026-12-11.jsonl); the corrected run asks for low reasoning with a 512-token cap and verifies the three values. The successful original stage data is in [`large-context-2026-12-11.jsonl`](results/large-context-2026-12-11.jsonl). Provider-reported `cache_read_tokens` was non-zero only in the 128K request (178,304); larger stages reported zero. The 128K prompt had been repeated during harness calibration, so that cache observation is a warm-prefix result, not a cold-start comparison.

A fixed-point integer-calibration rerun initially verified the 128K, 256K, 512K, 1M and 2M stages, then ended during the sequential 3.5M request with an unclassified transport timeout after 352.770 seconds. That attempt is retained in [`large-context-recheck-attempts-2026-12-11.jsonl`](results/large-context-recheck-attempts-2026-12-11.jsonl), with its five successful stage records in [`large-context-recheck-2026-12-11.jsonl`](results/large-context-recheck-2026-12-11.jsonl). The harness now records stage starts, logs cleanup outcomes before returning errors, and makes up to five delayed retries for transient or code-less cleanup failures. The subsequent full sequence passed all six levels in 157.1 seconds; actual input counts were 178,345; 255,925; 511,865; 999,865; 1,999,605; and 3,499,225, totaling 7,444,830 tokens. It recovered all three synthetic facts at every level and confirmed each conversation deletion. Measurements are in [`large-context-retry-2026-12-11.jsonl`](results/large-context-retry-2026-12-11.jsonl). Cache reads were high in this repeated run because the prefixes had been sent during previous calibration and attempts; they are warm-prefix results.

The 2026-12-12 follow-up measured larger contexts without repeating earlier stages. With a 4,000-byte-per-thousand calibration, the 3.7M target reported 3,746,945 input tokens (93.67% of the documented shared context), zero cached tokens, 57 output tokens, and 42 reasoning tokens. All three distributed facts were recovered. Encoding took 1,369ms; first visible text arrived at 85,245ms and completion at 102,587ms. Process RSS/HWM was measured, not SDK-isolated allocator memory. Norte's cleanup retried five times and returned a code-less 403; the ID remained secured with owner-only permissions. The documented raw DELETE returned `200 deleted=true`, after which the ID file was removed. A separate attempt using the former uncalibrated 5,500-byte default created a 20.6MB body and was rejected pre-stream with 403/no provider code and no usage; the rejection reason remains unknown. A 3.9M target was also rejected before streaming with 403 and no parsed provider code. These are evidence of a 3.747M effective request, not an exact-maximum test. The SDK cleanup discrepancy remains under investigation. See [`large-context-near-max-2026-12-12.jsonl`](results/large-context-near-max-2026-12-12.jsonl).

The current [SubQ FAQ](https://docs.subq.ai/using-the-api/faq/) says Savant's
4M context is shared between input and output. Default organization limits are
listed in [Rate limits](https://docs.subq.ai/using-the-api/rate-limits), with
organization-specific limits shown in the console. The 3.7M request remained
below the documented total context and default input-per-minute figures. It
does not establish account maximums or cold-cache performance at this size.

The SubQ Files documentation, as observed on this date, lists only
`POST /v1/files`, `GET /v1/files`, `GET /v1/files/{file_id}` and
`DELETE /v1/files/{file_id}`; it documents `assistants` as the accepted purpose.
The SDK's caller-supplied purpose was used explicitly. The SDK's generic
`user_data` default is not established as accepted by SubQ. SubQ's docs also
do not list the OpenAI-style `/files/{id}/content` route; download compatibility
was not asserted.

## Scope and remaining verification

The PR #8 follow-up ran one synthetic Chat stream against SubQ on SDK revision
`7b23bde`. The adapter assembled `BLUE`, reported `Stop`, and preserved the
provider's reported usage of 108 input and 21 output tokens. Reproduce with
`SUBQ_API_KEY` set in the process environment:

```sh
cargo test -p norte-openai --test subq_live subq_chat_stream_matches_native_text_usage_and_finish -- --ignored --exact --nocapture
```

See the [sanitized PR #8 result](results/pr8-chat-2026-12-13.jsonl).

These observations are a point-in-time check of one authorized account and
two pinned model IDs, not a service certification. Model aliases, broader
account limits, error families beyond the probes above, additional multimodal
formats, exact-maximum context, transient faults, browser/WASI operation and
other provider features remain separate requirements. Re-run with a valid
credential before relying on provider behavior after service changes.

See [`results/2026-12-11-sanitized.jsonl`](results/2026-12-11-sanitized.jsonl)
for the machine-readable observations. Local independent benchmark evidence
is recorded separately under [`../http-transport-depth`](../http-transport-depth).
