#!/usr/bin/env python3
"""Execute the real, caller-configured WASI HTTP ranking fixture on loopback.

Requires Rust target wasm32-wasip2, an offline Cargo dependency cache and wasmtime
on PATH. It makes no internet/provider requests and never installs dependencies.
"""
from http.server import BaseHTTPRequestHandler, HTTPServer
import json
from pathlib import Path
import subprocess
import threading

ROOT = Path(__file__).resolve().parents[1]
TARGET = "wasm32-wasip2"


def main():
    subprocess.run(["cargo", "build", "--offline", "-p", "norte-voyage", "--example",
                    "wasi_ranking", "--features", "wasi-http", "--target", TARGET], cwd=ROOT, check=True)
    metadata = json.loads(subprocess.check_output(["cargo", "metadata", "--offline",
                          "--no-deps", "--format-version", "1"], cwd=ROOT))
    artifact = Path(metadata["target_directory"]) / TARGET / "debug/examples/wasi_ranking.wasm"
    received = []

    class Handler(BaseHTTPRequestHandler):
        def do_POST(self):
            size = int(self.headers["Content-Length"])
            if size > 4096:
                self.send_error(413)
                return
            received.append((self.path, json.loads(self.rfile.read(size))))
            body = b'{"data":[{"index":0,"relevance_score":0.75}]}'
            self.send_response(200)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)

    with HTTPServer(("127.0.0.1", 0), Handler) as server:
        thread = threading.Thread(target=server.serve_forever, daemon=True)
        thread.start()
        try:
            subprocess.run(["wasmtime", "run", "-S", "http=y", "-S", "inherit-network=y",
                            str(artifact), f"http://127.0.0.1:{server.server_port}"],
                           cwd=ROOT, timeout=45, check=True)
        finally:
            server.shutdown()
            thread.join()
    expected = [("/rank-fixture", {"model": "host-chosen", "query": "green", "documents": ["tree"]})]
    if received != expected:
        raise RuntimeError("WASI fixture did not send the expected request")


if __name__ == "__main__":
    main()
