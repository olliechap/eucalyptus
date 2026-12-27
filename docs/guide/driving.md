# Driving

Put the player behind a wheel: getting in and out, keys and a pad that drive, and a
brake that backs. The vehicle itself is `euc_vehicles`' (`spawn_vehicle`, `VehicleDesc`).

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

## Get in and out

A vehicle is ridden as an animal is. Make its seats from its description, and give it something to use:

```rust
use euc_gameplay::{seats_of, InteractAction, Interactable, Interactor, SeatFit};

let car = spawn_vehicle(&mut world, &VehicleSpawn::at(CAR, at))?;
world.insert(car, seats_of(&desc, &SeatFit::default()))?;
world.insert(car, Interactable {
    prompt: LocKey::from_id("vehicle.enter"),
    hold_secs: 0.0,
    range_m: 3.0,
    required_tags: Vec::new(),
    action: InteractAction::Use,
    enabled: true,
})?;
world.insert(pawn, Interactor::default())?;
```

The player now gets in with `use`, and out with it again. The world needs `euc_animation`'s `AnimationPlugin`, which keeps riders
on their seats.

| Need | Use |
|---|---|
| Your character sits too high or low | `SeatFit::origin`: from the seat's point to the character's origin |
| An animation in and out | `SeatFit::mount_montage` and `dismount_montage`. It plays at the seat's own door; from another door the rider slides over |
| The seat of the nearest door, also for the driver | `driver_first: false`. By default the wheel is taken first |
| A seat you choose | `start_mount_on(world, pawn, car, seat)` |
| To change seats, also at speed | `change_seat(world, pawn, seat)` |
| To get out from code | `request_dismount(world, pawn, None)` |
| To jump out at speed | `bail_out(world, pawn)`. `use` only works up to `max_speed_mps`, 2 m/s |
| Who sits where | `seat_of(world, pawn)`, `riders_of(world, car)`, and the events `Mounted` and `Dismounted` |
| Another view from a seat | `camera_offset` of the seat in the `VehicleDesc`: x to the right, y up, z back |

- **The look of it is yours.** `Riding` on the pawn says that it sits; play a sitting pose from it. Doors and hands on the wheel are not moved.
- **A crash** that throws the driver off, or a wreck, throws everybody out. A motorbike that loses its rider at speed falls.
- **Parked.** A driver who gets out leaves the handbrake on, or the brake where there is none, as on a motorbike. A saved game does not keep it: brake a parked vehicle again after a load.
- **No way out.** If every side is blocked, `use` does nothing and the pawn stays in its seat.
- **Hold to get in.** With `hold_secs` above 0, a `use` that is held on after getting out counts again and gets back in.
- **A race** puts everybody on a grid and holds them until "go": [Races](races.md).
- **Bots** get in by `start_mount`, and then write the car's `VehicleInput` themselves.

## Shooting from a seat

Nobody shoots from a vehicle unless its seats say so. `SeatFit::driver_shoots` and `passengers_shoot` say it for all of
them, and `MountSeat::shoot` for one:

```rust
use euc_gameplay::{SeatFit, SeatShot, ShootArc};

let mut fit = SeatFit::default();
// Out of the right-hand window and behind: 0 is ahead, 90 left, -90 right, in the car's frame.
fit.passengers_shoot = SeatShot::Arc(ShootArc { yaw_deg: (-170.0, -10.0), pitch_deg: (-30.0, 60.0) });
fit.driver_shoots = SeatShot::Never;                     // as it is by default
```

- **Look out of the arc** and there is no trigger, and a burst ends. A reload goes on. `may_shoot` says so for the reticle. Online it goes by where the vehicle is simulated and the shot by where the player sees it, so the two can differ at the arc's edge while the car turns, and it does not know of a trigger that is still held from before.
- **A shot goes through the shooter's own vehicle and whoever sits in it,** with bullets and projectiles, enemies included: people in one car cannot hurt each other with guns. It is one-way. A shot from outside still stops at the collider.
- **The eye must be clear.** With a wall or a roof of the world between the seat and the pawn's eye, there is no shot.
- **No melee** from a vehicle's seat, and no shot while getting in or out.
- **Projectiles go where the reticle is,** as if the car stood still, so a slow grenade thrown ahead from a fast car is overtaken. `inherits: 1.0` in a weapon's `Projectile` has them leave with the car's velocity as well, as in the world, and something in between with a part of it. The player then has to aim off.
- **Ridden animals** are as they were: `MountSeat::shoot` is `Free` unless you set it, and their own body stops shots.

## Each tick

```rust
use euc_gameplay::{control_mode, drive_seated};

// On foot, driving or a passenger. Nothing happens unless it changed.
modes.set(&mut client.input.runtime.map, PLAYER, control_mode(&world, pawn));

let frames = client.input.runtime.assemble_frames(tick, tick_start_ns, tick_dt_ns);
let frame = frames.iter().find(|(player, _)| *player == PLAYER).map(|(_, frame)| frame);
if let Some(frame) = frame {
    drive_seated(&mut world, &intent, &[(pawn, frame)]);   // before the tick runs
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

Seats work as they do on one machine. On the server, give the vehicle its `seats_of` and its `Interactable`, call
`make_networked_vehicle`, and give each pawn its `Interactor`. A player's own `use` then gets them in and out, and
whoever takes the wheel drives.

- **The server answers.** Nothing happens on the player's screen until the server has said so: one round trip. Then the pawn is drawn on its way onto the seat for 0.2 seconds. A montage in or out is not played online.
- **The wheel gives the vehicle away.** The driver's `Owner` goes on the vehicle, and is taken back when they get out, change seat or are thrown off. A vehicle that you gave an `Owner` yourself stays that player's: everybody can ride along, and nobody takes its wheel by getting in.
- **A player who leaves the game** must lose their pawn: at the disconnect, despawn it or take its `Owner` off. Its controls are then let go in the same tick, and the car rolls out. Until you do, it drives on with the last buttons they held.
- **Clients make the seats themselves**, from the vehicle's model. With a `SeatFit` of your own, insert `NetSeatFit(fit)` on every client.
- **A prompt on the client** needs the `Interactable` there too: insert it as the vehicle arrives. A client's `use` on it does nothing by itself.
- **Changing seat and jumping out at speed** are for the server: send a message of your own, and call `change_seat` or `bail_out` there.
- **Who sits where** is the same on a client: `seat_of`, `riders_of`, `control_mode`, `Mounted` and `Dismounted`.
- **A shot stops at the vehicle's collider,** where the shooter saw it, and hits a rider only where they show past it. Give an open car, or one with windows, a collider that leaves them open.
- **A passenger shoots** from the seat on the car as they see it, and hits what they saw. Give the same `SeatFit` on both sides (`NetSeatFit`): sides that differ in who may shoot correct each other. The same for the vehicle's model: a driver whose client cannot predict the vehicle sees none of their own shots, while the server fires them. A trigger held through getting in, changing seat or getting out counts again once it was let go; a reload goes on.
- **Animals and other mounts with a skeleton** take no player's pawn online yet (GAME-72), and races are not run online.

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

Aircraft, steering wheels with force feedback, an engine
played from one recorded sweep (AUD-35).
