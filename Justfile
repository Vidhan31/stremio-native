# Task runner for stremio-native.
# Automatically runs inside the `stremio-dev` Distrobox container when invoked
# from a Linux host, or directly when already inside the container (or non-Linux).

set shell := ["bash", "-euo", "pipefail", "-c"]

container := "stremio-dev"

default:
    @just --list

# Run a command inside `stremio-dev` (with vcpkg env) if on a Linux host, or directly otherwise.
# Set STREMIO_IN_ENV_NATIVE=1 to run directly on a Linux host without
# Distrobox (used by pre-commit hooks when a native toolchain is present).
_in-env cmd:
    #!/usr/bin/env bash
    set -euo pipefail
    if [[ -n "${STREMIO_IN_ENV_NATIVE:-}" ]]; then
        exec bash -euo pipefail -c '{{cmd}}'
    fi
    if [[ "$(uname -s)" != "Linux" || -f /run/.containerenv ]]; then
        if [[ "$(uname -s)" == "Linux" ]]; then
            export VCPKG_ROOT="${VCPKG_ROOT:-/opt/vcpkg}"
            export VCPKG_INSTALLED_DIR="${VCPKG_INSTALLED_DIR:-/opt/vcpkg/installed}"
            export VCPKGRS_TRIPLET="${VCPKGRS_TRIPLET:-x64-linux-release}"
            export STREMIO_MPV_DIR="${STREMIO_MPV_DIR:-/opt/stremio-mpv}"
            export PKG_CONFIG_PATH="${STREMIO_MPV_DIR}/lib/pkgconfig${PKG_CONFIG_PATH:+:$PKG_CONFIG_PATH}"
            export QT_DIR="${QT_DIR:-/opt/qt/6.12.1/gcc_64}"
        fi
        exec bash -euo pipefail -c '{{cmd}}'
    fi
    if ! command -v distrobox >/dev/null 2>&1; then
        echo "error: not inside '{{container}}' container and 'distrobox' was not found on host" >&2
        exit 1
    fi
    exec distrobox enter "{{container}}" -- bash -euo pipefail -c '
        export VCPKG_ROOT="${VCPKG_ROOT:-/opt/vcpkg}"
        export VCPKG_INSTALLED_DIR="${VCPKG_INSTALLED_DIR:-/opt/vcpkg/installed}"
        export VCPKGRS_TRIPLET="${VCPKGRS_TRIPLET:-x64-linux-release}"
        export STREMIO_MPV_DIR="${STREMIO_MPV_DIR:-/opt/stremio-mpv}"
        export PKG_CONFIG_PATH="${STREMIO_MPV_DIR}/lib/pkgconfig${PKG_CONFIG_PATH:+:$PKG_CONFIG_PATH}"
        export QT_DIR="${QT_DIR:-/opt/qt/6.12.1/gcc_64}"
        eval "$1"
    ' _ '{{cmd}}'

# Format Rust code and TOML files (if taplo is installed)
fmt:
    @just _in-env "cargo fmt --all && if command -v taplo >/dev/null 2>&1; then taplo fmt; fi"

# Check formatting without modifying files
fmt-check:
    @just _in-env "cargo fmt --all -- --check && if command -v taplo >/dev/null 2>&1; then taplo fmt --check; fi"

# Lint Rust code with Clippy (defaults to entire workspace)
lint *args="":
    @just _in-env "cargo clippy --locked {{ if args == "" { "--workspace --all-targets" } else { args } }} -- -D warnings"

# Type-check Rust crates (defaults to entire workspace)
check *args="":
    @just _in-env "cargo check --locked {{ if args == "" { "--workspace --all-targets" } else { args } }}"

# Run tests (uses cargo-nextest if installed, falling back to cargo test)
test *args="":
    @just _in-env "if command -v cargo-nextest >/dev/null 2>&1; then cargo nextest run --locked {{ if args == "" { "--workspace" } else { args } }}; else cargo test --locked {{ if args == "" { "--workspace" } else { args } }}; fi"

# Build the desktop app (or pass custom cargo build args, e.g. `just build --release`)
build *args="":
    @just _in-env "cargo build {{ if args == "" { "--package stremio-native" } else { args } }}"

# Install vcpkg dependencies and build stream-server
build-server:
    @just _in-env "mkdir -p \"\$VCPKG_INSTALLED_DIR/vcpkg\" && \"\$VCPKG_ROOT/vcpkg\" install --x-install-root=\"\$VCPKG_INSTALLED_DIR\" --x-buildtrees-root=\"\$VCPKG_ROOT/downloads/buildtrees\" --triplet=\"\$VCPKGRS_TRIPLET\" --overlay-triplets=\"\$PWD/triplets\" --overlay-ports=\"\$PWD/vcpkg-overlays\" && cargo build --package server"

# Run the stremio-native GUI application
run *args="":
    @just _in-env "cargo run --package stremio-native {{ if args == "" { "" } else { "-- " + args } }}"

# Configure the Qt QML frontend with CMake
qt-configure preset="linux-qt6-debug":
    @just _in-env "cd qt && cmake --preset {{preset}}"

# Build the Qt QML frontend (CMake drives Cargo for qt-bridge)
qt-build preset="build-debug":
    @just _in-env "cd qt && cmake --build --preset {{preset}}"

# Run Qt QML C++ and link smoke tests
qt-test preset="test-debug":
    @just _in-env "cd qt && ctest --preset {{preset}}"

# Run qmllint on the Qt QML frontend
qt-lint build_dir="qt/build":
    @just _in-env "cmake --build {{build_dir}} --target all_qmllint"

# Check QML AOT compilation statistics (set STRICT_AOT=1 to fail on interpreted bindings)
qt-aot build_dir="qt/build":
    @just _in-env "cmake --build {{build_dir}} --target check-aot"

# Format Qt C++ and QML source files
qt-fmt build_dir="qt/build":
    @just _in-env "cmake --build {{build_dir}} --target format"

# Check Qt C++ formatting without modifying files
qt-fmt-check build_dir="qt/build":
    @just _in-env "cmake --build {{build_dir}} --target format-check-cpp"

# Run full Qt QML validation (build, test, qmllint, strict AOT check, C++ format check)
qt-ci: qt-build qt-test qt-lint
    @just _in-env "STRICT_AOT=1 cmake --build qt/build --target check-aot && cmake --build qt/build --target format-check-cpp"

# Run the Qt QML smoke-test application
qt-run build_dir="qt/build":
    @just _in-env "./{{build_dir}}/stremio-qt"

# Run dependency security, license, and unused-crate checks
audit:
    @just _in-env "cargo deny check && cargo machete"

# Check spelling with typos
typos:
    @just _in-env "typos"

# Run full local validation checks
ci: fmt-check lint check test typos

# Clean Cargo build outputs
clean:
    @just _in-env "cargo clean"

# Create or update the stremio-dev Distrobox container (host only)
devbox-create:
    ./scripts/devbox.sh create

# Open an interactive shell inside stremio-dev (host only)
devbox-enter:
    ./scripts/devbox.sh enter
