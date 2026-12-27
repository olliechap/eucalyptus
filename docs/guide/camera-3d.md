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
| Let the player fly a camera and take a picture | [Photo mode](#photo-mode) |
| A fixed or scripted camera | Give `Client::render` your own `Camera::looking_at(eye, target, fov_y)` |

## Photo mode

The player stops the game, flies a camera round the scene and takes a picture. For a game whose
cameras go by the `ViewArbiter` (above). Once, as the world is set up:

```rust
world.insert_resource(ViewArbiter::default());
world.insert(controller, ViewCandidate::new(ViewKind::Gameplay))?;
add_photo_camera(&mut world);                                 // off; made now, so a photo adds no entity
```

Open and close it after the frame's ticks. `photo` is the game's own state, an
`Option<(ViewAngles, bool)>`:

```rust
if photo.is_none() && open_pressed {
    let was_paused = client.time_flow.paused();
    let range = FreeCameraRange::Sphere { centre: player_at, radius_m: 15.0 };
    // `pause` is false online, where nothing stops.
    if client.time_flow.pause() {
        match open_photo_mode(&mut world, range, FreeCameraParams::default()) {
            Ok(()) => {
                client.input.runtime.map.push_context(photo_context());
                let look = client.input.runtime.look.as_mut().unwrap();
                photo = Some((look.tick_view(), was_paused));
                look.set_view(ViewAngles::default());         // from now it only measures turns
            }
            Err(why) => {
                if !was_paused { client.time_flow.resume(); }
                tracing::info!("no photo mode: {why}");
            }
        }
    }
} else if let Some((view, was_paused)) = photo.filter(|_| close_pressed) {
    close_photo_mode(&mut world);
    client.input.runtime.map.remove_context("photo");
    client.input.runtime.look.as_mut().unwrap().set_view(view);   // the pawn looks where it did
    if !was_paused { client.time_flow.resume(); }
    photo = None;
}
```

Every frame that it is open, present with no look, then fly the camera:

```rust
presenter.present(&mut world, dt, None);                      // the pawn's own camera stays put
let look = client.input.runtime.look.as_mut().unwrap();
let turn = look.cut();                                        // the mouse, at the player's speed
look.set_view(ViewAngles::default());
let map = client.input.map();
let fly = map.axis2d(PLAYER, FLY.id);
update_photo_mode(&mut world, &FreeCameraInput {
    right: fly.x,
    forward: fly.y,
    up: map.axis1d(PLAYER, RISE.id),
    turn_right: -turn.yaw,                                    // yaw grows to the left
    turn_up: turn.pitch,
    lean_right: map.axis1d(PLAYER, LEAN.id) * dt,
    widen_deg: map.axis1d(PLAYER, ZOOM.id) * 30.0 * dt,
    ..FreeCameraInput::default()
}, dt);                                                       // real seconds, not `game_dt`
```

Then draw from the `ActiveView` resource, and leave the HUD out while the world has a `PhotoMode` resource.

| Need | Use |
|---|---|
| Speed, how far it leans, tilts and zooms, how close to walls | `FreeCameraParams` |
| Where it may go | `FreeCameraRange::Sphere` or `Box`. With the view outside it does not open, so centre it on the player |
| Let it through leaves or railings | Leave their layer out of `FreeCameraParams::collision_layers` |
| Turn it with the stick | Bind the look action in `photo_context()` too, and `add_turn` it before the `cut`, as above |
| Keep the pawn still | `photo_context()` is an `InputContext` named `photo`, above the game's own, with `ConsumePolicy::All`. That hides every other binding, so bind what closes photo mode in it, with `FLY`, `RISE`, `LEAN` and `ZOOM`. A paused world runs no tick |
| Why it did not open | The `PhotoError`: no photo camera, no arbiter, online, and so on |
| The player's own body in a first person game | It is drawn while photo mode is open (the view's mode is `ThirdPerson`), and the camera flies out of its head |

A blend between cameras that ran as it opened is over when it closes, and shakes run out meanwhile.
Compare a `state_hash` with photo mode closed: the camera's `ViewCandidate` counts.

## Put the subject to one side

For a menu with a character beside it, shift the lens instead of turning the camera, so straight lines stay
straight: `camera.with_shift([0.2, 0.0])` moves the picture a fifth of the screen to the right. Up to half a
screen each way, right and down.

## Why the camera does not reach the simulation

A `CameraRig` and its view are for drawing only. A shot is aimed with the tick's look, not the camera's,
so a slow machine and a fast one hit the same thing, and replays repeat. Read `CameraView` to draw and
to place sounds, and never to decide what happens.

## Not built yet

- A picture file from photo mode in a running game: players use the system's or the store's screenshot key.
- Photo mode's filters, frames, depth of field and poses.
- Late latching for the gamepad stick and the gyro: they reach the camera a frame later than the mouse.
