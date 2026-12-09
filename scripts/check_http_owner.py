"""Check Cargo's resolved names for direct HTTP-client declarations in all members."""

import json
import subprocess
import sys

CLIENTS = {"reqwest", "hyper", "ureq", "isahc", "surf"}


def offenders(metadata):
    members = set(metadata["workspace_members"])
    for package in metadata["packages"]:
        if package["id"] not in members or package["name"] == "norte-http":
            continue
        for dep in package["dependencies"]:
            if dep["name"] in CLIENTS:
                yield (f'{package["manifest_path"]}: {dep["rename"] or dep["name"]} '
                       f'({dep["name"]}, {dep["kind"] or "normal"}, '
                       f'{dep["target"] or "all targets"})')


def main():
    metadata = subprocess.check_output(
        ["cargo", "metadata", "--format-version", "1", "--no-deps", "--offline"]
    )
    violations = sorted(offenders(json.loads(metadata)))
    if violations:
        print("Use norte_http::HttpTransport instead of a direct HTTP client:", file=sys.stderr)
        print(*violations, sep="\n", file=sys.stderr)
        return 1
    print("No workspace member outside norte-http declares a listed direct HTTP client.")
    return 0


if __name__ == "__main__":
    sys.exit(main())
