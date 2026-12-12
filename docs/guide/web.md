# Web build

The engine builds, packages and smoke-tests a game for the browser. Do not write your own page,
wasm-bindgen step, wasm-opt step or loader. [Web play](../game-engine/web-play.md) is the module
plan; [Browser builds](../games.md#browser-builds) covers features and online play.

## Build and play locally

From an engine checkout at the game's pinned `rev`:

```bash
cd engine
cargo run -p xtask -- web --manifest-path <game>/Cargo.toml --out <game>/web --serve
```

It builds the game's bin for `wasm32-unknown-unknown` in release, runs the `wasm-bindgen` CLI
(and checks its version against the game's `Cargo.lock`, saying what to install when they
differ), writes the page and its loader, and serves the folder on a loopback port. `--bin <name>`
picks the bin when there are several; `--content <content.mpak>` ships a cooked package beside
the page, which the client fetches and reads from memory.

A 2D game's browser build needs `default-features = false` on `euc_client` (no `world`, `opus`,
`https` or `online`), as every 2D game already has.

## Check it in a headless browser

```bash
cargo run -p xtask -- web --manifest-path <game>/Cargo.toml --out <game>/web --smoke shot.png
```

`--smoke` plays the build in headless Chromium, waits for the first frame and reports console
errors, saving a screenshot. A game can also read its own frame back in the page with
`ClientDesc::frame_checks` and `Client::check_frame`, because a screenshot of a WebGPU canvas is
blank ([Checking frames](checking-frames.md)).

## Package a release

```bash
cargo run -p xtask -- web --manifest-path <game>/Cargo.toml --out <game>/web --package <release dir>
```

`--package` runs `euc-package package --target web`: `wasm-opt -Oz` when binaryen 110 or newer is
installed (otherwise it ships the unoptimised wasm with a warning),
content hashing, compression and the size budget (`package.web_max_wasm_mb`), and strips debug
names from the shipped wasm. `--serve` and `--smoke` then play the release folder. Upload the
release folder as it is to any static host.

## Not built yet

- A `--no-browser` smoke for machines without Chromium (checking that the page's loader and the
  wasm agree on imports and exports). Asked for in round 2 feedback; until then, run the smoke
  where Chromium is installed.
- PLAT-38 (filed in round 2, PR #1045): the canvas without the browser's context and long-press
  menus, and a "page hidden" hook.
