# Realtime WebSocket loopback

Exercises Norte's production `SocketConnector`, OpenAI `SessionEvents` codec and native `NativeSocket` against synthetic WebSocket peers bound to `127.0.0.1`. The fixtures require no provider URL, credentials or external service. They are isolated from the workspace test matrix and have no timing thresholds.

Run from the Norte repository root:

```sh
CARGO_NET_OFFLINE=true cargo test --locked \
  --manifest-path benchmarks/realtime-loopback/Cargo.toml -- --nocapture
```

The three integration cases verify the configured realtime handshake, a user text command, decoded text/audio/usage/completion events, normal shutdown and sender invalidation; preservation of arbitrary binary WebSocket messages by `NativeSocket`; and rejection of an inbound message over the configured limit. Timeouts only prevent a broken local fixture from hanging indefinitely. The manifest uses `tokio-tungstenite 0.26`, already used by Norte's workspace; this artifact adds no new crate or workspace dependency.

The retained run passed all three tests in 0.08 seconds on the local Linux host; captured output is in [`results-2026-12-11.txt`](results-2026-12-11.txt). Command: `CARGO_NET_OFFLINE=true CARGO_TARGET_DIR=/tmp/norte-realtime-loopback-target cargo test --locked --manifest-path benchmarks/realtime-loopback/Cargo.toml -- --nocapture`. `cargo fmt --manifest-path benchmarks/realtime-loopback/Cargo.toml -- --check` and `CARGO_NET_OFFLINE=true CARGO_TARGET_DIR=/tmp/norte-realtime-loopback-target cargo clippy --manifest-path benchmarks/realtime-loopback/Cargo.toml --all-targets --locked -- -D warnings` also passed.

This adds executable local evidence for the WebSocket/realtime and bounded-message fault portions of maturity requirements §§18, 22 and 30. It does not cover TLS, remote provider behavior, realtime tools/resumption/go-away semantics, soak/backpressure, or every fault case; those ledger sections remain partial.
