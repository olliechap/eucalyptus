# Handoff: where Eucalyptus and Pokered stand

Written 2026-10-20 for whoever picks the work up next. `main` holds everything described here;
there is no work left uncommitted on this machine. The previous four parallel workers ran out of
API credit part-way through; their branches were committed, merged into `main`, built, tested and
pushed.

- **Repository:** the Eucalyptus Engine, Rust 1.99, crates prefixed `euc_`.
- **The game in the repo:** `engine/games/pokered`, a reimplementation of the pret/pokered
  disassembly. Its content is **not** in the repo: players make a data pack from their own clone.
- **Local CI:** `cargo run -p xtask -- ci` passes on Windows. The `ERROR: SymInitialize ...` lines
  are noise from Tracy; `helper_that_fails` in `euc_verify` is an `#[ignore]`d fixture, not a real
  failure.

## Update 2026-10-22: the build plan, M0 and part of M1

- **The plan is `docs/game-engine/build/`.** Every module has a build spec that breaks its
  remaining work into work packages (WPs) with a milestone (M0 guardrails, M1 v1 debts, then the
  3D slice and multiplayer), a size, dependencies and a status. `cargo run -p xtask -- plan
  --ready` lists what can start. An implementer sets a WP to `review`; a person marks it `done`.
- **Done and merged (status `review`):** all of M0 (server-safe sim crates, determinism lints, the
  determinism step in `xtask ci`, deterministic navigation containers, the ECS headless test) and
  M1's MEM-02, KERN-02 to KERN-06, KERN-08, MATH-01, MATH-02, DIAG-01 to DIAG-03, TELE-01 and
  BUILD-03. PRs #45 to #47 describe each package and the choices to check.
- **CI is local.** The account has no GitHub Actions minutes, so `.github/workflows/engine.yml`
  runs only from "Run workflow". `cargo run -p xtask -- ci` must pass before anything merges.
- **Blocked on a person:** SET-02 needs the reference GPU. Later milestones wait on the zstd,
  OpenUSD and DirectStorage licence decisions, console SDKs, and signing certificates.
- **Next:** the rest of M1, starting with REFL-01 to REFL-03, ECS-02, ECS-03 and ECS-05 (typed
  queries, then parallel waves), and REND-01 (move the renderer onto `euc_math` matrices).

## Getting going

```powershell
# Rust 1.99 comes from rust-toolchain.toml. Keep build output out of OneDrive and small:
$env:CARGO_TARGET_DIR='C:\euc-target'
$env:CARGO_PROFILE_DEV_DEBUG='0'
$env:CARGO_INCREMENTAL='0'

# A data pack (outside the repo; never commit it). Needs a pret/pokered clone:
cd engine
cargo run -p pokered --bin pokered-import -- <path-to-pokered-clone> C:\pokered-data
$env:POKERED_DATA='C:\pokered-data'

cargo run --release -p pokered -- --data C:\pokered-data   # play
cargo test -p pokered                                      # with POKERED_DATA set
cargo test -p pokered --test slice                         # bot plays the demo
cargo run -p euc_editor                                     # the studio
cargo run -p xtask -- ci                                    # fmt, clippy, all tests, determinism, checks
```

