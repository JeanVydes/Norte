"""Exercise the architectural boundary check on a real, network-free Cargo workspace."""

import json
import subprocess
import tempfile
import unittest
from pathlib import Path

from check_layer_ownership import violations


class LayerOwnership(unittest.TestCase):
    def test_cargo_edges_and_boundary_review(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root / "Cargo.toml").write_text(
                '[workspace]\nmembers=["norte-*"]\nexclude=["bridge","hyper"]\nresolver="2"\n'
            )

            def crate(name, deps=""):
                folder = root / name
                folder.mkdir(exist_ok=True)
                (folder / "lib.rs").touch()
                (folder / "Cargo.toml").write_text(
                    f'[package]\nname="{name}"\nversion="0.1.0"\n[lib]\npath="lib.rs"\n{deps}'
                )

            def check():
                result = subprocess.check_output(
                    ["cargo", "metadata", "--offline", "--all-features", "--format-version", "1"],
                    cwd=root,
                )
                return set(violations(json.loads(result)))

            crate("hyper")
            crate("norte-types")
            crate("norte-testing")
            crate("norte-http")
            crate("norte-gemini")
            crate("norte-openai", '[dev-dependencies]\nnorte-gemini={path="../norte-gemini"}')
            self.assertEqual(check(), set())

            crate("bridge", '[dependencies]\nhyper={path="../hyper"}')
            crate("norte-types", '[dependencies]\nbridge={path="../bridge"}')
            crate("norte-openai", """[target.'cfg(windows)'.dependencies]
alias={package="norte-gemini",path="../norte-gemini",optional=true}""")
            crate("norte-http", '[dependencies]\nnorte-testing={path="../norte-testing"}')
            crate("norte-feature-silo")
            self.assertEqual(check(), {
                "leaf must not reach leaf: norte-openai -> norte-gemini",
                "types must not reach a concrete runtime: norte-types -> bridge -> hyper",
                "http must not reach fixtures: norte-http -> norte-testing",
                "norte-feature-silo: unreviewed workspace crate; justify its boundary and assign a layer",
            })


if __name__ == "__main__":
    unittest.main()
