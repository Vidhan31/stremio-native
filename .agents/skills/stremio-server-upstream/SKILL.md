---
name: stremio-server-upstream
description: Consult upstream Stremio server.js reference when implementing, debugging, or updating server/, enginefs/, or bindings/.
---

# Stremio server upstream reference

Use the upstream `server.js` artifacts when checking behavior or parity for `server/`, `enginefs/`, and `bindings/`.

- `research/server.js`: Bundled upstream `server.js`, 6.5 MB. Search with `rg` and read targeted line ranges. Do not read the file whole.
- `research/unpacked/`: Unpacked modules from `server.js`, with third-party libraries moved to `research/unpacked/vendor/`.
- `docs/dependency_graph.md`: Read this first to locate a subsystem before opening individual files in `research/unpacked/`.
- `docs/unpack_server.md`: Follow this procedure when updating `research/server.js`.
