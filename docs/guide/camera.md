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

## Not built yet

- ISO-34: clamping an isometric follow camera to the projected map (a diamond, not a box).
  `bounds` clamps a box only; until ISO-34, clamp to the projected map's corners yourself.
- `IsoCamera::fit_box` for a fixed diorama camera that frames a room at whole pixels a
  metre (ISO-39, filed in round 2, PR #1045).
