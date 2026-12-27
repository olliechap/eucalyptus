# Start a 3D third-person game

This page builds up a small 3D game: a character that walks, runs and jumps, a camera that follows
it, and an enemy that finds its way round the walls. The whole of it is one file you can run and
copy from, [`examples/third_person.rs`](../../engine/crates/core/euc_client/examples/third_person.rs)
in `euc_client`. From `engine/`:

```bash
cargo run --release -p euc_client --example third_person
cargo run --release -p euc_client --example third_person -- --shot yard.png   # no window needed
```

Read [Start a game](start.md) first for making the repository, pinning the engine and the shape of a
game. The `3d_third_person` template of `games_create` has no starter code yet: its game's plugin
loads and does nothing, so start from the example. The other 3D pages go further into each part:

| I want to… | Page |
|---|---|
| Follow, aim, shake and cut the camera; first person | [3D camera](camera-3d.md) |
| Load a character model, animate it, change how it moves | [3D characters](characters-3d.md) |
| Light the scene, set the sky, fog and exposure | [3D lighting](lighting-3d.md) |
| Path an enemy, a crowd, or round things that move | [3D navigation](navigation-3d.md) |

## Which crates

A 3D game keeps `euc_client`'s default features (a 2D game turns them off). `ClientDesc::new` is a 3D
client; only `two_d()` changes that. Beside `euc_client`, the example uses:

| Crate | For |
|---|---|
| `euc_ecs` | The world that holds everything that moves |
| `euc_physics` | Collision, and drawing between ticks |
| `euc_gameplay` | Pawns, movement, the follow camera, respawning |
| `euc_animation`, `euc_char_render` | Posing a skinned body, and drawing it |
| `euc_nav`, `euc_nav_build` | The enemy's paths, and the navmesh they run over |
| `euc_lighting`, `euc_materials`, `euc_renderer` | The sun, the paint and the blocks |

## The world

Install the plugins in this order, because each reads what the one before writes:

```rust
let mut world = World::new(WorldDesc::default());
world.insert_resource(SimJobs(client.jobs().clone()));     // one job pool for the process
PhysicsPlugin::new(PhysicsWorldDesc { deterministic: true, ..Default::default() }).install(&mut world)?;
GameplayPlugin { respawn: RespawnRules { kill_height: -10.0 } }.install(&mut world)?;
AnimationPlugin { config: AnimConfig::default() }.install(&mut world);
euc_client::install_character_poses(&mut world);           // animation's poses reach the drawing
```

One metre is one unit, +Y is up, and yaw 0 looks along -Z and grows to the left. Solid level geometry
is an entity with a `WorldTransform` and a `Collider`. `euc_gameplay::harness::GreyboxBuilder` makes
boxes, ladders and checkpoints for a first level. Collision and drawing are separate: a collider draws
nothing, so the example makes both, and the navmesh, from one list of blocks.

## The player

`spawn_player` makes two entities. The **pawn** is the body: a capsule with a `WorldTransform` at its
feet. The **controller** is whoever steers it. Every tick, write a `ControllerInput` holding a
`MoveIntent` on the controller, and gameplay moves the pawn. An enemy is the same two entities with
`ControllerKind::NpcBrain`, so it walks, climbs steps and collides just as the player does.

```rust
let (controller, pawn) = spawn_player(&mut world, PlayerId(1), ControllerKind::LocalHuman,
    MovementParams::default(), feet, yaw)?;
world.insert(controller, CameraRig::default())?;            // the follow camera
```

`intent_from_actions` turns bound actions into the intent. It reads the actions named `jump`, `sprint`,
`crouch`, `fire`, `aim`, `reload`, `use` and `melee`, and either four `move_*` buttons or one 2D move
action, which you name in `IntentBindings::move_axis`. Mouse look is not an action: put a `LookLatch`
in `client.input.runtime.look`, and it reads the mouse as late as it can before each frame.

## The frame

The simulation runs at a fixed rate and the screen does not, so a frame runs the ticks that are due and
then draws between the last two. The order matters:

```rust
let dt = client.begin_frame();
client.input.sample(false);                                  // true while a menu has the input
let ticks = client.play_ticks(clock.advance(f64::from(dt)));
for _ in 0..ticks {
    poses.record(&mut world);                                // TickRecorder: poses before the tick
    aims.record(&mut world);                                 // PresentationRecorder
    let view = client.input.runtime.look.as_mut().unwrap().cut();   // the look this tick uses
    let intent = intent_from_actions(client.input.map(), PLAYER, &bindings, view.yaw, view.pitch);
    world.insert(controller, ControllerInput(intent))?;
    world.run_schedule();
}
publish_tick_alpha(&mut world, clock.alpha(), ticks, ticks); // how far to the next tick
let input = &mut client.input;
let look = input.runtime.late_latch(&mut input.raw, now_ns());
presenter.present(&mut world, dt, look.map(|view| (PLAYER, view)));   // FramePresenter: the camera
world.run_label(ScheduleLabel::Extract);
client.renderer.extract(&world);                             // moves what the world draws
let view = *world.get::<CameraView>(controller).unwrap();
client.render(&Camera::new(view.position, view.rotation, view.fov_deg.to_radians()), None)?;
```

