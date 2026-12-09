# First inference request

The runnable recipe uses a native, streaming Chat Completions endpoint. You
need Rust and Cargo, the base URL of a deployment you trust, a model ID that
deployment accepts for streamed text, and a credential authorized to call it.
A provider call can incur charges.

## Try it from a checkout

Set these variables in the example process's environment. Pass the key through
your normal secret manager or a protected environment; don't put it in source.

| Recipe input | Value to supply |
| --- | --- |
| `NORTE_BASE_URL` | API base including any version prefix. The wire appends the chat operation path. |
| `NORTE_MODEL` | The deployment's native model ID, including its own namespace if required. No SDK catalog lookup occurs. |
| `NORTE_API_KEY` | A bearer credential for that origin. Don't send it to an untrusted endpoint. |

From the repository root:

```sh
cargo run --manifest-path examples/cookbook/Cargo.toml --example model
```

The recipe sends one question and prints the provider's text or refusal.
A missing input stops the example before the request; an incompatible route,
credential, or model may result in a provider error. A model-list response
does not prove a model accepts streaming or a particular parameter.

Without an account, run `--example tools` instead. That recipe prints tool
schemas locally; it is not an inference request.

## Use the same code in your application

The complete source is `examples/cookbook/examples/model.rs` in this checkout.
Its imports use only the facade, Tokio, and the futures stream extension. To
use Norte from a sibling checkout, for example:

```toml
[dependencies]
norte = { path = "../Norte/norte", default-features = false, features = ["openai"] }
futures-util = "0.3"
tokio = { version = "1", features = ["macros", "rt-multi-thread"] }
```

Adjust the relative path to your checkout, or pin your chosen Git revision.
Select the wire(s) and optional integrations your application uses. For the
feature table generated from this revision, build `cargo doc -p norte
--all-features --no-deps --open` in the SDK and open the facade's **Features**
section.

## Why the recipe binds a profile

The host chooses a local provider ID and pairs it with the model from its
configuration. The profile ties that identity to the Chat wire, API base,
route map, and bearer auth. The adapter receives an explicit capability
declaration for text in, text out, and delta streaming. Your application can
then call `Model::stream` and consume neutral stream events.

A different compatible deployment can keep the wire and change the profile.
A different operation needs its own port: use the [operation matrix](reference/inference.md)
for embeddings, native jobs, and other inference families. The [architecture
guide](architecture.md) explains which parts the SDK owns and which stay
in your application.
