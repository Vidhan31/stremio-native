# Architectural boundaries

- Rewrite of stremio-server from server.js is already completed.
- We are now in process of rewriting UI from slint to QT QML 6.12.
- Do not add dependencies unless the user explicitly gives permission.
- Windows and Linux Wayland are priority for now.
- Sibling checkouts: `~/Projects/stremio-core`. Consult before changing integrations.
  - `stremio-core` is the open-source Rust core engine behind Stremio.
    - This domain layer contains the shared logic used by Stremio apps, including addon communication, catalogs, library and profile state, notifications, playback state, deep links, and streaming models.
    - We forked upstream `stremio-core` to fix dependency conflicts.
    - Avoid any modifications in the `stremio-core` source code.
- The server subsystem is a reverse-engineered Rust rewrite of Stremio's closed-source `server.js`. The server subsystem is split into modular crates:
  - `server/`: HTTP server, Axum routes, local addon indexing, and casting.
  - `enginefs/`: Torrent streaming engine, libtorrent alerts, piece caching, and transcoding.
  - `bindings/`: Native C++ FFI bridges (`libtorrent-sys`, `async-rar`, `async-sevenz`).
- The desktop client separates business logic from the Slint UI across two crates:
  - `client-core/`: Application state, session lifecycle, models, playback orchestration, storage, and UI event definitions. Put all non-UI state and business logic here. Keep `client-core/` free of `slint`, `slint-build`, `winit`, Qt, and all other UI toolkit dependencies.
  - `app/`: Thin Slint presentation shell, UI callback bindings, and OS window adapters. Keep only toolkit presentation and platform window code in `app/`.

# Upstream reference

- Reference bundle of `server.js` at `research/server.js` (6.5 MB). Do not read whole. Search with `rg` and read targeted line ranges.
- Unpacked modules live in `research/unpacked/` with third-party libraries moved to `research/unpacked/vendor/`. Check `docs/dependency_graph.md` to locate a subsystem before reading individual files, and follow `docs/unpack_server.md` when updating `server.js`.
- We must maintain API compatibility with upstream `stremio-core`.

# Build environment

- Never run cargo directly on the host. Execute all builds, checks, and runs inside Distrobox; follow the `stremio-build` skill.
