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
that every name it reads off what `init` returns (`const w = await init(); w.name`) is a wasm
export; and, when the page has an `euc-content-digests` meta, that it pins every package the page
names to that file's digest. It runs with `--smoke --no-browser` and before the browser smoke, which still plays
xtask's own page:

```bash
cargo run -p xtask -- web --manifest-path <game>/Cargo.toml --out <game>/web/pkg --smoke --no-browser --page <game>/web/index.html
```

Keep the page out of the `--out` folder (xtask writes its own `index.html` there), and name
files by literal paths: a URL built at run time is not followed.

## 3D on a phone

3D needs WebGPU: a current Chrome on Android, or iOS 26 on an iPhone. A page on a phone or tablet
starts on the **Phone** preset by itself, with automatic quality on. Do not write a phone mode,
a frame-rate watcher or a resolution switch of your own.

- **Your own steps.** When frames run slow the engine takes quality away in steps, and gives it back
  slowly. Give it your game's list, in the order you would miss things least:

```rust
client.set_quality_ladder(QualityLadder::new([
    QualityStep::new("smaller crowd"),
    QualityStep::new("near shadows").times("r.shadow.distance_m", 0.6),
    QualityStep::new("softer picture").resolution(0.8),
]))?;
```

  A step with only a name is yours to act on: ask `client.auto_quality().is_on("smaller crowd")`.
  `QualityLadder::standard()` is the list you get without one, and its `steps` can be added to.
  Changing the preset starts the steps again; any other setting keeps them. The log says each step, when the
  graphics chip has slowed itself down, and which of the lighting's two programs the view got and why. This works
  on a computer too, where the player turns on automatic quality or you do in `config/`.
- **A smaller final picture.** On the Phone preset a 3D page draws at most `plat.max_pixel_ratio` pixels
  a point (1.75) and the browser enlarges it. Lay out with `client.size()` and `client.ui_scale()`,
  never `devicePixelRatio`, and nothing else changes. A game with no 3D world is not limited. One
  that draws pixel art over a 3D world can set it to 0 to keep that art sharp.
  `r.post.max_output_height` caps the lines of the picture instead, natively too.
- **Maps made while playing.** `r.shadow.keep_still` (on at Phone) draws the shadows of things that
  stand still once. Do not call `set_transform` on things that have not moved, and spawn a map's
  still parts once.
- **Measure.** `cargo run -p xtask -- web-phone --serve` builds and serves a page that times a small
  3D town at each quality level; `client.auto_quality().level()` and
  `LightingStats::shadow_maps_idle` say what your own game is doing.

## Package a release

```bash
cargo run -p xtask -- web --manifest-path <game>/Cargo.toml --out <game>/web --package <release dir>
```

`--package` runs `euc-package package --target web`: `wasm-opt -Oz` when binaryen 110 or newer is
installed (otherwise it ships the unoptimised wasm with a warning),
content hashing, compression and the size budget (`package.web_max_wasm_mb`), and strips debug
names from the shipped wasm. `--serve` and `--smoke` then play the release folder. Upload the
release folder to any static host as the deploy steps below say.

The release pins its packages. The page names each package's digest in
`<meta name="euc-content-digests">`, and the client refuses any other package on every route,
with no fallback. The release refuses a package without a block hash table: cook it for
`web-client`, which writes the table. It also refuses a package with a corrupt block. The
release log prints each package's digest and build id.

If the page says a package "is not the package this build expects", the server sent other bytes
under the package's URL than the page pins. The cause is a rollback, a deploy in progress, or a
file uploaded again under its hashed name. Purge the page from the CDN. Never upload different
bytes under a hashed name.

### Sign the content

Sign a release's content, so the game refuses a package anyone else made. Once per game, make a
key, outside every repository:

```bash
cargo run -p euc_package --bin euc-package -- keygen --release --out <folder outside the repository>/<game>.key
```

Keep that file secret and backed up: whoever has it can sign content your game trusts. A game
already released trusts only its own key, so a lost key means new content needs a new build.
Never commit it; the tools refuse a key inside the project.

The game takes the key from its build, with one line where it makes its `ClientDesc` (a new game
has it already):

```rust
desc.content_key = euc_client::content_key!();
```

Then name the key with the content:

```bash
cargo run -p xtask -- web --manifest-path <game>/Cargo.toml --out <game>/web --content <content.mpak> --key <game>.key --package <release dir>
```

`--key` compiles the key's public half into the wasm and signs the built folder's copies of the
packages; your cooked files are not changed. The release log then says `content signature: checked
with key <id>`. Without `--key` nothing is signed, and the log and the page's console say the
signature is not checked.

If the page says a package "is not signed with this game's content key", the package was signed
with another key or not at all, or was changed after it was signed. Build the wasm and the package
together with the same `--key`. The game does not start on such a package, and there is no switch
to turn the check off.

### Deploy

To deploy:

1. Upload every file but `index.html`.
2. Upload `index.html` and `_headers` last.
3. Keep the previous release's hashed files until the new release has been live longer than a
   play session: a day at minimum, a week is safer.
4. Never put different bytes under a hashed name. A hashed name means one file for ever.
5. The host must answer `Range` requests on the package's own bytes, with the full length in
   `Content-Range`. A length that changes between answers stops loading.

`xtask web` pins its dev page too, when the package has the block hash table. If the game keeps
its own page (`--page`), copy the `euc-content-digests` meta that xtask writes into its
`index.html`. The page check then checks each pin against its file. A page that names packages
without the meta loads them unpinned, and the check prints a warning.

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
