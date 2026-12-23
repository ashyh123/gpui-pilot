#!/usr/bin/env python3
"""Prepare an isolated GPUI 0.3.0 or gpui-fast 0.1.23 source tree. Print a Cargo --config path."""
import argparse
from dataclasses import dataclass
import hashlib
import io
import json
import os
from pathlib import Path, PurePosixPath, PureWindowsPath
import re
import shutil
import subprocess
import sys
import tarfile

if sys.version_info < (3, 11):
    sys.exit(
        f"prepare-gpui.py needs Python 3.11+ (running {sys.version.split()[0]}). "
        "Install python@3.12 or set PYTHON=/path/to/python3.12."
    )

import tempfile
import tomllib

ROOT = Path(__file__).resolve().parents[1]
CARGO_TOML = "Cargo.toml"


@dataclass(frozen=True)
class TargetSpec:
    name: str
    crate: str
    version: str
    sha256: str
    patch: Path
    compatible_versions: frozenset[str]
    verify_cmd: str
    tree_re: re.Pattern[str]


def _make_target_spec(
    name: str,
    version: str,
    sha256: str,
    compatible_versions: frozenset[str],
) -> TargetSpec:
    return TargetSpec(
        name=name,
        crate=name,
        version=version,
        sha256=sha256,
        patch=ROOT / "patches" / f"{name}-{version}.patch",
        compatible_versions=compatible_versions,
        verify_cmd=f'cargo tree --config "$PILOT_CONFIG" --features pilot -i {name}',
        tree_re=re.compile(rf"^{re.escape(name)}\s+(v[^\s]+)(?:\s+\((?!\*\))([^)]+)\))?"),
    )


_GPUI_SPEC = _make_target_spec(
    "gpui",
    "0.3.0",
    # crates.io registry checksum for gpui 0.3.0, also recorded in Cargo.lock.
    "92c8921628e3982138048a3f759d156040a440ca299c99977a8472e4c311035c",
    frozenset({"0.3.0", "^0.3.0", "=0.3.0", "^0.3", "0.3", "~0.3.0", "~0.3"}),
)
_GPUI_FAST_SPEC = _make_target_spec(
    "gpui-fast",
    "0.1.23",
    # crates.io registry checksum for gpui-fast 0.1.23, also recorded in Cargo.lock.
    "40c4466236cb0d02818afc625222bf6189ae9b4e8013c57c6df3cadaab304d39",
    frozenset({"0.1.23", "^0.1.23", "=0.1.23", "^0.1", "0.1", "~0.1.23", "~0.1"}),
)
TARGETS: dict[str, TargetSpec] = {
    "gpui": _GPUI_SPEC,
    "gpui-fast": _GPUI_FAST_SPEC,
}
DEFAULT_TARGET = "gpui"

# Backward-compatible module constants for the default gpui target.
VERSION = TARGETS[DEFAULT_TARGET].version
SHA256 = TARGETS[DEFAULT_TARGET].sha256
PATCH = TARGETS[DEFAULT_TARGET].patch
VERIFY_CMD = TARGETS[DEFAULT_TARGET].verify_cmd
COMPATIBLE_VERSIONS = set(TARGETS[DEFAULT_TARGET].compatible_versions)
_CARGO_TREE_GPUI_RE = TARGETS[DEFAULT_TARGET].tree_re


def _resolve_target(target: str | TargetSpec = DEFAULT_TARGET) -> TargetSpec:
    name = target.name if isinstance(target, TargetSpec) else target
    if name == "gpui":
        return _GPUI_SPEC
    if name == "gpui-fast":
        return _GPUI_FAST_SPEC
    choices = ", ".join(TARGETS)
    raise SystemExit(f"Invalid --target {name!r}: expected one of {choices}")