`PACK_FORMAT` is **3** (story layer). Packs made before this handoff are older (the user's Desktop pack is format 1) and must be re-imported. The importer is deterministic; the same clone gives the same pack. The old
`C:\Users\ojcha\OneDrive\Desktop\pokered-data` on this machine is stale — regenerate it. A
format 3 test pack from the clone at `%TEMP%\opencode\pokered` is at `%TEMP%\opencode\pack-story`
on this machine; it is not part of the repo.

Controls: arrows to walk, Z/A for A, X/B for B, Enter for Start, Right Shift for Select, F2 or
Select toggles the voxel view, Esc quits. Options in the start menu cover text speed, battle
animation, battle style, widescreen, run speed and the view; they are saved with the player's
settings.

## What is built and working

### The engine phases 1 and 2

All modules are at their phase-1/2 levels except the debts recorded in `progress.md`. The phase 1
and 2 games (*Two-Up*, *Sky Pool Drop*) were removed in October 2026; their phase plans remain in
`docs/game-engine/roadmap/` as the definition of each module's level.

Recent engine additions from the Pokered work:

- `euc_tilemap`: tilesets, flags, animations, metatiles, layers, patterns.
- `euc_renderer`: pixel canvas, whole-pixel scaling, bitmap fonts, and an overlay mode that draws
  the canvas over a 3D world.
- `euc_client`: 3D, 2D, and **2D over 3D** (`ClientDesc::two_d_with_world()`), plus launch options
  so Play can pass a game's data and arguments.
- `euc_voxel`: height-field meshes, oblique boxes for buildings, sprite figures, pixel material.
- `euc_audio`: a Game Boy-style chip synthesiser (`chip.rs`) and sequencer (`sequencer.rs`) with a
  versioned RON song format. Pokered imports 45 songs, 161 effects and 154 cries from its clone.
- `euc_gameplay::grid`: grid movement; `euc_ui`: dialogue text boxes, menus, name entry;
  `euc_narrative::dialogue`: text boxes.

### Pokered: the demo up to the first gym

A new game is playable from the title screen to beating Brock and receiving the Boulder Badge.
`engine/games/pokered/README.md` is the player's guide. What is in:

- **Story and scripting:** a data-driven map script format (`games/pokered/scripts/*.ron`), event
  flags imported from the disassembly, toggleable objects, coordinated triggers, map-entry scripts,
  NPC walking paths, Oak's walk to the lab, the starter choice and the rival's counter-pick, the
  parcel and Pokédex, Route 2, Viridian Forest and Pewter Gym. The optional Route 22 rival
  battle is wired. The Pewter Museum fee is not wired up as a story beat (the map and text exist).
- **Systems meant to carry the rest of the game:** generic scripts and flags, trainers who spot the
  player within their sight range, show "!", walk over and battle; beaten trainers remember it;
  Pokémon Centers with the healing jingle; Marts with buy/sell menus and prices; PC storage
  (creatures and items); field items (potions, antidotes, repel counter, escape rope, TMs);
  blacking out to the last centre; a trainer card; the naming screen; the options screen; saving.
- **Battles:** all Gen 1 move effects, status conditions, trainer parties, AI tables, prize money,
  experience split, evolution, move learning and forgetting, the party summary, the Pokédex.
- **Music and sound:** map songs, battle music by battle kind, victory music, jingles, sound
  effects and cries, all rendered from the pack.
- **Views:** the classic 160×144 2D view, a 256×144 widescreen 2D view (menus and battle screen laid
  out for the wider canvas), and the voxel 3D overworld with the 2D text boxes/menus over it.
- **Tests:** 63 unit tests and 13 pack-gated slice tests. The headline test
  `the_bot_plays_from_the_title_to_the_boulder_badge` plays the whole demo with the bot. It needs
  `POKERED_DATA`; without it, pack tests skip. `--bot-shots <dir>` saves screenshots at the story
  marks.

Known gaps in Pokered: the story after Brock, field moves, link battles, EXP.ALL, choosing which
creature a potion is for in battle, the Pewter Museum fee, and animated tiles in the voxel view.
The bot's story plan (`src/bot.rs`, `story_plan`) is the reference for how the demo is reached; it is
deterministic.

### Phase 3 work merged in this handoff

These were built by the four workers and are in `main`, tested on their branches and again after
merging:

1. **Networking foundations (`wt/net1`)**
   - New `euc_transport`: the MNP protocol over UDP. Sans-IO connection core with a connect-token
     handshake (stateless cookie), ChaCha20-Poly1305 packets, unreliable, unreliable-sequenced and
     reliable-ordered channels with acks, resends and fragmentation to 256 KB, RTT/jitter/loss and
     bandwidth accounting, delay-based congestion control, UDP and loopback IO, a seeded network
     conditioner, and a kernel plugin.
   - `euc_math`: quantisers, bit packing, deterministic helpers, and an unbiased
     SplitMix-seeded `Rng`.
   - `euc_input`: timestamped `InputFrame`s with a delta-coded bit-packed codec, redundant packs and
     frame recordings.
   - `euc_kernel`: network receive/send phases, `TickTime`, latency-priority hooks.
   - `euc_diagnostics`: the net metrics registry (`euc.net.*`).
   - Tests: transport unit tests, a loopback demo with a server and two clients, a UDP demo, and
     fuzz-style garbage-packet robustness. Docs: transport/math/input/kernel/platform/diagnostics
     spec statuses and `transport.settings.ron` live flags.
2. **Navigation v1 (`wt/ai`)**
   - New `euc_nav_build` for offline baking; `euc_nav` grew a tiled navmesh runtime, `.mnav`
     save/load, sliced path requests (`PathRequests`), an ORCA crowd and debug drawing.
   - Tests: 672-line bake test suite, runtime tests, crowd/requests tests.
   - **Docs are stale:** `docs/game-engine/modules/game-ai/navigation.md` still says much of this is
     "Still to do". The code is ahead of the status paragraph. Remaining v1 items not done:
     watershed/monotone regions with contour tracing (polygons are merged rectangles), the detail
     mesh, a BV-tree (queries scan polygons), stitching tiles together, off-mesh links, navmesh
     raycasts, dynamic obstacles, area costs/filters, lane graphs and flight. No `nav.*` setting is
     live yet.
   - **Behaviour v1 was never started.** `euc_behavior` still has only the crowd score. The PEERS
     edge `euc_behavior -> euc_nav` was removed because nothing used it; add it back when brains
     start requesting paths.
3. **Client-side phase 3 (`wt/client`)**
   - `euc_telemetry` v1: event registry with typed schemas and a lint against personal data,
     consent levels, a batching sink with a ring and disk spool, plain-HTTP upload to a local ingest,
     crash reports read from `euc_diagnostics` with symbolication, crash-free-session figures,
     signed remote config with rollout and kill switch, and a local ingest server. A real TLS
     transport, zstd batches and platform minidumps are still to do.
   - `euc_ui`: the mission HUD set — minimap, crosshair, hit markers, damage-direction arcs, kill
     feed, objective tracker, projected world markers/nameplates, plus a line draw command.
   - `euc_player_settings`: session locks (a session pins settings, shown greyed with the reason),
     look units (cm/360 and DPI), roaming profile export/import, `settings.applied`.
   - `euc_audio`: the competitive cue bar — a spherical-head HRTF for a voice budget, distance
     bands, duck rules with a 3 dB cap, direct-path occlusion from a raycast callback, speed-of-sound
     delay, and an event-to-device latency marker. The device thread is still allocation-free.
   - `euc_post`: sharpening, colour-vision filters, a flash limiter, and competitive profile rules.
   - **Character rendering v1 was not done:** `euc_char_render` still has no `CharacterLodChain` or
     character culling/LOD; its spec's "Still to do" is accurate. The client merge commit message
     mentions "character LODs", but no `euc_char_render` files changed in it.
4. **Pokered story (`wt/story`)**
   - Everything under "Pokered: the demo up to the first gym" above. Pack format 3. New modules:
     `script.rs`, `story.rs`, `menus.rs`; `overworld.rs` gained sight/approach and NPC movement;
     `session.rs` grew the story scenes and save fields; `client.rs` gained widescreen and the
     story-bot screenshots.
   - The worker stopped after the story was built but before the bot could finish; the merge-time
     fixes in `c2e5177` finished it. In particular:
     - wild encounter tables inside `IF DEF(_RED)` / `IF DEF(_BLUE)` blocks were imported with no
       species (Viridian Forest had no wild battles, so the bot ground for two hours). The importer
       now reads Red's branch and the shared lines after it;
     - the bot now stays inside grass while pacing, leaves edge warps outwards, and waits for the
       badge rather than a text box that may already have closed.

### The Studio

- Windows bugs fixed: the World page test now starts from default settings and project picks (so a
  developer's saved `studio.json` can't change it), and the glyph shadow/arc canvas test tolerates
  GPU rounding at texel edges.
- Play can now pass a game's data path and launch arguments, so Pokered can be played from the
  studio with an external pack.
- `docs/studio-proposal.md` holds the proposed GUI changes, wireframes and roadmap for making whole
  games easier. **No decision has been taken on it;** the user said they would recommend changes
  later.

## What is half-built or not started

| Area | State |
|---|---|
| Replication v1 | not started. Build on `euc_transport`; the spec is `docs/game-engine/modules/networking/replication.md`. |
| Prediction and lag compensation | not started (`networking/prediction-lag-compensation.md`). |
| Anti-cheat v1 | not started (`networking/anti-cheat.md`). |
| Online services v1 | not started (`networking/online-services.md`). No dedicated servers, private sessions or accounts. |
| Behaviour v1 | not started. Brain runtime, behaviour trees, blackboard, perception, cover, squads, bots and the arena demo are all still to do. |
| Navigation leftovers | contour/watershed regions, detail mesh, BV-tree, tile stitching, off-mesh links, raycasts, dynamic obstacles, area costs, lane graph; docs status stale; no `nav.*` settings live. |
| Character rendering v1 | not started (LOD chain, culling, skin/eye/teeth shading, blendshapes). |
| Multi-client Play in the Studio | not started (depends on replication). |
| Verification for networking | only transport-level tests; no net soak, server image or 150-player soak. |
| Packaging for servers | not started; the playtest workflow now runs on demand and defaults to Pokered, and Pokered packages carry no content. |
| Pokered story after Brock | not built. The script system and flags are generic; the next towns/gyms are data. |
| Pokered battle leftovers | link battles, EXP.ALL, field moves, choosing a potion's target in battle; some original bugs are deliberately kept (see the battle notes in the game's docs). |

