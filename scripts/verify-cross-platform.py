#!/usr/bin/env python3
"""Unified cross-platform verification runner for gpui-pilot (macOS, Linux, Windows)."""

from __future__ import annotations

import argparse
from datetime import datetime, timezone
import os
from pathlib import Path
import platform
import secrets
import shutil
import subprocess
import sys
import tempfile
import time
from typing import Any
import json

if sys.version_info < (3, 11):
    sys.exit(
        f"verify-cross-platform.py needs Python 3.11+ (running {sys.version.split()[0]})."
    )

ROOT = Path(__file__).resolve().parents[1]
PNG_SIGNATURE = b"\x89PNG\r\n\x1a\n"
MAX_UNIX_SOCKET_BYTES = 100
REQUIRED_SNAPSHOT_IDS = (
    "inc-btn",
    "dec-btn",
    "new-task-input",
    "open-inspector-btn",
)
DOCTOR_TIMEOUT_SECS = 20.0
FOLLOW_TIMEOUT_SECS = 10.0
TERMINATE_TIMEOUT_SECS = 5.0


def normalize_os_name(platform_name: str | None = None) -> str:
    """Return a short OS label suitable for metadata and output directory names."""
    plat = sys.platform if platform_name is None else platform_name
    if plat == "darwin":
        return "macos"
    if plat == "win32":
        return "windows"
    if plat.startswith("linux"):
        return "linux"
    return plat


def _validate_out_dir(raw: str | os.PathLike[str], repo_root: Path = ROOT) -> Path:
    """Reject null bytes, traversal, symlinks, leading '-', and paths outside allowed roots."""
    raw_str = os.fspath(raw)
    if not raw_str:
        raise ValueError("Invalid --out path: must be non-empty")
    if "\x00" in raw_str:
        raise ValueError("Invalid --out path: null byte not allowed")
    if raw_str.startswith("-"):
        raise ValueError(f"Invalid --out path: leading '-' not allowed ({raw_str})")
    raw_path = Path(raw_str)
    if ".." in raw_path.parts:
        raise ValueError(f"Invalid --out path: '..' traversal component not allowed in {raw_str}")
    if raw_path.is_symlink():
        raise ValueError(f"Invalid --out path: symlinks are not allowed ({raw_str})")
    real_str = os.path.realpath(raw_path)
    if Path(real_str).is_symlink():
        raise ValueError(f"Invalid --out path: symlinks are not allowed ({real_str})")
    norm_real = os.path.normcase(real_str)
    allowed_bases = [
        os.path.normcase(os.path.realpath(repo_root)),
        os.path.normcase(os.path.realpath(os.getcwd())),
        os.path.normcase(os.path.realpath(tempfile.gettempdir())),
        os.path.normcase(os.path.realpath(Path.home())),
    ]
    if os.name == "posix":
        posix_tmp = os.path.join(os.sep, "tmp")
        if os.path.isdir(posix_tmp):
            allowed_bases.append(os.path.normcase(os.path.realpath(posix_tmp)))
    if not any(
        norm_real == base or norm_real.startswith(base if base.endswith(os.sep) else base + os.sep)
        for base in allowed_bases
    ):
        raise ValueError(f"Invalid --out path: outside allowed directories ({real_str})")
    if real_str.startswith("-"):
        raise ValueError(f"Invalid --out path: resolved path must not start with '-' ({real_str})")
    return Path(real_str)


