# Watching replays

How do I let the player watch a recorded race or match: go to any moment of it, follow anyone, fly round it?

A replication server writes the file (`ReplayDesc`, `ReplicationServer::start_replay`, or the `repl.replay.enabled` setting
with a `ReplayRequest` resource). A game with no network writes the same file with
[a recorder](#record-a-game-that-is-not-networked). `euc_gameplay_replay::ReplayViewer` plays it in a world of its own.

```toml
euc_gameplay_replay = { git = "…", rev = "…" }
```

## Record a game that is not networked

A race against bots, or anything else on one machine. The game plays exactly as it would without the recording: do not
give it `GameplayNetPlugin`, which changes how pawns move.

```rust
use euc_gameplay_net::{record_pawn, record_vehicle, SessionRecordPlugin};
use euc_replication::{
    NetClassDesc, RecorderPlugin, ReplayDesc, ReplicationConfig, ReplicationRecorder, ReplicationRegistry,
};

// One function for the registration: the world that plays the file calls it too.
fn registry(world: &mut World) -> Result<Arc<ReplicationRegistry>, RegistryError> {
    let mut b = ReplicationRegistry::builder();
    SessionRecordPlugin::register_replication(&mut b)?;   // pawns and vehicles
    b.register::<CarNumber>()?;                            // your own, if you have any
    b.register_class(NetClassDesc::new("pawn", 150.0))?;
    b.register_class(NetClassDesc::new("vehicle", 400.0))?;
    Ok(Arc::new(b.finish(world)?))
}

// As the game starts, after the physics, vehicles and gameplay plugins.
SessionRecordPlugin.install(&mut world)?;
let registry = registry(&mut world)?;
let (pawn_class, car_class) = (registry.class("pawn").unwrap(), registry.class("vehicle").unwrap());
let recorder = ReplicationRecorder::new(registry, &ReplicationConfig::default())?;
let world = Arc::new(Mutex::new(world));
let plugin = RecorderPlugin::new(Arc::clone(&world), recorder);
app.add_plugin(&plugin)?;
let recorder = plugin.recorder();

// For everything that is to be seen, once, when it is spawned. `world` is the locked world.
record_vehicle(&mut world, car, car_class);
record_pawn(&mut world, driver, pawn_class);

// On the line, and at the flag. Both between ticks.
let file = File::create(path)?;
recorder.lock().unwrap().start(ReplayDesc::new(replay_id), Box::new(file))?;
let result = recorder.lock().unwrap().finish();          // Some(Err(..)): the file is cut short
```

- Keep the one recorder for as long as the world lives, and start and finish as many files with it as you like. While
  none is written, pawns and vehicles cost nothing.
- What was not named with a call is not in the file: leave out a crowd in the distance. `stop_recording(&mut world,
  entity)` takes something out again; what is despawned goes by itself.
- Your own components are recorded as they are, on whatever has a `record_` call or a `NetReplicate`.
- A respawn or a placed car is cut to in the replay. There is nothing to mark.
- A system of yours that moves pawns or vehicles after the respawns goes before `SESSION_RECORD`:
  `world.chain(ScheduleLabel::Tick, &[RESPAWN, "my.system", SESSION_RECORD])`. Races are in order already.
- Despawn a vehicle that has somebody in it between ticks, or in a system before `SESSION_RECORD`. Later in the tick
  than that, a replay can show its driver on foot where they got in, for one tick.
- The app finishes a running file as it exits. `status()` says whether a file that was started is still being written,
  and why not.
- `RecorderPlugin` locks the recorder and then the world. Do the same if you need both at once.
- Do not install `GameplayNetPlugin` in this world later either: only `SessionRecordPlugin::install` checks for it.
- A browser cannot record: `start` returns an error there.
- Weather: add `NetWeatherPlugin::register_replication(&mut b)?` to the registration above. Install `NetWeatherPlugin`
  with `NetSide::Server` in the game's world, and with `NetSide::Client` in the one that plays the file ([Weather in a
  networked game](time.md#weather-in-a-networked-game)). Do it before the game starts and whether or not you will
  record, so that the game is the same either way. It works in every tick, recorded or not.
- A pawn on foot is recorded within 1,024 m of the origin and a vehicle, with whoever sits in it, within 8,192 m. Past
  that it stands at the edge, and the log says so once.
- Shots, tracers, effects and the weapon in somebody's hand are not recorded.

Recording 16 cars, their drivers and 40 pawns takes about 0.15 ms of a tick and 3 MB a minute.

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

Weapons and shots in the recording of a game that is not networked; kill-cams during a match, which need a second world beside the live one; watching a live
race (GAME-20); saving a picture or a film.
