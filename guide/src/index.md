# Norte

Norte is a protocol-agnostic, multimodal inference SDK for Rust. Application
code calls a typed operation. At the application boundary, bind a compatible
wire, a host-selected model, and the deployment that serves it.

For example, a reranker returns document indices and scores; your search code
need not know which HTTP wire supplied them. A text-generation wire alone
cannot provide a native reranker. Use the [operation and runtime matrix](reference/inference.md)
to see which combinations have implementations and which have local evidence.

| What do you want to do? | Start here |
| --- | --- |
| Send a first streaming text request | [Getting started](getting-started.md) |
| Choose an operation or transport | [Inference operations and portability](reference/inference.md) |
| Interpret a confidence, refusal, or moderation verdict | [Assessment semantics](reference/assessments.md) |
| Connect a deployment or implement a wire | [Wire conventions](reference/wire-conventions.md) |
| Decide who owns credentials, media, tools, and sessions | [Architecture and ownership](architecture.md) |
| Assess what a fixture actually proves | [Inference contract checks](reference/inference-conformance.md) |
| Find the crate that owns a type or adapter | [Workspace crates](reference/crates.md) |

Norte is not an agent runtime: it does not choose your model, provision
storage, or run an authorization policy for you. For version-matched API
documentation, run `cargo doc -p norte --all-features --no-deps --open` from
the checkout.

Source and fixture links in this guide point to the repository's main branch.
For evidence about a particular revision, inspect the same repository path
at that commit and run the fixture there.
