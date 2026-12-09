# Unpacking and mapping server.js

Use this process to unpack a new `server.js` release, separate third-party libraries from Stremio code, and generate a subsystem dependency map.

## Step 1. Unpack the bundle

Run `webcrack` on `research/server.js` and write the output to `research/unpacked/`.

```bash
pnx webcrack research/server.js -o research/unpacked
```

This creates `index.js`, `bundle.json`, `deobfuscated.js`, and numbered module files such as `0.js` and `1.js`.

## Step 2. Separate vendor modules

Webpack and `webcrack` strip license comments during bundling and unpacking. Because comments are absent, identify vendor modules by structural patterns and graph propagation instead of comment headers.

The script below detects dynamic module IDs for webpack's `module` wrapper and the `debug` package so it works when module numbers change across `server.js` releases. It protects files containing Stremio identifiers, marks direct vendor matches, propagates vendor status to any module called only by vendor modules, and moves matched files into `research/unpacked/vendor/`.

Save this script to a temporary path outside the repository and run it with `python3`.

```python
import os
import re
import shutil
from collections import defaultdict

ROOT = "research/unpacked"
VENDOR_DIR = os.path.join(ROOT, "vendor")

files = sorted(
    f for f in os.listdir(ROOT)
    if f.endswith(".js") and f != "deobfuscated.js"
)

req_re = re.compile(r'require\(["\'](\./\d+\.js)["\']\)')

adj = defaultdict(set)
rev_adj = defaultdict(set)
contents = {}

for f in files:
    with open(os.path.join(ROOT, f), "r", encoding="utf-8", errors="replace") as fh:
        txt = fh.read()
    contents[f] = txt
    for r in req_re.findall(txt):
        target = r[2:]
        adj[f].add(target)
        rev_adj[target].add(f)

# Detect dynamic module IDs for webpack buildin/module.js and debug.
webpack_mod_ids = [
    f[:-3] for f, txt in contents.items()
    if "module.webpackPolyfill" in txt
]
debug_ids = [
    f[:-3] for f, txt in contents.items()
    if 'process.type === "renderer"' in txt
]

STREMIO_GUARD = re.compile(
    r"(?i)(stremio|enginefs|11470|12470|cinemeta|hlsrouter|local-addon|nzbgrabber|opensubtitles)"
)

patterns = [
    ("builtin_shim", re.compile(r"/\*webcrack:missing\*/")),
    ("webpack_buildin", re.compile(r"__webpack_require__|__WEBPACK_AMD_DEFINE_RESULT__|module\.webpackPolyfill")),
    ("umd_amd", re.compile(
        r'typeof exports\s*={2,3}\s*["\']object["\']\s*&&\s*typeof module\s*!={1,2}\s*["\']undefined["\']'
        r'|typeof define\s*={2,3}\s*["\']function["\']\s*&&\s*define\.amd'
        r'|module\.exports = factory\(\);'
        r'|\}\)\.call\(this\);\s*$'
        r'|^\(function \(global\) \{'
        r'|var root = typeof self == "object" && self\.self == self'
    )),
    ("moment_locale", re.compile(r"^\(function \(moment\) \{")),
    ("bluebird", re.compile(r"^var tryCatchTarget;|function OperationalError\(|^module\.exports = function \(Promise, Context\) \{")),
    ("ebml_matroska", re.compile(r"^var byEbmlID = \{")),
    ("mp4box", re.compile(r"^var log_level;\s*var start;|MP4Box|^var MAJOR_BRAND;", re.M)),
    ("mux_js", re.compile(r"var CaptionStream = function CaptionStream\(|var VideoSegmentStream =|var _VideoSegmentStream;|var _TransportPacketStream;")),
    ("nacl_crypto", re.compile(r"^\(function \(nacl\) \{|function Blowfish\(\)|der\.endSequence\(\)")),
    ("sax_xml", re.compile(r"^\(function \(sax\) \{|var NodeType;\s*$|function DOMParser\(|^var C = \{\};")),
    ("psl_data", re.compile(r'^module\.exports = \["ac", "com\.ac"')),
    ("mime_db", re.compile(r'"application/1d-interleaved-parityfec"|"application/vnd\.3gpp')),
    ("iconv_tables", re.compile(r'^module\.exports = \[\["0", "\\0", 127')),
    ("diacritics", re.compile(r"^exports\.remove = function \(str\) \{")),
    ("minimist", re.compile(r"^function isNumber\(x\) \{")),
    ("ip_pkg", re.compile(r"^var ip = exports;")),
    ("es_shim", re.compile(r"^const reduce = Function\.bind\.call\(Function\.call, Array\.prototype\.reduce\);|^function objectToString\(o\) \{|^var defineProp;")),
    ("lang_detect", re.compile(r"^module\.exports = function \(conf, csName, lang\)")),
    ("sshpk_asn1", re.compile(r"^module\.exports = (?:Key|PrivateKey|Certificate|Fingerprint|Identity|Signature);\s*$", re.M)),
    ("readable_stream_def", re.compile(r"function ReadableState\(|function WritableState\(|function Stream\(\) \{")),
    ("node_fetch", re.compile(r"^function _interopDefault\(ex\) \{")),
    ("downloader_helper", re.compile(r"exports\.DownloaderHelper = exports\.DH_STATES =")),
    ("express_router_def", re.compile(r"function SendStream\(|function Layer\(path, options, fn\)|function Route\(path\)|function createApplication\(\)")),
    ("once_wrappy", re.compile(r"function once\(fn\) \{|function wrappy\(fn, cb\) \{")),
    ("inherits_def", re.compile(r'if \(typeof Object\.create === "function"\) \{\s*module\.exports = function inherits')),
    ("debug_def", re.compile(r'if \(typeof process != "undefined" && process\.type === "renderer"\)')),
    ("semver_def", re.compile(r"function SemVer\(version, options\)")),
    ("iconv_def", re.compile(r"function iconv\(buf, encoding, options\)|exports\.getCodec = function")),
    ("ajv_def", re.compile(r"function Ajv\(opts\)|var Ajv = module\.exports =")),
    ("forge_def", re.compile(r"var forge = module\.exports =|function _optionalChain\(ops\) \{")),
    ("bencode_def", re.compile(r"bencode\.encode =|bencode\.decode =")),
    ("torrent_stream_def", re.compile(r"var torrentStream = function \(torrent, opts\)|^module\.exports = DHT;")),
    ("k_rpc_def", re.compile(r"function RPC\(opts\) \{|function KBucket\(options\) \{")),
    ("ws_def", re.compile(r"function WebSocket\(address, protocols, options\)|function WebSocketServer\(options")),
    ("tar_def", re.compile(r"function Pack\(opt\)|function Unpack\(opt\)|function Extract\(opts\)|module\.exports = TarReader;")),
    ("yauzl_def", re.compile(r"function ZipFile\(reader, centralDirectoryOffset")),
    ("xml2js_def", re.compile(r"exports\.Parser = function|function Builder\(opts\)")),
    ("cheerio_def", re.compile(r"function Cheerio\(selector, context, root, options\)")),
    ("punycode_uri", re.compile(r"^var punycode;")),
    ("lodash_underscore", re.compile(r'__lodash_hash_undefined__|VERSION = "1\.8\.\d+"|VERSION = "4\.17\.\d+"')),
    ("protobuf_def", re.compile(r"function Message\(values\)|ProtoBuf\.loadProto")),
    ("ssdp_mdns_def", re.compile(r"function Ssdp\(opts\)|function MDNS\(opts\)")),
    ("upnp_cast_def", re.compile(r"function Client\(options\) \{\s*this\.timeout =|function NatUpnp\(|module\.exports = ChromecastClient;")),
    ("ftp_smb_def", re.compile(r"enterPassiveModeIPv6|header\.encodingLength\(result\)")),
    ("fluent_ffmpeg_def", re.compile(r"function FfmpegCommand\(input, options\)")),
    ("request_needle_def", re.compile(r"function Request\(options\) \{|new Needle\(method, uri")),
    ("async_def", re.compile(r"async\.eachSeries =|function _asyncMap\(")),
    ("hat_def", re.compile(r"var hat = module\.exports = function")),
    ("is_int_def", re.compile(r"^var MAX_SAFE_INTEGER = Number\.MAX_SAFE_INTEGER")),
    ("process_shim", re.compile(r'^if \(typeof process == "undefined" \|\| !process\.version')),
    ("minified_vendor", re.compile(r"^function e\(e, t\) \{")),
]

if webpack_mod_ids:
    joined = "|".join(re.escape(i) for i in webpack_mod_ids)
    patterns.append(("webpack_module_wrap", re.compile(rf'^var module = require\("\./(?:{joined})\.js"\)\(module\);')))

if debug_ids:
    joined = "|".join(re.escape(i) for i in debug_ids)
    patterns.append(("debug_pkg", re.compile(rf'require\("\./(?:{joined})\.js"\)\(["\'][a-z0-9_.:-]+["\']\)')))

vendor = set()
for f in files:
    if f == "index.js":
        continue
    txt = contents[f]
    if STREMIO_GUARD.search(txt):
        continue
    if any(pat.search(txt) for _, pat in patterns):
        vendor.add(f)

# Propagate vendor status to modules called only by vendor modules.
changed = True
while changed:
    changed = False
    for f in files:
        if f in vendor or f == "index.js":
            continue
        if STREMIO_GUARD.search(contents[f]):
            continue
        callers = rev_adj.get(f, set())
        if callers and callers.issubset(vendor):
            vendor.add(f)
            changed = True

os.makedirs(VENDOR_DIR, exist_ok=True)
for f in sorted(vendor):
    shutil.move(os.path.join(ROOT, f), os.path.join(VENDOR_DIR, f))

print(f"Moved {len(vendor)} vendor files. Remaining: {len(files) - len(vendor)}.")
```

