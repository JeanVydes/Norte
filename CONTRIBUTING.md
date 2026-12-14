# Contributing to Norte

Thank you for your interest in contributing! This repository is organized as a
Rust monorepo. Below you'll find how the workspace is structured and the preferred
workflow for contributing.

## Repository layout

- `norte/` — the facade: `norte-core` re-exported at the root, the `#[tool]`
  macro, and optional provider/helper modules. `norte/Cargo.toml` defines the
  features; `norte/src/lib.rs` defines the re-exports. Applications can depend on
  this crate alone. It provides no agent runtime.
  Its offline tests cover core types, macro metadata with implicit and explicit
  facade anchors, the default provider model and the opt-in `tools` feature,
  without starting a runtime or making network calls.
- `norte-core/` — the neutral domain model and adapter contracts, with no agent
  runtime or session store. `src/domain/` defines `Message`, `Part`, media and
  continuity types; `src/model.rs` defines `Model` and `ModelRequest`;
  `src/stream.rs` defines stream events and accumulation; `src/layer.rs` defines
  model-call layers. `src/tool/` owns tool declarations, the registry and
  execution; `src/blob.rs`, `src/media_adapter.rs` and `src/preprocess.rs` own
  the blob and media seams. `src/lib.rs` lists the public modules and re-exports.
  Session lifecycle and conversation persistence belong to the host application.
- `norte-http/` — shared HTTP and socket transport, service profiles, auth
  schemes, and provider-file media.
- `norte-openai/`, `norte-anthropic/`, `norte-gemini/`, `norte-bedrock/`,
  `norte-mistral/`, `norte-voyage/`, `norte-systemone/`, `norte-stability/`,
  and `norte-elevenlabs/` — protocol codecs and operation adapters.
- `norte-types/` — shared semantic identifiers, capability types and wire
  deviations; `norte-macros/` — procedural macros used by the facade.
- `norte-otel/`, `norte-tools/`, and `norte-mcp/` — optional telemetry,
  filesystem/process tools, and Model Context Protocol integrations.
- `norte-testing/` — a reusable public library of scripted models, fixture
  replay, request probes and conformance helpers.
- `examples/cookbook/` — standalone examples compiled in CI against the
  current API; they are not published crates or workspace members.
- `benchmarks/` — reproducible benchmark sources and evidence with their own
  manifests; they are not workspace members.
- `guide/` — the multi-page user guide, written in Markdown and built with
  [mdBook](https://rust-lang.github.io/mdBook/) (`mdbook serve guide`). CI
  publishes it to GitHub Pages from `dev`; a pull request only builds it.
- top-level `Cargo.toml` — the workspace manifest.

## How to Contribute

1. **Create a temporary branch from `dev`.** Use it for features, fixes,
   audits, or maintenance, and target `dev` when opening a pull request.
2. **Make changes in the crate that owns the behaviour.** Core contracts live in
   `norte-core`; vendor translations live in the wire crates; host tools
   live in `norte-tools`.
3. **Write clear, well-documented code** and include tests. Keep changes scoped.
4. **Run the local checks** (see below).
5. **Open a pull request** with a clear description and reference related issues.
6. Be respectful and constructive in code reviews and discussions.

`dev` is the integration branch for the next version. `main` holds stable code
and the commits used for official releases. Promote reviewed and validated
changes from `dev` to `main` when preparing a release. See [RELEASING.md](RELEASING.md).

### Commit attribution

Use the Git identity configured by the operator. AI assistants must leave that
identity intact and must not add automatic `Co-authored-by` trailers. Assistance
is welcome without automatic commit attribution. Preserve genuine human
authors and co-authors, and retain required attribution and license notices.
CI checks incoming commits for known automatic Copilot and CommandCode trailers.

## Code style

- Format the whole workspace:

```bash
cargo fmt --all
```

- Core compiles with its full surface, and a wire crate compiles whole. The
  facade uses feature-gated re-exports to select optional crates; preserve the
  feature definitions in `norte/Cargo.toml`, including `google` as an alias for
  `gemini`, and `testing` as an opt-in separate from `full`. Wire crates also
  expose a `fuzz` feature for their fuzz targets.
- Document public APIs with doc comments. Keep the public surface stable and
  documented.
- Clippy runs with `all` and `pedantic` denied (see `.github/workflows/rust.yml`).
  Do not add `#[allow(...)]` attributes; fix the lint.

## Local checks (pre-commit / pre-push)

These mirror CI so problems are caught before opening a PR.

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo doc --workspace --no-deps
bash scripts/check-dependencies.sh
bash scripts/check-coauthors.sh origin/dev
```

`scripts/check-dependencies.sh` enforces the dependency rule (NFR-ARCH-1): the
core depends on nothing internal, and wire crates never depend on each other.

The guide is not part of the Rust gate; build it with
`mdbook build guide` (or read it live with `mdbook serve guide`). CI builds it in
`.github/workflows/pages.yml`.

## Building and running

```bash
# Build the whole workspace:
cargo build --workspace

# Build a single crate:
cargo build -p norte-core

# Run a single crate's tests:
cargo test -p norte-tools
```

## Running tests

- All tests in the current workspace:

```bash
cargo test --workspace
```

- Doctests:

```bash
cargo test --doc --workspace
```

Tests are hermetic: there are no live API keys and no external services. Provider
behaviour is pinned by recorded fixtures; live smoke tests are run separately on a
schedule (FR-TEST-2).

For focused facade checks (no network or agent runtime):

```bash
cargo test --offline -p norte
cargo test --offline -p norte --no-default-features
```

The facade smoke test (`norte/tests/facade_smoke.rs`, needs the `tools`
feature) resolves every path through the facade, so it catches facade paths
that accidentally require an application to import an implementation crate.
It checks macro metadata, not an async tool executor. Offline checks require
dependencies to be cached locally.

Workspace commands do not validate the non-member cookbook or benchmark
manifests. Check those sources against the current contracts before running them;
benchmarks may contact paid models.

## Adding a new crate to the workspace

1. Add the crate folder at the repo root — or under `examples/` for something
   runnable and under `benchmarks/` for something measured.
2. Add it to the top-level `Cargo.toml` under `[workspace]` → `members` and to
   `[workspace.dependencies]`.
3. Extend `scripts/check-dependencies.sh` if the crate introduces a new layer in
   the dependency rule.
4. Add conformance coverage if it implements an adapter or a port.

## API stability

Norte follows [semantic versioning](https://semver.org/). While the major
version is zero, a new minor release may include breaking API changes. The
changelog and migration guide identify those changes. Patch releases preserve
the published API, and additive changes should remain source-compatible where
practical. The project does not promise permanent stability for every public
contract before `1.0.0`.

Every public item needs a doc comment. Before a release, run
`RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps` and review the
public API migration notes.

## Publishing crates

Norte contains 18 publishable crates with internal dependencies. Follow the
single versioned, topological procedure in [`RELEASING.md`](RELEASING.md); do not
publish the workspace in one command or bypass Cargo verification. The release
procedure covers package inspection, dependency waves, registry resolution,
external consumers, tagging and recovery from a partial upload. Never place a
crates.io token in a source file, issue or commit. Use Cargo's configured
credential provider and complete any interactive authentication locally.

## Reporting issues

- Use the issue tracker for bugs, feature requests, or questions.
- Provide as much detail as possible (logs, OS, steps to reproduce, crate name and
  version).

## Code of Conduct

- Be kind, inclusive, and respectful to others.

---

Happy coding!