def make_endpoint(
    platform_name: str,
    pid: int,
    token: str,
    socket_dir: str | os.PathLike[str] | None = None,
) -> str:
    """Return a platform-native IPC endpoint for verification runs."""
    clean_token = token.strip()
    if not clean_token:
        raise ValueError("endpoint token must be non-empty")
    if "\x00" in clean_token or "/" in clean_token or "\\" in clean_token or ".." in clean_token:
        raise ValueError(f"invalid endpoint token: {token!r}")
    if platform_name == "win32":
        return rf"\\.\pipe\gpui-pilot-verify-{pid}-{clean_token}"
    base_dir = Path(socket_dir) if socket_dir is not None else Path(tempfile.gettempdir())
    endpoint = str(base_dir / f"gp-{clean_token}.sock")
    if endpoint.startswith("-"):
        raise ValueError(f"Unix socket path must not start with '-': {endpoint}")
    byte_len = len(endpoint.encode("utf-8"))
    if byte_len >= MAX_UNIX_SOCKET_BYTES:
        raise ValueError(
            f"Unix socket path must be < {MAX_UNIX_SOCKET_BYTES} bytes, got {byte_len}: {endpoint}"
        )
    return endpoint


def binary_path(
    base_dir: Path,
    name: str,
    platform_name: str | None = None,
    cargo_target_dir: str | os.PathLike[str] | None = None,
) -> Path:
    """Resolve a Cargo debug binary path, respecting platform suffix and CARGO_TARGET_DIR."""
    plat = sys.platform if platform_name is None else platform_name
    filename = f"{name}.exe" if plat == "win32" else name
    if cargo_target_dir:
        target_dir = Path(cargo_target_dir)
        if not target_dir.is_absolute():
            target_dir = base_dir / target_dir
    else:
        target_dir = base_dir / "target"
    return target_dir / "debug" / filename


def should_capture(platform_name: str) -> bool:
    """Return whether screenshot capture is expected on the given platform.

    GPUI 0.3.0 Linux reports capabilities.capture == false, so capture is
    skipped there and only required on macOS (darwin) and Windows (win32).
    """
    return platform_name in ("darwin", "win32")


def _probe_command(cmd: list[str], cwd: Path) -> str:
    try:
        res = subprocess.run(
            cmd,
            cwd=cwd,
            text=True,
            capture_output=True,
            check=False,
            timeout=10,
        )
    except (OSError, subprocess.TimeoutExpired):
        return "unknown"
    if res.returncode != 0:
        return "unknown"
    first_line = res.stdout.strip().splitlines()
    return first_line[0].strip() if first_line else "unknown"


def collect_environment(mode: str, repo_root: Path = ROOT) -> dict[str, str]:
    """Collect runtime and toolchain metadata for summary.json and report.md."""
    return {
        "os": normalize_os_name(sys.platform),
        "platform": platform.platform(),
        "arch": platform.machine() or "unknown",
        "rustc": _probe_command(["rustc", "--version"], repo_root),
        "cargo": _probe_command(["cargo", "--version"], repo_root),
        "git_sha": _probe_command(["git", "rev-parse", "HEAD"], repo_root),
        "python": sys.version.split()[0],
        "mode": mode,
    }


def _make_step(
    name: str,
    cmd: list[str],
    status: str,
    exit_code: int | None,
    duration_ms: int,
    error: str | None = None,
) -> dict[str, Any]:
    return {
        "name": name,
        "cmd": cmd,
        "status": status,
        "exit_code": exit_code,
        "duration_ms": duration_ms,
        "error": error,
    }


def _run_step(
    name: str,
    cmd: list[str],
    *,
    cwd: Path = ROOT,
    timeout: float | None = None,
) -> tuple[dict[str, Any], subprocess.CompletedProcess[str] | None]:
    """Run a subprocess step and record structured status, exit code, and timing."""
    start = time.monotonic()
    try:
        proc = subprocess.run(
            cmd,
            cwd=cwd,
            text=True,
            capture_output=True,
            check=False,
            timeout=timeout,
        )
    except (OSError, subprocess.TimeoutExpired) as exc:
        elapsed_ms = int((time.monotonic() - start) * 1000)
        return _make_step(name, cmd, "fail", None, elapsed_ms, str(exc)), None

    elapsed_ms = int((time.monotonic() - start) * 1000)
    if proc.returncode != 0:
        err_text = (proc.stderr or proc.stdout).strip()
        if len(err_text) > 2000:
            err_text = err_text[-2000:]
        return (
            _make_step(
                name,
                cmd,
                "fail",
                proc.returncode,
                elapsed_ms,
                err_text or f"command exited with status {proc.returncode}",
            ),
            proc,
        )
    return _make_step(name, cmd, "pass", proc.returncode, elapsed_ms, None), proc


