# 3D camera

`euc_gameplay::camera::CameraRig` is a follow camera. Put it on the player's controller, and gameplay
places it behind the pawn's shoulder, keeps it out of walls and writes a `CameraView` beside it, which
you draw with. [`third_person.rs`](../../engine/crates/core/euc_client/examples/third_person.rs) uses
it, and [Start a 3D game](start-3d.md#the-frame) has the frame's order. For 2D and isometric games, see
[Camera](camera.md).

```rust
world.insert(controller, CameraRig {
    params: CameraParams { follow_distance: 4.0, fov_deg: 65.0, ..CameraParams::default() },
    ..CameraRig::default()
})?;
world.insert_resource(CameraPresentation::Frame);   // move every frame, not every tick
```

## Change how it follows

| Need | Use |
|---|---|
| Distance, field of view, pitch limits | `CameraParams::follow_distance`, `fov_deg` (vertical), `min_pitch_deg`, `max_pitch_deg` |
| A view that trails the mouse a little | `CameraParams::rotation_lag`, in seconds; 0 is none |
| Keep it from being pulled in by some geometry (railings, leaves) | Leave its layer out of `CameraParams::collision_layers` |
| Which shoulder, how high, how far to the side | An `AimRig` on the **pawn**: `pivot_height`, `shoulder_offset`, `probe_radius`. A `shoulder_offset` of 0 is a camera straight behind |
| Swap shoulders | `AimStance::swap` on the pawn |
| Zoom in to aim | `CameraParams::aim` with `AimParams`, and `AimRig::aim`; both read the intent's `aim` action |
| First person | `CameraRig::first_person()`; the eye's height is the pawn's `PawnEye` |
| Where the crosshair points, and whether something is in the gun's way | `euc_gameplay::reticle` |
| Follow something that is not the player's pawn | `CameraRig::target` |
| Smooth steps, dip on landing, kick when a gun fires, widen with speed, frame a tall screen | `CameraParams::feel`; see [Camera](camera.md#3d-follow-a-pawn-first-or-third-person) |

The numbers above are a game's design, so keep them in its own data.

## Look with the mouse and the stick

Mouse look is a `LookLatch` in `client.input.runtime.look`. Mouse right turns right. The player's
sensitivity setting replaces the rate you give it. For a stick, bind a 2D action with the player's own
dead zone, inversion and speed, and add the turn once a frame:

```rust
Binding::new(LOOK.id, Control::PadStick(Side::Right), Trigger::Down)
    .with(Modifier::PlayerStick).with(Modifier::PlayerInvert).with(Modifier::PlayerLookSpeed)
// Each frame, after sampling: the action is now in degrees a second, right and up positive.
let turn = client.input.map().axis2d(PLAYER, LOOK.id);
look.add_turn(turn.x.to_radians() * dt, turn.y.to_radians() * dt);
```

The view's yaw grows to the **left**, while `add_turn` takes a turn to the right. If you change
`ViewAngles` yourself, take away from `yaw` to look right. `LookLatch::set_view` points the view
somewhere, such as after a respawn.

## Cut, shake and switch

| Need | Use |
|---|---|
| Jump to a new place without sweeping there (a door, a teleport) | `CameraRig::cut`, and `world.post.reset_history()` so exposure and anti-aliasing start again. A `RespawnRequest` cuts the rig itself |
| Swap one thing for another in its place, or make it jump, with no trace of the old one | `world.post.drop_history(centre, radius)` with its bounds, in that frame. For a jump, call it for the old place and for the new one. The rest of the picture keeps its anti-aliasing |
| Shake on an explosion or a hit | `CameraRig::start_shake`; the player's shake setting scales it |
| Switch between cameras with a blend (a cutscene, a security camera, a vehicle) | A `ViewCandidate` on each entity with a `CameraView`, and the `ViewArbiter`, which picks one |
| A fixed or scripted camera | Give `Client::render` your own `Camera::looking_at(eye, target, fov_y)` |

## Put the subject to one side

For a menu with a character beside it, shift the lens instead of turning the camera, so straight lines stay
straight: `camera.with_shift([0.2, 0.0])` moves the picture a fifth of the screen to the right. Up to half a
screen each way, right and down.

## Why the camera does not reach the simulation

A `CameraRig` and its view are for drawing only. A shot is aimed with the tick's look, not the camera's,
so a slow machine and a fast one hit the same thing, and replays repeat. Read `CameraView` to draw and
to place sounds, and never to decide what happens.

## Not built yet

- Late latching for the gamepad stick and the gyro: they reach the camera a frame later than the mouse.
