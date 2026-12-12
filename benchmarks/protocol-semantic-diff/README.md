# protocol-semantic-diff

An offline, deterministic comparison of Norte's production streaming decoders
for OpenAI Responses, OpenAI Chat Completions, Anthropic Messages, and Gemini
Generate. Each adapter receives a synthetic SSE transcript for the same
semantic result and must produce the same canonical text, input/output usage,
and finish reason.

This fills a gap between per-wire decoder unit tests and
`roundtrip-fidelity`: those verify individual protocol handling and outgoing
history/request fidelity, while this runner compares decoded outcomes across
wire families. It makes no network calls and needs no credentials.

Run from this directory:

```sh
cargo run --locked
```

The JSONL output is written to stdout in fixed wire order. Every record includes
the fixture identifier, canonical result, expected result, and a pass flag; the
process exits unsuccessfully if a decoder errors or a canonical result differs.

## Scope

The fixture pins one shared case: text `BLUE`, 10 input tokens, 2 output tokens,
and a normal stop. It is a small differential conformance check, not exhaustive
protocol coverage. It does not compare tool calls, reasoning, multimodal data,
provider errors, fragmented event boundaries, or usage extensions. Bedrock's
binary EventStream is excluded because this runner constructs SSE streams. Those
remain separate requirements in the maturity ledger.
