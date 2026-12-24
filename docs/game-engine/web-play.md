# Web play (P4w)

| | |
|---|---|
| Created | 2026-11-27 |
| Author | Claude Code |
| Status | Draft. Graphics decided by Ollie on 2026-11-27: WebGPU for 3D, WebGL2 kept for 2D |
| Checked against | `main` at `7a44aca` (2026-11-27) |

The goal of milestone P4w is that games built on the engine can be played in Chrome: a player
opens a link and the game runs, with no install. This page is the plan: where the engine stands
today, the approach for each part, the order of work, and the decisions it needs. The work
packages are in the module build specs with milestone `P4w` (`cargo run -p xtask -- plan`
lists them).

## Where the engine stands

PLAT-24 (in review) already gives a browser build of the 2D client: `wasm32-unknown-unknown`
through wasm-bindgen, WebGL2 through wgpu, Web Audio through cpal, the page's keyboard and mouse
through winit, settings and saves in local storage, errors and panics to the console. `xtask ci`
runs clippy on the 2D client for wasm32. What had never been done was running it.

On 2026-11-27 the `2d_top_down` starter, built against this `main` for wasm32 in release and
bound with `wasm-bindgen --target web`, was opened in headless Chromium (Playwright's, WebGL2 on
SwiftShader, no GPU). It drew the map, the walker and the HUD, took arrow keys and walked. (Its
console also showed "GPU stall due to ReadPixels" each frame; a plain WebGL2 page that only clears
the canvas logs the same, so that is headless Chromium's software compositing reading the canvas,
not the engine.) That first run also found what is missing:

| Found | Work package |
|---|---|
| The client looks for content in the build machine's `content/` folder and stops ("content folder … not found"); a browser has no files | IO-16 |
| "The AudioContext was not allowed to start" each frame: Chrome starts sound only after a gesture | AUD-19 |
| The `.wasm` is 8.7 MB: the client links the source-format importers (`image`, `exr`, `zune-jpeg`) | APIPE-37, PKG-24 |
| No tool builds or serves a web build; it took a hand-written page and server | BUILD-30, VER-31 |

A `cargo check` of the client with the 3D `world` feature for wasm32 compiles every engine crate
except one C dependency: `ufbx`, the FBX importer, which needs libc headers. A shipped client
reads cooked content and needs no importer (APIPE-37). So 3D is not blocked at compile time; it
is blocked at run time by graphics, threads and content size, below.

## Approach

### Graphics

wgpu speaks both WebGL2 and WebGPU in a browser. They differ in what the engine can draw:

- **WebGL2** has no compute shaders and no storage buffers. The 2D pixel canvas works on it
  today. The 3D renderer (GPU scene, culling, meshlets, clustered lighting, VFX, post) is built
  on compute and storage buffers and cannot run on it without a second renderer.
- **WebGPU** has compute and storage buffers and is in Chrome on Windows, macOS and ChromeOS
  since 113 (2023) and on Android since 121 (2024); on Linux it depends on the GPU and driver
  and is partly behind a flag. It lacks some native extras the engine uses
  when present (push constants, multi-draw-indirect-count, binding arrays), which `Caps` already
  treats as optional; RHI-35 audits the 3D features for paths without them. Its adapter and
  device arrive asynchronously, and its error scopes and readbacks finish only when the browser's
  task queue runs, so the RHI's blocking waits must go on the web (RHI-33, RHI-34).

**Recommendation:** WebGPU for 3D, and keep WebGL2 as the 2D fallback that already works, chosen
at start (WebGPU when `navigator.gpu` gives an adapter). A WebGL2 path for 3D would be a second
renderer for browsers that are shrinking in number, and Chrome is the target. **Decided** by Ollie
on 2026-11-27: WebGPU for 3D, WebGL2 kept for 2D.

### Threads

A browser build runs on the page's one thread, and the job pool runs its jobs inline there
(KERN-32). That is the web build: it ships on stable Rust, needs no headers and works on every
host. Threads are an opt-in second build of a game's release for pages that are cross-origin
isolated. It needs a pinned nightly for `-Zbuild-std`. The loader picks it only when
`crossOriginIsolated` is true. GPU, audio and other JS objects stay on the page's thread, and
workers run CPU-only jobs. Whether it is built next follows VER-33's numbers by the rule in
`reviews/kern33-threads-ruling.md` (KERN-33, P5).

### Content

