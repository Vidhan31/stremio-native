---
name: stremio-build
description: Build, check, format, lint, and test the Qt 6.12 frontend, qt-bridge, client-core, and server inside stremio-dev Distrobox.
---

# Stremio build

Build and verification procedures for `qt/`, `qt-bridge/`, `client-core/`, and `server`.

## Task runner

`Justfile` routes commands into the `stremio-dev` Distrobox container from a Linux host and exports `VCPKG_*`, `STREMIO_MPV_DIR`, and `QT_DIR=/opt/qt/6.12.1/gcc_64`. Inside the container, `Justfile` runs commands directly. Setting `STREMIO_IN_ENV_NATIVE=1` bypasses Distrobox and runs directly on the host (the pre-commit hooks use this when a native toolchain is present).

Run `just --list` or read `Justfile` for all recipes. Key entrypoints:

- `just qt-ci`: Runs `qt-build`, `qt-test`, `qt-lint`, strict AOT compilation with `STRICT_AOT=1`, and C++ format checks.
- `just ci`: Runs `fmt-check`, `lint`, `check`, `test`, and `typos` across the Rust workspace.
- `just build-server`: Installs `vcpkg` dependencies and builds `target/debug/server`.
- `just audit`: Runs `cargo deny check` and `cargo machete` (dependency security, license, and unused-crate checks).

Pass custom Cargo flags to `just lint`, `just check`, and `just test` as a quoted string, for example `just test "-p qt-bridge"`. For fast multi-step Rust iteration, enter `stremio-dev` once with `./scripts/devbox.sh enter` and run `just` commands inside that shell to skip repeated container startup.

## Container setup

Run `./scripts/devbox.sh create` to provision `stremio-dev` from `distrobox.ini` (Fedora 44 image; Wayland and other system `-devel` packages come from its `additional_packages`). The container's init hook then runs `scripts/init-devbox.sh`, which bootstraps pinned `vcpkg` at `/opt/vcpkg`, builds pinned libmpv/libplacebo into `/opt/stremio-mpv`, and installs Qt `6.12.1` at `/opt/qt/6.12.1/gcc_64`.

## Cargo profiles

`Cargo.toml` defines `profiling` and `debugging` profiles in addition to `dev` and `release`.

## Build execution

- Prefer targeted incremental builds unless there is strong reason for clean rebuild.