What goes wrong when a line is missing:

| You see | Missing |
|---|---|
| Characters and the camera stutter at high frame rates | `TickRecorder::record`, or `publish_tick_alpha` |
| The camera never moves, and a warning after a second | `FramePresenter::present`, with `CameraPresentation::Frame` in the world |
| The camera turns in steps of a tick | The `CameraPresentation::Frame` resource |
| Characters stand where they started, or do not show | `run_label(Extract)`, or `renderer.extract` |
| A character slides about in its rest pose | `install_character_poses`, or the pawn has no `Pose` and `AnimGraphInstance` |
| The mouse does nothing in a window | `client.capture_cursor(true)`, in `Game::start` and when focus comes back |

## Starting up, and when something goes wrong

| Need | Use |
|---|---|
| A window that answers while the graphics card's programs are built | Nothing: `run` does it, with a plain bar after a third of a second. `ClientDesc::loading_bar` turns the bar off, and `ClientDesc::loading` is told the stage and how far it is |
| A game that loads much at the start | `run_in_steps` in place of `run`: each step does a part of the work and returns `MakeStep::NotYet { fraction, line }`, the last `MakeStep::Done(game)`. The window answers between two steps, so keep each under a tenth of a second or so. The line shows over the bar in `ClientDesc::loading_font`, a font file of your own |
| Full screen from the first loading picture, when your game keeps that choice itself | `ClientDesc::fullscreen: Some(true)`. Leave it `None` when players choose on the engine's display settings |
| What the engine reported on a player's computer | `<program>.log` in the logs folder (`ClientDesc::log_file`, on by default; `diag.log_dir` moves it), with the file of the last run that reported something beside it. `ClientDesc::log_hook` hands you each line |
| A very sharp screen that is too much for the graphics card | `r.post.max_output_height`, such as 1440: the finished picture is drawn no larger and then enlarged. Lay out with `client.size()` and `client.ui_scale()` |

## What a material costs

- Each material adds a draw for each mesh and level of detail it is on, and each side of a mirrored or two-sided one.
  A mesh used 100 times with one material is one draw; with ten materials it is ten.
- So share materials: give a mesh vertex colours ([Shapes](shapes.md)), or put several pictures on one sheet, before
  you make a material for each colour.
- `renderer.feature_counters("materials.surface")` has `raster.draws`, the most draws the materials made in the last
  frame. The log says so once when it passes 4,000.
- `ClientDesc::pipeline: PipelineKind::VisBuffer`, or `"r.pipeline": "visbuffer"` in the game's saved settings, draws
  the solid things once for all materials. Try it when a scene has many materials, and compare on a real graphics card.
  Cut-out (`Masked`) materials are still drawn one at a time there, each with its own things only. A browser or a
  device that cannot do it draws the usual way.

## Test it without a window

Keep the simulation in a type of its own with no client in it, as the example's `Yard` is. Its tests
then walk the player, let the enemy catch them and check that the same input gives the same
`World::state_hash`, on any machine. One more test draws the game with `Client::headless_for_test` and
pushes a key and mouse motion through `Client::push_input`. [Checking frames](checking-frames.md) has
the rest.

## Next steps for a real game

| Need | Use |
|---|---|
| Models in place of boxes | `Client::spawn_scene` for scenery ([3D lighting](lighting-3d.md#put-models-in-the-scene)); [3D characters](characters-3d.md) for people |
| Doors, pickups, talking | `Interactor` on the player's pawn and `Interactable` on the thing, with `CombatPlugin` installed |
| Health, damage, hit zones | `AttributeSet`, `DamageTaker`, `HitZoneCollider` (`CombatPlugin`) |
| Guns | `euc_gameplay_weapons` |
| Enemies that see, hear and decide | `euc_behavior` brains with `BotsPlugin` ([3D navigation](navigation-3d.md#give-an-enemy-a-mind)) |
| Checkpoints | A `Checkpoint` on a sensor collider; put a `RespawnRequest` on a pawn to send it back |
| Riding an animal | `Mountable` |
| Saving the world | `euc_gameplay`'s save system: mark entities `Persistent` |
| Menus and a HUD | [UI](ui.md), which draws over 3D the same way |

## Not built yet

- Starter code for the 3D templates of `games_create`.
- Vehicle seats over the network (GAME-73; on one machine they are built: [Driving](driving.md)), race starts (GAME-74), and a spawn system (GAME-19).
