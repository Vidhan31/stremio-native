#!/usr/bin/env bash
set -euo pipefail

# Ensure DNF parallel downloads is configured inside the container
if [[ ! -f /etc/dnf/libdnf5.conf.d/90-parallel-downloads.conf ]]; then
    sudo mkdir -p /etc/dnf/libdnf5.conf.d
    sudo sh -c 'printf "[main]\nfastestmirror=True\nmax_parallel_downloads=10\nmax_downloads_per_mirror=10\n" > /etc/dnf/libdnf5.conf.d/90-parallel-downloads.conf'
fi

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
PROJECT_DIR="$(cd "${SCRIPT_DIR}/.." && pwd)"

# Clone and bootstrap vcpkg in /opt/vcpkg if missing
if [[ ! -d /opt/vcpkg ]]; then
    printf 'Bootstrapping vcpkg in /opt/vcpkg...\n'
    sudo git clone https://github.com/microsoft/vcpkg.git /opt/vcpkg
    sudo git -C /opt/vcpkg checkout 84bab45d415d22042bd0b9081aea57f362da3f35
    sudo /opt/vcpkg/bootstrap-vcpkg.sh -disableMetrics
    sudo chmod -R a+rwX /opt/vcpkg
fi

# Build pinned libplacebo + libmpv into /opt/stremio-mpv if missing or outdated
bash "${SCRIPT_DIR}/build-mpv-linux.sh" --prefix /opt/stremio-mpv

# Configure vcpkg and pinned libmpv environment in /etc/profile.d/stremio-dev.sh
if [[ ! -f /etc/profile.d/stremio-dev.sh ]] \
    || ! grep -q 'STREMIO_MPV_DIR' /etc/profile.d/stremio-dev.sh \
    || ! grep -q '/opt/stremio-mpv/lib/pkgconfig' /etc/profile.d/stremio-dev.sh; then
    sudo sh -c 'cat << "EOF" > /etc/profile.d/stremio-dev.sh
export VCPKG_ROOT=/opt/vcpkg
export VCPKG_INSTALLED_DIR=/opt/vcpkg/installed
export VCPKGRS_TRIPLET=x64-linux-release
export STREMIO_MPV_DIR=/opt/stremio-mpv
export PKG_CONFIG_PATH=/opt/stremio-mpv/lib/pkgconfig${PKG_CONFIG_PATH:+:$PKG_CONFIG_PATH}
export PATH=$PATH:/opt/vcpkg
EOF'
fi

# Ensure parent Cargo config exists to link sibling checkouts
PROJECTS_DIR="$(cd "${PROJECT_DIR}/.." && pwd)"
PARENT_CARGO_CONFIG="${PROJECTS_DIR}/.cargo/config.toml"

if [[ ! -f "$PARENT_CARGO_CONFIG" ]]; then
    mkdir -p "${PROJECTS_DIR}/.cargo"
    cat << 'EOF' > "$PARENT_CARGO_CONFIG"
[patch."https://github.com/Vidhan31/stremio-core.git"]
stremio-core = { path = "stremio-core" }
EOF
fi

# Install Qt 6.12.1 into /opt/qt via pinned uv + aqtinstall if missing or incomplete
QT_VERSION="6.12.1"
QT_PREFIX="/opt/qt"
QT_SDK_DIR="${QT_PREFIX}/${QT_VERSION}/gcc_64"
QT_COMPLETE_MARKER="${QT_SDK_DIR}/.stremio-complete"
UV_VERSION="0.13.12"
UV_SHA256="0bc2e0afabc7791518b20545e54bc5dec8c401b4063ce4b5060133a73210f8ee"
AQTINSTALL_VERSION="3.3.0"

qt_sdk_present() {
    local sdk_dir="$1"
    [[ -x "${sdk_dir}/bin/qmake" ]] \
        && [[ -x "${sdk_dir}/bin/qmlformat" ]] \
        && [[ -x "${sdk_dir}/bin/qmllint" ]] \
        && [[ -f "${sdk_dir}/lib/cmake/Qt6/Qt6Config.cmake" ]]
}

