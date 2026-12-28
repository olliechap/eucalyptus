# Games in their own repositories

A game built on Eucalyptus lives in its own repository and depends on the engine's crates by git.
It never forks an `euc_*` crate. This page says how to set that up. The `games_create` tool
(and the studio's New game page) makes such a repository with all of this in place (MCP-17). The studio's repository is the
working example: its root `Cargo.toml` pins the engine this way.

## Depend on the engine

Pin one engine commit in the game's `[workspace.dependencies]`, one line per engine crate the game
uses:

```toml
[workspace]
resolver = "3"
members = ["crates/*"]

[workspace.dependencies]
euc_client = { git = "https://github.com/olliechap/eucalyptus", rev = "<engine commit>" }
euc_math = { git = "https://github.com/olliechap/eucalyptus", rev = "<engine commit>" }
```

Each member crate then names them with `euc_client = { workspace = true }`. Use the same `rev` on
every line, so the game builds against one engine. Set the workspace's `resolver` as shown: a
virtual workspace otherwise uses resolver 1, which turns dev-dependency features on in normal
builds. A new game starts from the engine's `engine/Cargo.lock` at its `rev`, when the commit has
one: copy it into the game before its first build, so it starts from the crates.io versions the
engine's checks ran. The engine commits its lock (BUILD-17); a commit from before that has none,
and the first build then resolves its own. The first build trims the lock to what the game uses.
Commit the `Cargo.lock` that build writes.

Cargo finds a package by name anywhere in a git repository (the Cargo book, "Specifying
dependencies from git repositories"). That is why the crates resolve from `engine/crates/...`
with no manifest at the repository root, and there will not be one.

To move to a newer engine, change the `rev` on every line, and take the engine's `engine/Cargo.lock`
at the new commit, when it has one; the next build fetches the engine and trims the lock again. Do not run a
bare `cargo update` for this: it also updates every other dependency. Read the
engine's `progress.md` and the build specs of the modules the game uses to see what changed.

A newer engine can add fields to public structs and variants to public enums. Two habits keep a
game compiling across the move. Build structs through their constructors and builders (`ClientDesc::new` then its fields,
`Sun::new` and `IsoShading::default()` with their `with_*` builders), or with a literal that
ends `..Default::default()`: `Sun`, `IsoShading`, `ClientDesc` and `euc_audio::Bus` have grown
fields this way. And give every `match` on an engine enum the game does not own a
`_` arm, unless the game wants the compiler to point at each new case (`RawInputKind::Touch`,
`Control::Touch*` and `ControlKey::Touch*` arrived this way).

A game from before IO-37 also adds `desc.content_key = euc_client::content_key!();` where it makes
its `ClientDesc`. `euc-package package` and `xtask web --key` then build it to load only content
signed with their key; a shipping desktop pack that holds a content package is refused without
the line. A run from cargo has no key and loads its content folder as before.

## Toolchain

Copy the engine's `engine/rust-toolchain.toml` into the game's repository root, so both build with
the same Rust (1.99 today). The engine's crates declare `rust-version = "1.99"`, so an older
toolchain fails with a message that names the version it needs, not with a compile error deep in
a dependency.

## While the engine repository is private

These steps are temporary. They go away if the engine repository is made public.

1. Cargo's built-in git supports only part of git's configuration and authentication (the Cargo
   book, "Git Authentication"). Tell Cargo to fetch with the git command line, so a fetch works
   exactly as `git clone` does with your configuration. Put this in the game's
   `.cargo/config.toml`:

   ```toml
   [net]
   git-fetch-with-cli = true
   ```

2. Give git a read-only credential for the engine repository through git's own configuration:
   `gh auth setup-git`, Git Credential Manager, or a credential helper that reads the token from
   an environment variable when git asks. Git does not expand environment variables in its
   config, so do not put the token in an `insteadOf` URL on your own machine. Never write the
   token into the game's repository, and never print it.
3. The game's CI gives git the same read-only credential from a repository secret, through a
   credential helper or a URL rewrite that exists only for that job.

## System packages

The engine's native crates need a C and C++ compiler. CMake (3.16 or later) builds libopus, the
audio codec. On Debian or Ubuntu the engine also needs the packages
[`CONTRIBUTING.md`](../CONTRIBUTING.md) lists:

```bash
sudo apt-get install pkg-config cmake libudev-dev libasound2-dev libxkbcommon-dev libwayland-dev \
  libxkbcommon-x11-0 mesa-vulkan-drivers
```

Mesa's lavapipe (`mesa-vulkan-drivers`) is a software Vulkan device. It is enough for headless
GPU tests and offscreen screenshots on a machine without a GPU. Windows and macOS need what
`CONTRIBUTING.md` lists for them.

## Check a shipped build

A build that ships turns on no test-only feature (any feature named `test-*`, and `euc_ecs`'s
determinism fixtures) and no dev-only one (`editor`, `tools`, `leak-sampling`, `fuzzing`) of an
engine or game crate. From an engine checkout, check the game's build in its own workspace:

```bash
cargo run -p xtask -- check-ship-features --manifest-path <game>/Cargo.toml -p <game crate> [--features <a,b>]
```

It fails naming each such feature and what turned it on: a crate, one of the game's own features,
or `--features`. `xtask package --game` runs it before it packages. A game's own build tooling can
call `euc_build::check_shipped_features` instead. Name a game's own test-only features `test-*`,
so the same check keeps them out of its shipped builds.

## Graphs compiled to Rust

A game ships its visual-script graphs (`.mgraph`) as Rust that the graph back end emits, not
through the interpreter (SCRIPT-24). It declares the set in a manifest beside the graphs,
`graphs.ron`, and points its crate at it:

```ron
(
    context: "crate::GameCtx",            // the host context type, from the generated module
    out: "../../src/graphs",              // where the module goes, relative to this file
    local_crate: Some("my_game"),         // optional: its functions become `crate::` paths
    rust_paths: {},                       // optional: item -> Rust path, for private modules
    content_root: Some("../.."),          // optional: what asset paths are relative to
    graphs: { "door": "door.mgraph", "lift": "lift.mgraph" },
)
```

```toml
[package.metadata.euc]
script_graphs = ["content/scripts/graphs.ron"]
```

The manifest holds what is data (which graphs, their module names, the context type, where
the code goes); the game's code holds what is code (its bindings and reflected functions). The
game's graph build is one test or tool of its own that loads the set, adds its functions and
compiles against its bindings, through the cook's step runner so only a graph whose program,
bindings or back end changed is emitted again:

```rust
let set = euc_script_bindgen::GraphSet::load(path_to_graphs_ron)?;
let graphs = set.rust_graphs().with_registry(&my_game::script_registry());
let build = set.build(graphs, my_game::bindings().api(), &runner)?; // runner: Cooker::step_runner()
build.generated.sync(&set.out_dir())?; // in a test; EUC_BLESS=1 writes. A tool calls write.
```

The module directory gets `graphs.lock`: each graph's source hash, program fingerprint and
module hash, and the back end version. Commit it with the module. A shipping build checks it
without the game's code, and fails, naming the graph and the fingerprint its module came from,
when a source changed, a module is missing or edited, or the engine's back end version moved:

```bash
cargo run -p xtask -- check-graphs --manifest-path <game>/Cargo.toml -p <game crate>
```

`xtask build --profile` and `xtask package --game` run it too. The engine's own graphs are the
working example: `engine/crates/gameplay/euc_script_engine_api/graphs/`.

A shipped game has no graph interpreter (SCRIPT-25). The interpreter is `euc_script`'s
`interpreter` feature, on by default; the shipping feature check refuses it in a shipped build
and names what turned it on. So take `euc_script` without its defaults and turn the interpreter
on for development only:

```toml
[dependencies]
euc_script = { git = "https://github.com/olliechap/eucalyptus", rev = "<engine commit>", default-features = false }

[features]
dev = ["euc_script/interpreter"]   # the studio, Play and tests; never in a shipped build
```

At run time the game adds its generated `add_all` to its bindings and loads each graph from its
code alone, with no `.mgraph` and no program:

```rust
graphs::add_all(&mut bindings);                     // the generated mod.rs
let id = host.load_compiled(&graphs::door::GRAPH)?; // keeps the graph's layout, not its program
```

A graph loaded from its program (`load_graph`) runs its code when the bindings hold code with
its fingerprint; in a build without the interpreter it otherwise faults, naming the graph and
the fingerprint, rather than being interpreted. Compiled code keeps a register no other block
reads in a Rust local; a development build can write every register back
(`ScriptHost::set_write_back(WriteBack::All)`), as a module with a breakpoint does.

## 2D games

A 2D game leaves out the 3D world: it depends on `euc_client` with `default-features = false`,
and its client then links the canvas, the UI, input, sound and settings, and no characters,
materials, lighting, sky, particles or physics engine (KERN-16). Such a client refuses the 3D pipelines
at start with an error that names the `world` feature. It links no post stack and no TLS either
(KERN-19): telemetry then uploads only over loopback, and a 2D game that wants HTTPS upload turns
on the client's `https` feature.

```toml
euc_client = { git = "https://github.com/olliechap/eucalyptus", rev = "<engine commit>", default-features = false }
```

A game made by `games_create` at an engine commit from after MCP-18 has `default-features = false`
on its workspace's `euc_client` line and `features = ["default"]` on its crate's; to go lean,
delete `features = ["default"]` and set `snd.cook_opus: false`. A game made from the
`2d_top_down` template is already lean: its starter lives in
`olliechap/eucalyptus-2d-starter`, and the game is pinned by default to the engine commit that
starter pins, with the starter's own `Cargo.lock`. [Starter templates](starters.md) says how a starter is checked
against the engine and bumped.

Cargo unifies features across a workspace. If any member of the game's workspace enables
`euc_client`'s defaults, every member gets them, so keep `default-features = false` on every edge
to `euc_client`.

The same edge also turns off `opus` (AUD-12), which is on by default: a game that never plays
Opus then builds without libopus and CMake. It also turns off the cook's Opus in its project
settings, so the packaged cook writes no media the game cannot decode. In
`config/audio-engine.ron`:

```ron
{ "snd.cook_opus": false }
```

Long sounds then cook to IMA ADPCM instead of Opus. A game that names `euc_audio` or
`euc_asset_pipeline` itself also sets `default-features = false` on them, keeping `euc_audio`'s
`device` feature. Opus media in such a build fails with an error that names the feature, and a
cook that would write Opus fails with one that names the feature and the setting.

## Browser builds

`cargo run -p xtask -- web` builds a game for `wasm32-unknown-unknown` ([web play](game-engine/web-play.md)).
A browser build turns off the client's `https` and `opus` features: the page does TLS, and
libopus has no wasm32 build. `online` and `net` compile for wasm32 since TRAN-34: in a browser
the transport's socket is a WebTransport session's datagrams (`WebTransportIo::open` to a gateway
URL, then `Endpoint::web_transport` once its state is `Open`), and there is no UDP. Playing online
from a page also needs the WebTransport gateway, `euc-webtransport-gw` (TRAN-35), running beside
the dedicated server on a loopback address the server lists in `net.trusted_gateways`, with the
game page's origin in `net.gateway.origins`; and online services from a page go through
`FetchTransport` (ONLN-26), with the page's origin listed in the services' `online.web_origins`.
A release build passes no certificate hashes to `WebTransportIo::open` and relies on the web PKI;
hashes are for development gateways only.

A game's browser client connects through the gateway with `euc_client::WebNetConnect` (KERN-45):
`WebGateway::from_page()` reads the page's `<meta name="euc-gateway" content="https://...">` and,
for a development gateway, `<meta name="euc-gateway-cert-hashes" content="<sha-256 hex>,...">`,
which `xtask web --gateway URL --gateway-cert-hash HEX` writes. Only a debug build honours the
hashes; a release build ignores them, warns once and relies on the web PKI. `WebNetConnect::open`
takes the gateway, the server address the connect token names first and the client endpoint's
description; poll it once a frame, and on `Ready(endpoint)` build `NetClientDesc` from that
endpoint with `NetClock::Wall` and the token online services gave the player. No engine API reads a
token from the page's URL. The loop steps from the page's frame or timer, so a page hidden for
longer than the connection timeout disconnects with `Timeout`. `xtask web-net` checks the whole path
in headless Chromium. To run a mixed session locally, browser and native clients against one
dedicated server, run `cargo run --release -p xtask -- soak net --transport udp --clients 3
--web-clients 1 --minutes 3 --seed 1` from the engine (VER-34): it builds the page, starts one
gateway for the browser clients and the online services for each, signs the page in, and judges
every client on the same rows.

Cargo merges every entry for one dependency that applies to the target being built, so a
wasm32-only entry with `default-features = false` beside a normal entry with defaults still gets
them. Keep `default-features = false` on the workspace's `euc_client` line, as `games_create`
writes it, and in the game crate name `world` in the normal entry and the defaults in a
non-wasm32 entry, both from the workspace line:

```toml
[dependencies]
euc_client = { workspace = true, features = ["world"] }

[target.'cfg(not(target_arch = "wasm32"))'.dependencies]
euc_client = { workspace = true, features = ["default"] }
```

With Cargo's version 2 resolver (edition 2021 and later), the second entry's features are on
only in a native build, and the `rev` stays the workspace's one.

A 2D game's browser build keeps none of them. `xtask check-server` resolves the browser client
with `world`, `online` and `net` on, and checks it links no TLS and no async runtime, and the
pre-merge pipeline compiles that build for wasm32 ("clippy 3d net client wasm32", TRAN-34).

## The analytic sky's light

A 3D game under `AnalyticSky` is lit by the sky's own colours by direction (ENV-31): a surface
facing a sunset is warmer than one facing away. Before, two flat colours lit everything, so a scene
made against an older engine looks slightly different. `AnalyticSky { directional_ambient: false, .. }`
gives the old light back.

## Which graphics API

A desktop game starts on the best adapter the computer has, and goes on to the next when one cannot start.
`--backend vulkan` (or `dx12`, `metal`, `gl`) puts one API first, `ClientDesc::backend` does it in code, and a game
that lists `rhi.api` among its settings rows lets the player choose. On Windows, a `dxcompiler.dll` beside the
executable (1.8.2502 or later, from Microsoft's DirectXShaderCompiler releases) makes Direct3D 12 compile its
shaders with the newer compiler; without it Windows' own is used (RHI-51). Only that folder is looked in, and the
game's log says which compiler it was. `Client::failed_adapters()` lists the adapters that could not run the game, so
it can tell the player that it is on a slower one.

A laptop with a separate card draws on that card, not on the graphics built into its processor (RHI-59). It is faster
and uses more battery. `--adapter NAME` (any part of the name) or `ClientDesc::adapter` puts another card first, and the log
lists every card and says which one draws. A player whose first start was on the built-in chip keeps the quality preset saved
then: the game does not raise it by itself, so offer them the automatic choice again.

Put that file beside a 3D game that may run on Direct3D 12. Windows' own compiler took minutes over some of
the engine's shaders (RHI-58), and the newer one a few seconds. Both were measured in Wine on slow cores, not yet on real
Windows, and nobody has checked that the engine draws the same with the newer one.

Direct3D 12 compiles every shader again at each start. `rhi.dx12_shader_cache` keeps what Windows' own compiler made on
disk (RHI-54); it does nothing beside `dxcompiler.dll`. It is off, because it has only run in Wine: turn it on in your
game's settings and try it on real Windows computers before you ship it. Wine's own `d3dcompiler_47.dll` cannot compile the
engine's shaders, so there Direct3D 12 needs Microsoft's file beside the game and
`WINEDLLOVERRIDES=d3dcompiler_47=n`; Vulkan needs neither.

## Screenshots after play

`ClientArgs` gives every game's window these flags (`euc_client::CLIENT_USAGE`):

- `--shot PATH` alone: one settled screenshot, which the game draws (the starters' scenes do), then quit.
- `--shot PATH --shot-at N`, or `--shot PATH@N`: frame `N` of an offscreen run, counting from 0. Frames step 1/60 s apart, so the same frame shows the same thing every run. Repeat `--shot` with its own `@N` for several shots in one run; the run ends after the last.
- `--film DIR@FROM-TO/EVERY`: every `EVERY`th frame from `FROM` to `TO`, saved as `DIR/frame_00120.png` and so on (leave out `/EVERY` for each one). The game plays every frame but draws only each picture's and the 8 before it, so a long run is quick without a GPU.
- `--shot-warm N`: how many frames to draw before each shot or picture; `all` draws every one, which `--shot` does by itself. GPU particles move on only in drawn frames, so film those with `all`.
- `--hear FILE.wav@SECONDS`: the first seconds of sound an offscreen run plays, up to 300, saved as a WAV. The run ends when it is saved.
- `--record FILE.mrec`: save this run's input when it stops, such as while you play to a state in a window.
- `--replay FILE.mrec`: feed that recording from frame 0, one sample a frame, so the game reaches the same state without an autopilot of its own.

```bash
cargo run -p my_game -- --record menu.mrec
cargo run -p my_game -- --replay menu.mrec --shot title.png@0 --shot options.png@240
cargo run -p my_game -- --replay menu.mrec --film out/menu@0-600/30
```

A game's `start` and `frame` need nothing for these: the client counts frames, takes the shots and feeds the input. A game that reads the wall clock rather than `Client::time` will not repeat.

## Type paths

The engine names a reflected type by its path, `TypeInfo::path`: the world, snapshots,
replication and the agent tools key it that way (ECS-22). By default the path is
`my_game::module::Type`, so renaming the crate or the lib target, or moving or renaming a module,
changes it. Pin the types that your saves, level files or replicated builds depend on:

```rust
#[derive(Reflect)]
#[reflect(path = "my_game::Health")]
struct Health { current: u32 }
```

A pin is two or more `::`-separated identifiers ending in the type's name. Tools and lookups still
accept the short name (`Health`) while no other reflected type has it. The rules are in the
reflection spec's "Type paths" section.

`FieldInfo::type_info` and `TypeInfo::element` are `euc_reflect::TypeRef` since SCRIPT-17; read them with `field_type` and `element_type`, and build them with `with_type_info` and `with_element`.

## Network telemetry

The engine's networked hosts step the network telemetry drivers themselves (KERN-35), once a tick
after the endpoint's poll, with what that poll produced:

- **Client.** `euc_client::NetClientLoop` (the client's `net` feature, on by default) connects
  with the connect token online services hand the player, runs transport, replication and netcode
  on a headless kernel app, and keeps a `ClientNetTelemetry` beside the connection. Call its
  `frame` once a frame with `Client::telemetry` and `quit` when the game quits, which closes the
  connection and reports `net.disconnect`. It reports the connect, a sample at
  `telemetry.perf_hz` with netcode's `PredictionStats` and `InterpolationClock`, and the
  disconnect; the reporter checks consent itself. Call `NetReporter::session` on online session
  start and end.
- **Dedicated server.** `euc_server::DedicatedServerHost` (the `euc_server` crate, side `server`; KERN-38: the old `euc_telemetry::DedicatedServerHost` path and telemetry's `server_host` feature are gone, so depend on `euc_server` at the same `rev` as your other engine crates) runs the
  server on the kernel's server tick loop with its endpoint, replication's and netcode's server
  plugins and its local seats. It opens the server's `TelemetryClient` under the operator's
  `telemetry.*` configuration with `SessionId::for_this_run()`, never the online session id, and
  steps a `ServerNetTelemetry`, which sends `net.server` once a second. The game binds the
  endpoint with its own key, sets the telemetry's uploader through `telemetry()`, and adds its own
  callbacks through `app_mut()`.
- **Your own host.** A game that runs its own endpoint instead steps the drivers the same way:
  `ClientNetTelemetry::step` or `ServerNetTelemetry::step` once a tick after its
  `Endpoint::poll`, with euc_telemetry's `net` feature on (it adds no async runtime).
- **Online errors.** Send a failed call from the game's own online code with
  `euc_client::report_online_error`. The engine's game client reports profile roaming's failed
  online calls itself, through `ProfileRoaming::step_reported`.

`euc_gameplay_net` cannot call these, because it sits below telemetry in the engine's layers.

## Smoke

Spawn smoke that blocks sight on the server with `euc_gameplay::spawn_sight_blocker`, or
`euc_gameplay_net::make_networked_smoke` for networked smoke; a `SightBlocker` cannot be built any
other way. At most 64 are live at once (from spawn until the volume ends, including smoke that has
not started yet), which is the most VFX can draw. A spawn past that returns
`GameplayError::TooManySightBlockers`, adds nothing, and is counted in `SightBlockerStats`: decide
what the throw does, for example fizzle with feedback to the thrower, or refund the grenade. A spawn
must not start before the current tick (`SmokeStartsInThePast`). Give networked smoke a `NetClass`
relevant at least as far as anyone can see it; smoke a client never receives is not drawn there,
while the server's sight still stops at it.

## Camera shake settings

A windowed client that installs `FramePresentationPlugin` hands the player's shake settings to it
with one line, after it builds the client:

```rust
let feed = frame_presentation.shake_settings();
client.on_settings_applied(move |get| feed.publish_from(get));
```

The client then publishes at start and after every settings change, and the next frame draws the
new shake (GAME-52). A game that applies settings itself calls `ShakeSettingsFeed::publish_resolved`.

## Joints with six ways

`JointKind::D6` is for what no other kind is: a strut with a spring, a crane, a motor, a seat on rubber. Each way along and
about the axes of `frame_a` is `Locked`, `Limited` or `Free`, and `drive` holds springs and motors in those that are not
locked:

```rust
let up = AxisDrive { stiffness: 20_000.0, damping: 2_000.0, max_force: Some(5_000.0) };
let kind = JointKind::D6(Box::new(D6Desc {
    linear: [AxisMotion::Locked, AxisMotion::Free, AxisMotion::Locked],
    angular: [AxisMotion::Locked; 3],
    drive: Some(JointDrive { linear: [AxisDrive::default(), up, AxisDrive::default()], ..JointDrive::default() }),
}));
```

- Move it with `PhysicsWorld::set_joint_drive`, or by the drive in the entity's `Joint`: a new `position` or `rotation` for a
  spring, a new velocity for a motor. Give the drive again for each tick that is simulated again after a rewind.
- Always give a motor a `max_force`. One without pushes as hard as it takes, through anything.
- A motor does not keep its bodies awake. A slow one, or one that starts slowly, stops for good when they fall asleep, so give
  them `can_sleep: false`.
- For a wheel that steers and spins, join a hub to the car and the wheel to the hub. One joint cannot tell the two turns apart
  past half a turn. For the same reason leave no way of turning free beside one that is limited and one that is locked: today's
  step jams it.
- `stiffness_hz` and `damping` of a limit do nothing yet: today's step holds every limit hard.

## Joints that break

A joint breaks at the newtons of `JointDesc::break_force` and the newton metres of `break_torque`. Before PHYS-63 it
read only a quarter of its load at the default four substeps (one part in as many as there are substeps, in general),
a rope (`JointKind::Distance`) never broke by force, and a hinge at its limit or a welded arm told little of its load.
When a game moves its pin past that:

- To have a joint break where it did, give it **four times** the old number (the old number times the substeps).
- For a rope, a hinge at its limit and a weld with a lever, the old number says nothing. Start from the load.

What hangs still pulls by its mass times 9.81. What is caught in a fall pulls far more, about its mass times its speed
over the tick: 10 kg that falls 1 to 1.4 m onto a rope, 98 N at rest, pulled 1,400 to 3,100 N. The backend's step reads
such a blow in its last substep only, and tells anything from next to nothing to four times too much (as many times as
there are substeps), by where in the tick it falls. So do not count on a joint to break, or to hold, at a given blow. A
steady load is told right.

## Shipping builds

A shipped binary keeps no folder of the machine that built it, and its crashes read as a
function, a file and a line once ingest has the build's symbols (TELE-06, TELE-20). Cargo
profiles do not pass from the engine to a game, and Cargo's `trim-paths` is not stable on the
pinned toolchain, so the game's shipping build sets three things itself:

- **The profile.** Build in release with the engine's `client-ship` or `server-ship` settings
  (`engine/ci/profiles.ron`): thin LTO, `debug = "line-tables-only"` and `strip = false`. The
  line tables cost the shipped binary nothing: `euc-package` publishes them and strips them.
- **The remap.** Every build-machine folder rustc or a C build script sees goes through
  `--remap-path-prefix` (in `CARGO_ENCODED_RUSTFLAGS`) and `-ffile-prefix-map` (in `CFLAGS` and
  `CXXFLAGS`, with `CC_SHELL_ESCAPED_FLAGS=1`; for an MSVC target, as `/clang:-ffile-prefix-map`
  with `CC` and `CXX` set to `clang-cl` and `CMAKE_GENERATOR` to `Ninja`, both of which must be on
  `PATH`): the home folder to `/home`, `RUSTUP_HOME` to
  `/rustup`, `CARGO_HOME` to `/cargo`, the game's workspace to `/build` and a set
  `CARGO_TARGET_DIR` to `/target`, least specific first. The folders differ per machine, so the
  flags are worked out at build time, not written in `.cargo/config.toml`.
  `euc_build::BuildProfile::plan` with `BuildPaths` gives exactly these flags and arguments; a
  game's own build tool can call it, or copy what `cargo run -p xtask -- build --profile
  client-ship --dry-run` prints in the engine. With the remap, a panic names the game's files
  as `crates/game/src/lib.rs` and the engine's as paths under `/cargo/git/checkouts/`.
- **The pack.** `euc-package package ... --symbols <store> --debuginfo` publishes the symbol
  table and the unstripped file to the store before it strips the binary. Without
  `--debuginfo` a crash still reads as function names, but not as files and lines. The pack
  refuses a binary that still holds a folder of the build machine.

Ingest reads the lines with telemetry's `debuginfo` feature (`SymbolIndex::from_store`).

## Engine changes a game needs

A game records the engine changes it needs in its own `docs/engine-improvements.md`. Each note
says what the game needed, what it did instead, and what the engine could offer. The engine's
build plan takes them from there.
