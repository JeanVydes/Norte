# Architecture and ownership

Norte is a set of SDK ports and adapters, not the agent that uses them. The host selects models, supplies credentials and storage, authorizes tools, and controls execution. The [crate reference](reference/crates.md) is generated from Cargo metadata.

## Service and operation composition

For model-bound work, the host composes `VendorProfile` → `ServiceBinding` →
`ModelBinding` → operation adapter. The profile supplies provider identity,
wire family, origin, routes, typed quirks and authentication configuration;
the service binding owns the validated profile and transport; the model
binding adds the host-selected model identity. Files and job-control ports
that only address a service use `ServiceBinding` directly.

Provider identity does not select the codec. Before use, each native adapter
checks that the profile's `WireFamily` matches the protocol its codec
implements. An injected or reusable codec can explicitly accept multiple
families through `supports_wire_family`; that declaration is the codec's
compatibility contract. Compatible services can reuse a codec with their own
provider identity, origin and routes. Capability declarations describe what
the host allows for the selected model; they are not inferred from provider or
model names and do not certify account entitlements. A genuinely different
protocol is implemented through an injected port without adding a vendor-name
dispatcher.

## Dependency boundaries

- `norte-types` owns cross-cutting value types; `norte-core` owns model, tool, file, media and continuity contracts. Neither selects a provider or opens HTTP connections.
- `norte-http` owns HTTP request preparation, transport implementations and shared framing. `GenerationWire` describes generation request encoding and stream decoding for adapters that expose those inspection hooks; discovery is a service operation on `ServiceBinding`, and auxiliary operations keep their own contracts.
- Provider crates know what an endpoint means, which status codes and response fields it requires, and how to map vendor data into core contracts. A successful socket exchange is not proof that a provider operation succeeded. Shared body-reading functions do not interpret status for the caller.
- MCP is a protocol client/server over its own message transports. Tools and telemetry are optional consumers: browser control uses the shared HTTP port for HTTP and a separate CDP socket for target commands; telemetry decorates the port rather than opening a second connection. The facade selects optional capabilities. Test fixtures do not supply production behavior.

## One HTTP request path

Address a request through its vendor profile, or use an explicit credential-free transfer URL. Readdress an existing request through its checked API, not by mutating its URL after credential selection. The canonical preparation step combines defaults and operation headers with the operation's Accept, body metadata and authentication before wire I/O. Do not trust a redirect or a separately negotiated transfer URL to inherit credentials from a different origin. Generated multipart metadata belongs to the encoder.

Native HTTPS validates certificates against the operating system trust store using rustls. Configure trusted roots on the host; do not disable certificate verification.

The raw port returns response headers, status and a body stream for every HTTP status; transport errors are separate. A provider checks success before interpreting either bytes or JSON. MCP treats a 202 acknowledgement, an optional GET/DELETE returning 405, or expiration of an established session as distinct protocol outcomes. Dropping a streaming body is a lifecycle event. Native, browser Fetch and the optional WASI port have different runtime and streaming capabilities: a successful cross-check is not a runtime test.

## MCP ownership and migration

Pass the transport **by value** to `McpClient::connect` or `McpServer::serve`. For a custom transport, implement `Transport::recv(&mut self)`, expose a shareable `MessageSender`, and return the same `Connection` used by the writer and reader. Do not wrap a shared receiver in an async mutex. A permanently unusable writer must finish that connection; an isolated bad HTTP request does not by itself break other streams.

The reader alone owns incoming messages and all server-response workers. It keeps the same pending read across worker completions. On saturation it closes the connection instead of waiting on a worker that needs it to drain the queue. The first terminal cause controls request admission, pending responses and cancellation of blocked operations. Reconnecting creates a different connection. Dropping the client signals local cancellation without scheduling remote work. Use `shutdown().await` to join the reader and attempt session DELETE or child reaping; Drop does not guarantee that remote cleanup has completed.

Each POST matches only its own final response. Norte does not replay a POST on disconnect. The optional GET is enabled with `start_stream()` before handing the transport to the client: the owned receiver drives it after initialization; only this stream resumes from its own last event ID. See the [pinned MCP transport specification](https://modelcontextprotocol.io/specification/2025-06-18/basic/transports).

Channel and HTTP incoming queues bound both slots and serialized bytes; this is not a bound on the application-owned input objects or the entire process. POST concurrency, in-flight requests, response workers, individual frames and pagination each have independent bounds. Byte-budget exhaustion or worker saturation fails explicitly instead of scheduling unbounded work. A configured request deadline covers the send and the answer; by default the generic client imposes no time limit, including for long-running tools. The HTTP transport separately bounds each complete POST/DELETE and opening a GET, not the duration of a healthy GET stream.

## Files and observability

Public UTC instants use `jiff::Timestamp`; persisted timestamps keep their RFC 3339 string representation.

The administrative file identifier, inference reference, provider identity and account scope are not interchangeable. Validate operations at the owning Files adapter; do not recover a write credential from a reference or from media bytes. A host replacing a Files port must not reuse its old revival cache. A revival owner releases its gate on success, error or cancellation; waiters do not own that gate. The cache is bounded and deterministic, not a promise of LRU eviction or indefinite provider availability.

Record lifecycle and numeric counters, not child stderr, credentials, body contents, signed URLs or per-file paths. A request or trace header present in an operation must be considered together with its profile defaults. A response-head observation and a completed or abandoned response body are different events.

## Verification

`python3 scripts/check.py` runs the configured local gates, not every CI job. See the CI workflow for target/toolchain, browser and security checks. The HTTP ownership gate inspects resolved Cargo workspace members and declared dependencies, including aliases; it does not prove that every call site interprets status or destinations correctly. Use contract fixtures for those claims. Live provider tests are separate and require authorization for credentials and possible billing.

Model-bound inference ports, native jobs and bidirectional session ownership are described in [Inference operations and portability](reference/inference.md).
