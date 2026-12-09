# Mistral-compatible wires

The batch wire encodes multiple scoped input files, a model and the native endpoint in the job request. Numbered result pages retain the original page size in the cursor. This is not the OpenAI single-file batch payload.

Classification and moderation use their native models and configured routes. Model-defined classification labels are not arbitrary answer choices supplied in a chat prompt. The caller, not the SDK, decides what to do with a returned score.

**Implementation and evidence:** [Batch protocol](src/batch.rs), [classification](src/classification.rs), [moderation](src/moderation.rs), [recorded batch exchanges](../norte/tests/batch_wires.rs).

See [wire adapter conventions](../guide/src/reference/wire-conventions.md) for the boundary between a protocol codec, host configuration and shared transport.
