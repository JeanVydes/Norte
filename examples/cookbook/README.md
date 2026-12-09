# Norte cookbook

Each example calls a public port on the `norte` facade. The standalone cookbook
enables the `openai` wire and the optional `testing` helpers. It does not
require a separate agent runtime.

## Run one recipe

From the repository root:

```sh
cargo run --manifest-path examples/cookbook/Cargo.toml --example model
```

For the deployment recipes, set `NORTE_BASE_URL` to your trusted API base
(including any version prefix), `NORTE_MODEL` to an ID that supports the
chosen operation, and `NORTE_API_KEY` through your normal secret manager or
environment. They can incur charges. Changing the model ID does not turn a
Chat endpoint into an Embeddings or Images endpoint.

| Deployment recipe | What it sends or writes |
| --- | --- |
| [model](examples/model.rs) | One Chat Completions text request. Prints streamed text or a refusal. |
| [turn](examples/turn.rs) | Three Chat Completions requests. The host carries forward its in-memory message history. |
| [embeddings](examples/embeddings.rs) | Three texts in one native Embeddings request. Prints vector indices, observed width, and reported input tokens if present; no fixed dimension or custom encoding is assumed. |
| [image_in](examples/image_in.rs) | A built-in one-pixel PNG and a question to an image-input, text-output Chat model. No input file or blob store is required. |
| [image_out](examples/image_out.rs) | One native Images generation, not a Chat completion. Requires a model accepting PNG output and a new output filename in an existing writable directory; does not overwrite files or fetch external URLs. |

For example, with an image-generation deployment configured:

```sh
cargo run --manifest-path examples/cookbook/Cargo.toml --example image_out -- ./generated.png
```

## Without a provider account

| Local recipe | What it exercises |
| --- | --- |
| [tools](examples/tools.rs) | Tool declarations and schemas; no model or network. |
| [chat](examples/chat.rs) and [tool_loop](examples/tool_loop.rs) | Host-owned conversation and tool loops with a scripted model. |
| [layer](examples/layer.rs) | A model wrapper around a scripted implementation. |
| [token_count](examples/token_count.rs) | A local HTTP peer returns an exact input count through the Responses wire. |
| [moderation](examples/moderation.rs) | A local HTTP peer reports a category verdict without an overall verdict; no policy decision is invented. |

The last two fixtures need only `NORTE_MODEL` (use any nonempty test ID);
they start their own loopback server and use no real credential. A fixture
response isn't a measurement of a commercial model.

Build every example together without running them:

```sh
cargo build --manifest-path examples/cookbook/Cargo.toml --examples
```