def _terminate_process(proc: subprocess.Popen[Any] | None) -> None:
    if proc is None or proc.poll() is not None:
        return
    try:
        proc.terminate()
    except OSError:
        return
    try:
        proc.wait(timeout=TERMINATE_TIMEOUT_SECS)
    except subprocess.TimeoutExpired:
        try:
            proc.kill()
        except OSError:
            return
        try:
            proc.wait(timeout=TERMINATE_TIMEOUT_SECS)
        except subprocess.TimeoutExpired:
            pass


def _remove_unix_socket(endpoint: str, platform_name: str) -> None:
    if platform_name == "win32":
        return
    sock_path = Path(endpoint)
    try:
        if sock_path.exists() or sock_path.is_symlink():
            sock_path.unlink()
    except OSError:
        pass


def _pilot_cmd(pilot_bin: Path, endpoint: str, out_dir: Path, *args: str) -> list[str]:
    if endpoint.startswith("-"):
        raise ValueError(f"endpoint must not start with '-': {endpoint}")
    out_str = str(out_dir)
    if out_str.startswith("-"):
        raise ValueError(f"--out must not start with '-': {out_str}")
    return [
        str(pilot_bin),
        "--socket",
        endpoint,
        "--method",
        "pilot",
        "--out",
        out_str,
        *args,
    ]


def _wait_for_doctor(
    pilot_bin: Path,
    endpoint: str,
    out_dir: Path,
    demo_proc: subprocess.Popen[Any],
    timeout_secs: float = DOCTOR_TIMEOUT_SECS,
) -> dict[str, Any]:
    cmd = _pilot_cmd(pilot_bin, endpoint, out_dir, "doctor")
    start = time.monotonic()
    deadline = start + timeout_secs
    last_error = "demo-app did not become ready in time"
    while time.monotonic() < deadline:
        exit_code = demo_proc.poll()
        if exit_code is not None:
            elapsed_ms = int((time.monotonic() - start) * 1000)
            return _make_step(
                "demo:wait-ready",
                cmd,
                "fail",
                exit_code,
                elapsed_ms,
                f"demo-app exited early with code {exit_code}",
            )
        try:
            proc = subprocess.run(
                cmd,
                cwd=ROOT,
                text=True,
                capture_output=True,
                check=False,
                timeout=5,
            )
        except (OSError, subprocess.TimeoutExpired) as exc:
            last_error = str(exc)
            time.sleep(0.2)
            continue
        if proc.returncode == 0:
            elapsed_ms = int((time.monotonic() - start) * 1000)
            return _make_step("demo:wait-ready", cmd, "pass", 0, elapsed_ms, None)
        last_error = (proc.stderr or proc.stdout).strip() or f"exit {proc.returncode}"
        time.sleep(0.2)
    elapsed_ms = int((time.monotonic() - start) * 1000)
    return _make_step("demo:wait-ready", cmd, "fail", None, elapsed_ms, last_error)


def _wait_for_timeline(
    timeline_path: Path,
    follow_proc: subprocess.Popen[Any],
    cmd: list[str],
    timeout_secs: float = FOLLOW_TIMEOUT_SECS,
) -> dict[str, Any]:
    start = time.monotonic()
    deadline = start + timeout_secs
    while time.monotonic() < deadline:
        if timeline_path.is_file() and timeline_path.stat().st_size > 0:
            elapsed_ms = int((time.monotonic() - start) * 1000)
            return _make_step("demo:follow-start", cmd, "pass", 0, elapsed_ms, None)
        exit_code = follow_proc.poll()
        if exit_code is not None:
            elapsed_ms = int((time.monotonic() - start) * 1000)
            return _make_step(
                "demo:follow-start",
                cmd,
                "fail",
                exit_code,
                elapsed_ms,
                f"follow process exited early with code {exit_code}",
            )
        time.sleep(0.1)
    elapsed_ms = int((time.monotonic() - start) * 1000)
    return _make_step(
        "demo:follow-start",
        cmd,
        "fail",
        None,
        elapsed_ms,
        f"timed out waiting for non-empty {timeline_path.name}",
    )


