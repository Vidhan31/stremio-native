---
name: stremio-deps
description: Use when working on dependencies.
---

# Stremio dependencies

Instructions for managing dependency forks, version pins, and local vendor patches.

## Repository forks and workspace crates

Stremio Native relies on one forked repository dependency (`stremio-core`) and maintains the streaming server locally in the workspace.

### Stream Server

`server/` is a local workspace crate exposed to `Cargo.toml` under the `stream-server` dependency alias (`path = "server", package = "server"`).
It pairs with the repository's `triplets/` and `vcpkg-overlays/` (specifically `vcpkg-overlays/libtorrent`) for native `libtorrent` builds; keep `server/`, `enginefs/`, `bindings/`, and those vcpkg overlays compatible when updating.

### Stremio Core

Stremio Core pins upstream `Stremio/stremio-core` at commit `feff147bc1be9585ecde5a902065704b8d7414d7`.
Upstream now uses `flate2 = "1"`, matching the app's `zip` crate and Stream Server (`flate2` 1.1.x), so the `Vidhan31/stremio-core` fork pin is no longer needed.

## Slint runtime and vendor patch

Slint runtime and build crates must remain pinned together at version 1.19.

The repository includes a patch at `vendor/i-slint-renderer-skia`.
The patch tries desktop OpenGL versions in descending order because glutin unversioned requests select OpenGL 3.3.
The driver selects the actual version.
Preserve this behavior when upgrading Slint unless you replace context selection.
