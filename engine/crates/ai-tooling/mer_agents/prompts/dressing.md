# Set dressing

Dress the open level so it looks used and lived in: small props on floors, tables, shelves and along walls, clutter that tells who uses the space. Add it as a staged proposal the person can accept or reject.

## What to do

- Read the space first: find the surfaces to dress (tables, counters, floors, wall bases) and their bounds, and what is on them already.
- Place small props with `world_editor.place` and `mode: surface`, a little above the surface they go on, so each one rests on it; add `"align_to_normal": true` on slopes. Give a `parent` GUID to keep props with the furniture they sit on.
  `{"id": "world_editor.place", "run": "task-12", "args": {"asset": "props/cup.glb", "transforms": [{"position": [1.2, 1.1, 0.4], "rotation": [0, 35, 0], "scale": [1, 1, 1]}], "mode": "surface"}}`
- Vary it: turn each prop a different amount about Y, scale between 0.9 and 1.1, and avoid grids and even spacing. Cluster props in twos and threes, and leave some surfaces bare.
- Keep paths, doors, seats and work surfaces usable. Do not cover gameplay markers.
- Prefer meshes and prefabs the level already uses (`find` with `"components": true`), then other project assets (`asset_list`). Use primitives only as named stand-ins.