def _verify_png_in_dir(out_dir: Path) -> str | None:
    pngs = sorted(out_dir.glob("*.png"))
    if not pngs:
        return f"no .png screenshot found in {out_dir}"
    for path in pngs:
        try:
            data = path.read_bytes()
        except OSError as exc:
            return f"failed to read screenshot {path.name}: {exc}"
        if data.startswith(PNG_SIGNATURE) and len(data) > len(PNG_SIGNATURE):
            return None
    return f"no valid non-empty PNG file found in {out_dir}"


def run_core_mode(steps: list[dict[str, Any]], repo_root: Path = ROOT) -> bool:
    """Run core verification checks (cargo check, cargo test, Python unit tests)."""
    commands = [
        ("core:cargo-check", ["cargo", "check", "--tests", "--locked"]),
        ("core:cargo-test", ["cargo", "test", "--locked"]),
        (
            "core:python-tests",
            [
                sys.executable,
                "-m",
                "unittest",
                "tests/test_prepare_gpui.py",
                "tests/test_verify_cross_platform.py",
            ],
        ),
    ]
    all_ok = True
    for name, cmd in commands:
        step, _ = _run_step(name, cmd, cwd=repo_root)
        steps.append(step)
        if step["status"] != "pass":
            all_ok = False
    return all_ok