def _validate_path_value(raw: str | os.PathLike[str], label: str) -> Path:
    """Reject null bytes, '..' traversal components, symlinks, and paths outside allowed roots."""
    raw_str = os.fspath(raw)
    if "\x00" in raw_str:
        raise ValueError(f"Invalid {label} path: null byte not allowed")
    raw_path = Path(raw_str)
    if ".." in raw_path.parts:
        raise ValueError(f"Invalid {label} path: '..' traversal component not allowed in {raw_str}")
    if raw_path.is_symlink():
        raise ValueError(f"Invalid {label} path: symlinks are not allowed ({raw_str})")
    real_str = os.path.realpath(raw_path)
    if Path(real_str).is_symlink():
        raise ValueError(f"Invalid {label} path: symlinks are not allowed ({real_str})")
    norm_real = os.path.normcase(real_str)
    allowed_bases = [
        os.path.normcase(os.path.realpath(os.getcwd())),
        os.path.normcase(os.path.realpath(ROOT)),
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
        raise ValueError(f"Invalid {label} path: outside allowed directories ({real_str})")
    return Path(real_str)


def _validate_cli_path(raw: str | os.PathLike[str], label: str) -> Path:
    try:
        return _validate_path_value(raw, label)
    except ValueError as exc:
        raise SystemExit(str(exc)) from exc


def _validate_archive_path(raw: str | os.PathLike[str], spec: TargetSpec | None = None) -> Path:
    """Validate --archive as a non-symlink regular .crate file."""
    spec = spec or TARGETS[DEFAULT_TARGET]
    real_path = _validate_cli_path(raw, "--archive")
    if not real_path.is_file():
        raise SystemExit(f"Invalid --archive path: not a regular file ({real_path})")
    expected_name = f"{spec.crate}-{spec.version}.crate"
    if real_path.name != expected_name and not real_path.name.endswith(".crate"):
        raise SystemExit(
            f"Invalid --archive filename: expected {expected_name} or *.crate, got {real_path.name}"
        )
    return real_path


def _validate_cache_path(raw: str | os.PathLike[str]) -> Path:
    """Validate --cache as a non-symlink directory path."""
    real_path = _validate_cli_path(raw, "--cache")
    if real_path.exists() and not real_path.is_dir():
        raise SystemExit(f"Invalid --cache path: exists and is not a directory ({real_path})")
    return real_path


def _sha256_file(path: Path) -> str:
    """Compute SHA-256 of a regular file without following symlinks."""
    flags = os.O_RDONLY | getattr(os, "O_NOFOLLOW", 0)
    fd = os.open(str(path), flags)
    digest = hashlib.sha256()
    with os.fdopen(fd, "rb") as handle:
        for chunk in iter(lambda: handle.read(65536), b""):
            digest.update(chunk)
    return digest.hexdigest()


def _read_verified_archive(path: Path, expected_sha256: str, label: str = "GPUI") -> bytes:
    """Read an archive once without following symlinks and verify its SHA-256 checksum."""
    flags = os.O_RDONLY | getattr(os, "O_NOFOLLOW", 0)
    fd = os.open(str(path), flags)
    data = bytearray()
    with os.fdopen(fd, "rb") as handle:
        for chunk in iter(lambda: handle.read(65536), b""):
            data.extend(chunk)
    if hashlib.sha256(data).hexdigest() != expected_sha256:
        raise SystemExit(f"{label} checksum mismatch in {path}")
    return bytes(data)


def _extract_crate_safely(archive_bytes: bytes, dest: Path) -> None:
    """Safely extract a gzipped crate tarball, stripping the first path component."""
    dest.mkdir(parents=True, exist_ok=True)
    dest_real = os.path.realpath(dest)
    dest_norm = os.path.normcase(dest_real)
    dest_prefix = dest_norm if dest_norm.endswith(os.sep) else dest_norm + os.sep

    with tarfile.open(fileobj=io.BytesIO(archive_bytes), mode="r:gz") as tar:
        for member in tar.getmembers():
            if member.issym() or member.islnk() or member.isdev():
                raise ValueError(f"Unsafe tar member type not allowed: {member.name!r}")
            if not (member.isdir() or member.isfile()):
                raise ValueError(f"Unsupported tar member type: {member.name!r}")

            raw_name = member.name
            if "\x00" in raw_name:
                raise ValueError(f"Null byte not allowed in tar member name: {raw_name!r}")
            posix_path = PurePosixPath(raw_name)
            if (
                posix_path.is_absolute()
                or raw_name.startswith(("/", "\\"))
                or bool(PureWindowsPath(raw_name).drive)
                or "\\" in raw_name
            ):
                raise ValueError(f"Absolute or drive-prefixed tar member not allowed: {raw_name!r}")
            parts = posix_path.parts
            if ".." in parts:
                raise ValueError(f"Path traversal not allowed in tar member: {raw_name!r}")
            if len(parts) <= 1:
                continue

            target_real = os.path.realpath(dest.joinpath(*parts[1:]))
            target_norm = os.path.normcase(target_real)
            if not target_norm.startswith(dest_prefix):
                raise ValueError(f"Tar member escapes destination directory: {raw_name!r}")

            target = Path(target_real)
            if member.isdir():
                target.mkdir(parents=True, exist_ok=True)
            else:
                target.parent.mkdir(parents=True, exist_ok=True)
                extracted = tar.extractfile(member)
                if extracted is None:
                    raise ValueError(f"Failed to extract regular tar member: {raw_name!r}")
                with extracted, target.open("wb") as handle:
                    shutil.copyfileobj(extracted, handle)


def prepare(archive, cache, target: str = DEFAULT_TARGET):
    spec = _resolve_target(target)
    cache = _validate_cache_path(cache)
    cache.mkdir(parents=True, exist_ok=True)
    archive_bytes: bytes | None = None
    if archive is not None:
        verified_archive = _validate_archive_path(archive, spec)
        archive_bytes = _read_verified_archive(verified_archive, spec.sha256, spec.crate)
    digest = _sha256_file(spec.patch)[:16]
    dest = cache / f"{spec.crate}-{spec.version}-{digest}"
    config = dest / "pilot.toml"
    # Cargo interprets paths in a config file relative to its parent's parent.
    expected = (
        f'[patch.crates-io]\n{spec.crate} = {{ path = {json.dumps(dest.name + "/" + spec.crate)} }}\n'
    )
    if dest.exists():
        if (dest.is_symlink() or not config.is_file() or config.read_text(encoding="utf-8") != expected
                or not (dest / spec.crate / CARGO_TOML).is_file()):
            raise SystemExit(f"Unexpected cache contents at {dest}. Choose a fresh --cache.")
        return config

    with tempfile.TemporaryDirectory(dir=cache) as tmp:
        stage = Path(tmp)
        if archive_bytes is None:
            downloaded = stage / f"{spec.crate}.crate"
            subprocess.run(["curl", "--proto", "=https", "--fail", "--silent", "--show-error",
                            "--retry", "2", "--max-time", "90", "-o", str(downloaded),
                            f"https://static.crates.io/crates/{spec.crate}/{spec.crate}-{spec.version}.crate"],
                           check=True)
            archive_bytes = _read_verified_archive(downloaded, spec.sha256, spec.crate)
        tree = stage / "sdk" / spec.crate
        tree.mkdir(parents=True)
        _extract_crate_safely(archive_bytes, tree)
        # Run git outside the enclosing checkout so a patch cannot silently skip src/.
        env = {k: v for k, v in os.environ.items() if k not in ("GIT_DIR", "GIT_WORK_TREE")}
        env["GIT_CEILING_DIRECTORIES"] = str(tree.parent)
        subprocess.run(["git", "-c", "core.autocrlf=false", "apply", "--whitespace=error", str(spec.patch)],
                       cwd=tree, env=env, check=True)
        if "pub fn set_ui_review_listener" not in (tree / "src/window.rs").read_text(encoding="utf-8"):
            raise SystemExit("Pilot hooks were not applied")
        (tree.parent / config.name).write_text(expected, encoding="utf-8")
        tree.parent.rename(dest)
    return config


def _load_toml(path: Path) -> dict:
    with path.open("rb") as handle:
        return tomllib.load(handle)


def _find_enclosing_workspace(app_dir: Path, app_manifest: dict) -> tuple[Path | None, dict | None]:
    """Return (workspace_dir, workspace_manifest) if app_dir belongs to an enclosing workspace."""
    if "workspace" in app_manifest:
        return app_dir, app_manifest
    for parent in app_dir.parents:
        candidate = parent / CARGO_TOML
        if candidate.is_file():
            data = _load_toml(candidate)
            if "workspace" in data:
                return parent, data
    return None, None


def _extract_dep(manifest: dict, name: str):
    for section in ("dependencies", "dev-dependencies", "build-dependencies"):
        deps = manifest.get(section)
        if isinstance(deps, dict) and name in deps:
            return deps[name]
    targets = manifest.get("target")
    if isinstance(targets, dict):
        for target_cfg in targets.values():
            if isinstance(target_cfg, dict):
                deps = target_cfg.get("dependencies")
                if isinstance(deps, dict) and name in deps:
                    return deps[name]
    return None


def _fail_check(message: str, fix: str, spec: TargetSpec = TARGETS[DEFAULT_TARGET]) -> int:
    print(f"error: {message}", file=sys.stderr)
    print(f"fix: {fix}", file=sys.stderr)
    print(f"verify: {spec.verify_cmd}", file=sys.stderr)
    return 1


def _find_lock_gpui(
    app_path: Path,
    ws_dir: Path | None,
    spec: TargetSpec = TARGETS[DEFAULT_TARGET],
) -> tuple[Path, dict | None]:
    lock_path = app_path / "Cargo.lock"
    if not lock_path.is_file() and ws_dir is not None:
        ws_lock = ws_dir / "Cargo.lock"
        if ws_lock.is_file():
            lock_path = ws_lock

    if not lock_path.is_file():
        return lock_path, None

    lock_data = _load_toml(lock_path)
    for pkg in lock_data.get("package", []):
        if isinstance(pkg, dict) and pkg.get("name") == spec.crate:
            return lock_path, pkg
    return lock_path, None


def _resolve_dep_with_source(
    app_manifest: dict,
    manifest_path: Path,
    ws_dir: Path | None,
    ws_manifest: dict | None,
    name: str,
) -> tuple[object, Path]:
    dep = _extract_dep(app_manifest, name)
    if isinstance(dep, dict) and dep.get("workspace") is True:
        ws_deps = (ws_manifest or app_manifest).get("workspace", {}).get("dependencies", {})
        resolved = ws_deps.get(name) if isinstance(ws_deps, dict) else None
        source_manifest = (ws_dir / CARGO_TOML) if ws_dir is not None else manifest_path
        return resolved, source_manifest
    return dep, manifest_path


def _resolve_dep(app_manifest: dict, ws_manifest: dict | None, name: str):
    dep, _ = _resolve_dep_with_source(app_manifest, Path(CARGO_TOML), None, ws_manifest, name)
    return dep


def _resolve_target_dep(
    app_manifest: dict,
    manifest_path: Path,
    ws_dir: Path | None,
    ws_manifest: dict | None,
    spec: TargetSpec,
) -> tuple[object, Path]:
    dep, dep_manifest_path = _resolve_dep_with_source(
        app_manifest, manifest_path, ws_dir, ws_manifest, spec.crate
    )
    if dep is None and spec.name == "gpui-fast":
        aliased_dep, aliased_path = _resolve_dep_with_source(
            app_manifest, manifest_path, ws_dir, ws_manifest, "gpui"
        )
        if isinstance(aliased_dep, dict) and aliased_dep.get("package") == spec.crate:
            return aliased_dep, aliased_path
    return dep, dep_manifest_path


def _check_patch_conflict(
    manifest: dict,
    manifest_path: Path,
    spec: TargetSpec = TARGETS[DEFAULT_TARGET],
) -> int | None:
    patch = manifest.get("patch")
    if not isinstance(patch, dict):
        return None
    crates_io = patch.get("crates-io")
    if isinstance(crates_io, dict) and spec.crate in crates_io:
        return _fail_check(
            f"existing [patch.crates-io] {spec.crate} override in {manifest_path} conflicts with pilot.toml",
            f"Remove [patch.crates-io] {spec.crate} from {manifest_path}, "
            f"or apply {spec.patch} directly to the vendored {spec.crate} tree.",
            spec,
        )
    return None


def _gpui_kit_has_gpui_fast(app_manifest: dict, ws_manifest: dict | None) -> bool:
    dep = _resolve_dep(app_manifest, ws_manifest, "gpui-kit")
    if isinstance(dep, dict):
        features = dep.get("features")
        return isinstance(features, list) and "gpui-fast" in features
    return False


def _has_compatible_gpui_kit(
    app_manifest: dict,
    ws_manifest: dict | None,
    spec: TargetSpec = TARGETS[DEFAULT_TARGET],
) -> bool:
    dep = _resolve_dep(app_manifest, ws_manifest, "gpui-kit")
    if isinstance(dep, str):
        if spec.name == "gpui-fast":
            return False
        return dep.strip() in {"1.0.0", "=1.0.0"}
    if isinstance(dep, dict):
        if "git" in dep or "path" in dep:
            return False
        version_req = dep.get("version")
        if not (isinstance(version_req, str) and version_req.strip() in {"1.0.0", "=1.0.0"}):
            return False
        features = dep.get("features")
        has_gpui_fast = isinstance(features, list) and "gpui-fast" in features
        if spec.name == "gpui-fast":
            return has_gpui_fast
        if has_gpui_fast:
            return False
        return True
    return False


def _check_manifest_gpui(
    dep,
    manifest_path: Path,
    spec: TargetSpec = TARGETS[DEFAULT_TARGET],
) -> int | None:
    if isinstance(dep, dict):
        pkg_name = dep.get("package")
        if isinstance(pkg_name, str) and pkg_name != spec.crate:
            return _fail_check(
                f"{spec.crate} in {manifest_path} is renamed to package `{pkg_name}`; "
                f"[patch.crates-io] {spec.crate} does not patch `{pkg_name}`",
                f'Switch to crates.io `{spec.crate} = "{spec.version}"` (without `package = "{pkg_name}"`) '
                f"in {manifest_path}, or patch the `{pkg_name}` source directly with {spec.patch}.",
                spec,
            )
        if "git" in dep or "path" in dep:
            source_kind = "git" if "git" in dep else "path"
            source_val = dep[source_kind]
            return _fail_check(
                f"{spec.crate} in {manifest_path} is sourced from {source_kind} ({source_val}) instead of crates.io; "
                "pilot.toml's [patch.crates-io] will be unused and Pilot hooks will not be compiled",
                f'Switch {spec.crate} in {manifest_path} to crates.io (`{spec.crate} = "{spec.version}"`), '
                f"or patch your {source_kind} source directly with {spec.patch}.",
                spec,
            )
        version_req = dep.get("version")
    elif isinstance(dep, str):
        version_req = dep
    else:
        version_req = None

    if version_req is not None:
        normalized = version_req.strip()
        if normalized not in spec.compatible_versions:
            return _fail_check(
                f"{spec.crate} version mismatch in {manifest_path}: found `{normalized}`, "
                f"but pilot.toml only patches crates.io {spec.crate} {spec.version}",
                f'Update {spec.crate} in {manifest_path} to `{spec.crate} = "={spec.version}"` '
                f'(or `"{spec.version}"`) and run `cargo update -p {spec.crate}`.',
                spec,
            )
    return None


def _check_lock_gpui(
    lock_gpui: dict | None,
    lock_path: Path,
    manifest_path: Path,
    spec: TargetSpec = TARGETS[DEFAULT_TARGET],
) -> int | None:
    if lock_gpui is None:
        return None
    lock_source = lock_gpui.get("source")
    if isinstance(lock_source, str) and lock_source.startswith("git+"):
        return _fail_check(
            f"{spec.crate} in {lock_path} is resolved from git ({lock_source}) instead of crates.io; "
            "pilot.toml's [patch.crates-io] will be unused",
            f'Switch {spec.crate} to crates.io `{spec.crate} = "={spec.version}"` '
            f"and run `cargo update -p {spec.crate}`.",
            spec,
        )
    lock_version = lock_gpui.get("version")
    if lock_version != spec.version:
        return _fail_check(
            f"{spec.crate} version mismatch in {lock_path}: found `{lock_version}`, "
            f"but pilot.toml only patches {spec.crate} {spec.version}",
            f'Update {spec.crate} to `"{spec.version}"` in {manifest_path} '
            f"and run `cargo update -p {spec.crate}`.",
            spec,
        )
    return None


def _check_all_patch_conflicts(
    app_manifest: dict,
    manifest_path: Path,
    app_path: Path,
    ws_dir: Path | None,
    ws_manifest: dict | None,
    spec: TargetSpec = TARGETS[DEFAULT_TARGET],
) -> int | None:
    patch_err = _check_patch_conflict(app_manifest, manifest_path, spec)
    if patch_err is not None:
        return patch_err
    if ws_manifest is not None and ws_dir is not None and ws_dir != app_path:
        return _check_patch_conflict(ws_manifest, ws_dir / CARGO_TOML, spec)
    return None


def _handle_missing_gpui(
    app_path: Path,
    app_manifest: dict,
    ws_manifest: dict | None,
    manifest_path: Path,
    lock_path: Path,
    spec: TargetSpec = TARGETS[DEFAULT_TARGET],
) -> int | None:
    if not lock_path.is_file() and _has_compatible_gpui_kit(app_manifest, ws_manifest, spec):
        return None
    lock_note = f" or {lock_path}" if lock_path.is_file() else ""
    if spec.name == "gpui" and _gpui_kit_has_gpui_fast(app_manifest, ws_manifest):
        return _fail_check(
            f"no {spec.crate} dependency found in {manifest_path}{lock_note} "
            "(gpui-kit enables the `gpui-fast` feature)",
            f"Re-run with `--target gpui-fast`, or remove the `gpui-fast` feature "
            f"from `gpui-kit` in {manifest_path}.",
            spec,
        )
    return _fail_check(
        f"no {spec.crate} dependency found in {manifest_path}{lock_note}",
        f'Add `{spec.crate} = "{spec.version}"` to [dependencies] in {manifest_path}.',
        spec,
    )


def _parse_cargo_tree_lines(stdout: str, spec: TargetSpec) -> list[tuple[str, str | None]]:
    """Extract (version, optional_source) pairs for resolved target crates."""
    entries: list[tuple[str, str | None]] = []
    for line in stdout.splitlines():
        match = spec.tree_re.match(line.strip())
        if match is not None:
            entries.append((match.group(1), match.group(2)))
    return entries


def _parse_cargo_tree_gpui_lines(stdout: str) -> list[tuple[str, str | None]]:
    """Extract (version, optional_source) pairs for resolved `gpui` crates."""
    return _parse_cargo_tree_lines(stdout, TARGETS[DEFAULT_TARGET])


def _is_git_source(source: str | None) -> bool:
    return source is not None and (
        source.startswith("git+")
        or source.startswith(("https://", "http://", "ssh://", "git://"))
    )


def _is_local_path_source(source: str | None) -> bool:
    return source is not None and (
        source.startswith("/") or bool(re.match(r"^[A-Za-z]:[\\/]", source))
    )


def _build_cargo_tree_cmd(
    manifest_path: Path,
    crate_name: str,
    config_path: Path | None,
    features: str | None,
    read_only: bool,
) -> list[str]:
    cmd = [
        "cargo",
        "tree",
        "--manifest-path",
        str(manifest_path),
        "-i",
        crate_name,
        "--prefix",
        "none",
        "--depth",
        "0",
    ]
    if config_path is not None:
        cmd.extend(["--config", str(config_path)])
    if features:
        cmd.extend(["--features", features])
    if read_only:
        cmd.append("--locked")
    return cmd


def _check_unexpected_gpui_fast_in_tree(
    manifest_path: Path,
    config_path: Path | None,
    features: str | None,
    read_only: bool,
) -> int | None:
    fast_spec = TARGETS["gpui-fast"]
    cmd = _build_cargo_tree_cmd(manifest_path, fast_spec.crate, config_path, features, read_only)
    try:
        result = subprocess.run(cmd, text=True, encoding="utf-8", capture_output=True, check=False)
    except FileNotFoundError:
        return None
    if result.returncode != 0:
        return None
    fast_entries = _parse_cargo_tree_lines(result.stdout, fast_spec)
    if fast_entries:
        versions = ", ".join(sorted({version for version, _ in fast_entries}))
        return _fail_check(
            f"resolved dependency graph includes `gpui-fast` ({versions}), "
            "which is not patched by the `gpui` target",
            "Re-run with `--target gpui-fast` to prepare and check the gpui-fast patch.",
            TARGETS[DEFAULT_TARGET],
        )
    return None


def _check_cargo_tree(
    manifest_path: Path,
    config_path: Path | None,
    features: str | None,
    *,
    allow_missing_target: bool = False,
    read_only: bool = False,
    target: str | TargetSpec = DEFAULT_TARGET,
) -> int | None:
    """Verify Cargo's resolved target dependency graph via `cargo tree`."""
    spec = _resolve_target(target)
    cmd = _build_cargo_tree_cmd(manifest_path, spec.crate, config_path, features, read_only)

    try:
        result = subprocess.run(cmd, text=True, encoding="utf-8", capture_output=True, check=False)
    except FileNotFoundError:
        return _fail_check(
            "cargo executable not found while running cargo tree",
            "Install Rust/Cargo or re-run with --no-cargo-tree.",
            spec,
        )

    if result.returncode != 0:
        stderr = result.stderr.strip()
        if allow_missing_target and "no targets specified in the manifest" in stderr:
            return None
        if read_only and "cannot update the lock file" in stderr:
            return None
        if spec.name == "gpui" and "did not match any packages" in stderr:
            fast_err = _check_unexpected_gpui_fast_in_tree(manifest_path, config_path, features, read_only)
            if fast_err is not None:
                return fast_err
        detail = stderr.splitlines()[-1] if stderr else f"exit code {result.returncode}"
        return _fail_check(
            f"cargo tree failed for {manifest_path}: {detail}",
            "Fix the Cargo manifest/feature error and re-run --check.",
            spec,
        )

    entries = _parse_cargo_tree_lines(result.stdout, spec)
    if not entries:
        if spec.name == "gpui":
            fast_err = _check_unexpected_gpui_fast_in_tree(manifest_path, config_path, features, read_only)
            if fast_err is not None:
                return fast_err
        if config_path is not None:
            return _fail_check(
                f"unused Cargo patch: `cargo tree` resolved no `{spec.crate}` crate with {config_path}",
                f"Ensure your app enables the feature that depends on {spec.crate} "
                f'(for example `--features pilot`) and uses crates.io `{spec.crate} = "{spec.version}"`.',
                spec,
            )
        return _fail_check(
            f"no `{spec.crate}` crate resolved by cargo tree in {manifest_path}",
            f'Add `{spec.crate} = "{spec.version}"` or pass the feature enabling {spec.crate} via `--features`.',
            spec,
        )

    if spec.name == "gpui":
        fast_err = _check_unexpected_gpui_fast_in_tree(manifest_path, config_path, features, read_only)
        if fast_err is not None:
            return fast_err

    versions = sorted({version for version, _ in entries})
    if len(versions) > 1:
        version_list = ", ".join(versions)
        return _fail_check(
            f"multiple distinct {spec.crate} versions resolved by cargo tree: {version_list}",
            f'Unify all direct and transitive dependencies on crates.io `{spec.crate} = "{spec.version}"`, '
            f"then run `cargo update -p {spec.crate}`.",
            spec,
        )

    git_sources = [source for _, source in entries if _is_git_source(source)]
    if git_sources:
        return _fail_check(
            f"{spec.crate} is resolved from git ({git_sources[0]}) instead of crates.io; "
            "pilot.toml's [patch.crates-io] will be unused",
            f'Switch direct and transitive dependencies to crates.io `{spec.crate} = "={spec.version}"`, '
            f"or apply {spec.patch} directly to that git/fork source.",
            spec,
        )

    if config_path is not None:
        unpatched = [
            f"{spec.crate} {version}" + (f" ({source})" if source else "")
            for version, source in entries
            if not _is_local_path_source(source)
        ]
        if unpatched:
            return _fail_check(
                f"unused Cargo patch: {config_path} did not override {', '.join(unpatched)} "
                "with a local patched path",
                f'Verify {manifest_path} depends on crates.io `{spec.crate} = "{spec.version}"`, '
                f"remove conflicting [patch.crates-io] entries, or apply {spec.patch} directly to your "
                f"{spec.crate} source tree.",
                spec,
            )

    return None


def check_app(
    app_dir: str | os.PathLike[str],
    *,
    config: str | os.PathLike[str] | None = None,
    features: str | None = None,
    run_cargo_tree: bool | None = None,
    target: str | TargetSpec = DEFAULT_TARGET,
) -> int:
    """Check whether <app-dir> is compatible with the target [patch.crates-io] config."""
    spec = _resolve_target(target)
    try:
        app_path = _validate_path_value(app_dir, "--check")
    except ValueError as exc:
        return _fail_check(str(exc), f"Pass a valid application directory containing {CARGO_TOML}.", spec)

    config_path: Path | None = None
    if config is not None:
        try:
            config_path = _validate_path_value(config, "--config")
        except ValueError as exc:
            return _fail_check(str(exc), "Pass the pilot.toml path printed by prepare-gpui.py.", spec)
        if not config_path.is_file():
            return _fail_check(
                f"missing --config file: {config_path}",
                "Run `python3 scripts/prepare-gpui.py` and pass its printed pilot.toml path.",
                spec,
            )

    manifest_path = app_path / CARGO_TOML
    if not app_path.is_dir() or not manifest_path.is_file():
        return _fail_check(
            f"missing {CARGO_TOML} in {app_path}",
            f"Pass the directory containing your app's {CARGO_TOML} (expected {manifest_path}).",
            spec,
        )

    app_manifest = _load_toml(manifest_path)
    ws_dir, ws_manifest = _find_enclosing_workspace(app_path, app_manifest)

    patch_err = _check_all_patch_conflicts(app_manifest, manifest_path, app_path, ws_dir, ws_manifest, spec)
    if patch_err is not None:
        return patch_err

    if spec.name == "gpui" and _gpui_kit_has_gpui_fast(app_manifest, ws_manifest):
        return _fail_check(
            f"gpui-kit in {manifest_path} enables the `gpui-fast` feature; "
            f"pilot.toml for `{spec.crate}` will not patch `gpui-fast`",
            f"Re-run with `--target gpui-fast`, or remove the `gpui-fast` feature "
            f"from `gpui-kit` in {manifest_path}.",
            spec,
        )

    lock_path, lock_gpui = _find_lock_gpui(app_path, ws_dir, spec)
    dep, dep_manifest_path = _resolve_target_dep(app_manifest, manifest_path, ws_dir, ws_manifest, spec)

    if dep is None and lock_gpui is None:
        missing_err = _handle_missing_gpui(
            app_path, app_manifest, ws_manifest, manifest_path, lock_path, spec
        )
        if missing_err is not None:
            return missing_err
    else:
        manifest_err = _check_manifest_gpui(dep, dep_manifest_path, spec)
        if manifest_err is not None:
            return manifest_err

        lock_err = _check_lock_gpui(lock_gpui, lock_path, dep_manifest_path, spec)
        if lock_err is not None:
            return lock_err

    should_run_tree = False
    implicit_tree = False
    if run_cargo_tree is False:
        should_run_tree = False
    elif run_cargo_tree is True or config_path is not None:
        should_run_tree = True
    else:
        looks_like_crate = (app_path / "src").is_dir() or (app_path / "Cargo.lock").is_file()
        if looks_like_crate and shutil.which("cargo") is not None:
            should_run_tree = True
            implicit_tree = True

    if should_run_tree:
        tree_err = _check_cargo_tree(
            manifest_path,
            config_path,
            features,
            allow_missing_target=implicit_tree,
            read_only=implicit_tree,
            target=spec,
        )
        if tree_err is not None:
            return tree_err

    print(f"ok: {app_path} is compatible with {spec.crate} {spec.version} [patch.crates-io]")
    return 0


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--target", choices=tuple(TARGETS), default=DEFAULT_TARGET,
                        help="target crate to prepare or check (default: gpui)")
    parser.add_argument("--archive", type=str, help="use a local .crate archive")
    parser.add_argument("--cache", type=str, default=str(ROOT / "target/pilot-sdk"))
    parser.add_argument("--check", type=str, metavar="APP_DIR",
                        help="check an app directory for patch compatibility")
    parser.add_argument("--config", type=str, metavar="PATH",
                        help="Cargo config file (pilot.toml) to pass to cargo tree during --check")
    parser.add_argument("--features", type=str, metavar="FEATURES",
                        help="Cargo features to pass to cargo tree during --check (e.g. pilot)")
    parser.add_argument("--no-cargo-tree", action="store_true",
                        help="skip running cargo tree during --check")
    args = parser.parse_args()
    target = "gpui-fast" if args.target == "gpui-fast" else "gpui"
    if args.check is not None:
        raise SystemExit(
            check_app(
                args.check,
                config=args.config,
                features=args.features,
                run_cargo_tree=False if args.no_cargo_tree else None,
                target=target,
            )
        )
    print(prepare(args.archive, args.cache, target=target))
