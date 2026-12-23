#!/usr/bin/env python3
"""Unit tests for scripts/prepare-gpui.py."""
import hashlib
import importlib.util
import io
import os
from pathlib import Path
import subprocess
import sys
import tarfile
import tempfile
import unittest
from unittest import mock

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


class PrepareGpuiPythonVersionTests(unittest.TestCase):
    def test_rejects_python_older_than_3_11_without_traceback(self) -> None:
        snippet = (
            "import runpy, sys\n"
            "sys.version_info = (3, 9, 6, 'final', 0)\n"
            "sys.version = '3.9.6 (default)'\n"
            f"runpy.run_path({str(SCRIPT)!r}, run_name='__main__')\n"
        )
        res = subprocess.run(
            [sys.executable, "-c", snippet],
            cwd=ROOT,
            text=True,
            capture_output=True,
            check=False,
        )
        self.assertNotEqual(res.returncode, 0)
        self.assertIn("Python 3.11+", res.stderr)
        self.assertIn("3.9.6", res.stderr)
        self.assertNotIn("Traceback", res.stderr)


class PrepareGpuiPathValidationTests(unittest.TestCase):
    def test_accepts_tmp_dir_on_posix_and_still_rejects_etc_and_traversal(self) -> None:
        if os.name != "posix":
            self.skipTest("POSIX-only /tmp check")
        mod = _load_prepare_module()
        with tempfile.TemporaryDirectory(dir="/tmp") as tmp:
            with (
                mock.patch.object(os, "getcwd", return_value=str(ROOT)),
                mock.patch.object(tempfile, "gettempdir", return_value=str(ROOT)),
            ):
                resolved = mod._validate_path_value(tmp, "--cache")
                self.assertEqual(resolved, Path(os.path.realpath(tmp)))
                with self.assertRaises(ValueError):
                    mod._validate_path_value("/etc", "--cache")
                with self.assertRaises(ValueError):
                    mod._validate_path_value(os.path.join(tmp, "..", "etc"), "--cache")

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
            self.assertIn("enables the `gpui-fast` feature", res.stderr.lower())
            self.assertIn("--target gpui-fast", res.stderr)

    def test_check_rejects_gpui_kit_gpui_fast_without_default_features_false(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            app_dir = Path(tmp)
            (app_dir / "Cargo.toml").write_text(
                '[package]\nname = "fixture"\nversion = "0.1.0"\nedition = "2021"\n\n'
                '[dependencies]\ngpui-kit = { version = "1.0.0", features = ["gpui-fast"] }\n'
            )
            res = run_prepare("--check", str(app_dir))
            self.assertNotEqual(res.returncode, 0)
            self.assertIn("enables the `gpui-fast` feature", res.stderr.lower())
            self.assertIn("--target gpui-fast", res.stderr)

    def test_check_workspace_git_gpui_reports_root_cargo_toml(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            ws_dir = Path(tmp)
            root_toml = ws_dir / "Cargo.toml"
            root_toml.write_text(
                '[workspace]\nmembers = ["app"]\n\n'
                '[workspace.dependencies]\ngpui = { git = "https://github.com/zed-industries/zed" }\n'
            )
            app_dir = ws_dir / "app"
            app_dir.mkdir()
            member_toml = app_dir / "Cargo.toml"
            member_toml.write_text(
                '[package]\nname = "fixture"\nversion = "0.1.0"\nedition = "2021"\n\n'
                '[dependencies]\ngpui.workspace = true\n'
            )
            res = run_prepare("--check", str(app_dir))
            self.assertNotEqual(res.returncode, 0)
            expected_root = str(Path(os.path.realpath(root_toml)))
            unexpected_member = str(Path(os.path.realpath(member_toml)))
            self.assertIn(expected_root, res.stderr)
            self.assertNotIn(unexpected_member, res.stderr)

    def test_check_target_gpui_fast_accepts_direct_dep(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            app_dir = Path(tmp)
            (app_dir / "Cargo.toml").write_text(
                '[package]\nname = "fixture"\nversion = "0.1.0"\nedition = "2021"\n\n'
                '[dependencies]\ngpui-fast = "0.1.23"\n'
            )
            res = run_prepare("--target", "gpui-fast", "--check", str(app_dir))
            self.assertEqual(res.returncode, 0, msg=res.stderr)
            self.assertIn("gpui-fast 0.1.23", res.stdout)

    def test_check_target_gpui_fast_accepts_gpui_kit_with_gpui_fast_feature(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            app_dir = Path(tmp)
            (app_dir / "Cargo.toml").write_text(
                '[package]\nname = "fixture"\nversion = "0.1.0"\nedition = "2021"\n\n'
                '[dependencies]\ngpui-kit = { version = "1.0.0", features = ["gpui-fast"] }\n'
            )
            res = run_prepare("--target", "gpui-fast", "--check", str(app_dir))
            self.assertEqual(res.returncode, 0, msg=res.stderr)
            self.assertIn("gpui-fast 0.1.23", res.stdout)

    def test_check_target_gpui_fast_accepts_renamed_gpui_package(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            app_dir = Path(tmp)
            (app_dir / "Cargo.toml").write_text(
                '[package]\nname = "fixture"\nversion = "0.1.0"\nedition = "2021"\n\n'
                '[dependencies]\ngpui = { package = "gpui-fast", version = "0.1.23" }\n'
            )
            res = run_prepare("--target", "gpui-fast", "--check", str(app_dir))
            self.assertEqual(res.returncode, 0, msg=res.stderr)
            self.assertIn("gpui-fast 0.1.23", res.stdout)

    def test_check_target_gpui_fast_rejects_version_mismatch(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            app_dir = Path(tmp)
            (app_dir / "Cargo.toml").write_text(
                '[package]\nname = "fixture"\nversion = "0.1.0"\nedition = "2021"\n\n'
                '[dependencies]\ngpui-fast = "0.1.22"\n'
            )
            res = run_prepare("--target", "gpui-fast", "--check", str(app_dir))
            self.assertNotEqual(res.returncode, 0)
            self.assertIn("0.1.22", res.stderr)
            self.assertIn("-i gpui-fast", res.stderr)

    def test_check_target_gpui_fast_rejects_gpui_only_manifest(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            app_dir = Path(tmp)
            (app_dir / "Cargo.toml").write_text(
                '[package]\nname = "fixture"\nversion = "0.1.0"\nedition = "2021"\n\n'
                '[dependencies]\ngpui = "0.3.0"\n'
            )
            res = run_prepare("--target", "gpui-fast", "--check", str(app_dir))
            self.assertNotEqual(res.returncode, 0)
            self.assertIn("no gpui-fast dependency", res.stderr.lower())

    def test_rejects_invalid_target_flag(self) -> None:
        res = run_prepare("--target", "unknown", "--check", str(ROOT / "examples" / "demo-app"))
        self.assertNotEqual(res.returncode, 0)
        self.assertIn("invalid choice", res.stderr.lower())


class CheckCargoTreeTests(unittest.TestCase):
    def test_with_config_resolving_to_local_patch_path_passes(self) -> None:
        module = _load_prepare_module()
        manifest = Path("/tmp/app/Cargo.toml")
        config = Path("/tmp/pilot.toml")
        gpui_ok = subprocess.CompletedProcess(
            args=[],
            returncode=0,
            stdout="gpui v0.3.0 (/Users/dev/target/pilot-sdk/gpui-0.3.0-deadbeef/gpui)\n",
            stderr="",
        )
        fast_absent = subprocess.CompletedProcess(
            args=[],
            returncode=101,
            stdout="",
            stderr="error: package ID specification `gpui-fast` did not match any packages\n",
        )
        with mock.patch.object(
            module.subprocess, "run", side_effect=[gpui_ok, fast_absent]
        ) as run_mock:
            result = module._check_cargo_tree(manifest, config, "pilot")
        self.assertIsNone(result)
        self.assertEqual(run_mock.call_count, 2)
        cmd = run_mock.call_args_list[0].args[0]
        self.assertEqual(
            cmd,
            [
                "cargo",
                "tree",
                "--manifest-path",
                str(manifest),
                "-i",
                "gpui",
                "--prefix",
                "none",
                "--depth",
                "0",
                "--config",
                str(config),
                "--features",
                "pilot",
            ],
        )
        fast_cmd = run_mock.call_args_list[1].args[0]
        self.assertEqual(fast_cmd[fast_cmd.index("-i") + 1], "gpui-fast")

    def test_target_gpui_rejects_gpui_fast_in_resolved_tree(self) -> None:
        module = _load_prepare_module()
        manifest = Path("/tmp/app/Cargo.toml")
        config = Path("/tmp/pilot.toml")
        gpui_ok = subprocess.CompletedProcess(
            args=[],
            returncode=0,
            stdout="gpui v0.3.0 (/Users/dev/target/pilot-sdk/gpui-0.3.0-deadbeef/gpui)\n",
            stderr="",
        )
        fast_present = subprocess.CompletedProcess(
            args=[],
            returncode=0,
            stdout="gpui-fast v0.1.23\n",
            stderr="",
        )
        with mock.patch.object(
            module.subprocess, "run", side_effect=[gpui_ok, fast_present]
        ), mock.patch("sys.stderr") as fake_stderr:
            fake_stderr_chunks: list[str] = []
            fake_stderr.write.side_effect = fake_stderr_chunks.append
            result = module._check_cargo_tree(manifest, config, "pilot")
        stderr = "".join(fake_stderr_chunks)
        self.assertEqual(result, 1)
        self.assertIn("gpui-fast", stderr)
        self.assertIn("--target gpui-fast", stderr)

    def test_target_gpui_fast_checks_gpui_fast_tree(self) -> None:
        module = _load_prepare_module()
        manifest = Path("/tmp/app/Cargo.toml")
        config = Path("/tmp/pilot.toml")
        fast_ok = subprocess.CompletedProcess(
            args=[],
            returncode=0,
            stdout="gpui-fast v0.1.23 (/Users/dev/target/pilot-sdk/gpui-fast-0.1.23-deadbeef/gpui-fast)\n",
            stderr="",
        )
        with mock.patch.object(module.subprocess, "run", return_value=fast_ok) as run_mock:
            result = module._check_cargo_tree(manifest, config, "pilot", target="gpui-fast")
        self.assertIsNone(result)
        run_mock.assert_called_once()
        cmd = run_mock.call_args.args[0]
        self.assertEqual(cmd[cmd.index("-i") + 1], "gpui-fast")

    def test_with_config_resolving_to_unpatched_crates_io_reports_unused_patch(self) -> None:
        module = _load_prepare_module()
        manifest = Path("/tmp/app/Cargo.toml")
        config = Path("/tmp/pilot.toml")
        completed = subprocess.CompletedProcess(
            args=[],
            returncode=0,
            stdout="gpui v0.3.0\n",
            stderr="",
        )
        with mock.patch.object(module.subprocess, "run", return_value=completed), \
                mock.patch("sys.stderr") as fake_stderr:
            fake_stderr_chunks: list[str] = []
            fake_stderr.write.side_effect = fake_stderr_chunks.append
            result = module._check_cargo_tree(manifest, config, None)
        stderr = "".join(fake_stderr_chunks)
        self.assertEqual(result, 1)
        self.assertIn("unused Cargo patch", stderr)
        self.assertIn("gpui v0.3.0", stderr)
        self.assertIn(VERIFY_CMD, stderr)

    def test_transitive_git_gpui_fails(self) -> None:
        module = _load_prepare_module()
        manifest = Path("/tmp/app/Cargo.toml")
        completed = subprocess.CompletedProcess(
            args=[],
            returncode=0,
            stdout="gpui v0.3.0 (git+https://github.com/zed-industries/zed?rev=abc123#abc123)\n",
            stderr="",
        )
        with mock.patch.object(module.subprocess, "run", return_value=completed), \
                mock.patch("sys.stderr") as fake_stderr:
            fake_stderr_chunks: list[str] = []
            fake_stderr.write.side_effect = fake_stderr_chunks.append
            result = module._check_cargo_tree(manifest, None, None)
        stderr = "".join(fake_stderr_chunks)
        self.assertEqual(result, 1)
        self.assertIn("git", stderr.lower())
        self.assertIn(VERIFY_CMD, stderr)

    def test_multiple_gpui_versions_fail(self) -> None:
        module = _load_prepare_module()
        manifest = Path("/tmp/app/Cargo.toml")
        config = Path("/tmp/pilot.toml")
        completed = subprocess.CompletedProcess(
            args=[],
            returncode=0,
            stdout="gpui v0.2.2\ngpui v0.3.0 (/Users/dev/target/pilot-sdk/gpui-0.3.0-deadbeef/gpui)\n",
            stderr="",
        )
        with mock.patch.object(module.subprocess, "run", return_value=completed), \
                mock.patch("sys.stderr") as fake_stderr:
            fake_stderr_chunks: list[str] = []
            fake_stderr.write.side_effect = fake_stderr_chunks.append
            result = module._check_cargo_tree(manifest, config, "pilot")
        stderr = "".join(fake_stderr_chunks)
        self.assertEqual(result, 1)
        self.assertIn("v0.2.2", stderr)
        self.assertIn("v0.3.0", stderr)
        self.assertIn(VERIFY_CMD, stderr)

    def test_check_app_runs_cargo_tree_when_config_provided(self) -> None:
        module = _load_prepare_module()
        with tempfile.TemporaryDirectory() as tmp:
            app_dir = Path(tmp) / "app"
            app_dir.mkdir()
            (app_dir / "Cargo.toml").write_text(
                '[package]\nname = "fixture"\nversion = "0.1.0"\nedition = "2021"\n\n'
                '[dependencies]\ngpui = "0.3.0"\n'
            )
            config = Path(tmp) / "pilot.toml"
            config.write_text('[patch.crates-io]\ngpui = { path = "gpui" }\n')
            gpui_ok = subprocess.CompletedProcess(
                args=[],
                returncode=0,
                stdout="gpui v0.3.0 (/tmp/patched/gpui)\n",
                stderr="",
            )
            fast_absent = subprocess.CompletedProcess(
                args=[],
                returncode=101,
                stdout="",
                stderr="error: package ID specification `gpui-fast` did not match any packages\n",
            )
            with mock.patch.object(
                module.subprocess, "run", side_effect=[gpui_ok, fast_absent]
            ) as run_mock:
                rc = module.check_app(app_dir, config=config, features="pilot")
            self.assertEqual(rc, 0)
            self.assertEqual(run_mock.call_count, 2)
            cmd = run_mock.call_args_list[0].args[0]
            self.assertIn("--config", cmd)
            self.assertIn("--features", cmd)

    def test_check_app_respects_no_cargo_tree(self) -> None:
        module = _load_prepare_module()
        with tempfile.TemporaryDirectory() as tmp:
            app_dir = Path(tmp) / "app"
            app_dir.mkdir()
            (app_dir / "Cargo.toml").write_text(
                '[package]\nname = "fixture"\nversion = "0.1.0"\nedition = "2021"\n\n'
                '[dependencies]\ngpui = "0.3.0"\n'
            )
            config = Path(tmp) / "pilot.toml"
            config.write_text('[patch.crates-io]\ngpui = { path = "gpui" }\n')
            with mock.patch.object(module.subprocess, "run") as run_mock:
                rc = module.check_app(app_dir, config=config, run_cargo_tree=False)
            self.assertEqual(rc, 0)
            run_mock.assert_not_called()


def _build_tar_gz(entries: list[tuple[str, bytes | None, bytes, str | None]]) -> bytes:
    """Build an in-memory .tar.gz from (name, content_or_None, typeflag, linkname) tuples."""
    buf = io.BytesIO()
    with tarfile.open(fileobj=buf, mode="w:gz") as tar:
        for name, data, typeflag, linkname in entries:
            info = tarfile.TarInfo(name=name)
            info.type = typeflag
            if linkname is not None:
                info.linkname = linkname
            if data is not None:
                info.size = len(data)
                tar.addfile(info, io.BytesIO(data))
            else:
                tar.addfile(info)
    return buf.getvalue()


class ExtractCrateSafelyTests(unittest.TestCase):
    def test_strips_top_level_component_and_extracts_regular_files(self) -> None:
        module = _load_prepare_module()
        archive = _build_tar_gz([
            (".", None, tarfile.DIRTYPE, None),
            ("gpui-0.3.0", None, tarfile.DIRTYPE, None),
            ("gpui-0.3.0/src", None, tarfile.DIRTYPE, None),
            ("gpui-0.3.0/Cargo.toml", b'[package]\nname = "gpui"\n', tarfile.REGTYPE, None),
            ("gpui-0.3.0/src/lib.rs", b"pub fn hello() {}\n", tarfile.REGTYPE, None),
        ])
        with tempfile.TemporaryDirectory() as tmp:
            dest = Path(tmp) / "gpui"
            module._extract_crate_safely(archive, dest)
            self.assertEqual((dest / "Cargo.toml").read_bytes(), b'[package]\nname = "gpui"\n')
            self.assertEqual((dest / "src" / "lib.rs").read_bytes(), b"pub fn hello() {}\n")
            self.assertFalse((dest / "gpui-0.3.0").exists())

    def test_rejects_dot_dot_traversal(self) -> None:
        module = _load_prepare_module()
        archive = _build_tar_gz([
            ("gpui-0.3.0/../escape.txt", b"evil", tarfile.REGTYPE, None),
        ])
        with tempfile.TemporaryDirectory() as tmp:
            dest = Path(tmp) / "gpui"
            with self.assertRaises(ValueError):
                module._extract_crate_safely(archive, dest)
            self.assertFalse((Path(tmp) / "escape.txt").exists())

    def test_rejects_absolute_path(self) -> None:
        module = _load_prepare_module()
        archive = _build_tar_gz([
            ("/tmp/evil.txt", b"evil", tarfile.REGTYPE, None),
        ])
        with tempfile.TemporaryDirectory() as tmp:
            with self.assertRaises(ValueError):
                module._extract_crate_safely(archive, Path(tmp) / "gpui")

    def test_rejects_windows_drive_prefix(self) -> None:
        module = _load_prepare_module()
        archive = _build_tar_gz([
            ("C:/evil.txt", b"evil", tarfile.REGTYPE, None),
        ])
        with tempfile.TemporaryDirectory() as tmp:
            with self.assertRaises(ValueError):
                module._extract_crate_safely(archive, Path(tmp) / "gpui")

    def test_rejects_symlink_member(self) -> None:
        module = _load_prepare_module()
        archive = _build_tar_gz([
            ("gpui-0.3.0/link", None, tarfile.SYMTYPE, "/etc/passwd"),
        ])
        with tempfile.TemporaryDirectory() as tmp:
            with self.assertRaises(ValueError):
                module._extract_crate_safely(archive, Path(tmp) / "gpui")

    def test_rejects_hardlink_member(self) -> None:
        module = _load_prepare_module()
        archive = _build_tar_gz([
            ("gpui-0.3.0/hardlink", None, tarfile.LNKTYPE, "gpui-0.3.0/Cargo.toml"),
        ])
        with tempfile.TemporaryDirectory() as tmp:
            with self.assertRaises(ValueError):
                module._extract_crate_safely(archive, Path(tmp) / "gpui")

    def test_rejects_fifo_member(self) -> None:
        module = _load_prepare_module()
        archive = _build_tar_gz([
            ("gpui-0.3.0/pipe", None, tarfile.FIFOTYPE, None),
        ])
        with tempfile.TemporaryDirectory() as tmp:
            with self.assertRaises(ValueError):
                module._extract_crate_safely(archive, Path(tmp) / "gpui")


if __name__ == "__main__":
    unittest.main()
