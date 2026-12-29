# Slow motion and hit stop

A game runs its world slower, stops it for a moment on a big hit, or pauses it with an ease, through
one value: `client.time_flow` (`euc_kernel::TimeFlow`). The simulation still steps in whole fixed
ticks, only fewer of them, so replays and determinism are unchanged and the picture stays smooth
between ticks.

## Step the world on game time

`Client::begin_frame` returns real seconds. Give the tick clock `client.game_dt()` instead:

```rust
let dt = client.begin_frame();                       // real: cameras, input
client.input.sample(menu_open);
let due = self.clock.advance(f64::from(client.game_dt())); // the world
self.app.step_ticks(client.play_ticks(due));
let out = client.update_ui(&mut ui, &mut cx, client.ui_dt()); // the interface
```

`client.time`, which effects and shaders draw at, runs on game time already. With nothing slowed,
`game_dt` and `begin_frame` give the same number.

## Slow it

| Need | Use |
|---|---|
| A moment of slow motion | `client.time_flow.slow_motion(SlowMotion { speed: 0.3, ease_in_s: 0.1, hold_s: 0.6, ease_out_s: 0.4 })` |
| A short freeze as a big hit lands | `client.time_flow.freeze(0.06)`. Hits at once do not add up, and slow motion waits and goes on after it |
| Slow for as long as something lasts (a weapon wheel, an aim ability) | `set_speed(0.2, 0.15)` as it starts and `set_speed(1.0, 0.3)` as it ends |
| Pause for a menu or photo mode | `pause()`, then `resume()`. A slow motion or a freeze that runs waits, and goes on after it; `set_speed(0.0, 0.0)` would only take hold once the slow motion is over. `pause()` returns `false` online, where nothing stops |
| Pause what may be paused already (photo mode from the pause menu) | `let was = time_flow.paused()` first, and `resume()` only if `was` is false: pausing twice is one pause |
| Come back from a pause with an ease | `set_speed(0.0, 0.0)`, `resume()`, then `set_speed(1.0, 0.5)` |
| Whether it is slowed now, for a screen tint | `altered()`, `speed()`, `frozen()` |
| Back to normal at once (a new level, a respawn) | `reset()` |

Every length is in real seconds, and the game time that passes is the same at any frame rate.
An app stepped by `App::step_frames` (a headless session, a tool) has a flow of its own:
`app.time_flow_mut()`, or `PhaseContext::request_time` from a phase callback. The loop above steps
with `step_ticks`, which does not read it: have the simulation report the hit, as an event or a flag,
and call `client.time_flow` where the view reads it.

A freeze of 0.03 to 0.1 seconds reads as weight; longer reads as a stutter. Pair it with a shake or
a rumble, which both run on real time and so play through it.

## Choose what else slows

By default only the world does: menus still move and music plays on. `client.slows_with_game` picks
the rest:

```rust
client.slows_with_game = SlowsWithGame {
    ui: false,                                        // true: ui_dt() is game time
    sound_buses: vec!["sfx".into(), "ambience".into()], // slower and lower, as a tape is
};
```

A bus slows with every bus under it. Leave `music`, `ui` and `voice` off the list unless you want
them to drop in pitch. Sounds follow slow motion and not a freeze, so the hit is heard whole; at speed 0 they fall
silent and go on from where they were. To slow
one bus yourself, call `AudioEngine::set_bus_speed`.

## Online games

A networked client's ticks follow the server's, so nothing a client asks for may slow its world.
Give `NetClientLoop::frame` the real seconds from `begin_frame`, not `game_dt()`, and call
`client.time_flow.hold_real_time()` once as the match starts, after which every call on it does
nothing. `euc_netcode`'s client plugin does the same to the app's own flow. For a kill cam's feel online, slow only what is drawn or heard: an animation's own rate, a
bus's speed, the camera.

## Weather in a networked game

Everybody is under the server's sky once both ends install `NetWeatherPlugin`
(`euc_gameplay_net`), beside the `WeatherPlugin` that moves each world's own clock and weather:

```rust
// Shared setup, on both ends.
NetWeatherPlugin::register_replication(&mut builder)?;
// The same description, seed and climate on both ends.
world.insert_resource(WeatherGrid::new(desc, climate)?);
// The game's `env.snapshot_hz`; `settings` are its resolved settings, or give 1, the default.
let snapshot_hz = euc_weather::snapshot_hz(&settings)?;
NetWeatherPlugin { side: NetSide::Server }.install(&mut world, &registry, snapshot_hz);
// On a client: its own world and registry. It does not read the rate.
NetWeatherPlugin { side: NetSide::Client }.install(&mut world, &registry, snapshot_hz);
```

Change the time, a region, a front or an override on the server only, on its `WorldClock` and
`WeatherGrid`. It is on every client a moment later, and whoever joins later has it too, with the
ground as wet as the server's. The wind follows by itself.

A client reads the `WeatherSync` resource: `Waiting` until all of it has come (keep the loading screen
up), `Following`, `ClockOnly` where one end has no grid, or `OtherGrid` where the two grids were not
made alike. In that last case the weather stays clear, and the log has a warning.
