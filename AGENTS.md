# Architectural boundaries

- Prioritize Windows and Linux Wayland for now.
- The server subsystem is a Rust rewrite of `server.js`, split into three crates:
  - `server/`: HTTP server, Axum routes, local addon indexing, and casting.
  - `enginefs/`: Torrent streaming engine, libtorrent alerts, piece caching, and transcoding.
  - `bindings/`: Native C++ FFI bridges for `libtorrent-sys`, `async-rar`, and `async-sevenz`.
- The desktop client splits logic and UI across three directories:
  - `client-core/`: Application state, session lifecycle, models, playback orchestration, storage, and UI event definitions. Put all non-UI state and business logic here, free of UI toolkit and FFI glue.
  - `qt-bridge/`: Rust `cxx` FFI bridge connecting `client-core/` and `qt/` as a `staticlib` and `lib`.
  - `qt/`: Qt 6.12 QML and C++ frontend. CMake is the build authority, and Corrosion drives Cargo for `qt-bridge`.
- Follow the `stremio-build` skill for all builds, checks, and tests.
- Prefer `QtQuick.Templates` over `QtQuick.Controls`.
- Runtime logs are written to `~/.local/share/stremio-native/logs/stremio.log` on Linux.
- Video player integration is not a priority right now. It's for the last.
- We don't have any users so don't worry about backward compatibility with respect to our app. Compatibility with upstream is still required.
