# cookbook

Small recipes for specific Norte tasks. Nothing is shared between them, so a
recipe can be read — and copied — without the rest of the crate.

Every recipe depends on the `norte` facade alone, never on a crate behind it:
the core types come from its root, a provider from `norte::openai`, the shared
HTTP types from `norte::http`, and the scripted model from `norte::testing`.
They speak to the `Model` port or the turn loop directly, without an engine.
`tools` never calls a model at all.

## Run

The recipes that call a model spell the endpoint, the model and the key out as
constants at the top of the file, so one can be copied and run without setting
anything in the environment:

```sh
cargo run -p norte-cookbook --example model
```

The model is `openai/gpt-6.2-sol` on OpenRouter, and the key is a placeholder:
replace `API_KEY` with a real one, or the provider answers with an
authentication error. `tools` needs no key and calls no model.

## Recipes

| Example | What it shows |
| --- | --- |
| `model` | One request against a real provider, every event printed. |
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
