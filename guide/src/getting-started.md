# Getting started

The [README quickstart](https://github.com/JeanVydes/Norte/blob/main/README.md#make-a-request) contains a complete
program. To run its cookbook source from a Norte checkout, set the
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
   `Reranker`, `NativeBatch`, or `RealtimeConnector`.
2. Choose a wire the deployment speaks. Supply a model label and the
   actual capabilities allowed by that deployment.
3. Materialize an inspectable preset with host-supplied authentication or
   build a custom profile. Install a custom transport if required by
   your runtime.
4. Use the operation's return shape. Drain or drop streaming responses.
   For jobs, keep the scoped reference and schedule polling in the host.
   For duplex, retain the session owner and close it when finished.

See [the operation matrix](reference/inference.md) for restrictions and paths
to the compiled examples. [Service configuration](reference/configuration.md)
covers custom profiles and optional schemas.
