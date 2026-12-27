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

## Not built yet

Seats and getting in and out with an animation (GAME-15), engine sounds (AUD-07), aircraft, steering wheels
with force feedback.
