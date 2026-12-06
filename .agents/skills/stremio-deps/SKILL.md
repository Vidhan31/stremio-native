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

Stremio Core pins `Vidhan31/stremio-core` at commit `7fb155ff838f1425d75b136c2373b6f70af3f108`.
Upstream requires `flat2` 1.0.x.
The app's `zip` crate and Stream Server require `flat2` 1.1.x.
Cargo cannot resolve these requirements together.
The fork widens the Stremio Core requirement to `flat2 = "1"`.
Keep this pin until upstream widens the constraint.

## Slint runtime and vendor patch

Slint runtime and build crates must remain pinned together at version 1.19.

The repository includes a patch at `vendor/i-slint-renderer-skia`.
The patch tries desktop OpenGL versions in descending order because glutin unversioned requests select OpenGL 3.3.
The driver selects the actual version.
Preserve this behavior when upgrading Slint unless you replace context selection.
