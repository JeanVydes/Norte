# SubQ live protocol observations

These probes ran on 2026-12-11 against the official `https://api.subq.ai`
origin with synthetic inputs and the pinned `subq-savant-1.4` and
`subq-snap-1.3` model IDs. Raw HTTP calls use Python `http.client` directly,
independent of Norte request encoders and decoders. The SDK checks use opt-in
ignored tests and the provider's documented OpenAI-compatible profiles. The
sanitized JSONL records classifications, token counts and cleanup outcomes;
it contains no credentials, response text beyond synthetic labels, resource
IDs or request IDs.

## Reproduce

The credential is read from `/home/jean/.config/norte-code/secrets.json` in
process memory. The scripts send only to `api.subq.ai`, validate TLS and do not
follow redirects. Do not print shell environment, headers, or the secret file.
The live tests are ignored by normal CI because they consume quota and need a
local credential.

```sh
python3 scripts/subq_raw_probe.py
python3 scripts/subq_resource_probe.py
cargo test -p norte-openai --test subq_live -- --ignored --test-threads=1 --nocapture
cargo test -p norte-systemone --test subq_live -- --ignored --nocapture
```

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
| Responses `store: false` | Both raw JSON and SSE exposed a conversation ID. The Items endpoint returned two items; DELETE returned 200. | Concrete provider behavior: `store: false` did not prevent conversation persistence. SDK metadata now exposes `provider_conversation_id`; SDK live test deletes its resource. This does not establish a general provider retention policy. |
| Responses continuation | SDK continued a host-created conversation and produced `BLUE`; it deleted that conversation afterward. | Verified one conversation continuation. Previous-response-ID continuation and expired IDs were not live-tested here. |
| Chat `temperature: 0` | HTTP 400, `unsupported_value`. | The value is rejected for this model; do not infer all temperature values behave identically. |
| Chat and Responses reasoning `none` | HTTP 400, `unsupported_value`. | Disabling reasoning with `none` is rejected in both tested wire forms. |
| Chat `max_completion_tokens` | Accepted alone. With conflicting `max_tokens: 16` and `max_completion_tokens: 32`, reported completion usage was 32. | Alias accepted and appeared to take precedence in this probe; not a permanent precedence guarantee. |
| Chat `max_tokens: 16` | HTTP 200 with `finish_reason: length` and 16 completion tokens, all reported as reasoning tokens. | A successful response can still be incomplete when the budget is consumed by reasoning. |
| Anthropic Messages candidate `/v1/messages` | HTTP 404 `not_found_error` / `not_found`. | Candidate path was not found on this account/origin. This does not prove every possible Anthropic-compatible route is unsupported. |
| [Files](https://docs.subq.ai/endpoints/files-api/), raw and SDK | Purpose `assistants`; upload processed; list and retrieve matched; delete returned true and raw follow-up retrieve returned 404. | Verified this text-file lifecycle. No file content download or document inference was attempted. |
| [SystemOne Decisions](https://docs.subq.ai/endpoints/decisions-api/), Snap 1.3 | Raw endpoint and SDK returned the named blue/red choice, both probability keys, confidence and input usage. Output tokens were zero. | Verified one synthetic choice question; other question kinds, images and context boundaries remain unverified live. |

The SubQ Files documentation, as observed on this date, lists only
`POST /v1/files`, `GET /v1/files`, `GET /v1/files/{file_id}` and
`DELETE /v1/files/{file_id}`; it documents `assistants` as the accepted purpose.
The SDK's caller-supplied purpose was used explicitly. The SDK's generic
`user_data` default is not established as accepted by SubQ. SubQ's docs also
do not list the OpenAI-style `/files/{id}/content` route; download compatibility
was not asserted.

## Scope and remaining verification

These observations are a point-in-time check of one authorized account and
two pinned model IDs, not a service certification. Model aliases, account
limits, error families beyond the probes above, tool-call round trips,
multimodal inputs, large context, transient faults, browser/WASI operation and
other provider features remain separate requirements. Re-run with a valid
credential before relying on provider behavior after service changes.

See [`results/2026-12-11-sanitized.jsonl`](results/2026-12-11-sanitized.jsonl)
for the machine-readable observations. Local independent benchmark evidence
is recorded separately under [`../http-loopback`](../http-loopback).
