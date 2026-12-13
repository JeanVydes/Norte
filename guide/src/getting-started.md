# Getting started

The [README quickstart](https://github.com/JeanVydes/Norte/blob/main/README.md#make-a-request) contains a complete
manually configured program. To run its cookbook source from a Norte checkout, set the
`OPENAI_MODEL` and `OPENAI_API_KEY` environment variables and run:

```sh
cargo run --manifest-path examples/cookbook/Cargo.toml --example responses
```

The [turn example](https://github.com/JeanVydes/Norte/blob/main/examples/cookbook/examples/turn.rs)
demonstrates how an application keeps history between requests. The
[embeddings example](https://github.com/JeanVydes/Norte/blob/main/examples/cookbook/examples/embeddings.rs) shows
how to bind a separate model and operation. The [image input
example](https://github.com/JeanVydes/Norte/blob/main/examples/cookbook/examples/image_in.rs) shows how to use
an application-supplied image with a compatible wire.

## Choose the binding

1. Pick the narrow operation port, such as `Model`, `EmbeddingModel`,
   `Reranker`, `DecisionModel`, `NativeBatch`, or `RealtimeConnector`.
2. Choose the protocol wire the deployment speaks. Supply its provider
   identity, origin, relative routes and authentication explicitly.
3. Bind the host-selected model ID and declare the capabilities allowed for
   that model. The SDK does not infer them from the provider or model name.
4. Build the adapter for the operation. Share a `ServiceBinding` across model
   bindings that use the same service and transport.
5. Use the operation's return shape. Drain or drop streaming responses.
   For jobs, keep the scoped reference and schedule polling in the host.
   For duplex, retain the session owner and close it when finished.

The composition is `VendorProfile` → `ServiceBinding` → `ModelBinding` →
operation adapter when an operation needs a model. Files and job-control
operations that use only a service do not need a model binding. The
[cookbook](https://github.com/JeanVydes/Norte/tree/main/examples/cookbook)
has complete manual recipes, including a second provider using the same
Responses wire. Presets are
optional, inspectable service descriptors; their limits and customization
are described in [configuration](reference/configuration.md#optional-service-presets).

See [the operation matrix](reference/inference.md) for restrictions and paths
to the compiled examples. [Service configuration](reference/configuration.md)
covers custom profiles, authentication and optional schemas.
