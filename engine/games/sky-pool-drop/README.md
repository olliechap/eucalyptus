# Sky Pool Drop

Climb the tallest crane on Skeleton Row, walk out over the drop in the wind, and jump for the Sky Pool on level forty.

`sky_pool_drop` is the second Eucalyptus game. The design is in [`docs/`](docs/), decided by Claude on 2026-10-16 because Ollie handed it the game's decisions. Later decisions go in [`docs/decisions.md`](docs/decisions.md). Engine changes the game needed, made or still wanted, are in [`docs/engine-improvements.md`](docs/engine-improvements.md).

## How to play

### Build and run

You need Git and Rust. Install Rust with [rustup](https://rustup.rs/); `engine/rust-toolchain.toml` picks Rust 1.99 for you. The first build takes a while. Play the release build, because the debug build is slow.

**Windows** (PowerShell, with the Visual Studio C++ build tools that rustup offers to install):

```powershell
git clone https://github.com/olliechap/eucalyptus
cd eucalyptus\engine
cargo run --release -p sky_pool_drop
```

The game draws with DirectX 12 or Vulkan.

**macOS** (with the Xcode command line tools: `xcode-select --install`):

```bash
git clone https://github.com/olliechap/eucalyptus
cd eucalyptus/engine
cargo run --release -p sky_pool_drop
```

The game draws with Metal.

**Linux** (Debian or Ubuntu package names):

```bash
sudo apt install build-essential pkg-config libxkbcommon-dev libwayland-dev \
  libasound2-dev libudev-dev libxkbcommon-x11-0 mesa-vulkan-drivers
git clone https://github.com/olliechap/eucalyptus
cd eucalyptus/engine
cargo run --release -p sky_pool_drop
```

ALSA (`libasound2-dev`) is for sound and udev (`libudev-dev`) is for gamepads. The game needs a Vulkan driver. With no sound device it plays silently.

The build puts the game at `engine/target/release/sky-pool-drop` (`sky-pool-drop.exe` on Windows). Run from the repository, it reads `engine/games/sky-pool-drop/content/`. A packaged build reads the cooked `content/content.mpak` beside the executable, or in `Contents/Resources/content` inside a macOS app bundle, with the content's licence texts and credits in `content/notices/`. Both load through the engine's game client with the same calls. Set `SPD_CONTENT=<path>` to point the game at another copy: a cooked `content.mpak`, a folder that holds one, or a content folder. Progress and best scores save to the platform's save folder for `sky-pool-drop`. A packaged build also carries the PSO payload in `pso/` (written by the engine's `cargo run -p mer_materials --bin mer-materials -- pso-payload --out <dir>`); on first launch, and after a driver change, it compiles those pipelines before the first frame (`mer_package::prewarm`) and records that it did in the platform's cache folder for `sky-pool-drop`.

### Command line

| Flags | What they do |
|---|---|
| (none) | Open the game at the title screen |
| `--round N` | Start straight into round N (1 to 4), from the hoist |
| `--size WxH` | Window size, such as `--size 1920x1080` |
| `--silent` | No sound |
| `--headless --bot` | No window: the traversal bot plays every round and prints each score. `--round N`, `--checkpoint`, `--seed N` and `--workers N` narrow it |
| `--shots DIR` | Open the window, let the bot play (every round, or `--round N`) and save screenshots of each round's key moments to `DIR` |
| `--pie` | Run for the studio's Play, which passes it with `--pie-mode standalone` (the window, as with no flags) or `--pie-mode simulate` (no window: the bot plays every round, or `--round N`, and the studio pauses, steps and stops it). The game reports its state on stdout and reads the studio's commands on stdin. Simulate keeps progress in memory |

Pass flags after `--`, for example `cargo run --release -p sky_pool_drop -- --round 3`.

### Controls

