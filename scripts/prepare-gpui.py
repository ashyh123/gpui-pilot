#!/usr/bin/env python3
"""Prepare an isolated GPUI 0.3.0 source tree. Print a Cargo --config path."""
import argparse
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
VERSION = "0.3.0"
CARGO_TOML = "Cargo.toml"
# crates.io registry checksum for gpui 0.3.0, also recorded in Cargo.lock.
SHA256 = "92c8921628e3982138048a3f759d156040a440ca299c99977a8472e4c311035c"
PATCH = ROOT / "patches" / f"gpui-{VERSION}.patch"
VERIFY_CMD = 'cargo tree --config "$PILOT_CONFIG" --features pilot -i gpui'
COMPATIBLE_VERSIONS = {"0.3.0", "^0.3.0", "=0.3.0", "^0.3", "0.3", "~0.3.0", "~0.3"}
_CARGO_TREE_GPUI_RE = re.compile(
    r"^gpui\s+(v[^\s]+)(?:\s+\((?!\*\))([^)]+)\))?"
)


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


def _validate_archive_path(raw: str | os.PathLike[str]) -> Path:
    """Validate --archive as a non-symlink regular .crate file."""
    real_path = _validate_cli_path(raw, "--archive")
    if not real_path.is_file():
        raise SystemExit(f"Invalid --archive path: not a regular file ({real_path})")
    if real_path.name != f"gpui-{VERSION}.crate" and not real_path.name.endswith(".crate"):
        raise SystemExit(
            f"Invalid --archive filename: expected gpui-{VERSION}.crate or *.crate, got {real_path.name}"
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


def _read_verified_archive(path: Path, expected_sha256: str) -> bytes:
    """Read an archive once without following symlinks and verify its SHA-256 checksum."""
    flags = os.O_RDONLY | getattr(os, "O_NOFOLLOW", 0)
    fd = os.open(str(path), flags)
    data = bytearray()
    with os.fdopen(fd, "rb") as handle:
        for chunk in iter(lambda: handle.read(65536), b""):
            data.extend(chunk)
    if hashlib.sha256(data).hexdigest() != expected_sha256:
        raise SystemExit(f"GPUI checksum mismatch in {path}")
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


def prepare(archive, cache):
    cache = _validate_cache_path(cache)
    cache.mkdir(parents=True, exist_ok=True)
    archive_bytes: bytes | None = None
    if archive is not None:
        verified_archive = _validate_archive_path(archive)
        archive_bytes = _read_verified_archive(verified_archive, SHA256)
    digest = _sha256_file(PATCH)[:16]
    dest = cache / f"gpui-{VERSION}-{digest}"
    config = dest / "pilot.toml"
    # Cargo interprets paths in a config file relative to its parent's parent.
    expected = f'[patch.crates-io]\ngpui = {{ path = {json.dumps(dest.name + "/gpui")} }}\n'
    if dest.exists():
        if (dest.is_symlink() or not config.is_file() or config.read_text(encoding="utf-8") != expected
                or not (dest / "gpui" / CARGO_TOML).is_file()):
            raise SystemExit(f"Unexpected cache contents at {dest}. Choose a fresh --cache.")
        return config

    with tempfile.TemporaryDirectory(dir=cache) as tmp:
        stage = Path(tmp)
        if archive_bytes is None:
            downloaded = stage / "gpui.crate"
            subprocess.run(["curl", "--proto", "=https", "--fail", "--silent", "--show-error",
                            "--retry", "2", "--max-time", "90", "-o", str(downloaded),
                            f"https://static.crates.io/crates/gpui/gpui-{VERSION}.crate"], check=True)
            archive_bytes = _read_verified_archive(downloaded, SHA256)
        tree = stage / "sdk/gpui"
        tree.mkdir(parents=True)
        _extract_crate_safely(archive_bytes, tree)
        # Run git outside the enclosing checkout so a patch cannot silently skip src/.
        env = {k: v for k, v in os.environ.items() if k not in ("GIT_DIR", "GIT_WORK_TREE")}
        env["GIT_CEILING_DIRECTORIES"] = str(tree.parent)
        subprocess.run(["git", "-c", "core.autocrlf=false", "apply", "--whitespace=error", str(PATCH)],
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


def _fail_check(message: str, fix: str) -> int:
    print(f"error: {message}", file=sys.stderr)
    print(f"fix: {fix}", file=sys.stderr)
    print(f"verify: {VERIFY_CMD}", file=sys.stderr)
    return 1


def _find_lock_gpui(app_path: Path, ws_dir: Path | None) -> tuple[Path, dict | None]:
    lock_path = app_path / "Cargo.lock"
    if not lock_path.is_file() and ws_dir is not None:
        ws_lock = ws_dir / "Cargo.lock"
        if ws_lock.is_file():
            lock_path = ws_lock

    if not lock_path.is_file():
        return lock_path, None

    lock_data = _load_toml(lock_path)
    for pkg in lock_data.get("package", []):
        if isinstance(pkg, dict) and pkg.get("name") == "gpui":
            return lock_path, pkg
    return lock_path, None


def _resolve_dep(app_manifest: dict, ws_manifest: dict | None, name: str):
    dep = _extract_dep(app_manifest, name)
    if isinstance(dep, dict) and dep.get("workspace") is True:
        ws_deps = (ws_manifest or app_manifest).get("workspace", {}).get("dependencies", {})
        return ws_deps.get(name) if isinstance(ws_deps, dict) else None
    return dep


def _check_patch_conflict(manifest: dict, manifest_path: Path) -> int | None:
    patch = manifest.get("patch")
    if not isinstance(patch, dict):
        return None
    crates_io = patch.get("crates-io")
    if isinstance(crates_io, dict) and "gpui" in crates_io:
        return _fail_check(
            f"existing [patch.crates-io] gpui override in {manifest_path} conflicts with pilot.toml",
            f"Remove [patch.crates-io] gpui from {manifest_path}, "
            f"or apply {PATCH} directly to the vendored GPUI tree.",
        )
    return None


def _has_compatible_gpui_kit(app_manifest: dict, ws_manifest: dict | None) -> bool:
    dep = _resolve_dep(app_manifest, ws_manifest, "gpui-kit")
    if isinstance(dep, str):
        return dep.strip() in {"1.0.0", "=1.0.0"}
    if isinstance(dep, dict):
        if "git" in dep or "path" in dep:
            return False
        features = dep.get("features")
        if (
            dep.get("default-features") is False
            and isinstance(features, list)
            and "gpui-fast" in features
        ):
            return False
        version_req = dep.get("version")
        return isinstance(version_req, str) and version_req.strip() in {"1.0.0", "=1.0.0"}
    return False


def _check_manifest_gpui(dep, manifest_path: Path) -> int | None:
    if isinstance(dep, dict):
        pkg_name = dep.get("package")
        if isinstance(pkg_name, str) and pkg_name != "gpui":
            return _fail_check(
                f"gpui in {manifest_path} is renamed to package `{pkg_name}`; "
                f"[patch.crates-io] gpui does not patch `{pkg_name}`",
                f'Switch to crates.io `gpui = "{VERSION}"` (without `package = "{pkg_name}"`) '
                f"in {manifest_path}, or patch the `{pkg_name}` source directly with {PATCH}.",
            )
        if "git" in dep or "path" in dep:
            source_kind = "git" if "git" in dep else "path"
            source_val = dep[source_kind]
            return _fail_check(
                f"gpui is sourced from {source_kind} ({source_val}) instead of crates.io; "
                "pilot.toml's [patch.crates-io] will be unused and Pilot hooks will not be compiled",
                f'Switch gpui in {manifest_path} to crates.io (`gpui = "{VERSION}"`), '
                f"or patch your {source_kind} source directly with {PATCH}.",
            )
        version_req = dep.get("version")
    elif isinstance(dep, str):
        version_req = dep
    else:
        version_req = None

    if version_req is not None:
        normalized = version_req.strip()
        if normalized not in COMPATIBLE_VERSIONS:
            return _fail_check(
                f"gpui version mismatch in {manifest_path}: found `{normalized}`, "
                f"but pilot.toml only patches crates.io gpui {VERSION}",
                f'Update gpui in {manifest_path} to `gpui = "={VERSION}"` (or `"{VERSION}"`) '
                "and run `cargo update -p gpui`.",
            )
    return None


def _check_lock_gpui(lock_gpui: dict | None, lock_path: Path, manifest_path: Path) -> int | None:
    if lock_gpui is None:
        return None
    lock_source = lock_gpui.get("source")
    if isinstance(lock_source, str) and lock_source.startswith("git+"):
        return _fail_check(
            f"gpui in {lock_path} is resolved from git ({lock_source}) instead of crates.io; "
            "pilot.toml's [patch.crates-io] will be unused",
            f'Switch gpui to crates.io `gpui = "={VERSION}"` and run `cargo update -p gpui`.',
        )
    lock_version = lock_gpui.get("version")
    if lock_version != VERSION:
        return _fail_check(
            f"gpui version mismatch in {lock_path}: found `{lock_version}`, "
            f"but pilot.toml only patches gpui {VERSION}",
            f'Update gpui to `"{VERSION}"` in {manifest_path} and run `cargo update -p gpui`.',
        )
    return None


def _check_all_patch_conflicts(
    app_manifest: dict,
    manifest_path: Path,
    app_path: Path,
    ws_dir: Path | None,
    ws_manifest: dict | None,
) -> int | None:
    patch_err = _check_patch_conflict(app_manifest, manifest_path)
    if patch_err is not None:
        return patch_err
    if ws_manifest is not None and ws_dir is not None and ws_dir != app_path:
        return _check_patch_conflict(ws_manifest, ws_dir / CARGO_TOML)
    return None


def _handle_missing_gpui(
    app_path: Path,
    app_manifest: dict,
    ws_manifest: dict | None,
    manifest_path: Path,
    lock_path: Path,
) -> int | None:
    if not lock_path.is_file() and _has_compatible_gpui_kit(app_manifest, ws_manifest):
        return None
    lock_note = f" or {lock_path}" if lock_path.is_file() else ""
    return _fail_check(
        f"no gpui dependency found in {manifest_path}{lock_note}",
        f'Add `gpui = "{VERSION}"` to [dependencies] in {manifest_path}.',
    )


def _parse_cargo_tree_gpui_lines(stdout: str) -> list[tuple[str, str | None]]:
    """Extract (version, optional_source) pairs for resolved `gpui` crates."""
    entries: list[tuple[str, str | None]] = []
    for line in stdout.splitlines():
        match = _CARGO_TREE_GPUI_RE.match(line.strip())
        if match is not None:
            entries.append((match.group(1), match.group(2)))
    return entries


def _is_git_source(source: str | None) -> bool:
    return source is not None and (
        source.startswith("git+")
        or source.startswith(("https://", "http://", "ssh://", "git://"))
    )


def _is_local_path_source(source: str | None) -> bool:
    return source is not None and (
        source.startswith("/") or bool(re.match(r"^[A-Za-z]:[\\/]", source))
    )


def _check_cargo_tree(
    manifest_path: Path,
    config_path: Path | None,
    features: str | None,
    *,
    allow_missing_target: bool = False,
    read_only: bool = False,
) -> int | None:
    """Verify Cargo's resolved `gpui` dependency graph via `cargo tree`."""
    cmd = [
        "cargo",
        "tree",
        "--manifest-path",
        str(manifest_path),
        "-i",
        "gpui",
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

    try:
        result = subprocess.run(cmd, text=True, encoding="utf-8", capture_output=True, check=False)
    except FileNotFoundError:
        return _fail_check(
            "cargo executable not found while running cargo tree",
            "Install Rust/Cargo or re-run with --no-cargo-tree.",
        )

    if result.returncode != 0:
        stderr = result.stderr.strip()
        if allow_missing_target and "no targets specified in the manifest" in stderr:
            return None
        if read_only and "cannot update the lock file" in stderr:
            return None
        detail = stderr.splitlines()[-1] if stderr else f"exit code {result.returncode}"
        return _fail_check(
            f"cargo tree failed for {manifest_path}: {detail}",
            "Fix the Cargo manifest/feature error and re-run --check.",
        )

    entries = _parse_cargo_tree_gpui_lines(result.stdout)
    if not entries:
        if config_path is not None:
            return _fail_check(
                f"unused Cargo patch: `cargo tree` resolved no `gpui` crate with {config_path}",
                "Ensure your app enables the feature that depends on gpui (for example `--features pilot`) "
                f"and uses crates.io `gpui = \"{VERSION}\"`.",
            )
        return _fail_check(
            f"no `gpui` crate resolved by cargo tree in {manifest_path}",
            f'Add `gpui = "{VERSION}"` or pass the feature enabling gpui via `--features`.',
        )

    versions = sorted({version for version, _ in entries})
    if len(versions) > 1:
        version_list = ", ".join(versions)
        return _fail_check(
            f"multiple distinct gpui versions resolved by cargo tree: {version_list}",
            f'Unify all direct and transitive dependencies on crates.io `gpui = "{VERSION}"`, '
            "then run `cargo update -p gpui`.",
        )

    git_sources = [source for _, source in entries if _is_git_source(source)]
    if git_sources:
        return _fail_check(
            f"gpui is resolved from git ({git_sources[0]}) instead of crates.io; "
            "pilot.toml's [patch.crates-io] will be unused",
            f'Switch direct and transitive dependencies to crates.io `gpui = "={VERSION}"`, '
            f"or apply {PATCH} directly to that git/fork source.",
        )

    if config_path is not None:
        unpatched = [
            f"gpui {version}" + (f" ({source})" if source else "")
            for version, source in entries
            if not _is_local_path_source(source)
        ]
        if unpatched:
            return _fail_check(
                f"unused Cargo patch: {config_path} did not override {', '.join(unpatched)} "
                "with a local patched path",
                f'Verify {manifest_path} depends on crates.io `gpui = "{VERSION}"`, remove conflicting '
                f"[patch.crates-io] entries, or apply {PATCH} directly to your GPUI source tree.",
            )

    return None


def check_app(
    app_dir: str | os.PathLike[str],
    *,
    config: str | os.PathLike[str] | None = None,
    features: str | None = None,
    run_cargo_tree: bool | None = None,
) -> int:
    """Check whether <app-dir> is compatible with the gpui 0.3.0 [patch.crates-io] config."""
    try:
        app_path = _validate_path_value(app_dir, "--check")
    except ValueError as exc:
        return _fail_check(str(exc), f"Pass a valid application directory containing {CARGO_TOML}.")

    config_path: Path | None = None
    if config is not None:
        try:
            config_path = _validate_path_value(config, "--config")
        except ValueError as exc:
            return _fail_check(str(exc), "Pass the pilot.toml path printed by prepare-gpui.py.")
        if not config_path.is_file():
            return _fail_check(
                f"missing --config file: {config_path}",
                "Run `python3 scripts/prepare-gpui.py` and pass its printed pilot.toml path.",
            )

    manifest_path = app_path / CARGO_TOML
    if not app_path.is_dir() or not manifest_path.is_file():
        return _fail_check(
            f"missing {CARGO_TOML} in {app_path}",
            f"Pass the directory containing your app's {CARGO_TOML} (expected {manifest_path}).",
        )

    app_manifest = _load_toml(manifest_path)
    ws_dir, ws_manifest = _find_enclosing_workspace(app_path, app_manifest)

    patch_err = _check_all_patch_conflicts(app_manifest, manifest_path, app_path, ws_dir, ws_manifest)
    if patch_err is not None:
        return patch_err

    lock_path, lock_gpui = _find_lock_gpui(app_path, ws_dir)
    dep = _resolve_dep(app_manifest, ws_manifest, "gpui")

    if dep is None and lock_gpui is None:
        missing_err = _handle_missing_gpui(app_path, app_manifest, ws_manifest, manifest_path, lock_path)
        if missing_err is not None:
            return missing_err
    else:
        manifest_err = _check_manifest_gpui(dep, manifest_path)
        if manifest_err is not None:
            return manifest_err

        lock_err = _check_lock_gpui(lock_gpui, lock_path, manifest_path)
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
        )
        if tree_err is not None:
            return tree_err

    print(f"ok: {app_path} is compatible with gpui {VERSION} [patch.crates-io]")
    return 0


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--archive", type=str, help="use a local gpui-0.3.0.crate")
    parser.add_argument("--cache", type=str, default=str(ROOT / "target/pilot-sdk"))
    parser.add_argument("--check", type=str, metavar="APP_DIR",
                        help="check an app directory for gpui 0.3.0 patch compatibility")
    parser.add_argument("--config", type=str, metavar="PATH",
                        help="Cargo config file (pilot.toml) to pass to cargo tree during --check")
    parser.add_argument("--features", type=str, metavar="FEATURES",
                        help="Cargo features to pass to cargo tree during --check (e.g. pilot)")
    parser.add_argument("--no-cargo-tree", action="store_true",
                        help="skip running cargo tree during --check")
    args = parser.parse_args()
    if args.check is not None:
        raise SystemExit(
            check_app(
                args.check,
                config=args.config,
                features=args.features,
                run_cargo_tree=False if args.no_cargo_tree else None,
            )
        )
    print(prepare(args.archive, args.cache))
