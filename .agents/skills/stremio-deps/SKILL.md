---
name: stremio-deps
description: Use when working on dependencies.
---

# Stremio dependencies

Instructions for managing dependency version pins and local vendor patches.

## Repository dependency and workspace crates

Stremio Native pins one upstream repository dependency (`stremio-core`) and maintains the streaming server locally in the workspace.

### Stream Server

`server/` is a local workspace crate exposed to `Cargo.toml` under the `stream-server` dependency alias (`path = "server", package = "server"`).
It pairs with the repository's `triplets/` and `vcpkg-overlays/` (specifically `vcpkg-overlays/libtorrent`) for native `libtorrent` builds; keep `server/`, `enginefs/`, `bindings/`, and those vcpkg overlays compatible when updating.

### Stremio Core

Stremio Core pins upstream `Stremio/stremio-core` at commit `feff147bc1be9585ecde5a902065704b8d7414d7`.
Upstream uses `flate2 = "1"`, matching the app's `zip` crate and Stream Server (`flate2` 1.1.x), so all three share one locked `flate2` version.

## Vendored sources

`vendor/stremio-translations` is a git submodule (`Stremio/stremio-translations`); bump it with `git submodule update --remote vendor/stremio-translations` only when intentionally updating translations.
`bindings/` vendors its native sources (`libtorrent-sys/cpp/`, `async-rar/vendor/unrar/`, `async-sevenz/vendor/7zip/`); keep those in step with the crates in `bindings/` when updating them.
