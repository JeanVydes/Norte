# Browser, WASI and Windows GNU verification — 2026-12-11

This artifact records executable runtime evidence gathered locally against Norte SDK at the PR #5 baseline (`71e2abba61e7b8292f7e4f7255c76adfb86d272a`). All test inputs are synthetic; no provider credential or external inference service was used.

## Browser Fetch

The browser integration test now includes a synthetic `POST` JSON exchange through the production `FetchTransport`. In a real Chrome instance it checks the method, JSON content type and body received by the browser Fetch implementation, then checks a `201` response, a visible request ID, and a response streamed in two chunks. The fixture restores the original browser `fetch` even if assertions fail.

The successful run used Chrome and ChromeDriver `157.0.8103.78`; the matching driver was unpacked under `/tmp` from the official Chrome for Testing distribution. It was not installed system-wide.

```sh
mkdir -p /tmp/norte-chromedriver
curl -fL https://storage.googleapis.com/chrome-for-testing-public/157.0.8103.78/linux64/chromedriver-linux64.zip \
  -o /tmp/norte-chromedriver/driver.zip
unzip -o /tmp/norte-chromedriver/driver.zip -d /tmp/norte-chromedriver
PATH=/tmp/norte-chromedriver/chromedriver-linux64:$PATH \
CARGO_TARGET_WASM32_UNKNOWN_UNKNOWN_RUNNER=wasm-bindgen-test-runner \
WASM_BINDGEN_TEST_TIMEOUT=120 \
cargo test -p norte-http --target wasm32-unknown-unknown --test fetch_transport
```

**Result:** 3 browser tests passed: live page-body streaming, cancellation and terminal body states, and synthetic JSON POST plus chunked `201` response. The separate Voyage browser target also passed its provider-blind buffered ranking test:

```sh
PATH=/tmp/norte-chromedriver/chromedriver-linux64:$PATH \
CARGO_TARGET_WASM32_UNKNOWN_UNKNOWN_RUNNER=wasm-bindgen-test-runner \
WASM_BINDGEN_TEST_TIMEOUT=120 \
cargo test -p norte-voyage --target wasm32-unknown-unknown --test browser
```

**Result:** 1 passed. It sends a browser Fetch request through `HttpReranker` to an intercepted synthetic endpoint and validates the mapped response. This does not verify provider CORS, credentials, browser WebSocket, a browser upload/download workflow, or production provider behavior.

## WASI Preview 2

Wasmtime `48.0.11` was unpacked under `/tmp` from the official project release. WASI HTTP request-shape tests now also cover the full HTTP method set and synthetic bearer-header preparation, in addition to authority/port, path/query and JSON body type.

```sh
mkdir -p /tmp/norte-wasmtime
curl -fL https://github.com/bytecodealliance/wasmtime/releases/download/v48.0.11/wasmtime-v48.0.11-x86_64-linux.tar.xz \
  -o /tmp/norte-wasmtime/wasmtime.tar.xz
tar -xJf /tmp/norte-wasmtime/wasmtime.tar.xz -C /tmp/norte-wasmtime
cargo test -p norte-http --features wasi-http --test wasi_request \
  --target wasm32-wasip2 --no-run
/tmp/norte-wasmtime/wasmtime-v48.0.11-x86_64-linux/wasmtime run \
  "$(find target/wasm32-wasip2/debug/build/norte-http -path '*/out/wasi_request-*.wasm' -type f | sort | tail -n 1)"
```

**Result:** 3 WASI-target tests passed under Wasmtime. The `norte-http` library test binary also ran under Wasmtime with `wasi-http` enabled: 95 passed. Its model-discovery test binary added 4 passes and prepared-credential tests added 2 passes; the SSE throughput microbenchmark is intentionally ignored by default.

The Wasmtime CLI does not provide a compatible `wasi:http` host implementation for the generated `wasi:http/types@0.2.12` imports. A test that directly linked `WasiHttpTransport` therefore could not start (`resource implementation is missing`). The executed WASI evidence covers real Preview 2 component execution and request preparation, not outbound HTTP dispatch or network streaming. No external host was configured.

## Workspace cross-compilation

Both all-feature library checks completed successfully:

```sh
cargo check --workspace --all-features --lib --target wasm32-unknown-unknown
cargo check --workspace --all-features --lib --target wasm32-wasip2
```

The local machine had Rust target components but lacked a Windows GNU linker. Running as an unprivileged user, these Debian Trixie packages were downloaded and extracted under `/tmp/norte-mingw`; no system package installation or repository dependency change was made:

```sh
mkdir -p /tmp/norte-mingw/debs /tmp/norte-mingw/root
cd /tmp/norte-mingw/debs
apt-get download gcc-mingw-w64-x86-64-posix \
  gcc-mingw-w64-x86-64-posix-runtime binutils-mingw-w64-x86-64 \
  mingw-w64-x86-64-dev mingw-w64-common gcc-mingw-w64-base
for deb in /tmp/norte-mingw/debs/*.deb; do
  dpkg-deb -x "$deb" /tmp/norte-mingw/root
done
cd <norte-sdk-checkout>
```

The needed native shared-library dependencies (glibc, libgcc, GMP, ISL, MPC, MPFR, zstd and zlib) were already present on this machine. The extracted GCC tools used the POSIX variant; unversioned `x86_64-w64-mingw32-gcc`, `cpp`, `gcc-ar`, `gcc-nm`, `gcc-ranlib`, and matching `ar` aliases were symlinked to the extracted POSIX tools in `/tmp` for build scripts. The cross-check command exposes the compiler and selects it as Cargo's linker:

```sh
PATH=/tmp/norte-mingw/root/usr/bin:$PATH \
CC_x86_64_pc_windows_gnu=/tmp/norte-mingw/root/usr/bin/x86_64-w64-mingw32-gcc-posix \
CARGO_TARGET_X86_64_PC_WINDOWS_GNU_LINKER=/tmp/norte-mingw/root/usr/bin/x86_64-w64-mingw32-gcc-posix \
cargo check --workspace --all-features --lib --target x86_64-pc-windows-gnu
```

**Result:** all workspace libraries checked for `x86_64-pc-windows-gnu`. This is cross-compilation evidence, not Windows-native execution or Windows integration testing.

## Lint result

The targeted strict Clippy commands were also attempted for both changed runtime tests:

```sh
cargo clippy -p norte-http --test fetch_transport --target wasm32-unknown-unknown -- -D warnings
cargo clippy -p norte-http --features wasi-http --test wasi_request --target wasm32-wasip2 -- -D warnings
```

Both stop in existing `norte-http` library code before test linting completes. Reported lints include `default_transport`'s wrapped return, Fetch helper ownership/match style, and WASI helper ownership plus `send_blocking`'s async signature. None refer to the added test code. They were left outside this runtime-verification change.
