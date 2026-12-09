# Stability-compatible images

Core image generation and mask inpainting use distinct multipart endpoints. Those routes select the product; the host’s model reference identifies its deployment and is not injected as an undocumented model field.

The wire owns multipart form names, mask semantics and response decoding. Supplying a platform’s API key or naming a model does not turn this into a general image-editing service. Input representations and output formats are checked by the adapter.

**Implementation and evidence:** [Multipart encoder and client](src/lib.rs), [generation/edit fixtures](tests/inference.rs).

See [wire adapter conventions](../guide/src/reference/wire-conventions.md) for the boundary between a protocol codec, host configuration and shared transport.
