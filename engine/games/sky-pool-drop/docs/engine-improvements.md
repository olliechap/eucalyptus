# Engine improvements

Recommended changes to the shared engine for this game. Add a row only when a later prompt has a real recommendation. Do not invent rows.

| Area | Recommendation | Why | Status |
| --- | --- | --- | --- |
| Gameplay movement (`mer_gameplay`) | An `External` movement mode, ladder stamina with a hang, and a camera pivot offset | The game's fall model and the hoist move Troy themselves; the design's ladder drains grip; the camera leads where Troy is heading and sways in the wind | Done, eb1e857 |
| New-game flow (`mer_knowledge`, `mer_editor` new-game page) | Optional systems in the new-game questions: wind, crowds and cutscenes | The flow could not make a game that needed the weather, behaviour or narrative modules | Done, fd46ed4 |
| Wind (`mer_weather`) | A gust boost a game sets on the wind field, felt everywhere at once | The game runs its own gust schedule, so the warning and the push line up for every reader of the field | Done, a386114 |
| Animation parameters (`mer_gameplay`) | An `external` animation parameter for the `External` movement mode | The anim parameters must cover every movement mode, or the merged animation code does not build | Done, cf07d6a |
| Moving platforms (`mer_physics`, `mer_gameplay`) | Carry a grounded pawn with the kinematic body it stands on | The hoist cage and the trolley move; the game rides the cage in `External` mode and places Troy itself | Needed |
| New-game template text (`mer_knowledge`) | Drop the template's "starter code arrives with gameplay framework v1" and "design notes are all Open" lines once a game has code and a decided design | The generated README went stale as soon as the game was written | Needed |
| Studio guide (`docs/studio.md`) | Describe the new-game Systems step | The guide does not mention the step fd46ed4 added | Needed |
| UI text (`mer_ui`) | Text shadow, `font-family`, descendant selectors and a ring meter | `07-look.md` asks for white type with a soft shadow and no panels, and a stamina ring; the HUD uses faint panels and the meter bar until then | Needed |
| Static mesh tangents (`mer_renderer`, `mer_materials`) | Tangents in the static vertex format, so glTF normal maps can draw | The figures and props import with normal maps that the client has to leave off | Needed |
| Sky backdrop (`mer_env_render`, `mer_lighting`) | A sky the deferred path draws behind the scene that matches the `SkyLight` | The client drew the sky as an emissive dome far out | Done, 9038877 |
| Camera collision layers (`mer_gameplay`) | A layer mask for the camera's sweep, so it can pass through see-through geometry | The mast is an open lattice with a solid box collider. At the top of the tier one and tier two ladders the camera popped into Troy's back and stayed pinned to the mast | Done, e1f4ea7 |

## Details

### Gameplay movement

`MovementMode::External` leaves the feet alone for a tick so a game can move the pawn. Ladder stamina drains while climbing (`ladder_drain_moving`, `ladder_drain_idle`), and an empty meter hangs the pawn until `stamina_resume` comes back at `hang_regen`. With both drains at 0 the ladder is free, as before. The camera's `pivot_offset` moves the point it orbits, for a lead or a sway; the rig keeps it until the game changes it. Tests are in `mer_gameplay/tests/movement.rs` and `tests/framework.rs`.

### New-game flow

`docs/game-engine/new-game.ron` gains optional systems (wind, crowds, cutscenes) that add `mer_weather`, `mer_behavior` and `mer_narrative` to a game. The check and its tests cover them.

### Wind

`WindField::set_gust_boost` adds a gust, as a share of the mean speed, on top of the field's own gusts everywhere at once. A game or script drives it from a gust schedule. Negative and non-finite values read as 0. The spec is `docs/game-engine/modules/world/time-weather.md`.

### Animation parameters

The phase-2 merge brought animation parameters that name each movement mode. `external` joined them so the `External` mode maps to a parameter.

### Moving platforms

Character movement does not move a pawn with the body under it. The game works around it for the hoist; a general carry would let any game ride lifts and trolleys.

### New-game template text

The template README says the game has no gameplay code and that the design is Open. A game that grows past that has to rewrite it by hand.

### Studio guide

`docs/studio.md` lists the new-game steps without Systems.

### UI text

The theme has no text shadow or font family, and selectors match one element only, so each button carries its own class. There is no ring widget for stamina.

### Static mesh tangents

The static vertex format has no tangent, so normal maps cannot be sampled. The client maps every other glTF material field.

### Sky backdrop

Without a drawn sky, the far background was the clear colour, so the client drew an emissive dome tinted from each round's sky light. `mer_env_render`'s sky and fog pass (9038877) now draws the analytic sky where nothing was drawn and hands lighting the sky's ambient. The client uses it and has dropped the dome.

### Camera collision layers

`CameraParams::collision_layers` (default every layer) limits the layers the camera's sphere sweep hits. The game puts pieces tagged `lattice` on their own layer and leaves it out of the rig's mask, so the camera passes through the mast. The client hides lattice bars within 0.6 m of the camera so a post at arm's length does not fill the frame. Tests: `mer_gameplay/tests/framework.rs` (`camera_passes_through_layers_it_does_not_collide_with`) and the game's `tests/camera.rs`.