## Step 3. Extract the dependency graph

Run this script after Step 2 to parse `require("./123.js")` across the remaining custom files and write `docs/dependency_graph.md`. It groups modules by walking from each direct import of `index.js`, stopping at shared custom hubs with fan-in of 4 or more so each subsystem stays separate. Sizes are byte counts. The header records the `stremio-server` version embedded in the unpacked files and the SHA-256 of `research/server.js` when that file is present, so staleness can be checked at a glance. Re-running the script on the same unpack must reproduce the committed `dependency_graph.md` exactly.

```python
import hashlib
import os
import re
from collections import defaultdict, deque

ROOT = "research/unpacked"
VENDOR_DIR = os.path.join(ROOT, "vendor")
SERVER_JS = "research/server.js"
FENCE = chr(96) * 3

custom_files = sorted(
    f for f in os.listdir(ROOT)
    if f.endswith(".js") and f != "deobfuscated.js"
)
vendor_files = set(os.listdir(VENDOR_DIR)) if os.path.isdir(VENDOR_DIR) else set()
custom_set = set(custom_files)

req_re = re.compile(r'require\(["\'](\./\d+\.js)["\']\)')
route_re = re.compile(r'\.(?:get|post|put|delete|use|all)\(["\'](/[^"\']*)["\']')
export_re = re.compile(r"module\.exports\s*=\s*([A-Za-z0-9_$.]+)|exports\.([A-Za-z0-9_$]+)\s*=")
version_re = re.compile(r'name:\s*"stremio-server",\s*\n\s*version:\s*"([^"]+)"')

adj_custom = defaultdict(list)
adj_vendor = defaultdict(list)
rev_custom = defaultdict(list)
sizes = {}
hints = {}
server_version = None

for f in custom_files:
    path = os.path.join(ROOT, f)
    with open(path, "r", encoding="utf-8", errors="replace") as fh:
        txt = fh.read()
    sizes[f] = os.path.getsize(path)
    if server_version is None:
        m = version_re.search(txt)
        if m:
            server_version = m.group(1)
    seen_c = []
    seen_v = []
    for r in req_re.findall(txt):
        target = r[2:]
        if target in vendor_files:
            if target not in seen_v:
                seen_v.append(target)
        elif target in custom_set:
            if target not in seen_c:
                seen_c.append(target)
                rev_custom[target].append(f)
    adj_custom[f] = seen_c
    adj_vendor[f] = seen_v

    routes = sorted(set(route_re.findall(txt)))[:8]
    exps = []
    for m in export_re.findall(txt):
        name = m[0] or m[1]
        if name and name not in ("function", "require", "{") and name not in exps:
            exps.append(name)
        if len(exps) >= 3:
            break
    first_line = txt.splitlines()[0].strip()[:60] if txt else ""
    hints[f] = {"routes": routes, "exports": exps, "first": first_line}

shared_hubs = {f for f in custom_files if len(rev_custom[f]) >= 4}

def get_exclusive_subtree(root):
    seen = []
    visited = {root}
    q = deque([root])
    while q:
        cur = q.popleft()
        seen.append(cur)
        for nxt in adj_custom[cur]:
            if nxt not in visited and nxt not in shared_hubs:
                visited.add(nxt)
                q.append(nxt)
    return seen

def module_key(f):
    stem = f[:-3]
    return (0, int(stem), "") if stem.isdigit() else (1, 0, f)

out_md = os.path.join("docs", "dependency_graph.md")
with open(out_md, "w", encoding="utf-8") as out:
    out.write("# Stremio `server.js` Unpacked Dependency Graph\n\n")
    out.write(f"- **Custom modules**: {len(custom_files)} files ({sum(sizes.values()):,} bytes)\n")
    out.write(f"- **Vendor modules** (moved to `vendor/`): {len(vendor_files)} files\n")
    out.write(f"- **Shared custom hubs** (fan-in >= 4): {len(shared_hubs)} files\n")
    source_parts = []
    if server_version:
        source_parts.append(f"`stremio-server` {server_version}")
    if os.path.exists(SERVER_JS):
        with open(SERVER_JS, "rb") as fh:
            digest = hashlib.sha256(fh.read()).hexdigest()
        source_parts.append(f"SHA-256 `{digest}` (`{SERVER_JS}`)")
    if source_parts:
        out.write("- **Source bundle**: " + ", ".join(source_parts) + "\n")
    out.write("\n## 1. `index.js` Subsystem Import Trees\n\n")
    out.write("Each direct custom import of `index.js` and its owned subtree (stopping at shared hubs with fan-in >= 4):\n\n")

    roots = sorted(
        adj_custom["index.js"],
        key=lambda r: sum(sizes[x] for x in get_exclusive_subtree(r)),
        reverse=True,
    )
    for r in roots:
        sub = get_exclusive_subtree(r)
        sub_bytes = sum(sizes[x] for x in sub)
        h = hints[r]
        if h["exports"]:
            label = "exports " + ", ".join(f"`{e}`" for e in h["exports"])
        else:
            label = f"`{h['first']}`"
        word = "file" if len(sub) == 1 else "files"
        out.write(f"### `{r}` — {len(sub)} {word} ({sub_bytes:,} B) | {label}\n")
        all_routes = []
        for x in sub:
            for rt in hints[x]["routes"]:
                if rt not in all_routes:
                    all_routes.append(rt)
        if all_routes:
            out.write("- **Routes**: " + ", ".join(f"`{rt}`" for rt in all_routes[:10]) + "\n")
        if len(sub) > 1:
            top_sub = sorted(sub[1:], key=lambda x: sizes[x], reverse=True)[:8]
            out.write("- **Key submodules**: " + ", ".join(f"`{x}` ({sizes[x]:,} B)" for x in top_sub) + "\n")
        used_hubs = sorted({d for x in sub for d in adj_custom[x] if d in shared_hubs})
        if used_hubs:
            out.write("- **Uses shared hubs**: " + ", ".join(f"`{x}`" for x in used_hubs) + "\n")
        out.write("\n")

    out.write("## 2. Shared Custom Hubs (fan-in >= 4)\n\n")
    out.write("| Module | Fan-in | Size (B) | First Line |\n")
    out.write("| --- | ---: | ---: | --- |\n")
    for f in sorted(shared_hubs, key=lambda f: (-len(rev_custom[f]), module_key(f))):
        out.write(f"| `{f}` | {len(rev_custom[f])} | {sizes[f]:,} | `{hints[f]['first']}` |\n")
    out.write("\n")

    omitted = sum(1 for f in custom_files if not adj_custom[f] and not adj_vendor[f])
    out.write("## 3. Custom Module Adjacency List\n\n")
    out.write("Format: `module (size) -> [custom_deps] (vendor: N)`\n\n")
    out.write(f"Modules with no custom or vendor imports are omitted ({omitted} files).\n\n")
    out.write(FENCE + "text\n")
    ordered = ["index.js"] + sorted(
        [f for f in custom_files if f != "index.js"],
        key=lambda x: sizes[x],
        reverse=True,
    )
    for f in ordered:
        if adj_custom[f] or adj_vendor[f]:
            c_deps = ", ".join(adj_custom[f])
            out.write(f"{f} ({sizes[f]} B) -> [{c_deps}] (vendor: {len(adj_vendor[f])})\n")
    out.write(FENCE + "\n")

print(f"Wrote {out_md}")
```

## Notes for future releases

- Do not commit `research/unpacked/` if it is ignored or temporary. Keep `research/server.js` as the source bundle.
- Check the `index.js` direct imports printed in `dependency_graph.md` after each run. If a Stremio file was moved to `vendor/`, add its unique identifier to `STREMIO_GUARD` and rerun on a fresh unpack.
- If the header's source bundle line (version or SHA-256) disagrees with a fresh `research/server.js`, the graph is stale: re-unpack and re-run Step 3 before trusting it.
- If a large third-party package remains in `unpacked/`, add a defining regex to `patterns` rather than matching caller imports.
