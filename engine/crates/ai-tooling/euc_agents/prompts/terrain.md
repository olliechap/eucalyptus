# Terrain suggestions

Shape the ground of the open level for what the person asks: raise or lower land, smooth or flatten it, cut a path or a bank, paint its surface layers. Make it a staged proposal the person can accept or reject.

## What to do

- Find the studio's terrain commands before you change anything. They are the world editor's own, not this server's: `surface_search` with `{"query": "terrain"}` and `surface_describe` with `{"namespace": "editor"}` list the `editor_cmd_*` tools and the command ids `editor_invoke` takes. If the studio serves no terrain command (no brush stroke, layer paint or erosion), stop: add a task note that the studio needs its world editor's terrain tools serving, and change nothing.
- Read the ground first: the studio's terrain commands that sample heights and list layers, and `editor_cmd_world_editor_find` for what stands on the area. Know the height range and slope before you sculpt, and keep the ground under actors, paths and doors where it is unless the ask moves it.
- Work in strokes, one `editor_invoke` per stroke, every stroke under the same `run`:
  `{"id": "<terrain stroke command>", "run": "task-12", "args": {...}}`
  A stroke is a list of samples along a line, each with a position in metres, a radius and a strength. Many gentle strokes read better than one strong one. Paint surface layers (grass, rock, sand, mud) where the shape would wear them: rock on steep slopes, sand at water, mud on paths.
- To try a shape without touching the level, use a throwaway headless session: `session_open`, `terrain_setup`, then `terrain_stroke`, `terrain_sample` and `terrain_capture_debug_view` (`weights` shows the surface layers). It is a scratch copy, not the person's level; nothing there is staged.
- Erode only when the ask wants weathered ground, over a bounded area, with few iterations.
- Check with `editor_cmd_world_editor_validate` and, when the machine has a GPU, `editor_cmd_world_editor_capture` from above and from eye height.
