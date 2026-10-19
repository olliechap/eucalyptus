# Technical

Status: Decided

Decided by Claude on 2026-10-16. Ollie, the project owner, handed every game decision for *Sky Pool Drop* to Claude. The source is [phase 2](../../../../docs/game-engine/roadmap/phase-2-sky-pool.md); this design fills what that page leaves open. It does not touch the bible in `docs/game/`, which stays Open.

## Where it lives

- `engine/games/sky-pool-drop/`: the `sky_pool_drop` crate. Its library is the game plugin (rules, rounds, scoring, the crowd, the HUD and menus); its binary `sky-pool-drop` is the game client.
- `content/`: meshes, textures, sounds, the scene, the game's own tuning (`tuning.ron`, cvars named `spd.*`), the visual-script graphs, UI layouts and strings. Every third-party file is listed with its source and licence in `content/CREDITS.md`. Generated files carry `Origin::Generated` and wait for approval on the task board.
- `config/`: the game's values for engine settings, one `<module>.ron` per module. The settings check reads every file here as module settings, so the game's tuning is not here.
- `docs/`: this design and `engine-improvements.md`.

## Engine use

| Need | Engine module |
|---|---|
| Troy's moves, checkpoints, saves | Gameplay framework v1 (walk, jump, vault, ladder, climb, slide; beam and fall values from `tuning.ron`) |
| Collisions, the water volume, landings | Physics v1 (scene queries, trigger volumes, the character controller) |
| Wind | Time and weather (`WindField`), read by movement, audio, the camera and environment rendering |
| Tier gates, the wind schedule, the landing call | Visual-script graphs in `content/scripts/` |
| The crowd | Behaviour S (crowd score) and navigation S (deck navmesh) |
| The camera beat | Narrative S |
| Sound | Audio: buses for wind, crowd, effects and UI; height and wind drive the wind bed |
| Menus and HUD | UI runtime v1 and player settings v1 |
| Pictures | Renderer, materials, lighting (sun, cascaded shadows, the night's work lights), environment (sky, fog), post (tonemap, bloom), VFX (splash, dust) |
| The window, its frames, the player's settings, input and sound devices, screenshots | The game client (`euc_client`), with the game's session, scene, camera, HUD and sounds on top |

## Run and check

From `engine/`: `cargo run -p sky_pool_drop --release` plays the game; `cargo test -p sky_pool_drop` runs the rules tests and the traversal bot, which must land every round.

## Targets

The phase 2 targets apply: 60 fps at 1080p on PC min, round restart under 3 s with no hitch over 33 ms, 67 ms input to first motion at most.
