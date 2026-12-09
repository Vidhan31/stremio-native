#!/usr/bin/env bash
set -euo pipefail

PROJECT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
CONTAINER_NAME="stremio-dev"
DISTROBOX_INI="$PROJECT_DIR/distrobox.ini"

usage() {
    cat <<EOF
Usage: $0 [command]

Commands:
  create       Create or update the distrobox container from distrobox.ini
  enter        Enter the interactive container terminal
  build-server Build libtorrent via vcpkg and compile stream-server
  build-app    Compile the Qt QML frontend
  run          Run the Qt QML GUI application from inside the container
  rm           Remove the container
  help         Show this message
EOF
}

cmd="${1:-enter}"

case "$cmd" in
    create)
        distrobox assemble create --file "$DISTROBOX_INI"
        ;;
    enter)
        distrobox enter "$CONTAINER_NAME"
        ;;
    build-server)
        distrobox enter "$CONTAINER_NAME" -- bash -c '
            set -euo pipefail
            export VCPKG_ROOT=/opt/vcpkg
            export VCPKG_INSTALLED_DIR=/opt/vcpkg/installed
            export VCPKGRS_TRIPLET=x64-linux-release

            cd "'"$PROJECT_DIR"'"
            mkdir -p "$VCPKG_INSTALLED_DIR/vcpkg"
            "$VCPKG_ROOT/vcpkg" install \
                --x-install-root="$VCPKG_INSTALLED_DIR" \
                --x-buildtrees-root="$VCPKG_ROOT/downloads/buildtrees" \
                --triplet=x64-linux-release \
                --overlay-triplets="$PROJECT_DIR/triplets" \
                --overlay-ports="$PROJECT_DIR/vcpkg-overlays"
            cargo build --package server
        '
        ;;
    build-app)
        distrobox enter "$CONTAINER_NAME" -- bash -c '
            set -euo pipefail
            export VCPKG_ROOT=/opt/vcpkg
            export VCPKG_INSTALLED_DIR=/opt/vcpkg/installed
            export VCPKGRS_TRIPLET=x64-linux-release
            export STREMIO_MPV_DIR=/opt/stremio-mpv
            export PKG_CONFIG_PATH=/opt/stremio-mpv/lib/pkgconfig${PKG_CONFIG_PATH:+:$PKG_CONFIG_PATH}
            export QT_DIR=/opt/qt/6.12.1/gcc_64
            cd "'"$PROJECT_DIR"'/qt"
            cmake --preset linux-qt6-debug
            cmake --build --preset build-debug
        '
        ;;
    run)
        distrobox enter "$CONTAINER_NAME" -- bash -c '
            set -euo pipefail
            export VCPKG_ROOT=/opt/vcpkg
            export VCPKG_INSTALLED_DIR=/opt/vcpkg/installed
            export VCPKGRS_TRIPLET=x64-linux-release
            export STREMIO_MPV_DIR=/opt/stremio-mpv
            export PKG_CONFIG_PATH=/opt/stremio-mpv/lib/pkgconfig${PKG_CONFIG_PATH:+:$PKG_CONFIG_PATH}
            export QT_DIR=/opt/qt/6.12.1/gcc_64
            cd "'"$PROJECT_DIR"'/qt"
            cmake --preset linux-qt6-debug
            cmake --build --preset build-debug
            ./build/stremio-qt
        '
        ;;
    rm)
        distrobox assemble rm --file "$DISTROBOX_INI"
        ;;
    help|--help|-h)
        usage
        ;;
    *)
        printf "Unknown command: %s\n\n" "$cmd" >&2
        usage >&2
        exit 1
        ;;
esac
