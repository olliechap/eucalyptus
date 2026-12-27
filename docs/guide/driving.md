# Driving

Put the player behind a wheel: keys and a pad that drive, one call as they get in and out, and a
brake that backs. The vehicle itself is `euc_vehicles`' (`spawn_vehicle`, `VehicleDesc`). Which seat
is free, the walk to the door and the animation are the game's until GAME-15.

## Set it up

```toml
euc_gameplay = { git = "…", rev = "…", features = ["vehicles"] }
```

Add the driver's actions to your own, and make the frame reader from the map that has them:

```rust
use euc_gameplay::VehicleIntent;
use euc_input::{driving_actions, ControlMode, ControlModes, InputFrameAssembler};

let input = &mut client.input.runtime;
input.map.add_actions(&driving_actions());
let frames = InputFrameAssembler::from_map(&input.map, 8)?;
input.frames = Some(frames.clone());           // builds each player's frame, tick by tick
let intent = VehicleIntent::new(frames);
let mut modes = ControlModes::default();
```

## Each tick

```rust
// Say what the player's pawn does. Nothing happens unless it changed.
let mode = if seat.is_some() { ControlMode::Driving } else { ControlMode::OnFoot };
modes.set(&mut client.input.runtime.map, PLAYER, mode);

let frames = client.input.runtime.assemble_frames(tick, tick_start_ns, tick_dt_ns);
let frame = frames.iter().find(|(player, _)| *player == PLAYER).map(|(_, frame)| frame);

if let Some(car) = seat {
    let asked = intent.read_for(&world, car, frame);
    if let Some(input) = world.get_mut::<VehicleInput>(car) {   // before `vehicles.simulate`
        *input = VehicleInput { assists_override: input.assists_override, ..asked };
    }
}
```

| | Keys | Pad |
|---|---|---|
| Throttle, brake | W, S or the arrows | Right trigger, left trigger |
| Steer | A, D or the arrows | Left stick |
| Handbrake | Space | South |
| Gear up, down | Left Shift, left Ctrl | Right shoulder, left shoulder |
| Clutch | C | none |
| Horn (yours to play) | H | Left stick pressed |

- **Your on-foot context stays below.** Driving hides only the controls it uses. So the look and your `use` button go on
  working, to get out with, and so do **fire, jump and anything else on a control that driving leaves free**. Ignore them while
  seated, or hide them in a context of your own.
- **Held controls carry over.** W held while getting in is throttle at once. A `use` that is still held
  does not get out again, and a held Shift or Ctrl changes no gear. The other way, Space held while getting out
  jumps if your jump is `Trigger::Down`; bind it `Trigger::Pressed` to have it wait for a new press.
- **A menu** that consumes everything takes the wheel too: throttle, brake and steering read 0.

## The brake backs

In an automatic, the brake backs the car once it stands, and the throttle then brakes it and drives off.
`intent.backs = false` turns that off, for a game whose players change gear by the buttons. It does nothing for a
manual gearbox, a vehicle without a reverse gear, or a boat. On a deck that moves, only the button gets it into reverse.

A computer driver writes `VehicleInput` itself: its brake only brakes, and it asks for a gear with
`GearRequest::Set(-1)`.

## Change the controls

| Need | Use |
|---|---|
| Other bindings | Your own `InputContext` or `ContextDef` (RON) for the same actions: `ControlModes::default().with(ControlMode::Driving, mine)` |
| The player's curves on them | `Modifier::PlayerPedal` on a trigger, `Modifier::PlayerSteer` on a stick's x. The "Driving" rows on the settings screen set them: `input.drive.pedal_curve`, `input.drive.pedal_inner`, `input.drive.steer_curve` |
| Your own action names | `VehicleBindings` in `VehicleIntent::bindings` |
| Touch | Bind your layout's `TouchStick`, `TouchButton` or `TouchAim` controls to these actions in your context ([Input](input.md)) |
| Controls for a passenger or a rider | `with(ControlMode::Passenger, …)`, `with(ControlMode::Riding, …)`. Without one they keep the on-foot controls, which is what a mount reads |

## Over the network

Give the same `VehicleIntent` to `euc_gameplay_net::NetVehiclePlugin` (as `NetVehicleIntent`) on the server and on every
client. It calls `read_for` on both sides. Nothing sends the bindings or `backs`: sides that differ in them correct
each other all the time.

## How it sounds

`VehicleSounds` starts and stops the loops of the vehicles nearest to the listener and tells them how fast the engine
turns and how the tyres slide. You bring the sounds: a set per vehicle model that names events, and a bank that has them.

```ron
// VehicleSoundSet. Whatever you leave out is not heard.
(
    version: 1,
    engine: Some("car.engine"),   // a loop
    roll: Some("car.roll"),       // a loop, while the wheels turn on the ground
    skid: Some("car.skid"),       // a loop, while a tyre slides
    horn: Some("car.horn"),       // a loop, while the game blows it
    gear: Some("car.gear"),       // once a change of gear
    audible_m: 150.0,             // heard within this; end your events' curves here
    size_m: 2.0,
)
```

An engine is loops recorded at steady speeds. A `Blend` plays the two on either side of the engine's own speed, and pitches
them to it:

