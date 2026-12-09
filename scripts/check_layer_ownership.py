"""NFR-ARCH-1: check reviewed package boundaries on Cargo's resolved normal edges."""

import json
import subprocess
import sys
from collections import deque

# This is a repository review list, not a runtime registry of valid providers.
# A third-party adapter needs no entry. A new *workspace crate* needs review.
LAYERS = {
    "types": {"norte-types"},
    "macros": {"norte-macros"},
    "core": {"norte-core"},
    "http": {"norte-http"},
    "leaf": {"norte-anthropic", "norte-bedrock", "norte-elevenlabs", "norte-gemini",
             "norte-mcp", "norte-mistral", "norte-openai", "norte-otel",
             "norte-stability", "norte-systemone", "norte-tools", "norte-voyage"},
    "fixtures": {"norte-testing"},
    "facade": {"norte"},
}
FOUNDATION = {"types", "macros"}
PERMITTED = {
    "types": set(),
    "macros": set(),
    "core": FOUNDATION,
    "http": FOUNDATION | {"core"},
    "leaf": FOUNDATION | {"core", "http"},
    "fixtures": FOUNDATION | {"core"},
    "facade": set(LAYERS) - {"facade"},
}
# Preserve the core's transitive exclusion of concrete HTTP and database stacks.
CONCRETE = {"reqwest", "hyper", "axum", "tower-http", "sqlx", "diesel", "mongodb",
            "redis", "rusqlite", "tokio-postgres", "aws-sdk"}


def violations(metadata):
    names = {p["id"]: p["name"] for p in metadata["packages"]}
    layers = {name: layer for layer, packages in LAYERS.items() for name in packages}
    normal = {n["id"]: [dep["pkg"] for dep in n["deps"]
                         if any(k["kind"] is None for k in dep["dep_kinds"])]
              for n in metadata["resolve"]["nodes"]}
    for root in metadata["workspace_members"]:
        source = names[root]
        if source not in layers:
            yield f"{source}: unreviewed workspace crate; justify its boundary and assign a layer"
            continue
        role = layers[source]
        queue = deque([(root, source)])
        visited = {root}
        while queue:
            node, path = queue.popleft()
            for dep in normal[node]:
                if dep in visited:
                    continue
                visited.add(dep)
                name = names[dep]
                chain = f"{path} -> {name}"
                if name in layers and layers[name] not in PERMITTED[role]:
                    yield f"{role} must not reach {layers[name]}: {chain}"
                elif role in ("types", "core") and (name in CONCRETE or name.startswith("aws-sdk-")):
                    yield f"{role} must not reach a concrete runtime: {chain}"
                else:
                    queue.append((dep, chain))


def minimal_consumer():
    """Use the actual facade feature selection; workspace-wide metadata unifies more features."""
    flags = ["-p", "norte", "--no-default-features", "--features", "http,testing"]
    tree = subprocess.check_output(
        ["cargo", "tree", *flags, "-e", "normal", "--prefix", "none", "--format", "{p}"], text=True
    )
    leaves = {line.split()[0] for line in tree.splitlines() if line.strip()} & LAYERS["leaf"]
    if leaves:
        print("Minimal host consumer pulls concrete adapters:", ", ".join(sorted(leaves)), file=sys.stderr)
        return 1
    return subprocess.call(["cargo", "test", *flags, "--test", "architecture_contract"])


def main():
    if sys.argv[1:] == ["--minimal-consumer"]:
        return minimal_consumer()
    if sys.argv[1:]:
        raise SystemExit("usage: check_layer_ownership.py [--minimal-consumer]")
    metadata = subprocess.check_output(["cargo", "metadata", "--all-features", "--format-version", "1"])
    found = sorted(violations(json.loads(metadata)))
    if found:
        print(*found, sep="\n", file=sys.stderr)
        return 1
    print("NFR-ARCH-1: all workspace crates have reviewed boundaries; normal dependency paths conform.")
    return 0


if __name__ == "__main__":
    sys.exit(main())
