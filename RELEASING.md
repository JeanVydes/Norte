# Releasing Norte

Norte's 18 publishable workspace crates share a version. This plan is for
`0.1.0`. The published `0.0.1` line and the Git revision used by existing
consumers remain separate release points.

## Validate a release candidate

Use a clean checkout of the exact release commit, a current stable Cargo
with workspace packaging support, and Rust 1.85.0 for the MSRV checks.
Confirm the published versions and owners in crates.io before selecting a
version, and verify that the release tag is unused.

```sh
cargo package --workspace --all-features
cargo publish --workspace --all-features --dry-run
```

Workspace packaging stages the unpublished internal crates in a temporary
local registry. Cargo verifies the unpacked library sources against the
packaged dependency versions. `cargo package --list -p CRATE` prints a
crate's archive inventory. Confirm that the archives contain the SPDX
metadata, license text, README, and all fixtures used by packaged tests.

To check test targets and MSRV from the actual archives, extract each
`target/package/*.crate` under an empty directory. In that directory, create
an independent workspace with resolver `3`, listing the 18 extracted folders
as members. Add a `[patch.crates-io]` entry for each internal crate, pointing
at its extracted folder. Keep the normalized `Cargo.toml` files unchanged.
Run the checks below from the temporary workspace. The patches supply local
copies of the as-yet unpublished internal crates.

```sh
cargo +1.85.0 check --workspace --all-features --all-targets
cargo check --workspace --lib --no-default-features --locked
cargo test --workspace --all-features --locked
```

## Publication waves

The order includes versioned development dependencies. Wait until every
version in a wave is visible in the crates.io index before relying on it in
the next wave. Crates listed in one wave have no dependency on each other.

| Wave | Crates |
| --- | --- |
| 1 | `norte-macros`, `norte-types` |
| 2 | `norte-core` |
| 3 | `norte-http` |
| 4 | `norte-mistral`, `norte-otel`, `norte-testing`, `norte-tools`, `norte-voyage` |
| 5 | `norte-anthropic`, `norte-bedrock`, `norte-elevenlabs`, `norte-gemini`, `norte-mcp`, `norte-openai`, `norte-stability`, `norte-systemone` |
| 6 | `norte` |

After publication is authorized, run `cargo publish -p CRATE --all-features
--dry-run` against the real registry before each upload. Individual package
checks require the earlier versioned dependencies to be in the index.
Remove `--dry-run` only for the authorized upload. After all 18 versions
are visible, verify a fresh consumer with `norte = "=0.1.0"` and an external
fixture consumer with `norte-testing = "=0.1.0"`, without local overrides.
Record the release in `CHANGELOG.md` on the release commit before publishing.
Create the annotated `v0.1.0` tag at that commit, and push the tag once the
publication and registry consumer checks pass.

## Recover from a failed wave

Publication is not atomic. If a package upload or index check fails, record
which crates reached crates.io and inspect each exact `0.1.0` version before
retrying. Distinguish authentication, package verification, dependency
resolution, index propagation and registry availability errors. Re-run the
dry-run for the affected unpublished crate after its earlier-wave dependencies
are visible, then retry only that crate. Do not republish an existing version,
yank a version automatically, or bump the workspace as an automatic response.
If published content has a defect that requires a source change, stop and agree
on a recovery plan before further uploads.