## Where things live

- `engine/crates/networking/euc_transport` — transport; `crates/core/euc_{math,input,kernel,diagnostics}`
  — the phase-3 foundations.
- `engine/crates/game-ai/euc_nav`, `euc_nav_build`, `euc_behavior`.
- `engine/crates/build-ops/euc_telemetry` — telemetry; `crates/gameplay/euc_ui` — HUD and widgets;
  `crates/gameplay/euc_player_settings`; `crates/audio/euc_audio`; `crates/rendering/euc_post`,
  `euc_char_render`, `euc_voxel`.
- `engine/games/pokered/src` — `session.rs` (scenes), `story.rs` (story acts and sight), `script.rs`
  (script format and checks), `overworld.rs` (map, movement, warps, encounters, NPCs), `battle.rs` +
  `fight.rs` + `moves.rs` (`trainer.rs`, `mon.rs`, `evolution.rs`, `learn.rs`), `menus.rs` (party,
  Pokédex, PC, options, trainer card), `sound.rs`, `voxel.rs`, `client.rs`, `bot.rs`, `import/`.
- `engine/games/pokered/scripts` — the story's data. `engine/games/pokered/docs/` — engine gaps and
  game notes. `docs/game-engine/modules/` — every module spec with an Implementation status.
- `progress.md` — the master matrix of modules against phases.
- Worktrees (this machine only, all merged): `C:\Users\ojcha\OneDrive\Desktop\euc-wt\{story,net1,ai,client}`
  on branches `wt/{story,net1,ai,client}`. They are local branches; `main` contains their commits.
  Delete them when convenient. The repositories' build output was kept out of OneDrive at
  `C:\euc-target*`.

