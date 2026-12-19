# Shared macOS, Python 3.11+, and Rust 1.100.0+ preflight checks.
# Source from repository scripts: source "<repo>/scripts/lib/preflight.sh"

if [[ "$(uname -s)" != "Darwin" ]]; then
  echo "The demo needs a macOS desktop. The standalone Unix client builds with cargo build --locked." >&2
  exit 1
fi

_pilot_python_ver() {
  local py="$1"
  local ver
  ver="$("$py" -c 'import sys; print(f"{sys.version_info[0]}.{sys.version_info[1]}")' 2>/dev/null || true)"
  if [[ "$ver" =~ ^([0-9]+)\.([0-9]+)$ ]]; then
    echo "$ver"
    return 0
  fi
  return 1
}

_pilot_is_py311_plus() {
  local ver="$1"
  if [[ "$ver" =~ ^([0-9]+)\.([0-9]+)$ ]]; then
    local major="${BASH_REMATCH[1]}"
    local minor="${BASH_REMATCH[2]}"
    if (( 10#$major > 3 || (10#$major == 3 && 10#$minor >= 11) )); then
      return 0
    fi
  fi
  return 1
}

if [[ -n "${PYTHON:-}" ]]; then
  _pilot_py_path="$(command -v "$PYTHON" 2>/dev/null || true)"
  if [[ -z "$_pilot_py_path" || ! -x "$_pilot_py_path" ]]; then
    cat >&2 <<EOF
error: PYTHON=$PYTHON was not found or is not executable.
GPUI Pilot scripts require Python 3.11+ (for tomllib).
Install a newer Python with Homebrew:
  brew install python@3.12
Or point to an existing one:
  PYTHON=/path/to/python3.12 <command>
EOF
    exit 1
  fi
  _pilot_py_v="$(_pilot_python_ver "$_pilot_py_path" || true)"
  if ! _pilot_is_py311_plus "$_pilot_py_v"; then
    cat >&2 <<EOF
error: PYTHON=$PYTHON is Python ${_pilot_py_v:-unknown}, but Python 3.11+ is required (for tomllib).
Install a newer Python with Homebrew:
  brew install python@3.12
Or point to an existing one:
  PYTHON=/path/to/python3.12 <command>
EOF
    exit 1
  fi
  export PYTHON="$_pilot_py_path"
  unset _pilot_py_path _pilot_py_v
else
  _pilot_py_selected=""
  _pilot_py_found=""
  for _pilot_cand in python3 python3.13 python3.12 python3.11 /opt/homebrew/bin/python3; do
    _pilot_py_path="$(command -v "$_pilot_cand" 2>/dev/null || true)"
    if [[ -z "$_pilot_py_path" && -x "$_pilot_cand" ]]; then
      _pilot_py_path="$_pilot_cand"
    fi
    [[ -n "$_pilot_py_path" ]] || continue
    _pilot_py_v="$(_pilot_python_ver "$_pilot_py_path" || true)"
    if _pilot_is_py311_plus "$_pilot_py_v"; then
      _pilot_py_selected="$_pilot_py_path"
      break
    fi
    _pilot_entry="${_pilot_py_path} (${_pilot_py_v:-unknown})"
    case ", ${_pilot_py_found}, " in
      *", ${_pilot_entry}, "*) ;;
      *)
        if [[ -z "$_pilot_py_found" ]]; then
          _pilot_py_found="$_pilot_entry"
        else
          _pilot_py_found="${_pilot_py_found}, ${_pilot_entry}"
        fi
        ;;
    esac
  done
  if [[ -z "$_pilot_py_selected" ]]; then
    cat >&2 <<EOF
error: Python 3.11+ is required (for tomllib), but none was found.
Found: ${_pilot_py_found:-none}
Install a newer Python with Homebrew:
  brew install python@3.12
Or point to an existing one:
  PYTHON=/path/to/python3.12 <command>
EOF
    exit 1
  fi
  export PYTHON="$_pilot_py_selected"
  unset _pilot_py_selected _pilot_py_found _pilot_cand _pilot_py_path _pilot_py_v _pilot_entry
fi

# Locate rustup (including Homebrew rustup without invoking brew unless needed).
if ! command -v rustup >/dev/null 2>&1 && command -v brew >/dev/null 2>&1; then
  _pilot_brew_rustup="$(brew --prefix rustup 2>/dev/null || true)"
  if [[ -n "$_pilot_brew_rustup" && -x "$_pilot_brew_rustup/bin/rustup" ]]; then
    export PATH="$_pilot_brew_rustup/bin:$PATH"
  fi
  unset _pilot_brew_rustup
fi

if [[ -z "${RUSTUP_TOOLCHAIN:-}" ]] && command -v rustup >/dev/null 2>&1; then
  _pilot_rustc_path="$(rustup which --toolchain 1.100.0 rustc 2>/dev/null || true)"
  if [[ -n "$_pilot_rustc_path" ]]; then
    export PATH="$(dirname "$_pilot_rustc_path"):$PATH"
    export RUSTUP_TOOLCHAIN=1.100.0
  fi
  unset _pilot_rustc_path
elif [[ -n "${RUSTUP_TOOLCHAIN:-}" ]] && command -v rustup >/dev/null 2>&1 && ! command -v rustc >/dev/null 2>&1; then
  _pilot_rustc_path="$(rustup which --toolchain "$RUSTUP_TOOLCHAIN" rustc 2>/dev/null || true)"
  if [[ -n "$_pilot_rustc_path" ]]; then
    export PATH="$(dirname "$_pilot_rustc_path"):$PATH"
  fi
  unset _pilot_rustc_path
fi

if ! command -v rustc >/dev/null 2>&1; then
  cat >&2 <<'EOF'
rustc not found. Install the tested toolchain with:
  rustup toolchain install 1.100.0 --profile minimal
If you installed rustup with Homebrew, also run:
  export PATH="$(brew --prefix rustup)/bin:$PATH"
EOF
  exit 1
fi

_pilot_rustc_line="$(rustc --version 2>/dev/null || true)"
if [[ "$_pilot_rustc_line" =~ ^rustc[[:space:]]+([0-9]+)\.([0-9]+) ]]; then
  _pilot_rustc_major="${BASH_REMATCH[1]}"
  _pilot_rustc_minor="${BASH_REMATCH[2]}"
  if (( 10#$_pilot_rustc_major < 1 || (10#$_pilot_rustc_major == 1 && 10#$_pilot_rustc_minor < 100) )); then
    cat >&2 <<EOF
Use Rust 1.100.0 or newer for GPUI (found ${_pilot_rustc_line}). Try:
  rustup toolchain install 1.100.0 --profile minimal
EOF
    exit 1
  fi
else
  cat >&2 <<EOF
Could not determine rustc version from: ${_pilot_rustc_line:-<empty>}
Use Rust 1.100.0 or newer for GPUI. Try:
  rustup toolchain install 1.100.0 --profile minimal
EOF
  exit 1
fi
unset _pilot_rustc_line _pilot_rustc_major _pilot_rustc_minor

if ! xcode-select -p >/dev/null 2>&1; then
  echo "warning: Xcode Command Line Tools not found. If builds fail, run: xcode-select --install" >&2
fi
for _pilot_tool in git curl; do
  if ! command -v "$_pilot_tool" >/dev/null 2>&1; then
    echo "warning: $_pilot_tool not found in PATH." >&2
  fi
done
unset _pilot_tool
