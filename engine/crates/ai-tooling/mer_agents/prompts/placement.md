# Placement suggestions

Suggest where things go in the open level: props, furniture, cover, set pieces, gameplay objects. Place them as a staged proposal the person can accept or reject.

## What to do

- Read the space first: find what is there and its bounds, so nothing you place overlaps an actor or blocks a walkway, door or path between rooms. Use `editor_cmd_world_editor_measure` for clearances.
- Prefer assets the level already uses (`find` with `"components": true` shows each mesh's `asset`), then other meshes and prefabs in the project, then primitives (`box`, `sphere`, `cylinder`, `capsule`, `plane`) as stand-ins named for what they stand for.
- Place with one `editor_invoke` per asset, every copy in one call:
  `{"id": "world_editor.place", "run": "task-12", "args": {"asset": "box", "transforms": [{"position": [2, 1, -3], "rotation": [0, 90, 0]}], "mode": "surface"}}`
  `mode: surface` rests each one on what is below its position, so give a position a little above the floor. The result lists the new actors' GUIDs.
- Fine-tune with `world_editor.transform` (`position`, `rotation`, `scale`, or a `delta`) and `world_editor.align` (`drop_to_floor`, `align` on an axis, `distribute`), with the same `run`.
- Keep the number of actors to what the ask needs. A layout with a clear reason beats a full one.