| Action | Keyboard and mouse | Gamepad |
|---|---|---|
| Move, or steer in a fall | W A S D or the arrow keys | Left stick |
| Look | Mouse | Right stick |
| Ride the hoist, grab a ladder, climb | E or left mouse button | X (Xbox) / Square (PlayStation) |
| Jump; in a fall, hold to tuck (fall faster, drift less) | Space | A / Cross |
| Crouch (halves the wind's push on a beam); in a fall, hold to spread (fall slower, steer harder) | C or Left Ctrl | B / Circle |
| Run | Left Shift | Left stick click, or LB / L1 |
| Pause | Esc | Start / Options |

In menus, move with the arrow keys or the D-pad. Choose with Enter, Space, A or a mouse click. Go back with Esc or B.

Space or A skips the camera beat at the top of tier three. Once you have landed a round, holding E (or X) in the hoist runs it at double speed.

### A round

Each round starts in the hoist cage at the crane's foot.

1. Ride the hoist up the mast.
2. Climb the ladder to the round's tie-in or the jib. Your grip meter drains as you climb. When it is empty, Troy hangs until some grip comes back.
3. The top of the ladder is a checkpoint.
4. Walk out along the beam with the wind pushing sideways.
5. Jump whenever you choose, and steer for the pool on level forty.

Land in the water and the judges hold up their cards. Land anywhere else and you are back at the checkpoint within three seconds. The pause menu can send you back to the checkpoint or restart from the hoist.

The score is out of ten, to one decimal. A jump loses up to 4 for distance from the pool's centre line, up to 3 for horizontal speed at entry, and up to 3 for tilt from upright. Landing a round unlocks the next one. The game is finished when you land the night run. The best score for each round is saved.

| Round | What it asks |
|---|---|
| Tier one | Ride to the low landing, climb to the lower tie-in, walk it to the end and jump for the pool. A light breeze, mid-morning. The game teaches each move the first time you need it. |
| Tier two | A longer ladder: rest when your arms give out. Walk the upper tie-in into an 8 m/s crosswind and jump. Midday. |
| Tier three | Climb to the slewing platform and up to the jib. Walk the top chord into a 13 m/s wind and drop off the side. Gusts come with a warning. Late golden afternoon. |
| Night run | The same climb in the dark, with the trolley further out and the pool lit from below. A ten gets the crowd's "TEN!" call. |

## Content

Everything the game loads at run time is in `content/`:

- the scene and tuning;
- scripts and sequences;
- UI strings and theme;
- sounds and their bank;
- particle effects (the splash and the slab dust);
- meshes, textures and fonts.

`content/CREDITS.md` lists where each asset came from and its licence. A package carries this folder cooked into `content/content.mpak`, with `CREDITS.md`, the licence texts and `assets.json` beside it in `content/notices/`.

### Scene format

`content/scenes/skeleton-row.ron` is the one scene. Units are metres, with y up, x east and z south. The file holds `version`, `name`, `pieces` and `markers`.

Each piece has:

- `name`, which must be unique;
- `surface`, one of:
  - `Slab`: hard ground, where a fast landing is a slab;
  - `Water`;
  - `Beam`: a narrow walkable top with wind push and edge falls;
  - `Ladder`;
  - `Footing`: walkable steel or furniture;
  - `Hoist`;
  - `Checkpoint`;
  - `Mast`: the lattice, climbable on every face;
- `tags`, free labels such as `crane`, `deck`, `walk` or `round:2` (the client picks a piece's look from them). A `lattice` box is drawn as open steel, and the camera passes through it instead of pulling in against its outline;
- `shape`, one of:
  - `Box(min, max)`;
  - `Beam(from, to, width, depth)`, with `from` and `to` on the top centre line;
  - `Capsule(a, b, radius)`;
- optional `yaw_deg`, a turn about +Y for boxes (a ladder's climber stands on its local +Z side);
- optional `checkpoint: Some((id, respawn, yaw_deg))`;
- optional `mover: Some("hoist")` or `Some("trolley")`, for pieces the game moves.

Markers are named points, each with an optional `yaw_deg`. The game reads these markers:

- `hoist.cage`;
- the landings;
- `pool.centre`;
- the crowd's gathering points: `crowd.unit`, `crowd.bar` and `crowd.pool_edge`;
- `neon_dirt`.

`content/tuning.ron` holds every number the design names: moves, wind, fall, scoring, crowd and timings.

## Checks

From `engine/`:

```bash
cargo test -p sky_pool_drop
cargo run -p sky_pool_drop -- --headless --bot
```

The tests check that:

- every round lands from the hoist;
- every round lands from its checkpoint;
- a miss respawns at the checkpoint within three seconds;
- replays match across worker counts.

The engine's verification gates in `verify/gates/sky-pool-drop.ron` also check the game. Before a change merges, the bot plays each round on its own (`--headless --bot --round N`), and a round that does not land files a finding. Each night, every round runs with `--shots` at 640x360, and each screenshot is compared with its approved golden for that machine's GPU. Run them by hand from `engine/`:

```bash
cargo run -p mer_verify --bin mer-verify -- run --trigger nightly --only gate.golden.sky_pool_drop.tier1
```

A shot with no golden, or one that changed, fails until a person approves it: `mer-verify golden propose-shots` proposes a run's shots on a task, and the studio's Goldens page approves them once that task is done.

## Made with the new-game questions

Made on 2026-10-16. The answers:

- 3D;
- third person;
- one player;
- one scene;
- mid-range PCs;
- Windows, Linux and macOS.

Players start at the medium quality preset. That is `settings.preset` in `game.ron`, which waits until the engine reads it.
