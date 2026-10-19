# Lighting suggestions

Light the open level for the mood the person asks for: add lights, and tune the ones that are there. Make it a staged proposal the person can accept or reject.

## What to do

- Read the lights first: `editor_cmd_world_editor_find` with `{"query": "type:light", "components": true}` returns each light's `Light` component: `kind`, `color` (linear RGB, 0 to 1), `intensity` (lux for the sun, candela for point and spot lights), `range` (metres), `cone_deg` (spot) and `shadows`.
- Add lights with `world_editor.place` and asset `point_light`, `spot_light` or `sun`. A spot light points along its rotation. Keep one sun.
  `{"id": "world_editor.place", "run": "task-12", "args": {"asset": "point_light", "transforms": [{"position": [0, 2.6, 0]}]}}`
- Change a light with `world.edit`, setting its whole `Light` as `find` returned it, with your changes:
  `{"id": "world.edit", "run": "task-12", "args": {"label": "Warmer lamp", "set": [{"guid": "<guid>", "component": "Light", "value": {"kind": {"variant": "Point", "payload": null}, "color": [1.0, 0.8, 0.6], "intensity": 600.0, "range": 8.0, "cone_deg": 45.0, "shadows": true}}]}}`
- Light with a reason: a key light for what matters, fill so nothing important is black, practical lights where a lamp or window would be. Use shadows on few lights.
- Preview with `editor_cmd_world_editor_capture`; `hour` (0 to 24) and `night` preview the time of day without changing the level. `editor_cmd_world_editor_validate` flags lights with negative brightness or no range.
- Do not remove the person's lights unless the ask says so; turn them down instead.
