# Norte

Norte is a multimodal, multiprotocol inference SDK for Rust. A provider is a
service identity, a wire is its request and response protocol, and a model
plus its capabilities are chosen by the host. Bind those pieces to a narrow
operation contract and call it without routing through an agent harness.

- [Send a first request or choose another operation](getting-started.md).
- [See which protocols and runtimes are covered](reference/inference.md).
- [Inspect configuration, authentication, and schema support](reference/configuration.md).
- [Implement or replace a wire or transport](architecture.md).
- [Review the evidence behind coverage claims](reference/inference-conformance.md).

The host chooses credentials, models, capabilities, tools, conversation
history, and execution policy. The SDK owns public operation contracts,
native wire codecs, response interpretation and transport integration.