def run_demo_mode(
    out_dir: Path,
    steps: list[dict[str, Any]],
    *,
    keep_demo_log: bool = False,
    repo_root: Path = ROOT,
    platform_name: str | None = None,
) -> tuple[bool, bool]:
    """Run demo-app verification flow. Returns (passed, capture_skipped)."""
    plat = sys.platform if platform_name is None else platform_name
    out_dir = _validate_out_dir(out_dir, repo_root)
    out_dir.mkdir(parents=True, exist_ok=True)
    capture_skipped = False
    demo_ok = True

    prepare_step, prepare_proc = _run_step(
        "demo:prepare-gpui",
        [sys.executable, str(repo_root / "scripts" / "prepare-gpui.py")],
        cwd=repo_root,
    )
    steps.append(prepare_step)
    if prepare_step["status"] != "pass" or prepare_proc is None:
        return False, capture_skipped

    lines = [line.strip() for line in prepare_proc.stdout.splitlines() if line.strip()]
    if not lines:
        steps.append(
            _make_step(
                "demo:pilot-config",
                [],
                "fail",
                None,
                0,
                "prepare-gpui.py did not print a pilot.toml config path",
            )
        )
        return False, capture_skipped
    pilot_config = lines[-1]
    if not Path(pilot_config).is_file():
        steps.append(
            _make_step(
                "demo:pilot-config",
                [],
                "fail",
                None,
                0,
                f"pilot config file not found: {pilot_config}",
            )
        )
        return False, capture_skipped

    build_pilot_step, _ = _run_step(
        "demo:build-pilot",
        ["cargo", "build", "--locked", "--bin", "gpui-pilot"],
        cwd=repo_root,
    )
    steps.append(build_pilot_step)
    if build_pilot_step["status"] != "pass":
        return False, capture_skipped

    demo_dir = repo_root / "examples" / "demo-app"
    build_demo_step, _ = _run_step(
        "demo:build-app",
        [
            "cargo",
            "build",
            "--manifest-path",
            str(demo_dir / "Cargo.toml"),
            "--config",
            pilot_config,
        ],
        cwd=repo_root,
    )
    steps.append(build_demo_step)
    if build_demo_step["status"] != "pass":
        return False, capture_skipped

    cargo_target_dir = os.environ.get("CARGO_TARGET_DIR") or None
    pilot_bin = binary_path(repo_root, "gpui-pilot", plat, cargo_target_dir)
    demo_bin = binary_path(demo_dir, "gpui-pilot-demo", plat, cargo_target_dir)

    for label, path in (("demo:resolve-pilot-bin", pilot_bin), ("demo:resolve-demo-bin", demo_bin)):
        if not path.is_file():
            steps.append(
                _make_step(label, [str(path)], "fail", None, 0, f"binary not found: {path}")
            )
            return False, capture_skipped

    sock_dir: str | None = None
    if plat != "win32":
        sock_dir = tempfile.mkdtemp(prefix="gpv-")
    token = secrets.token_hex(4)
    try:
        endpoint = make_endpoint(plat, os.getpid(), token, socket_dir=sock_dir)
    except Exception:
        if sock_dir is not None:
            shutil.rmtree(sock_dir, ignore_errors=True)
        raise
    _remove_unix_socket(endpoint, plat)

    demo_log_path = out_dir / "demo.log"
    demo_proc: subprocess.Popen[Any] | None = None
    follow_proc: subprocess.Popen[Any] | None = None
    follow_started = False

    try:
        with demo_log_path.open("w", encoding="utf-8") as log_handle:
            demo_cmd = [str(demo_bin), "--background", "--socket", endpoint]
            try:
                demo_proc = subprocess.Popen(
                    demo_cmd,
                    cwd=repo_root,
                    stdout=log_handle,
                    stderr=subprocess.STDOUT,
                )
            except OSError as exc:
                demo_ok = False
                steps.append(_make_step("demo:launch-app", demo_cmd, "fail", None, 0, str(exc)))
                return False, capture_skipped

        ready_step = _wait_for_doctor(pilot_bin, endpoint, out_dir, demo_proc)
        steps.append(ready_step)
        if ready_step["status"] != "pass":
            demo_ok = False
            return False, capture_skipped

        follow_cmd = _pilot_cmd(pilot_bin, endpoint, out_dir, "--follow")
        try:
            follow_proc = subprocess.Popen(
                follow_cmd,
                cwd=repo_root,
                stdout=subprocess.DEVNULL,
                stderr=subprocess.DEVNULL,
            )
            follow_started = True
        except OSError as exc:
            demo_ok = False
            steps.append(_make_step("demo:follow-start", follow_cmd, "fail", None, 0, str(exc)))
            return False, capture_skipped

        follow_step = _wait_for_timeline(out_dir / "timeline.jsonl", follow_proc, follow_cmd)
        steps.append(follow_step)
        if follow_step["status"] != "pass":
            demo_ok = False
        else:
            # 1. doctor
            step, _ = _run_step(
                "demo:doctor",
                _pilot_cmd(pilot_bin, endpoint, out_dir, "doctor"),
                cwd=repo_root,
            )
            steps.append(step)
            demo_ok = demo_ok and step["status"] == "pass"

            # 2. snapshot (verify core element IDs appear)
            snap_step, snap_proc = _run_step(
                "demo:snapshot",
                _pilot_cmd(pilot_bin, endpoint, out_dir, "snapshot"),
                cwd=repo_root,
            )
            if snap_step["status"] == "pass" and snap_proc is not None:
                missing = [
                    el_id for el_id in REQUIRED_SNAPSHOT_IDS if f"#{el_id}" not in snap_proc.stdout
                ]
                if missing:
                    snap_step["status"] = "fail"
                    snap_step["error"] = f"snapshot missing ids: {', '.join(missing)}"
            steps.append(snap_step)
            demo_ok = demo_ok and snap_step["status"] == "pass"

            # 3. click --id inc-btn + wait-for --id count-label --name "Count: 1"
            for name, args in (
                ("demo:click-inc", ("click", "--id", "inc-btn")),
                (
                    "demo:wait-count-1",
                    ("wait-for", "--id", "count-label", "--name", "Count: 1"),
                ),
            ):
                step, _ = _run_step(
                    name,
                    _pilot_cmd(pilot_bin, endpoint, out_dir, *args),
                    cwd=repo_root,
                )
                steps.append(step)
                demo_ok = demo_ok and step["status"] == "pass"

            # 4. click --id new-task-input + type "Ship cross-platform" + press enter
            for name, args in (
                ("demo:click-input", ("click", "--id", "new-task-input")),
                ("demo:type-task", ("type", "Ship cross-platform")),
                ("demo:press-enter", ("press", "enter")),
            ):
                step, _ = _run_step(
                    name,
                    _pilot_cmd(pilot_bin, endpoint, out_dir, *args),
                    cwd=repo_root,
                )
                steps.append(step)
                demo_ok = demo_ok and step["status"] == "pass"

            # 5. screenshot (platform policy)
            if should_capture(plat):
                shot_step, _ = _run_step(
                    "demo:screenshot",
                    _pilot_cmd(pilot_bin, endpoint, out_dir, "screenshot"),
                    cwd=repo_root,
                )
                if shot_step["status"] == "pass":
                    png_err = _verify_png_in_dir(out_dir)
                    if png_err is not None:
                        shot_step["status"] = "fail"
                        shot_step["error"] = png_err
                steps.append(shot_step)
                demo_ok = demo_ok and shot_step["status"] == "pass"
            else:
                capture_skipped = True
                steps.append(
                    _make_step(
                        "demo:screenshot",
                        _pilot_cmd(pilot_bin, endpoint, out_dir, "screenshot"),
                        "skip",
                        None,
                        0,
                        f"skipped on {plat}: capabilities.capture is false in GPUI 0.3.0 Linux",
                    )
                )
    finally:
        _terminate_process(follow_proc)
        _terminate_process(demo_proc)
        _remove_unix_socket(endpoint, plat)
        if sock_dir is not None:
            shutil.rmtree(sock_dir, ignore_errors=True)

        if follow_started:
            for artifact_name in ("timeline.jsonl", "timeline.html"):
                artifact_path = out_dir / artifact_name
                if artifact_path.is_file() and artifact_path.stat().st_size > 0:
                    steps.append(
                        _make_step(
                            f"demo:verify-{artifact_name}",
                            [str(artifact_path)],
                            "pass",
                            0,
                            0,
                            None,
                        )
                    )
                else:
                    demo_ok = False
                    steps.append(
                        _make_step(
                            f"demo:verify-{artifact_name}",
                            [str(artifact_path)],
                            "fail",
                            None,
                            0,
                            f"missing or empty artifact: {artifact_name}",
                        )
                    )

        if demo_ok and not keep_demo_log:
            try:
                if demo_log_path.is_file():
                    demo_log_path.unlink()
            except OSError:
                pass

    return demo_ok, capture_skipped


