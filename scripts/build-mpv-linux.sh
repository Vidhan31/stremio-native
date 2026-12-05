#!/usr/bin/env bash
set -euo pipefail

# Pinned upstream revisions built into the Linux prefix.
LIBPLACEBO_REPOSITORY="https://github.com/haasn/libplacebo.git"
LIBPLACEBO_COMMIT="82f81db0cac57e72ff9b06a1d82ad27139e181f5"

MPV_REPOSITORY="https://github.com/mpv-player/mpv.git"
MPV_COMMIT="fada47d1580c5a3dce64c19ddeb5393b1757cd24"

PREFIX="${STREMIO_MPV_DIR:-/opt/stremio-mpv}"
FORCE=0

while (($# > 0)); do
    case "$1" in
        --force)
            FORCE=1
            shift
            ;;
        --prefix)
            PREFIX="$2"
            shift 2
            ;;
        *)
            printf 'Usage: %s [--force] [--prefix DIR]\n' "$0" >&2
            exit 1
            ;;
    esac
done

EXPECTED_PIN="$(printf 'libplacebo=%s\nmpv=%s\n' "$LIBPLACEBO_COMMIT" "$MPV_COMMIT")"
PIN_FILE="${PREFIX}/.pin"

if [[ "$FORCE" -eq 0 ]] \
    && [[ -f "$PIN_FILE" ]] \
    && [[ "$(<"$PIN_FILE")" == "$EXPECTED_PIN" ]] \
    && [[ -e "${PREFIX}/lib/libmpv.so" ]] \
    && [[ -e "${PREFIX}/lib/libplacebo.so" ]] \
    && [[ -f "${PREFIX}/lib/pkgconfig/mpv.pc" ]] \
    && [[ -f "${PREFIX}/lib/pkgconfig/libplacebo.pc" ]]; then
    exit 0
fi

SUDO=""
if [[ "$(id -u)" -ne 0 ]] && command -v sudo >/dev/null 2>&1; then
    SUDO="sudo"
fi

if [[ ! -d "$PREFIX" ]]; then
    $SUDO mkdir -p "$PREFIX"
fi
if [[ ! -w "$PREFIX" && -n "$SUDO" ]]; then
    $SUDO chown -R "$(id -u):$(id -g)" "$PREFIX"
fi

BUILD_DIR="$(mktemp -d "${TMPDIR:-/tmp}/stremio-mpv-build.XXXXXX")"
trap 'rm -rf "$BUILD_DIR"' EXIT

clone_pinned() {
    local repo="$1"
    local commit="$2"
    local dest="$3"

    git init --quiet "$dest"
    git -C "$dest" remote add origin "$repo"
    git -C "$dest" fetch --quiet --depth=1 origin "$commit"
    git -C "$dest" checkout --quiet --detach FETCH_HEAD
    if [[ "$(git -C "$dest" rev-parse HEAD)" != "$commit" ]]; then
        printf 'Error: fetched commit for %s does not match %s\n' "$repo" "$commit" >&2
        exit 1
    fi
}

printf 'Building libplacebo (%s) into %s...\n' "$LIBPLACEBO_COMMIT" "$PREFIX"
clone_pinned "$LIBPLACEBO_REPOSITORY" "$LIBPLACEBO_COMMIT" "${BUILD_DIR}/libplacebo"
git -C "${BUILD_DIR}/libplacebo" submodule update --quiet --init --depth 1 3rdparty/glad 3rdparty/fast_float

meson setup "${BUILD_DIR}/libplacebo/build" "${BUILD_DIR}/libplacebo" \
    --prefix="$PREFIX" \
    --libdir=lib \
    --buildtype=release \
    -Ddemos=false \
    -Dtests=false \
    -Dvulkan=enabled \
    -Dshaderc=enabled \
    -Dglslang=enabled \
    -Dlcms=enabled \
    -Dxxhash=enabled \
    -Dopengl=enabled
meson compile -C "${BUILD_DIR}/libplacebo/build"
meson install -C "${BUILD_DIR}/libplacebo/build"

printf 'Building libmpv (%s) into %s...\n' "$MPV_COMMIT" "$PREFIX"
clone_pinned "$MPV_REPOSITORY" "$MPV_COMMIT" "${BUILD_DIR}/mpv"

PKG_CONFIG_PATH="${PREFIX}/lib/pkgconfig${PKG_CONFIG_PATH:+:$PKG_CONFIG_PATH}" \
meson setup "${BUILD_DIR}/mpv/build" "${BUILD_DIR}/mpv" \
    --prefix="$PREFIX" \
    --libdir=lib \
    --buildtype=release \
    -Dlibmpv=true \
    -Dcplayer=false \
    -Dtests=false \
    -Dvulkan=enabled \
    -Dwayland=enabled \
    -Dgl=enabled \
    -Dc_link_args="-Wl,-rpath,${PREFIX}/lib" \
    -Dcpp_link_args="-Wl,-rpath,${PREFIX}/lib"
meson compile -C "${BUILD_DIR}/mpv/build"
meson install -C "${BUILD_DIR}/mpv/build"

printf '%s\n' "$EXPECTED_PIN" > "$PIN_FILE"

if [[ -d /etc/ld.so.conf.d ]]; then
    if [[ "$(id -u)" -eq 0 ]]; then
        printf '%s\n' "${PREFIX}/lib" > /etc/ld.so.conf.d/stremio-mpv.conf
        ldconfig
    elif [[ -n "$SUDO" ]]; then
        printf '%s\n' "${PREFIX}/lib" | $SUDO tee /etc/ld.so.conf.d/stremio-mpv.conf >/dev/null
        $SUDO ldconfig
    fi
fi
