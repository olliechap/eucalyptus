# Places and rooms

A game with a town, a forest and rooms indoors needs to know which place the player is in, what
collides there, what is drawn there and how to move between places.

## Today

The engine has no scene or place type for 2D games yet (GAME-58). Until it lands, this is the
pattern that works and keeps to what the engine has:

- **One collision world per place.** Give each place its own `CollisionWorld` rather than laying
  places side by side in one world. Blockers are global to a world, so a prop drawn past one
  place's edge for looks would otherwise block the neighbour that shares those coordinates.
- **One bake cache per place.** `euc_iso::ChunkCache` is keyed by world chunk only. Keep a cache
  per place, or call `ChunkCache::clear` on a change of place; otherwise a place's ground seen
  past its own edge can show the neighbour's.
- **Exits as zones.** An exit is a rectangle in the place's world that the walker's position
  enters; the game swaps the current place and cuts the camera (set `FollowCamera2d::center`).
- **The fade is the game's.** Draw a full-canvas quad with a rising alpha (`CanvasQuad::tinted`),
  or fade a `euc_ui` panel; respect `ui.reduced_motion` by cutting instead.
- **Streamed regions.** For an endless area, let `euc_tilemap::StreamedGrid` say which regions to
  lay out and drop round the camera; insert each as a collision chunk plus its blockers, and
  `ChunkCache::invalidate` what changed. The cache's LRU eviction bounds memory.

## Not built yet

- Places and moving between them (GAME-58, filed in round 2, PR #1045): a place handle that owns its
  props, ground, collision and cache, and a transition helper (fade or dither dissolve). Check its
  status at your pin before writing your own, and keep yours behind one type so it can be swapped.
- `IsoFrame::set_paper` (empty pixels take a paper colour) and `IsoCamera::fit_box` for diorama
  rooms (ISO-39, filed in round 2, PR #1045).
