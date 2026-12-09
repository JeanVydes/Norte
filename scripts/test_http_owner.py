"""Offline regression fixture: let Cargo resolve actual workspace manifests."""

import json
import subprocess
import tempfile
import unittest
from pathlib import Path

from check_http_owner import offenders


def crate(root, directory, name, declarations=""):
    path = root / directory
    path.mkdir(parents=True)
    (path / "lib.rs").touch()
    (path / "Cargo.toml").write_text(
        f'[package]\nname="{name}"\nversion="0.1.0"\n'
        f'[lib]\npath="lib.rs"\n{declarations}'
    )


class HttpOwner(unittest.TestCase):
    def test_cargo_declarations(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root / "Cargo.toml").write_text(
                '[workspace]\nmembers=["members/*"]\nresolver="2"\n'
                '[workspace.dependencies]\nshared={package="surf",version="1"}\n'
            )
            crate(root, "members/owner", "norte-http", '[dependencies]\nreqwest="1"\n')
            crate(root, "members/consumer", "consumer",
                  '[dependencies]\nreqwest="1"\n[dev-dependencies]\nhyper="1"\n'
                  '[build-dependencies]\nclient={package="isahc",version="1"}\n'
                  '[target.\'cfg(windows)\'.dependencies]\nshared.workspace=true\n')
            data = subprocess.check_output(
                ["cargo", "metadata", "--format-version", "1", "--no-deps", "--offline"], cwd=root
            )
            found = sorted(x.split(": ", 1)[1] for x in offenders(json.loads(data)))
            self.assertEqual(found, ["client (isahc, build, all targets)",
                                     "hyper (hyper, dev, all targets)",
                                     "reqwest (reqwest, normal, all targets)",
                                     "shared (surf, normal, cfg(windows))"])


if __name__ == "__main__":
    unittest.main()