A page has no file system. A 2D game's cooked package is small enough to fetch whole before the
game starts and mount from memory (IO-16). A 3D game's is not: its reads go to an IO backend that
issues HTTP range requests and completes on later frames (IO-17), with the package laid out for
that (APIPE-38). Content integrity over HTTP is met by the page's pin (IO-24, done): a web
release's page names each package's digest in `<meta name="euc-content-digests">`, and the
client refuses any other package (an older release served in its place, or another build's
tables) on every route, before any block is read, with no fallback; every range answer must
keep the package's length, and a chunk from another build fails its block's leaf and is fetched
again. In a release built with `--key`
the package's signature check runs either way (IO-37, review): the wasm carries the public half
of the key the package is signed with, the client refuses a package that is not signed with it on
every route, and a package read in range chunks is checked block by block against that signature
(IO-22, done). A release built without `--key` is pinned but its signature is not checked, and
the console says so. A package's fetched chunks are
kept within `io.web_chunk_budget_mb`, least recently used dropped first (IO-21, done), which a
3D web game whose package is over about 1 GiB needs before it ships.

A 3D game can ship two packages: `web-client` (BC) and `web-client-etc2` (ETC2, EAC and RGB9E5)
for adapters without BC, which would otherwise decode every BC texture on the CPU at four to eight
times the memory. The release lists them in order in `<meta name="euc-content-variants">`, and the
page fetches the first one its WebGPU adapter's features can load, with the BC package last as the
fallback (APIPE-50b). ASTC is not cooked yet; the list takes a third entry when it is.

### Sound

Web Audio plays the mixer's output once the player's first gesture resumes it (AUD-19). Chip
sounds and PCM need nothing more. libopus needs a C toolchain the browser target lacks, so Opus
is decoded by the browser's WebCodecs `AudioDecoder` into the mixer's stream ring (AUD-20),
keeping one cooked sound format for every platform.

### Packaging and hosting

`xtask web` builds a game into a folder (BUILD-30); `euc_package` makes the release form of it,
size-optimised, hashed and precompressed (PKG-24), its page pinning each package it ships
(IO-24). The folder works on any static host
(itch.io, GitHub Pages, a CDN): no server code for single-player.

### Online (accepted)

This step answers two Open questions: `transport.md`'s "do we need browser clients
(WebTransport)…", whose lean was no for runtime, and `online-services.md`'s "region ping from a
web build", which follows the transport's web path. Ollie accepted it on 2026-12-01 (project chat cmsg_01LTfZgig7JEGHXLqUk7Vi14SF8CxuE35X4QVLfzrPD36S), so both are
now Decided and TRAN-34 is no longer `blocked: decision`. Steps 1 and 2 do not wait on it.

Browsers cannot send raw UDP. **WebTransport** gives unreliable datagrams over QUIC in Chrome,
which maps onto the transport's packets with the transport's own channels, reliability and
encryption unchanged (TRAN-34), with its MTU capped at the session's datagram size. The dedicated
server stays as it is: a separate gateway `service` process terminates WebTransport and relays
each browser session's datagrams to the server over loopback UDP, carrying the player's real
address so the server's per-address defences still work (TRAN-35). That keeps async runtimes out
of the server, as the project's rule requires. Online services already speak gRPC-Web, which
needs a `fetch` driver on the page (ONLN-26). WebSocket (TCP) and WebRTC were considered:
WebSocket's head-of-line blocking hurts an action game, and WebRTC's data channels bring a much
larger signalling stack for the same result.

In a cluster the gateway runs as a second container of each dedicated server's pod (TRAN-43): an
Agones port named `gateway`, relaying on the pod's loopback, with its own certificate and no
connect-token key. A WebTransport join (`join_session_over`, ONLN-31) gets that server's
`web_gateway` URL. `xtask web-net --cluster` proves it on the local kind cluster
(`euc_online_svc/cluster/README.md`).

### Checking it

