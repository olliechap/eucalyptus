# Watching replays

How do I let the player watch a recorded race or match: go to any moment of it, follow anyone, fly round it?

A replication server writes the file (`ReplayDesc`, `ReplicationServer::start_replay`, or the `repl.replay.enabled` setting
with a `ReplayRequest` resource). `euc_gameplay_replay::ReplayViewer` plays it in a world of its own. Only a server records
today: a game that is not networked has no file to watch yet (GAME-79).

```toml
euc_gameplay_replay = { git = "…", rev = "…" }
```

## Set it up

Make a new world, and an app for it, as a client's: the same plugins, scenery and vehicle models, `GameplayNetPlugin` (and
`NetVehiclePlugin`) with `NetSide::Client`, and the same `ReplicationRegistry`. Three things differ:

- **No netcode plugin and no connection.** Nothing is predicted. Physics steps in the world's own schedule
  (`PhysicsPlugin::new` with no step mode).
- **Replication plays.** `ReplicationPlugin::new(NetRole::ReplayPlayback, host)`.
- **Draw between ticks.** `TickInterpolationPlugin` on the app; without it slow motion moves in steps.

```rust
let player = replication.player().unwrap();
player.lock().unwrap().open(ReplaySource::Bytes(bytes.into()))?;   // refuses a file of another build
world.insert_resource(ViewArbiter::default());
world.insert_resource(CameraPresentation::Frame);
let mut viewer = ReplayViewer::new(&mut world, player, CameraParams::default())?;
```

It takes the view, starts at the first tick and follows the first pawn it finds. `viewer.close(&mut world)` gives the view back.
A file plays one recorded tick for each of the world's, so `new` refuses one with another tick rate.

## Every frame

In this order:

```rust
let dt = client.begin_frame();
let due = clock.advance(f64::from(client.game_dt()));
let ran = viewer.ticks(due);                                  // 0 while paused, more for a seek
app.step_ticks(ran);
publish_tick_alpha(&mut world, clock.alpha(), ran, due);
viewer.update(&mut world, &mut presenter, &FreeCameraInput {  // instead of presenter.present
    turn_right: -turn.yaw,
    turn_up: turn.pitch,
    right: fly.x,
    forward: fly.y,
    ..FreeCameraInput::default()
}, dt);
```

Then draw from the `ActiveView` resource. Run exactly as many ticks as `ticks` says.

## The time line

| Need | Use |
|---|---|
| Where it is, and how long it is | `time_s()`, `length_s()`, or in ticks `tick()`, `first_tick()`, `last_tick()` |
| Go somewhere | `seek_s(seconds)` or `seek(tick)`. Call it on every move of a dragged handle: the last one in a frame counts |
| Pause, play | `pause()`, `resume()`; at the end `resume` starts again. Nothing in the world moves while it is paused. Call `client.time_flow.pause()` and `resume()` with them, so that sounds and shaders stop too |
| One tick on or back | `step(1)`, `step(-1)`: it pauses |
| Slow motion, fast forward | `client.time_flow.set_speed(0.25, 0.0)`, up to `MAX_GAME_SPEED`; the clock drops ticks past its catch-up limit |
| The end | `ended()` |
| It stopped by itself | `error()`: the file is damaged there. It is paused, and may play on after a seek; the error goes when one lands |

A seek plays on from the keyframe before it, all in one frame. Keyframes come every 10 seconds; set
`ReplayDesc::chunk_ticks` lower when you record for smoother dragging and a larger file.

**Sounds and effects.** A seek delivers every message since that keyframe in one tick. On a frame when `viewer.landed()` is
true, drop the shots, sounds and effects that your game made in its ticks, and clear those that were running.

## Whom to watch

| Need | Use |
|---|---|
| The next or previous player | `follow_next(&mut world)`, `follow_previous(&mut world)` |
| A list to pick from | `targets(&world)`, then `follow(&mut world, id)` |
| A vehicle, or anything with a place | `follow` with its id. Whoever sits in a vehicle is seen with the seat's own camera |
| Turn with them, or look all round | `set_look(&world, ReplayLook::Behind)` or `Around`; the input turns the camera in both |
| Fly | `fly(&mut world, range, params)`, from the view drawn now. `follow` ends it |

- Ids are the file's own, and stay the same all through it. They need not be the ids of the live match, so do not look for "me" by
  the live id: record who is who, for example a car's number, in a component of your own.
- A player whose game gives them a new pawn after a death has a new id with it: `follow` that one.
- While the file has nobody by that id, before they came or after they left, the picture stays where it was.
- A camera that flies is stopped by what does not move. A car drives through it.
- There is no view through a player's eyes: a recording does not hold where they looked up or down.

## Who may see a file

It holds everything, including what a player of the match could not see. Never send one of a match that is still running.
Personal data stays out of it: a recording refuses to start with a component whose name or fields read as personal, until you
exclude it or list it as public.

## Not built yet

Recording without a server (GAME-79); kill-cams during a match, which need a second world beside the live one; watching a live
race (GAME-20); saving a picture or a film.
