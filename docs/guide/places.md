# Places and rooms

A game with a town, a forest and rooms indoors needs to know which place the player is in, what
collides there, what is drawn there and how to move between places.

## Places and moving between them

_Round 2: built on `main` at `e7c870d`, at `review` (a person has not marked it done yet)._

`euc_gameplay_topdown::Places<P>` holds several places, one active, and a timed move between
them. `P` is the game's own type: typically the place's `CollisionWorld`, its `ChunkCache` and
its ground and scenery functions. It runs on ticks and keeps no clock, so it is safe in sim code.

```rust
// The exits are the game's: here a `Vec<ExitZone>` field of its place type `P`.
// `with_facing` (radians from +x toward +y) and `with_tag` (the game's own u32) are optional.
town.exits.push(ExitZone::new(min, max, PlaceId(1), Vec2::new(4.0, 6.0)).with_facing(FRAC_PI_2));
let mut places = Places::new(town);              // PlaceId(0)
let house = places.add(house_inside);            // PlaceId(1), the order it was added
// Each tick (an ExitZone is Copy, so the copy ends the borrow of `places`):
if let Some(&exit) = ExitZone::find(&places.current().exits, walker.pos) {
    places.take_exit(&exit, 0.6);                // starts once; false while one runs
}
if let Some(change) = places.tick(dt) {          // once, at the midpoint, when the screen is darkest
    if let Some(at) = change.arrive { walker.pos = at; }
    if let Some(heading) = change.facing { walker.facing = Dir8::from_heading(heading); }
    camera.center = walker.pos;                  // a cut
}
// Each frame: places.fade() rises 0 -> 1 -> 0; grade the canvas or dissolve with it.
```

- **One collision world and one bake cache per place**, not one world cleared on each move.
  Blockers are global to a world, so a prop drawn past one place's edge would block the
  neighbour that shares those coordinates; and `euc_iso::ChunkCache` is keyed by world chunk
  only, so a shared cache can show the neighbour's ground past a place's edge.
- **Keep `arrive` outside the destination's own exit zones**, or the player is sent straight back.
- **Without a move** (GAME-59, at `review`): `set_active(id)` puts the player in a place at once,
  for a loaded save, waking up somewhere or a test; it drops a move under way, and reports no
  `PlaceChange`, so place the player yourself. `fade_in(secs)` fades from 1 to 0 with no move,
  for a first frame or the start of a day (it counts as a move: `is_moving()` is true and `go`
  waits). Follow `set_active` with `fade_in` to fade the new place in.
- **Within one place** (a teleport that lands in the same area): `hop(secs, arrive)`, or
  `go_to(id, secs, Arrival::at(pos).facing(h).tag(t))` for any place, the active one included.
  It fades like a move and gives a `PlaceChange` with `from == to` (`is_hop()`) at its midpoint.
  `go` and `take_exit` still refuse the active place; take a same-place exit with
  `go_to(exit.to, secs, (&exit).into())`.
- **Calling a move off:** `cancel()` before the midpoint fades back with no change and returns
  true. From the midpoint it is too late: the place has changed and you have had the
  `PlaceChange`, so it returns false and the move runs to its end.
- **The fade is drawn by the game.** Use `fade()` for a full-canvas quad's alpha
  (`CanvasQuad::tinted`) or a dither threshold; with `ui.reduced_motion`, pass 0 seconds to cut.

## Streamed regions

_Round 2: built on `main` at `e7c870d`, at `review` (a person has not marked it done yet)._

For an endless area, `euc_tilemap::StreamedRegions::update` lays out the regions round the camera
and drops the far ones. Its `load` callback fills a region (`RegionLoad::set_cells` for the cells,
`add_blocker` for its props, `contains` to skip a prop drawn past the region's edge), and its
`unload` callback drops what the game kept; the region's collision chunk and blockers go together.
For the drawing, `euc_iso::ChunkProps` keeps props by chunk and region (`add` per region,
`remove_region`, `in_chunk` in the scenery closure, `invalidate_changed` before
`ChunkCache::update`), so chunks baked before a region's props existed are baked again. The
cache's LRU eviction bounds memory.

## Diorama rooms

_Round 2: built on `main` at `e7c870d`, at `review` (a person has not marked it done yet)._

A room drawn as a small diorama on paper: `IsoFrame::set_paper(colour)` gives every empty pixel
the paper colour, and `IsoCamera::fit_box(lo, hi, fill)` frames the room at whole pixels a metre,
filling at most that share of the canvas ([Camera](camera.md)).
