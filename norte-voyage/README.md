# Voyage-compatible wires

The batch codec sends one input file and the host-selected model in job-level request parameters. Results correlate by custom ID; job pagination uses a batch ID rather than a page number.

The indexed ranking codec preserves original document positions and native relevance scores. A relevance score is not a calibrated probability; the request must use a document representation the selected profile actually supports.

**Implementation and evidence:** [Batch codec](src/batch.rs), [indexed ranking codec](src/rerank.rs), [batch fixture](../norte/tests/batch_wires.rs), [ranking fixtures](../norte/tests/ranking_wires.rs).

See [wire adapter conventions](../guide/src/reference/wire-conventions.md) for the boundary between a protocol codec, host configuration and shared transport.
