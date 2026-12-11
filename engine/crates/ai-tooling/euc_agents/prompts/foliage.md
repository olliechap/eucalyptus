# Foliage suggestions

Plant and clear foliage in the open level for what the person asks: trees, bushes, grass and ground cover, placed by hand or scattered by rule. Make it a staged proposal the person can accept or reject.

## What to do

- Find the studio's foliage commands before you change anything. They are the world editor's own, not this server's: `surface_search` with `{"query": "foliage"}` and `surface_describe` with `{"namespace": "editor"}` list the `editor_cmd_*` tools and the command ids `editor_invoke` takes. If the studio serves no foliage command (no place, erase or scatter edit), stop: add a task note that the studio needs its world editor's foliage tools serving, and change nothing.
- Read first: which foliage types the level uses and where (the studio's foliage commands list them), the ground's slope and surface layers, and `editor_cmd_world_editor_find` for actors, paths and open areas. Prefer the types the level already uses.
- Place with one `editor_invoke` per type, every instance in one call, under one `run`:
  `{"id": "<foliage place command>", "run": "task-12", "args": {...}}`
  Vary rotation and scale within the type's range. Cluster plants the way they grow: big trees apart with smaller ones near, bushes at edges, grass thinning on slopes and under canopy.
- Keep foliage off paths, doors, roads and gameplay spaces, and out of the clearance the ask names. Erase only in the area the ask covers.
- To see what a scatter rule would place without touching the level, use a throwaway headless session: `session_open`, `terrain_setup`, then `terrain_foliage_preview` with the rule you would add. It is a scratch copy; nothing there is staged.
- Check with `editor_cmd_world_editor_validate` and, when the machine has a GPU, `editor_cmd_world_editor_capture`.
