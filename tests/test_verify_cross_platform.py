#!/usr/bin/env python3
"""Unit tests for scripts/verify-cross-platform.py."""

from __future__ import annotations

import importlib.util
import json
import os
from pathlib import Path
import tempfile
import unittest
from unittest import mock

ROOT = Path(__file__).resolve().parents[1]
SCRIPT = ROOT / "scripts" / "verify-cross-platform.py"


def _load_module():
    spec = importlib.util.spec_from_file_location("verify_cross_platform", SCRIPT)
    assert spec is not None
    assert spec.loader is not None
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


class MakeEndpointTests(unittest.TestCase):
    def test_unix_endpoint_format_and_length(self) -> None:
        mod = _load_module()
        with mock.patch.object(tempfile, "gettempdir", return_value="/custom-tmp"):
            for plat in ("darwin", "linux"):
                endpoint = mod.make_endpoint(plat, 4242, "abcd1234")
                self.assertEqual(endpoint, str(Path("/custom-tmp") / "gp-abcd1234.sock"))
                self.assertLess(len(endpoint.encode("utf-8")), 100)

    def test_unix_endpoint_uses_explicit_socket_dir(self) -> None:
        mod = _load_module()
        with tempfile.TemporaryDirectory(prefix="gpv-") as sock_dir:
            endpoint = mod.make_endpoint("darwin", 4242, "abcd1234", socket_dir=sock_dir)
            self.assertEqual(endpoint, str(Path(sock_dir) / "gp-abcd1234.sock"))
            self.assertLess(len(endpoint.encode("utf-8")), 100)

    def test_unix_endpoint_rejects_overlong_token(self) -> None:
        mod = _load_module()
        with self.assertRaises(ValueError):
            mod.make_endpoint("linux", 12345, "x" * 100)

    def test_unix_endpoint_rejects_leading_dash_and_separators(self) -> None:
        mod = _load_module()
        with self.assertRaises(ValueError):
            mod.make_endpoint("linux", 1, "abcd", socket_dir="-bad")
        with self.assertRaises(ValueError):
            mod.make_endpoint("linux", 1, "a/b")
        with self.assertRaises(ValueError):
            mod.make_endpoint("linux", 1, "..")

    def test_windows_named_pipe_endpoint(self) -> None:
        mod = _load_module()
        endpoint = mod.make_endpoint("win32", 4242, "abcd1234")
        self.assertTrue(endpoint.startswith(r"\\.\pipe" + "\\"))
        self.assertEqual(endpoint, r"\\.\pipe\gpui-pilot-verify-4242-abcd1234")

    def test_empty_token_rejected(self) -> None:
        mod = _load_module()
        with self.assertRaises(ValueError):
            mod.make_endpoint("darwin", 1, "   ")


class ValidateOutDirTests(unittest.TestCase):
    def test_accepts_repo_and_temp_paths(self) -> None:
        mod = _load_module()
        repo_out = ROOT / "target" / "pilot-runs" / "unit-check"
        self.assertEqual(mod._validate_out_dir(repo_out, ROOT), Path(os.path.realpath(repo_out)))
        with tempfile.TemporaryDirectory() as tmp:
            tmp_out = Path(tmp) / "out"
            self.assertEqual(mod._validate_out_dir(tmp_out, ROOT), Path(os.path.realpath(tmp_out)))

    def test_rejects_traversal_etc_symlink_and_leading_dash(self) -> None:
        mod = _load_module()
        with self.assertRaises(ValueError):
            mod._validate_out_dir("-flag-like", ROOT)
        with self.assertRaises(ValueError):
            mod._validate_out_dir("foo/../bar", ROOT)
        with self.assertRaises(ValueError):
            mod._validate_out_dir("bad\x00path", ROOT)
        if os.name == "posix":
            with self.assertRaises(ValueError):
                mod._validate_out_dir("/etc/gpui-pilot-out", ROOT)
        with tempfile.TemporaryDirectory() as tmp:
            target = Path(tmp) / "real"
            target.mkdir()
            link = Path(tmp) / "link"
            link.symlink_to(target)
            with self.assertRaises(ValueError):
                mod._validate_out_dir(link, ROOT)


class BinaryPathTests(unittest.TestCase):
    def test_unix_binary_names(self) -> None:
        mod = _load_module()
        repo = Path("/repo")
        for plat in ("darwin", "linux"):
            self.assertEqual(
                mod.binary_path(repo, "gpui-pilot", platform_name=plat),
                repo / "target" / "debug" / "gpui-pilot",
            )
            demo_dir = repo / "examples" / "demo-app"
            self.assertEqual(
                mod.binary_path(demo_dir, "gpui-pilot-demo", platform_name=plat),
                demo_dir / "target" / "debug" / "gpui-pilot-demo",
            )

    def test_windows_binary_names_use_exe_suffix(self) -> None:
        mod = _load_module()
        repo = Path("/repo")
        self.assertEqual(
            mod.binary_path(repo, "gpui-pilot", platform_name="win32"),
            repo / "target" / "debug" / "gpui-pilot.exe",
        )
        demo_dir = repo / "examples" / "demo-app"
        self.assertEqual(
            mod.binary_path(demo_dir, "gpui-pilot-demo", platform_name="win32"),
            demo_dir / "target" / "debug" / "gpui-pilot-demo.exe",
        )

    def test_respects_cargo_target_dir(self) -> None:
        mod = _load_module()
        repo = Path("/repo")
        custom_target = Path("/custom-target")
        self.assertEqual(
            mod.binary_path(
                repo,
                "gpui-pilot",
                platform_name="linux",
                cargo_target_dir=str(custom_target),
            ),
            custom_target / "debug" / "gpui-pilot",
        )
        self.assertEqual(
            mod.binary_path(
                repo,
                "gpui-pilot",
                platform_name="win32",
                cargo_target_dir="out-target",
            ),
            repo / "out-target" / "debug" / "gpui-pilot.exe",
        )


