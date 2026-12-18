#!/usr/bin/env python3
"""Unit tests for scripts/prepare-gpui.py."""
import hashlib
import importlib.util
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]
SCRIPT = ROOT / "scripts" / "prepare-gpui.py"
VERIFY_CMD = 'cargo tree --config "$PILOT_CONFIG" --features pilot -i gpui'


def _load_prepare_module():
    spec = importlib.util.spec_from_file_location("prepare_gpui", SCRIPT)
    assert spec is not None
    assert spec.loader is not None
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def run_prepare(*args: str) -> subprocess.CompletedProcess[str]:
    return subprocess.run(
        [sys.executable, str(SCRIPT), *args],
        cwd=ROOT,
        text=True,
        capture_output=True,
        check=False,
    )


class PrepareGpuiPathValidationTests(unittest.TestCase):
    def test_rejects_archive_symlink(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            tmp_dir = Path(tmp)
            real_file = tmp_dir / "gpui-0.3.0.crate"
            real_file.write_bytes(b"not-a-real-crate")
            symlink_file = tmp_dir / "link.crate"
            symlink_file.symlink_to(real_file)

            res = run_prepare("--archive", str(symlink_file), "--cache", str(tmp_dir / "cache"))
            self.assertNotEqual(res.returncode, 0)
            self.assertIn("symlink", res.stderr.lower())

    def test_rejects_cache_symlink(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            tmp_dir = Path(tmp)
            real_dir = tmp_dir / "real-cache"
            real_dir.mkdir()
            symlink_dir = tmp_dir / "link-cache"
            symlink_dir.symlink_to(real_dir)

            res = run_prepare("--cache", str(symlink_dir))
            self.assertNotEqual(res.returncode, 0)
            self.assertIn("symlink", res.stderr.lower())

    def test_rejects_traversal_in_archive_and_cache(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            tmp_dir = Path(tmp)
            res_archive = run_prepare(
                "--archive", str(tmp_dir / "sub" / ".." / "gpui-0.3.0.crate"),
                "--cache", str(tmp_dir / "cache"),
            )
            self.assertNotEqual(res_archive.returncode, 0)
            self.assertIn("..", res_archive.stderr)

            res_cache = run_prepare("--cache", str(tmp_dir / "sub" / ".." / "cache"))
            self.assertNotEqual(res_cache.returncode, 0)
            self.assertIn("..", res_cache.stderr)

    def test_rejects_wrong_archive_filename(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            tmp_dir = Path(tmp)
            bad_file = tmp_dir / "gpui-0.3.0.tar.gz"
            bad_file.write_bytes(b"dummy")

            res = run_prepare("--archive", str(bad_file), "--cache", str(tmp_dir / "cache"))
            self.assertNotEqual(res.returncode, 0)
            self.assertIn("filename", res.stderr.lower())

    def test_rejects_wrong_archive_checksum(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            tmp_dir = Path(tmp)
            crate_file = tmp_dir / "gpui-0.3.0.crate"
            crate_file.write_bytes(b"corrupted-crate-bytes")

            res = run_prepare("--archive", str(crate_file), "--cache", str(tmp_dir / "cache"))
            self.assertNotEqual(res.returncode, 0)
            self.assertIn("checksum mismatch", res.stderr.lower())


class ReadVerifiedArchiveTests(unittest.TestCase):
    def test_reads_and_verifies_valid_archive(self) -> None:
        module = _load_prepare_module()
        payload = b"valid-gpui-archive-bytes" * 4096
        expected = hashlib.sha256(payload).hexdigest()
        with tempfile.TemporaryDirectory() as tmp:
            crate_file = Path(tmp) / "gpui-0.3.0.crate"
            crate_file.write_bytes(payload)
            result = module._read_verified_archive(crate_file, expected)
            self.assertIsInstance(result, bytes)
            self.assertEqual(result, payload)

    def test_raises_system_exit_on_checksum_mismatch(self) -> None:
        module = _load_prepare_module()
        with tempfile.TemporaryDirectory() as tmp:
            crate_file = Path(tmp) / "gpui-0.3.0.crate"
            crate_file.write_bytes(b"corrupted-bytes")
            with self.assertRaises(SystemExit) as ctx:
                module._read_verified_archive(crate_file, "0" * 64)
            self.assertIn("checksum mismatch", str(ctx.exception).lower())

    @unittest.skipUnless(hasattr(os, "O_NOFOLLOW"), "O_NOFOLLOW not available on platform")
    def test_rejects_symlink_with_o_nofollow(self) -> None:
        module = _load_prepare_module()
        payload = b"target-bytes"
        expected = hashlib.sha256(payload).hexdigest()
        with tempfile.TemporaryDirectory() as tmp:
            tmp_dir = Path(tmp)
            real_file = tmp_dir / "real.crate"
            real_file.write_bytes(payload)
            symlink_file = tmp_dir / "link.crate"
            symlink_file.symlink_to(real_file)
            with self.assertRaises(OSError):
                module._read_verified_archive(symlink_file, expected)


class PrepareGpuiCheckTests(unittest.TestCase):
    def test_check_passes_on_demo_app(self) -> None:
        res = run_prepare("--check", str(ROOT / "examples" / "demo-app"))
        self.assertEqual(res.returncode, 0, msg=res.stderr)
        self.assertIn("ok:", res.stdout)

    def test_check_rejects_version_mismatch(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            app_dir = Path(tmp)
            (app_dir / "Cargo.toml").write_text(
                '[package]\nname = "fixture"\nversion = "0.1.0"\nedition = "2021"\n\n'
                '[dependencies]\ngpui = "0.2.2"\n'
            )
            res = run_prepare("--check", str(app_dir))
            self.assertNotEqual(res.returncode, 0)
            self.assertIn("0.2.2", res.stderr)
            self.assertIn(VERIFY_CMD, res.stderr)

    def test_check_rejects_git_dependency(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            app_dir = Path(tmp)
            (app_dir / "Cargo.toml").write_text(
                '[package]\nname = "fixture"\nversion = "0.1.0"\nedition = "2021"\n\n'
                '[dependencies]\ngpui = { git = "https://github.com/zed-industries/zed" }\n'
            )
            res = run_prepare("--check", str(app_dir))
            self.assertNotEqual(res.returncode, 0)
            self.assertIn("git", res.stderr.lower())
            self.assertIn("[patch.crates-io]", res.stderr)
            self.assertIn(VERIFY_CMD, res.stderr)

    def test_check_rejects_path_dependency(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            app_dir = Path(tmp)
            (app_dir / "Cargo.toml").write_text(
                '[package]\nname = "fixture"\nversion = "0.1.0"\nedition = "2021"\n\n'
                '[dependencies]\ngpui = { path = "../zed/crates/gpui" }\n'
            )
            res = run_prepare("--check", str(app_dir))
            self.assertNotEqual(res.returncode, 0)
            self.assertIn("path", res.stderr.lower())
            self.assertIn("[patch.crates-io]", res.stderr)
            self.assertIn(VERIFY_CMD, res.stderr)

    def test_check_rejects_missing_gpui_dependency(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            app_dir = Path(tmp)
            (app_dir / "Cargo.toml").write_text(
                '[package]\nname = "fixture"\nversion = "0.1.0"\nedition = "2021"\n\n'
                '[dependencies]\nserde = "1.0"\n'
            )
            res = run_prepare("--check", str(app_dir))
            self.assertNotEqual(res.returncode, 0)
            self.assertIn("no gpui dependency", res.stderr.lower())
            self.assertIn(VERIFY_CMD, res.stderr)

    def test_check_rejects_missing_cargo_toml(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            res = run_prepare("--check", tmp)
            self.assertNotEqual(res.returncode, 0)
            self.assertIn("missing cargo.toml", res.stderr.lower())
            self.assertIn(VERIFY_CMD, res.stderr)

    def test_check_rejects_existing_patch_crates_io_gpui_in_app(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            app_dir = Path(tmp)
            (app_dir / "Cargo.toml").write_text(
                '[package]\nname = "fixture"\nversion = "0.1.0"\nedition = "2021"\n\n'
                '[dependencies]\ngpui = "0.3.0"\n\n'
                '[patch.crates-io]\ngpui = { path = "vendor/gpui" }\n'
            )
            res = run_prepare("--check", str(app_dir))
            self.assertNotEqual(res.returncode, 0)
            self.assertIn("[patch.crates-io]", res.stderr)
            self.assertIn("gpui-0.3.0.patch", res.stderr)
            self.assertIn(VERIFY_CMD, res.stderr)

    def test_check_rejects_existing_patch_crates_io_gpui_in_workspace(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            ws_dir = Path(tmp)
            (ws_dir / "Cargo.toml").write_text(
                '[workspace]\nmembers = ["app"]\n\n'
                '[patch.crates-io]\ngpui = { path = "vendor/gpui" }\n'
            )
            app_dir = ws_dir / "app"
            app_dir.mkdir()
            (app_dir / "Cargo.toml").write_text(
                '[package]\nname = "fixture"\nversion = "0.1.0"\nedition = "2021"\n\n'
                '[dependencies]\ngpui = "0.3.0"\n'
            )
            res = run_prepare("--check", str(app_dir))
            self.assertNotEqual(res.returncode, 0)
            self.assertIn("[patch.crates-io]", res.stderr)
            self.assertIn("gpui-0.3.0.patch", res.stderr)
            self.assertIn(VERIFY_CMD, res.stderr)

    def test_check_rejects_renamed_gpui_package(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            app_dir = Path(tmp)
            (app_dir / "Cargo.toml").write_text(
                '[package]\nname = "fixture"\nversion = "0.1.0"\nedition = "2021"\n\n'
                '[dependencies]\ngpui = { package = "gpui-pre", version = "0.3.0" }\n'
            )
            res = run_prepare("--check", str(app_dir))
            self.assertNotEqual(res.returncode, 0)
            self.assertIn("gpui-pre", res.stderr)
            self.assertIn("[patch.crates-io] gpui", res.stderr)
            self.assertIn(VERIFY_CMD, res.stderr)

    def test_check_accepts_transitive_gpui_kit_without_lockfile(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            app_dir = Path(tmp)
            (app_dir / "Cargo.toml").write_text(
                '[package]\nname = "fixture"\nversion = "0.1.0"\nedition = "2021"\n\n'
                '[dependencies]\ngpui-kit = "1.0.0"\n'
            )
            res = run_prepare("--check", str(app_dir))
            self.assertEqual(res.returncode, 0, msg=res.stderr)
            self.assertIn("ok:", res.stdout)

    def test_check_accepts_transitive_gpui_kit_with_crates_io_lockfile(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            app_dir = Path(tmp)
            (app_dir / "Cargo.toml").write_text(
                '[package]\nname = "fixture"\nversion = "0.1.0"\nedition = "2021"\n\n'
                '[dependencies]\ngpui-kit = "=1.0.0"\n'
            )
            (app_dir / "Cargo.lock").write_text(
                'version = 3\n\n'
                '[[package]]\n'
                'name = "gpui"\n'
                'version = "0.3.0"\n'
                'source = "registry+https://github.com/rust-lang/crates.io-index"\n'
            )
            res = run_prepare("--check", str(app_dir))
            self.assertEqual(res.returncode, 0, msg=res.stderr)
            self.assertIn("ok:", res.stdout)

    def test_check_rejects_gpui_kit_gpui_fast_only_without_lockfile(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            app_dir = Path(tmp)
            (app_dir / "Cargo.toml").write_text(
                '[package]\nname = "fixture"\nversion = "0.1.0"\nedition = "2021"\n\n'
                '[dependencies]\ngpui-kit = { version = "1.0.0", default-features = false, features = ["gpui-fast"] }\n'
            )
            res = run_prepare("--check", str(app_dir))
            self.assertNotEqual(res.returncode, 0)
            self.assertIn("no gpui dependency", res.stderr.lower())


if __name__ == "__main__":
    unittest.main()