Headless Chromium runs in the cloud containers with no GPU (WebGL2 on SwiftShader; WebGPU on
SwiftShader's Vulkan). `xtask web --smoke` builds a fixture, opens it, sends input, saves a
screenshot and fails on any console error (VER-31), in `xtask ci` when a Chromium is installed.
`xtask ci` also plays the fixture's web release, `--smoke --package` (VER-70).
Without a browser, `xtask web --smoke --no-browser` builds the same folder and checks statically
that the wasm's imports and the JS's calls into it match (VER-55); it plays nothing. `--page
<file>` checks a game's own page the same way: the files it names, the names it takes from the
module and reads off the wasm's exports, and the wasm it loads (VER-57). A game outside the engine
workspace is built under the engine's `target/web-games/`, not its own `target/` (VER-58).
The 3D smoke runs nightly (VER-32). `xtask web-net` plays a lean client page against a dedicated
server through the WebTransport gateway, all on loopback with the page pinning the gateway's
development certificate by hash: it must connect, sync its clock, hold and close, with no relay
fault and no datagram dropped (KERN-45, pre-merge "browser net smoke"). `xtask soak net
--transport udp --clients 3 --web-clients 1` runs the multiplayer soak with a browser client beside
native ones, each through the gateway, after signing in to the online services through `fetch`,
and judges it on every native row, on exact snapshot agreement and on its round trip and loss
against the native clients (VER-34, done; nightly "net soak web"). Desktop Chrome on real
hardware is a person's check (VER-33). The phone checks (VER-23) load the touch page
(`engine/xtask/fixtures/web_touch`, VER-60): the touch controls, a panel of what they read and a
quiet tune, through `TouchUi` or `TouchCanvas` (`--no-default-features` builds the canvas path
alone). Serve it with `xtask web --manifest-path engine/xtask/fixtures/web_touch/Cargo.toml --out
<dir> --serve 8080`; an Android phone on USB reaches it after `adb reverse tcp:8080 tcp:8080` at
`http://localhost:8080`, and a phone on the same network after adding `--listen 0.0.0.0` (the
default stays loopback; anyone on that network can then load the page, and the server answers
at most 64 connections at once and refuses a request head over 16 KiB). A LAN address is not a
secure context, so the page has no WebGPU there and runs on WebGL2 only: a WebGPU run on a phone
needs Android with `adb reverse` (localhost) or an HTTPS host. The page that times 3D on a phone is
`xtask web-phone` (VER-75): one folder, a Start button and a table of frame rates at each preset;
`--smoke` plays it as a phone in headless Chromium.

## Decisions it touches

A person re-reads these; the plan does not edit them.

- **Graphics** (above): decided by Ollie on 2026-11-27.
- **`deny.toml`'s `webpki-root-certs` exception** (`reviews/p3b-crates-tran04-decision.md`) rests
  on the engine shipping no web build. BUILD-31 keeps TLS out of browser builds so it stays true
  in effect. Re-read by a person: it stands (Ollie, 2026-12-01, project chat cmsg_01LTfZgig7JEGHXLqUk7Vi14SF8CxuE35X4QVLfzrPD36S, taking the recommendation).
- **`check-server`'s wasm32 exemption** has narrowed, since a web build ships: BUILD-31 runs the
  async-runtime check on the browser client's wasm32 builds, and BUILD-18 (review) on every
  shared, server and client crate. A person answered that `wasm-bindgen-futures` does not count
  as an async runtime, since it only drives the page's own microtask queue (Ollie, 2026-12-01, project chat cmsg_01LTfZgig7JEGHXLqUk7Vi14SF8CxuE35X4QVLfzrPD36S, taking the recommendation).
- **`transport.md`'s Open question on browser clients** and **`online-services.md`'s on region
  ping from a web build**: answered by the online step, which Ollie accepted on 2026-12-01.
- **Threads**: decided (delegated review, 2026-12-11, `reviews/kern33-threads-ruling.md`).
  Single-threaded is the web build and the fallback. Threads, if built, are an opt-in isolated
  variant on a pinned nightly. Whether they come next follows VER-33's numbers by that ruling's
  rule, which keeps Ollie's 2026-12-01 order.
- **New crates** for the gateway: decided (delegated review, 2026-12-11): `wtransport` 0.7 with
  ring, in the `euc_webtransport_gw` service crate only (`reviews/tran35-crate-ruling.md`; TRAN-35).

## Order of work

1. **2D in Chrome** (first batch): BUILD-30, VER-31, BUILD-31, IO-16, AUD-19, KERN-32, PLAT-26,
   then APIPE-37, PKG-24, PLAT-25, PLAT-27 and MCP-34, which makes every new 2D game playable in
   a browser from its first commit. All of it rests on PLAT-24, which is in review with its
   person check open, so it starts with `plan --ready --allow-review` until that check is done.
2. **3D in Chrome**: RHI-33, RHI-34, the RHI-35 audit and the per-feature fixes it files,
   MEM-18, AUD-20, APIPE-38, IO-17, VER-32, then the person's frame-budget run (VER-33).
3. **Online** (accepted 2026-12-01): TRAN-34, TRAN-35, ONLN-26, VER-34.

Estimate: about 18 agent-days for step 1, 27 for step 2 (before the fixes the RHI-35 audit files) and 12 for step 3, before review. Threads, if VER-33's rule calls for them, are about 10 agent-days in P5 (KERN-33, BUILD-43, RHI-39, ECS-37, PKG-31, VER-54).

## Targets

For the P3a phase game on the reference machine in desktop Chrome: first frame within 10 s on a
50 Mbit/s link, 60 fps at 1080p on its default quality, under 2 GiB of tab memory. For a 2D
starter game: under 5 MB of compressed download and a first frame within 3 s. These figures are the defaults of the
`verify.web.*` settings in `verification.settings.ron`, which `xtask web-budget` (VER-52) reads;
the two change together, by a person.