class ShouldCaptureTests(unittest.TestCase):
    def test_capture_policy_by_platform(self) -> None:
        mod = _load_module()
        self.assertTrue(mod.should_capture("darwin"))
        self.assertTrue(mod.should_capture("win32"))
        self.assertFalse(mod.should_capture("linux"))


class WriteReportsTests(unittest.TestCase):
    def test_pass_report_with_capture_skipped(self) -> None:
        mod = _load_module()
        env = {
            "os": "linux",
            "platform": "Linux-6.x-x86_64",
            "arch": "x86_64",
            "rustc": "rustc 1.85.0",
            "cargo": "cargo 1.85.0",
            "git_sha": "abc123",
            "python": "3.11.9",
            "mode": "all",
        }
        steps = [
            {
                "name": "core:cargo-check",
                "cmd": ["cargo", "check", "--tests", "--locked"],
                "status": "pass",
                "exit_code": 0,
                "duration_ms": 1200,
                "error": None,
            },
            {
                "name": "demo:screenshot",
                "cmd": ["gpui-pilot", "screenshot"],
                "status": "skip",
                "exit_code": None,
                "duration_ms": 0,
                "error": "skipped on linux",
            },
        ]
        with tempfile.TemporaryDirectory() as tmp:
            out_dir = Path(tmp) / "verify-out"
            out_dir.mkdir()
            (out_dir / "timeline.jsonl").write_text('{"seq":1}\n', encoding="utf-8")
            summary_path, report_path = mod.write_reports(
                out_dir,
                status="pass",
                mode="all",
                environment=env,
                capture_skipped=True,
                steps=steps,
            )
            self.assertTrue(summary_path.is_file())
            self.assertTrue(report_path.is_file())

            summary = json.loads(summary_path.read_text(encoding="utf-8"))
            self.assertEqual(summary["status"], "pass")
            self.assertEqual(summary["mode"], "all")
            self.assertEqual(summary["environment"], env)
            self.assertTrue(summary["capture_skipped"])
            self.assertEqual(summary["steps"], steps)
            self.assertIn("summary.json", summary["artifacts"])
            self.assertIn("report.md", summary["artifacts"])
            self.assertIn("timeline.jsonl", summary["artifacts"])

            report = report_path.read_text(encoding="utf-8")
            self.assertIn("**Status:** pass", report)
            self.assertIn("**Capture skipped:** true", report)
            self.assertIn("core:cargo-check", report)
            self.assertIn("demo:screenshot", report)
            self.assertIn("[timeline.jsonl](timeline.jsonl)", report)

    def test_failure_report_records_error_details(self) -> None:
        mod = _load_module()
        env = {
            "os": "macos",
            "platform": "macOS-15-arm64",
            "arch": "arm64",
            "rustc": "rustc 1.85.0",
            "cargo": "cargo 1.85.0",
            "git_sha": "def456",
            "python": "3.14.5",
            "mode": "demo",
        }
        steps = [
            {
                "name": "demo:snapshot",
                "cmd": ["gpui-pilot", "snapshot"],
                "status": "fail",
                "exit_code": 1,
                "duration_ms": 87,
                "error": "snapshot missing ids: inc-btn | dec-btn\nline2",
            }
        ]
        with tempfile.TemporaryDirectory() as tmp:
            out_dir = Path(tmp) / "verify-fail"
            summary_path, report_path = mod.write_reports(
                out_dir,
                status="fail",
                mode="demo",
                environment=env,
                capture_skipped=False,
                steps=steps,
            )
            summary = json.loads(summary_path.read_text(encoding="utf-8"))
            self.assertEqual(summary["status"], "fail")
            self.assertEqual(summary["mode"], "demo")
            self.assertFalse(summary["capture_skipped"])
            self.assertEqual(summary["steps"][0]["exit_code"], 1)
            self.assertEqual(summary["steps"][0]["status"], "fail")

            report = report_path.read_text(encoding="utf-8")
            self.assertIn("**Status:** fail", report)
            self.assertIn("**Capture skipped:** false", report)
            self.assertIn("demo:snapshot", report)
            self.assertIn(r"inc-btn \| dec-btn line2", report)


if __name__ == "__main__":
    unittest.main()