install_pinned_uv() {
    local tmp_dir
    tmp_dir="$(mktemp -d)" || return 1
    (
        trap 'rm -rf "$tmp_dir"' EXIT
        local tarball="${tmp_dir}/uv-x86_64-unknown-linux-gnu.tar.gz"
        curl -fsSL "https://github.com/astral-sh/uv/releases/download/${UV_VERSION}/uv-x86_64-unknown-linux-gnu.tar.gz" -o "$tarball" || exit 1
        printf '%s  %s\n' "$UV_SHA256" "$tarball" | sha256sum -c - >/dev/null || exit 1
        tar -xzf "$tarball" -C "$tmp_dir" || exit 1
        mkdir -p "${HOME}/.local/bin" || exit 1
        install -m 0755 "${tmp_dir}/uv-x86_64-unknown-linux-gnu/uv" "${HOME}/.local/bin/uv" || exit 1
        install -m 0755 "${tmp_dir}/uv-x86_64-unknown-linux-gnu/uvx" "${HOME}/.local/bin/uvx" || exit 1
    ) || return 1
    export PATH="${HOME}/.local/bin:${PATH}"
}

install_qt_sdk() {
    sudo mkdir -p "$QT_PREFIX" || return 1
    sudo chown "$(id -u):$(id -g)" "$QT_PREFIX" || return 1
    chmod 0755 "$QT_PREFIX" || return 1

    exec 9>"${QT_PREFIX}/.install.lock" || return 1
    flock 9 || return 1

    if [[ -f "$QT_COMPLETE_MARKER" ]] && qt_sdk_present "$QT_SDK_DIR"; then
        return 0
    fi

    printf 'Installing Qt %s into %s...\n' "$QT_VERSION" "$QT_PREFIX"

    if ! command -v uvx >/dev/null 2>&1; then
        install_pinned_uv || return 1
    fi

    local staging_dir backup_dir=""
    staging_dir="$(mktemp -d "${QT_PREFIX}/.staging.XXXXXX")" || return 1
    trap 'rm -rf "$staging_dir"' RETURN

    if ! uvx --from "aqtinstall==${AQTINSTALL_VERSION}" aqt install-qt linux desktop "$QT_VERSION" linux_gcc_64 -O "$staging_dir" -m qtshadertools qtimageformats qttasktree; then
        return 1
    fi

    local staged_sdk_dir="${staging_dir}/${QT_VERSION}/gcc_64"
    if ! qt_sdk_present "$staged_sdk_dir"; then
        printf 'Error: Staged Qt %s SDK at %s is incomplete.\n' "$QT_VERSION" "$staged_sdk_dir" >&2
        return 1
    fi

    : > "${staged_sdk_dir}/.stremio-complete" || return 1
    chmod -R u+rwX,go+rX,go-w "${staging_dir}/${QT_VERSION}" || return 1

    if [[ -e "${QT_PREFIX}/${QT_VERSION}" ]]; then
        backup_dir="${QT_PREFIX}/.${QT_VERSION}.old.$$"
        mv "${QT_PREFIX}/${QT_VERSION}" "$backup_dir" || return 1
    fi

    if ! mv "${staging_dir}/${QT_VERSION}" "${QT_PREFIX}/${QT_VERSION}"; then
        if [[ -n "$backup_dir" ]] && [[ -e "$backup_dir" ]]; then
            mv "$backup_dir" "${QT_PREFIX}/${QT_VERSION}"
        fi
        return 1
    fi

    if [[ -n "$backup_dir" ]] && [[ -e "$backup_dir" ]]; then
        rm -rf "$backup_dir"
    fi
}

if (install_qt_sdk); then
    if ! grep -q '^export QT_DIR=' /etc/profile.d/stremio-dev.sh; then
        sudo sh -c 'printf "export QT_DIR=/opt/qt/6.12.1/gcc_64\n" >> /etc/profile.d/stremio-dev.sh'
    fi
else
    printf 'Warning: Qt %s installation failed; vcpkg, libmpv, and Cargo setup succeeded, but Qt builds will be unavailable.\n' "$QT_VERSION" >&2
fi