```ron
// SoundBank
(
    version: 2,
    name: "car",
    events: [
        (
            name: "car.engine",
            params: [
                (name: "vehicle.rpm", max: 8000.0),
                (name: "vehicle.load"),
            ],
            root: Blend(param: "vehicle.load", children: [
                (0.0, Blend(param: "vehicle.rpm", follow_pitch: true, children: [
                    (900.0, Sample(media: "idle", looping: true)),
                    (3000.0, Sample(media: "coast_3000", looping: true)),
                    (6000.0, Sample(media: "coast_6000", looping: true)),
                ])),
                (1.0, Blend(param: "vehicle.rpm", follow_pitch: true, children: [
                    (1500.0, Sample(media: "pull_1500", looping: true)),
                    (3000.0, Sample(media: "pull_3000", looping: true)),
                    (6000.0, Sample(media: "pull_6000", looping: true)),
                ])),
            ]),
            attenuation: (min_m: 4.0, max_m: 150.0),
            doppler: 1.0,
        ),
        (
            name: "car.roll",
            params: [(name: "vehicle.speed", max: 60.0)],
            bindings: [(param: "vehicle.speed", target: VolumeDb, curve: [(0.0, -40.0), (10.0, -12.0), (40.0, 0.0)])],
            root: Switch(
                group: "surface",
                cases: [("gravel", Sample(media: "roll_gravel", looping: true))],
                default: Some(Sample(media: "roll_road", looping: true)),
            ),
            attenuation: (min_m: 3.0, max_m: 60.0),
        ),
        (
            name: "car.skid",
            params: [(name: "vehicle.skid", max: 20.0)],
            bindings: [(param: "vehicle.skid", target: VolumeDb, curve: [(0.0, -30.0), (3.0, -6.0), (10.0, 0.0)])],
            root: Sample(media: "skid", looping: true),
            attenuation: (min_m: 4.0, max_m: 120.0),
        ),
        (name: "car.horn", root: Sample(media: "horn", looping: true), attenuation: (min_m: 8.0, max_m: 150.0)),
        (name: "car.gear", root: Sample(media: "gear"), attenuation: (min_m: 2.0, max_m: 30.0)),
    ],
)
```

`AudioWorld` and `AudioListener` are `euc_audio_world`'s: add it beside `euc_gameplay`. One `AudioWorld` places every sound of the
world, so if your game has one already, use that.

```rust
// At the start. The bank's sounds lie beside it, as `idle.wav` (or `.flac`, `.ogg`, `.mp3`).
let audio = client.audio.as_mut().unwrap();                     // `None` where there is no sound
audio.load_bank(&client.content, "sounds/car.ron")?;
let mut sets = VehicleSoundSets::default();
sets.insert(car_model, &VehicleSoundSet::from_ron(&text)?)?;   // the `AssetId` in `Vehicle::model`
sets.name_surface(SurfaceType(3), "gravel");                   // your material table's surface
world.insert_resource(sets);
let (mut sounds, mut placed) = (VehicleSounds::default(), AudioWorld::default());
// Who hears: the camera's entity, or the player's. It needs a `WorldTransform`, which you keep where the camera is.
world.insert(ears, AudioListener::default())?;

// Once a frame, on a client, in this order.
let heard_from = world.get::<WorldTransform>(ears).map(|at| at.position);
sounds.update(&mut world, heard_from, frame_s, &mut audio.engine);
placed.update(&world, &mut audio.engine, frame_s);
// The client updates `audio.engine` itself.
```

| What it tells an event | |
|---|---|
| `vehicle.rpm` | How fast the engine turns, never negative |
| `vehicle.load` | What it gives, 0 to 1. Another player's vehicle gives its throttle, and does not dip while it shifts |
| `vehicle.speed`, `vehicle.skid` | Metres per second: the vehicle's, either way, and the worst tyre's over the ground |
| `vehicle.immersed` | How much of a boat's hull is under water, 0 to 1 |
| The switch `surface` | What most wheels stand on, by the name you gave it; the switch's default for any other |

- **Horn and key.** Give the vehicle a `VehicleSoundState { engine_on, horn }`. Without one the engine is on. Nothing sends it over
  the network: set it on each client from what your game sends.
- **Make the loops of a blend from separate recordings.** Two that are copies of each other rise by up to 3 dB half way between them.
- **A pause.** The engine goes on turning while the game is paused unless the vehicles' bus is among the
  `sound_buses` of your [time settings](time.md), which also slow it down in slow motion. The bank above plays on `sfx`, with all other
  effects. For a bus of their own, `add_named_bus("vehicles", sfx, ..)` on `audio.engine` before the bank loads, and `bus: "vehicles"` in its events.
- **How many.** `gameplay.vehicle_sounds_max` (24) are heard, the nearest; call `apply_setting` with its value when settings change. An engine as
  above takes up to four voices of `snd.max_voices`, and only while it is heard.
- **On a path.** A `Kinematic` vehicle has a speed and nothing else, so only its tyres are heard.
- **Split screen.** There is one listener: vehicles near the second player only are not heard.

## Not built yet

Seats and getting in and out with an animation (GAME-15), aircraft, steering wheels with force feedback, an engine
played from one recorded sweep (AUD-35).
