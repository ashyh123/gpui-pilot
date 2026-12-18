#!/usr/bin/env python3
"""Prepare an isolated GPUI 0.3.0 source tree. Print a Cargo --config path."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import subprocess
import tempfile

ROOT = Path(__file__).resolve().parents[1]
VERSION = "0.3.0"
# crates.io registry checksum for gpui 0.3.0, also recorded in Cargo.lock.
SHA256 = "92c8921628e3982138048a3f759d156040a440ca299c99977a8472e4c311035c"
PATCH = ROOT / "patches" / f"gpui-{VERSION}.patch"


def prepare(archive, cache):
    cache = cache.resolve()
    cache.mkdir(parents=True, exist_ok=True)
    digest = hashlib.sha256(PATCH.read_bytes()).hexdigest()[:16]
    dest = cache / f"gpui-{VERSION}-{digest}"
    config = dest / "pilot.toml"
    # Cargo interprets paths in a config file relative to its parent's parent.
    expected = f'[patch.crates-io]\ngpui = {{ path = {json.dumps(dest.name + "/gpui")} }}\n'
    if archive and hashlib.sha256(archive.read_bytes()).hexdigest() != SHA256:
        raise SystemExit(f"GPUI checksum mismatch in {archive}")
    if dest.exists():
        if (dest.is_symlink() or not config.is_file() or config.read_text() != expected
                or not (dest / "gpui/Cargo.toml").is_file()):
            raise SystemExit(f"Unexpected cache contents at {dest}. Choose a fresh --cache.")
        return config

    with tempfile.TemporaryDirectory(dir=cache) as tmp:
        stage = Path(tmp)
        if not archive:
            archive = stage / "gpui.crate"
            subprocess.run(["curl", "--proto", "=https", "--fail", "--silent", "--show-error",
                            "--retry", "2", "--max-time", "90", "-o", str(archive),
                            f"https://static.crates.io/crates/gpui/gpui-{VERSION}.crate"], check=True)
            if hashlib.sha256(archive.read_bytes()).hexdigest() != SHA256:
                raise SystemExit("GPUI download did not match the pinned crates.io checksum")
        tree = stage / "sdk/gpui"
        tree.mkdir(parents=True)
        subprocess.run(["tar", "-xzf", str(archive.resolve()), "--strip-components", "1"],
                       cwd=tree, check=True)
        # Run git outside the enclosing checkout so a patch cannot silently skip src/.
        env = {k: v for k, v in os.environ.items() if k not in ("GIT_DIR", "GIT_WORK_TREE")}
        env["GIT_CEILING_DIRECTORIES"] = str(tree.parent)
        subprocess.run(["git", "apply", "--whitespace=error", str(PATCH)],
                       cwd=tree, env=env, check=True)
        if "pub fn set_ui_review_listener" not in (tree / "src/window.rs").read_text():
            raise SystemExit("Pilot hooks were not applied")
        (tree.parent / config.name).write_text(expected)
        tree.parent.rename(dest)
    return config


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--archive", type=Path, help="use a local gpui-0.3.0.crate")
    parser.add_argument("--cache", type=Path, default=ROOT / "target/pilot-sdk")
    args = parser.parse_args()
    print(prepare(args.archive, args.cache))
