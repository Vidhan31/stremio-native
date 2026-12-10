# Architectural boundaries

- Ask the user before adding any dependency.
- Prioritize Windows and Linux Wayland.
- Consult `~/Projects/stremio-core` before changing integrations, keep API compatibility with upstream `stremio-core`, and do not modify its source code.
- The server subsystem is a Rust rewrite of `server.js`, split into three crates:
  - `server/`: HTTP server, Axum routes, local addon indexing, and casting.
  - `enginefs/`: Torrent streaming engine, libtorrent alerts, piece caching, and transcoding.
  - `bindings/`: Native C++ FFI bridges for `libtorrent-sys`, `async-rar`, and `async-sevenz`.
- The desktop client splits logic and UI across three directories:
  - `client-core/`: Application state, session lifecycle, models, playback orchestration, storage, and UI event definitions. Put all non-UI state and business logic here, free of UI toolkit and FFI glue.
  - `qt-bridge/`: Rust `cxx` FFI bridge connecting `client-core/` and `qt/` as a `staticlib` and `lib`.
  - `qt/`: Qt 6.12 QML and C++ frontend. CMake is the build authority, and Corrosion drives Cargo for `qt-bridge`. Use `QtQuick.Templates` for controls so QML keeps 100% AOT compilation under `STRICT_AOT=1` and `STREMIO_QT_WERROR=ON`.
- Follow the `stremio-build` skill for all builds, checks, and tests.
- Prefer `QtQuick.Templates` over `QtQuick.Controls`.
- Do things the Qt QML way. You can refer to how the legacy frontend integrated with stremio-core, client-core and stremio-server (see the `backup/main-pre-slint-removal` branch) in case of problems, but that's it.
- Keep styling centralized as much as possible.
- libmpv video player integration will be taken up at last and is not a priority right now.
- Runtime logs are written to `~/.local/share/stremio-native/logs/stremio.log` on Linux.
- You are allowed to run build, ci related commands inside stremio distrobox.