def _escape_md_cell(value: Any) -> str:
    text = "-" if value is None else str(value)
    return text.replace("|", "\\|").replace("\r", " ").replace("\n", " ")


def write_reports(
    out_dir: Path,
    *,
    status: str,
    mode: str,
    environment: dict[str, str],
    capture_skipped: bool,
    steps: list[dict[str, Any]],
    artifacts: list[str] | None = None,
    repo_root: Path = ROOT,
) -> tuple[Path, Path]:
    """Write summary.json and report.md into out_dir."""
    out_dir = _validate_out_dir(out_dir, repo_root)
    out_dir.mkdir(parents=True, exist_ok=True)
    if artifacts is None:
        discovered = {p.name for p in out_dir.iterdir() if p.is_file()}
        discovered.update(("summary.json", "report.md"))
        artifact_list = sorted(discovered)
    else:
        artifact_list = list(artifacts)

    summary = {
        "status": status,
        "mode": mode,
        "environment": environment,
        "capture_skipped": capture_skipped,
        "steps": steps,
        "artifacts": artifact_list,
    }
    summary_path = out_dir / "summary.json"
    summary_path.write_text(json.dumps(summary, indent=2) + "\n", encoding="utf-8")

    lines = [
        "# Cross-platform verification report",
        "",
        f"- **Status:** {status}",
        f"- **Mode:** {mode}",
        f"- **Capture skipped:** {'true' if capture_skipped else 'false'}",
        "",
        "## Environment",
        "",
        "| Key | Value |",
        "|---|---|",
    ]
    for key, val in environment.items():
        lines.append(f"| {_escape_md_cell(key)} | {_escape_md_cell(val)} |")

    lines.extend(
        [
            "",
            "## Steps",
            "",
            "| Step | Status | Exit | Duration (ms) | Error |",
            "|---|---|---:|---:|---|",
        ]
    )
    for step in steps:
        lines.append(
            "| {name} | {status} | {exit_code} | {duration_ms} | {error} |".format(
                name=_escape_md_cell(step.get("name")),
                status=_escape_md_cell(step.get("status")),
                exit_code=_escape_md_cell(step.get("exit_code")),
                duration_ms=_escape_md_cell(step.get("duration_ms")),
                error=_escape_md_cell(step.get("error")),
            )
        )

    lines.extend(["", "## Artifacts", ""])
    for artifact in artifact_list:
        lines.append(f"- [{artifact}]({artifact})")
    lines.append("")

    report_path = out_dir / "report.md"
    report_path.write_text("\n".join(lines), encoding="utf-8")
    return summary_path, report_path