## Recommended next steps

1. **Networking, in order:** replication v1 (registry, baselines and deltas, RPCs, relevance,
   ownership), prediction and lag compensation, anti-cheat v1, online services v1. Then wire
   multi-client Play into the Studio and add a net soak to verification. The transport API was
   designed for these; read its spec's "Still to do" and the replication spec before changing it.
2. **Behaviour v1 and its arena demo,** then wire navigation and behaviour together and restore the
   `euc_behavior -> euc_nav` PEERS edge. Fix the navigation spec's implementation status as you go,
   and finish the navigation v1 leftovers above.
3. **Character rendering v1** (LOD chain and culling first), then the cheaper telemetry gaps (TLS
   transport, zstd, minidumps) if a real backend is needed.
4. **Pokered beyond Brock:** each town and gym is more `scripts/*.ron` data plus imported labels;
   the demo's tests are the harness. Keep original content out of the repo, and rebuild packs when
   `PACK_FORMAT` changes.
5. **Studio:** read `docs/studio-proposal.md` and decide the GUI direction with the user before
   large UI work.

## Gotchas

- **Never commit pokered content.** No text, graphics, maps or tables from a clone or a pack; the
  game reads labels from the pack. `pokered-data/`, `pokered-data*.zip` and `/pokered/` are
  gitignored, but don't rely on it.
- **Packs are outside the repo** and are versioned by `PACK_FORMAT` (3). A stale pack fails loudly;
  re-import rather than editing pack files.
- **Pack-gated tests** need `POKERED_DATA`; without it they return early and appear to pass. CI's
  Pokered run needs the variable set.
- **Build output:** OneDrive syncs the repo; keep `CARGO_TARGET_DIR` outside it. Debug info off and
  incremental off keeps the four worktrees from filling the disk (they filled C: twice).
- **Line endings:** `.gitattributes` stores text as LF; `git add --renormalize .` after adding files
  that came from Windows tools.
- **Windows-only test details already fixed:** `euc_package`'s tampered-archive test now marks its
  rewritten zip entries as Unix so modes survive; `euc_verify`'s slow-gate test uses `ping` on
  Windows (there is no `sleep`).
- **The bot:** `story_plan` is deterministic and is the quickest way to check the demo; `walk_grid`
  prints the map and why a goal is stuck. Marks are written by `--bot-shots` and by
  `story_watchers()`.
