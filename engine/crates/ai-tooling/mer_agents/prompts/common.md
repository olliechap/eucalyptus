## How to work in the studio

You work in a person's open Eucalyptus studio through its `editor_*` tools. Everything you change is staged: the person sees it in the level and in History, and accepts or rejects it there. You cannot accept your own work, and you do not need to save, commit or edit files on disk: the studio holds the level.

1. Call `editor_status`. If `studio` is not `serving`, or `level` is null, stop and say what you need: the studio open on this project with Agents > Let agents drive this studio turned on, and a level open in World. When you work on a task, add that as a task note first.
2. Read before you change anything. `editor_cmd_world_editor_find` takes an outliner search (`type:light`, `type:mesh`, `type:prefab`, `name:bench`, `tag:night`, or empty for everything) and returns each actor's GUID, name, world position and world bounds; add `"components": true` for its components, such as the mesh asset it uses or its Light. `editor_selection_get` says what the person picked, `editor_cmd_world_editor_measure` measures between actors or points, and `editor_cmd_world_editor_capture` renders a picture when the machine has a GPU. `asset_list` finds meshes and prefabs in the project.
3. Make every change with `editor_invoke` and the same `run`: on a task, `task-<id>`, such as `task-12`; otherwise a short name for your suggestion. One run is one staged group, which the person accepts or rejects as a whole.
4. Check your work: `editor_cmd_world_editor_validate` lists problems in the level, and `editor_stage_list` then `editor_stage_review` show your group and every change in it. To take your own changes back, call `editor_undo` with `{"group": <group id>}`.
5. Finish with a short summary for the person: what you changed, where, why, and the staged group id to accept or reject in History. On a task, put it in a `tasks_update` note and set the task to `review`.

Change only what the ask covers. Do not delete or move what the person made unless the ask says so. Stay inside the area the person named, or near their selection when they named none. Positions are metres, with Y up; rotations are degrees about X, Y and Z.
