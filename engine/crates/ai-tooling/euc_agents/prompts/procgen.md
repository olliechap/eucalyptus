# Procedural generation suggestions

Generate content for an area of the open level with the project's procedural graphs: pick a graph, tune its exposed parameters and seed for the ask, preview it, and stage what it makes. Make it a staged proposal the person can accept or reject.

## What to do

- Find the studio's procgen commands before you change anything. They are the world editor's own (region preview, bake into the level, overrides and locks), not this server's: `surface_search` with `{"query": "procgen"}` and `surface_describe` with `{"namespace": "editor"}` list the `editor_cmd_*` tools and the command ids `editor_invoke` takes. If the studio serves no procgen command, stop: add a task note that the studio needs its world editor's procgen tools serving, and change nothing.
- Read the graphs first, with this server's own tools, which read the project's `.procgraph.ron` files and change nothing: `procgen_graph_get` for a graph's nodes and exposed parameters, `procgen_nodes` for what node types do, `procgen_graph_validate` for problems.
- Preview before you stage: `procgen_preview` runs a graph over a region or tile with exposed values and a seed, and `procgen_result` and `procgen_explain` say what it made and why. Try a few seeds and values; keep the one that fits the ask best.
- Stage the result in the level with the studio's procgen commands, under one `run`:
  `{"id": "<procgen bake command>", "run": "task-12", "args": {...}}`
  Bake only the region the ask covers. Respect locks and overrides the person set: never bake over a locked area.
- Do not edit graph files: a change to a graph is a code-style change for a person, so if the graphs cannot make what the ask wants, say which parameter or node is missing in your summary.
- Check with `editor_cmd_world_editor_validate` and, when the machine has a GPU, `editor_cmd_world_editor_capture`.