def _default_out_dir(repo_root: Path = ROOT) -> Path:
    stamp = datetime.now(timezone.utc).strftime("%Y%m%dT%H%M%SZ")
    return repo_root / "target" / "pilot-runs" / f"verify-{normalize_os_name()}-{stamp}"


def parse_args(argv: list[str] | None = None) -> argparse.Namespace:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--mode",
        choices=("core", "demo", "all"),
        default="core",
        help="verification mode to run (default: core)",
    )
    parser.add_argument(
        "--out",
        type=Path,
        default=None,
        help="output directory (default: target/pilot-runs/verify-<os>-<timestamp>)",
    )
    parser.add_argument(
        "--keep-demo-log",
        action="store_true",
        help="always keep demo.log in --out even when verification passes",
    )
    return parser.parse_args(argv)


def main(argv: list[str] | None = None) -> int:
    args = parse_args(argv)
    raw_out = args.out if args.out is not None else _default_out_dir(ROOT)
    try:
        out_dir = _validate_out_dir(raw_out, ROOT)
    except ValueError as exc:
        print(f"error: {exc}", file=sys.stderr)
        return 2
    out_dir.mkdir(parents=True, exist_ok=True)

    environment = collect_environment(args.mode, ROOT)
    steps: list[dict[str, Any]] = []
    capture_skipped = False
    all_ok = True

    if args.mode in ("core", "all"):
        core_ok = run_core_mode(steps, ROOT)
        all_ok = all_ok and core_ok

    if args.mode in ("demo", "all"):
        demo_ok, capture_skipped = run_demo_mode(
            out_dir,
            steps,
            keep_demo_log=args.keep_demo_log,
            repo_root=ROOT,
        )
        all_ok = all_ok and demo_ok

    status = "pass" if all_ok else "fail"
    summary_path, report_path = write_reports(
        out_dir,
        status=status,
        mode=args.mode,
        environment=environment,
        capture_skipped=capture_skipped,
        steps=steps,
    )
    print(f"status: {status}")
    print(f"summary: {summary_path}")
    print(f"report: {report_path}")
    return 0 if all_ok else 1


if __name__ == "__main__":
    raise SystemExit(main())
