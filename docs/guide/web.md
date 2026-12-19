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
`--features <list>` and `--no-default-features` pick the game's features for the build. To
play it on a phone, an Android phone on USB reaches the loopback port after `adb reverse
tcp:8000 tcp:8000`; `--listen 0.0.0.0` serves it to the whole network instead (anyone on it can
then load the page), and the default stays loopback. A LAN address is not a secure context, so
the page has no WebGPU there and runs on WebGL2; for WebGPU on a phone use `adb reverse`
(localhost) or an HTTPS host.

The wasm is built under the engine's target folder (`engine/target/web-games/<game folder>-<hash>`,
one per game, kept between runs), not in the game's own `target/`, so a game on a mount that
cannot run programs builds too (VER-58). `--target-dir <dir>` or
`CARGO_TARGET_DIR` picks another folder. A `build.target-dir` in the game's own
`.cargo/config.toml` is overridden by this default: pass `--target-dir` to keep it.

A 2D game's browser build needs `default-features = false` on `euc_client` (no `world`, `opus`,
`https` or `online`), as every 2D game already has.

## Check it in a headless browser

```bash
cargo run -p xtask -- web --manifest-path <game>/Cargo.toml --out <game>/web --smoke shot.png
```

`--smoke` plays the build in headless Chromium, waits for the first frame and reports console
errors, saving a screenshot. Where there is no Chromium, `--smoke --no-browser` checks that every wasm
import is provided by the page's script and every export it calls is in the wasm (add `--package`
to check the release); run the browser smoke where Chromium is installed before a release. A game can also read its own frame back in the page with
`ClientDesc::frame_checks` and `Client::check_frame`, because a screenshot of a WebGPU canvas is
blank ([Checking frames](checking-frames.md)).

If the game keeps a page of its own instead of the one xtask writes, add `--page <file>` (VER-57). Without playing it, xtask checks that every file the page names (`src`, `href`,
the `euc-content` meta, `fetch("…")`, `new URL("…", import.meta.url)`, the `.wasm` it hands
init) is there, read from the page's folder; that every name it imports from a module or reads
off a namespace is exported; that the wasm-bindgen module it imports matches the wasm it loads;
and that every name it reads off what `init` returns (`const w = await init(); w.name`) is a wasm
export. It runs with `--smoke --no-browser` and before the browser smoke, which still plays
xtask's own page:

```bash
cargo run -p xtask -- web --manifest-path <game>/Cargo.toml --out <game>/web/pkg --smoke --no-browser --page <game>/web/index.html
```

Keep the page out of the `--out` folder (xtask writes its own `index.html` there), and name
files by literal paths: a URL built at run time is not followed.

## Package a release

```bash
cargo run -p xtask -- web --manifest-path <game>/Cargo.toml --out <game>/web --package <release dir>
```

`--package` runs `euc-package package --target web`: `wasm-opt -Oz` when binaryen 110 or newer is
installed (otherwise it ships the unoptimised wasm with a warning),
content hashing, compression and the size budget (`package.web_max_wasm_mb`), and strips debug
names from the shipped wasm. `--serve` and `--smoke` then play the release folder. Upload the
release folder as it is to any static host.

## Content over HTTP: what comes in first

A package cooked for `--target web-client` is read over HTTP in range chunks: the page fetches
its tables, then a start set, then everything else as the game reads it. Name the start set in
the game's `config/asset-pipeline.ron` with `cook.start_content` (comma-separated content paths,
such as the first level or scene): the cook lays each path out first with everything it needs,
and a game whose `ClientDesc::start_content` is empty fetches exactly that before it starts.
Paths in `ClientDesc::start_content` win over the cooked set. With neither, the page fetches as
much of the package as `io.web_chunk_budget_mb` holds. A start set larger than that budget stops
the start, naming the setting; a path the cook does not have fails the cook.

## What the page does for you

- No context menu, long-press menu, zoom, scroll or pull to refresh over the game.
- While the tab is hidden the client pauses its sound and holds its clock, and the first frame
  back is one step (`ClientDesc::pause_when_hidden`, on by default; `Client::page_hidden()` says
  whether it is hidden). Do not listen for `visibilitychange` yourself.
- Touch works as the mouse ([Input](input.md#touch)).
