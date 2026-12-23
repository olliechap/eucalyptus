# Camera

## Top-down: follow in metres

`euc_gameplay_topdown::FollowCamera2d` follows a target with a dead zone, exponential smoothing
and the map's bounds, and hands the canvas a whole-pixel origin. It is cosmetic: it runs on the
frame clock and nothing reads it back into the simulation.

```rust
let mut camera = FollowCamera2d {
    center: start,
    dead_zone: Vec2::new(1.5, 1.0),        // half size, metres
    smoothing: 8.0,                        // a second; 0 snaps
    view: Vec2::new(320.0 / 16.0, 180.0 / 16.0), // the canvas in metres
    bounds: Some((Vec2::ZERO, map_size)),
};
camera.update(start, 1.0);                 // start framed
// Each frame, with the position between ticks (TickClock::alpha):
camera.update(presented, f64::from(dt));
let origin = camera.origin_px(16.0);        // subtract from every world_to_px
```

Draw everything with `world_to_px` minus the origin, so sprites and the camera snap by the same
rule. Setting `center` directly is a cut (a respawn, a door).

## Isometric: follow in screen pixels

`euc_iso::IsoCamera` holds the projection and the view; the same `FollowCamera2d` drives it in
screen pixels (its units are whatever you give it):

```rust
let mut cam = IsoCamera::new(IsoProjection::dimetric_2to1(10.0), Vec2::new(320.0, 180.0));
let mut follow = FollowCamera2d { center: cam.target_px(player3), dead_zone: Vec2::new(30.0, 20.0),
    smoothing: 8.0, view: cam.view, bounds: None };
// Each frame:
follow.update(cam.target_px(player3), f64::from(dt));
cam.look_at_px(follow.center);
let proj = cam.view_projection();          // draw and pick with this; its origin is whole pixels
```

The origin snaps to whole pixels so dither stays fixed to the world while it scrolls. Pick the
ground under the pointer with `proj.screen_to_plane(pixel, height)`.

Clamp to the map after the follow and before `view_projection`, so the view never shows past
the edge of the projected map (a diamond on screen, not a box). The frame above becomes:

```rust
follow.update(cam.target_px(player3), f64::from(dt));
cam.look_at_px(follow.center);
cam.clamp_to_ground(map_lo, map_hi, 0.0);   // ground-plane corners in metres, and the height
follow.center = cam.center_px;              // keep the follow where the clamp put it
let proj = cam.view_projection();           // only now: the clamped view
```

To let the view pass the map's edge on purpose, or to keep following on a map smaller than the
view, use `cam.clamp_to_ground_with(map_lo, map_hi, 0.0, ClampMode::Corners { overscan_m: 2.0 })`
(the corners may pass the map by that many metres) or `ClampMode::Centre` (only the view's centre
stays on the map).

## 3D: fade what gets in the way

A 3D view can fade what is too close to the camera and what stands between it and the player. It
fades as dots, so nothing is sorted and shadows stay whole. Say how in the camera, each frame:

```rust
let player = body_middle;                       // a WorldPos, not the feet
let camera = Camera::looking_at(eye, player, fov)
    .with_fade(ViewFade::near(0.8, 2.4)         // gone at 0.8 m, solid from 2.4 m
        .with_sight(SightFade::to(player)));    // a 1 m hole round the player
```

Nothing fades until it opts in, with `FLAG_NEAR_FADE`, `FLAG_SIGHT_FADE` or both:

| What | How |
|---|---|
| A character | `SkinnedCharacter::fade_flags`, or `Characters::set_fade_flags` |
| A crowd body | `CrowdCharacter::fade_flags`, or `Crowds::set_fade_flags` |
| A scene file's props | `SceneOptions::fade_flags` |
| Trees and bushes | `FoliageTypeDraw::fade_flags` |
| Anything else in the GPU scene | the flags in `InstanceDesc::flags`, or `GpuScene::set_flags` |

- **Leave `FLAG_SIGHT_FADE` off** the player, and off floors: a camera looking down through a floor
  would open it.
- **Several players on one screen:** `SightFade::to(a).and(b)`, up to four.
- **Open the hole over time** by raising `SightFade::amount` from 0. Below 1 a trace of the wall
  stays.
- An orthographic view has the hole but no near fade.
- To fade one character yourself, as for a ghost or a despawn, use `Characters::set_fade`.

## A fixed room camera

`IsoCamera::fit_box(lo, hi, fill)` picks the whole pixels a metre at which a box (a room
with its walls) fills at most `fill` of the canvas on each axis (0.6 leaves a margin), centres the
view on it, and returns the share of the canvas it covers. Use it for rooms that do not
scroll; pair it with `IsoFrame::set_paper` ([Places](places.md#diorama-rooms)).
