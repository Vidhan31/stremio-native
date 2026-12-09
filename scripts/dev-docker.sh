#!/usr/bin/env bash
set -euo pipefail

PROJECT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
IMAGE_NAME="stremio-fedora44-dev:local"

docker build \
    --build-arg "DEV_UID=$(id -u)" \
    --build-arg "DEV_GID=$(id -g)" \
    --file "$PROJECT_DIR/Dockerfile.dev" \
    --tag "$IMAGE_NAME" \
    "$PROJECT_DIR"

docker run --rm -it \
    --name stremio-fedora44-dev \
    --volume "$PROJECT_DIR:/work/stremio-native:Z" \
    --volume stremio-dev-cargo-registry:/home/dev/.cargo/registry \
    --volume stremio-dev-cargo-git:/home/dev/.cargo/git \
    --volume stremio-dev-cargo-target:/home/dev/.cargo/target \
    --volume stremio-dev-vcpkg-downloads:/home/dev/vcpkg/downloads \
    --workdir /work/stremio-native \
    "$IMAGE_NAME" \
    bash -lc '
        set -euo pipefail

        export VCPKG_ROOT=/home/dev/vcpkg
        export VCPKG_INSTALLED_DIR=/home/dev/vcpkg/downloads/installed
        export VCPKGRS_TRIPLET=x64-linux-release
        export CARGO_TARGET_DIR=/home/dev/.cargo/target

        cd /work/stremio-native
        mkdir -p "$VCPKG_INSTALLED_DIR/vcpkg"
        "$VCPKG_ROOT/vcpkg" install \
            --x-install-root="$VCPKG_INSTALLED_DIR" \
            --x-buildtrees-root="$VCPKG_ROOT/downloads/buildtrees" \
            --triplet=x64-linux-release \
            --overlay-triplets="$PWD/triplets" \
            --overlay-ports="$PWD/vcpkg-overlays"
        cargo build --locked --package server
        cargo build --locked --package qt-bridge
    '
