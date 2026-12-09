# cookbook

Small recipes for specific Norte tasks. Nothing is shared between them, so a
recipe can be read — and copied — without the rest of the crate.

Every recipe depends on the `norte` facade alone, never on a crate behind it:
the core types come from its root, a provider from `norte::openai`, the shared
HTTP types from `norte::http`, and the scripted model from `norte::testing`.
They speak to the `Model` port or the turn loop directly, without an engine.
`tools` never calls a model at all.

## Run

From the repository root, the first streaming Chat Completions recipe is:

```sh
cargo run --manifest-path examples/cookbook/Cargo.toml --example model
```

Supply a trusted API base (including its version prefix) in `NORTE_BASE_URL`,
your deployment's native model ID in `NORTE_MODEL`, and a bearer credential
in `NORTE_API_KEY`. This recipe sends one real request and prints the answer or
refusal; your deployment may charge for it. Don't put the key in source.
Use `--example tools` for a no-network, no-key introduction. Other recipes
have their own configuration: inspect their inputs before running them.

## Recipes

| Example | What it shows |
| --- | --- |
| `model` | One streamed text request to your configured deployment. |
| `turn` | The turn loop reduced to its bones: history as a `Vec<Message>`. |
| `tool_loop` | A complete tool loop: the recipe a host copies to write its own. |
| `chat` | A whole conversation: several turns, tools and a bounded retry. |
| `tools` | Declaring and running tools, no model involved. |
| `embeddings` | Content to vectors through `EmbeddingModel`, with a declared width and encoding. |
| `layer` | A layer around a model call. |
| `image_in` | Sending an image to a model. |
| `image_out` | Receiving an image back and storing it. |

The cookbook is not a workspace member: build it on its own with
`cargo run -p norte-cookbook --example <name>` from this directory.
