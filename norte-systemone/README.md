# System One decision snapshots

This crate implements a named-question protocol. A request carries state, questions and, where supported, image evidence. It is not a generic chat-completion wrapper.

A host binds a model and a configured native decision endpoint. An answer refers back to its question; receiving it neither executes an action nor establishes an application acceptance threshold. Other decision wires own their own field names, limits and supported forms of evidence.

**Implementation and evidence:** [Native question and answer mapping](src/decision.rs), [provider-neutral decision contract](../norte-core/src/decision.rs).

See [wire adapter conventions](../guide/src/reference/wire-conventions.md) for the boundary between a protocol codec, host configuration and shared transport.
