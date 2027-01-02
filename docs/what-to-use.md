# What to use for X

A short map from what a game needs to what the engine already has, for game makers (and the
agents working for them). The 2D rows come first, and the 3D ones are under
[3D games](#3d-games). Each row names the crate and the type or function; the crate docs and module specs say more.
The [game developer guide](guide/README.md) walks through each task with an example.
If what you need is not here, check the crate table in [`engine/README.md`](../engine/README.md)
before writing it yourself, and record a real gap in your game's `docs/engine-improvements.md`.

## Randomness and procedural generation

| Need | Use |
|---|---|
| A seeded random stream (dice, loot, spawns) | `euc_math::Rng` (PCG, seeded with SplitMix64; one `StreamId` per use) and `Rng::range_u32` for unbiased ranges |
| Items, an inventory with slots and equipment, loot tables | `euc_gameplay`'s `ItemCatalog`, `Inventory`, `InventoryTxn` and `LootTables` (guide: [Items, inventory and loot](guide/items.md)); `Carried` for a plain count |
| Abilities with tag conditions, costs, cooldowns and timed steps; an item that casts one; one that takes what you aim at | `euc_gameplay`'s `AbilityDef`, `AbilityLibrary`, `try_activate`, `preview_target` and `InventoryOp::Use` (guide: [Abilities](guide/abilities.md)) |
| A fresh seed for a new run, on desktop and in the browser | `euc_platform::entropy_seed()` (outside the fixed tick; record it with the run) |
| A random value from a position or an id, with no state | `euc_math::HashRng` |
| Value, Perlin or simplex noise, fBm, domain warp | `euc_math::Noise` (`value2`, `perlin2`, `simplex2`, `fbm3`, `domain_warp3`) |
| Points spread evenly with a minimum gap (trees, rocks, spawn points) | `euc_math::poisson_disc` |
| Deterministic `sin`, `cos`, `atan2` on the fixed tick | `euc_math::det` |

## Moving, colliding and pathing on the ground plane

| Need | Use |
|---|---|
| A collision grid with chunks, props as oriented boxes, circle moves, raycasts, sight | `euc_tilemap::CollisionWorld` (`move_circle`, `raycast`, `line_of_sight`, `insert_chunk`, `add_blocker`) |
| Many enemies on a 3D navmesh, chasing, climbing | `euc_nav::Crowd` (guide: [Crowds and hordes](guide/crowds.md)) |
| Enemies that fly, hover over a target and swoop | `euc_nav::FlightCrowd` over `euc_nav_build::bake_flight` (guide: [Flying enemies](guide/flying.md)) |
| A body that walks, brakes, slows on slow ground and faces eight ways | `euc_gameplay_topdown::Walker`; `step_scaled` for a sprint or a slow |
| A stamina meter (sprint, dodge) with a regen delay and an exhausted state | `euc_gameplay_topdown::Stamina` |
| A car that drifts | `euc_gameplay_topdown::ArcadeCar` |
| Path following round obstacles, or to the nearest reachable cell of a blocked goal | `euc_gameplay_topdown::GridPathFollower` (`plan`, `plan_near`) |
| Knowing a walk arrived or gave up (tap to walk) | `GridPathFollower::with_give_up` and `status()` (`FollowStatus`) |
| A fence or bench the player places or removes | `CollisionWorld::add_blocker` and `remove_blocker`, not a rebuilt chunk |
| Blockers that come and go together (a region's props, a door, a dressing pass) | `CollisionWorld::add_blocker_in` with a `BlockerScope` (`Chunk(key)` goes with `remove_chunk`; `Group(n)`), `remove_scope`, `set_scope_enabled` to mask |
| "Who is in this arc in front of me" (melee, cones) | `euc_tilemap::Sector`, `overlap_arc`, `CollisionWorld::overlap_arc_visible`; `overlap_circle` for a radius |
| "The first body this ray passes within r of, before a wall" (bullets, pellets) | `CollisionWorld::raycast_bodies` over a `Body` slice |
| NPC sight cone, hearing and reaction delay | `euc_gameplay_topdown::Perception`, `SoundEvent`, `heard_by` |
| 3D ground that is slippery, slow or bouncy | `euc_gameplay::SurfaceMovement`, by physics `SurfaceType` (GAME-67) |
| Rivers, wind, bounce pads, low gravity, knockback on a 3D pawn | `euc_gameplay::MovementVolume` on a sensor, `MovementPush` on the pawn (GAME-68) |
| Swimming, diving and breath on a 3D pawn | `MovementVolume { swim: true, .. }` or `MovementPush::water`, and `Breath` (GAME-69) |
| A 3D character's arms, spine and head aimed at a target | `euc_animation::AimLayers` (ANIM-35) |
| A camera that follows with a dead zone | `euc_gameplay_topdown::FollowCamera2d` (any units, so projected pixels work too) |
| A 3D camera behind the shoulder or in the eyes, with shake, kick, landing dip, smoothed steps and a wider view at speed | `euc_gameplay::camera::CameraRig` with `CameraParams::feel`; `ShakeTriggers::on` and `kick_on` (guide: [Camera](guide/camera.md)) |
| Slow motion, a freeze on a big hit, a pause | `Client::time_flow` (`euc_kernel::TimeFlow`) and `Client::game_dt` (guide: [Slow motion and hit stop](guide/time.md)) |
| Loading a game in steps, with the window answering and a line over the bar | `run_in_steps` and `MakeStep` (guide: [Start a 3D game](guide/start-3d.md#starting-up-and-when-something-goes-wrong)) |
| Showing how far a starting game is | `ClientDesc::loading` and `ClientDesc::loading_bar` (guide: [Start a 3D game](guide/start-3d.md#starting-up-and-when-something-goes-wrong)) |
| What the engine reported, on a player's computer | `ClientDesc::log_file` (on by default) and `ClientDesc::log_hook` |
| Several places (outdoor areas, rooms) kept apart, with a fade between them | `euc_gameplay_topdown::Places<P>` (`go`, `take_exit`, `tick` gives the `PlaceChange` at the midpoint, `fade()` for a canvas grade or dither dissolve) and `ExitZone`; one `CollisionWorld` and `ChunkCache` per place, not one world cleared on each move |
| Putting the player in a place with no transition (a loaded save, waking up, a test), a teleport within one place, a fade-in alone, or calling a move off | `Places::set_active`, `Places::hop` or `go_to(id, secs, Arrival)` (a `PlaceChange` with `from == to`), `Places::fade_in`, `Places::cancel` (GAME-59), not `go(id, 0.0)` then `tick(0.0)` or a jump of your own |
| The heading the player arrives with through an exit, and which exit it was | `ExitZone::with_facing` and `with_tag`, read off the `PlaceChange`'s `facing` and `tag` (GAME-59), not a lookup of your own |

## Big and endless maps

| Need | Use |
|---|---|
| Which regions to generate or load round the player, and which to drop | `euc_tilemap::StreamedGrid` and `StreamChanges` |
| Collision for regions as they arrive | `CollisionWorld::insert_chunk` and `remove_chunk` (a missing chunk reads as the `outside` value) |
| Laying out regions as the player walks and dropping them, collision and props together | `euc_tilemap::StreamedRegions::update` with a `load` callback (`RegionLoad::set_cells`, `add_blocker`, `contains` to skip props drawn past the edge) and an `unload` callback |
| A 2D map larger than memory, streamed around the camera | Cook it with `eucalyptus-cook tilemap chunks`, or `euc_tilemap_cook::MapCooker::cook_chunked` (`.tilechunks`; `cook_world` joins a Tiled `.world` file or an LDtk world into one map); `euc_tilemap::StreamedTileMap` with `IoChunkReads` over `content.io()`: `update` each frame, `visible_sets` to draw, `value_cells` in `StreamedRegions`' `load`, and hold the fixed tick until `ready`; `charge_to` shows its memory in the IO overlay; `set_tile` and `set_value` edit any of its layers, `reset_cell` sets one cell back, `save_edits` and `restore_edits` carry the edits through a save (guide: `docs/guide/big-maps.md`) |
| A follow camera that never shows past an iso map's edge | `FollowCamera2d`, then `IsoCamera::clamp_to_ground(lo, hi, height)` (the map's projected diamond, not a screen box) |
| A follow camera that may pass an iso map's edge, or follows on a map smaller than the view | `IsoCamera::clamp_to_ground_with(lo, hi, height, ClampMode::Corners { overscan_m })` or `ClampMode::Centre` |
| A palette that changes (seasons, night) over baked chunks | Pass the new `Palette` to `ChunkCache::shade_baked`: it shades every chunk again by itself |
| A `Sun` or `IsoShading` that keeps compiling when fields are added | `Sun::new(dir).with_ambient(..)`, `IsoShading::default().with_dither_amount(..)`, or a literal ending `..Default::default()` |
| Props of streamed regions drawn into baked chunks that were baked before the props existed | `euc_iso::ChunkProps` (`add` per region, `remove_region`, `in_chunk` in the scenery closure, `invalidate_changed` before `update`) |
| Fog of war, a "seen" map | `euc_tilemap::ExploreMask`: `reveal_visible`, `changed_since`, `snapshot` |
| Seen ground that fills in over a second, a ragged rim | `ExploreMask::set_draw_in` and `advance`, `set_edge_noise` |
| Keeping only the mask near the camera | `ExploreMask::take_chunk` and `insert_chunk` |

## Drawing

| Need | Use |
|---|---|
| UI gradients, polygons, round clips, pictures drawn small | `euc_ui::DrawList::gradient`, `polygon`, `push_clip`; `ImageStore::add_mipped` (guide: [UI](guide/ui.md#draw-shapes-of-your-own)) |
| Fading what is close to a 3D camera, or between it and the player | `euc_renderer::ViewFade` on the `Camera` or `View`, with `FLAG_NEAR_FADE` and `FLAG_SIGHT_FADE` on what may fade (guide: [Camera](guide/camera.md#3d-fade-what-gets-in-the-way)) |
| A 3D cylinder, cone, tube, ball or rounded box made in code, and many still ones drawn at once | `euc_renderer::MeshData::cylinder`, `cone`, `tube`, `rounded_box`; `MeshJoiner` (guide: [Shapes from code](guide/shapes.md)) |
| A low-resolution pixel canvas scaled to the window | `euc_client::ClientDesc::two_d()` and the renderer's `Canvas2d` |
| A texture rewritten every frame (a CPU-drawn picture) | the canvas's streaming textures (REND-27) |
| The mouse in canvas pixels | `Client::cursor_canvas` |
| A lake, a pool, a river or a sea in a 3D game, with its colour, ripples and lamps in it | `euc_env_water::WaterWorld`, then `EnvironmentHandle::draw_water` each frame and `WaterLook` for the look (guide: [Water and waves](guide/water.md)) |
| Small HUD text | `BitmapFont::small` (a built-in 4 × 6 font); `BitmapFont::debug` is 8 × 8 |
| Text that stays readable over busy ground | `TextStyle::outlined`, `shadowed`, `boxed` with `BitmapFont::styled_quads` |
| A monospace UI font (panels, stats, logs) | `euc_ui`'s `mono-font` feature (or `euc_client`'s), `euc_ui::add_mono_font(ui.text_system())`, then `font-family: monospace` or the theme's `.mono` class (UI-22; JetBrains Mono, OFL-1.1) |
| A panel in the engine's UI drawn each frame over the game | Your own `UiTree` and signals, then `Client::update_ui(&mut ui, &mut cx, dt)` before `render`/`render_2d`; `euc_client::PanelSample` is a small example (KERN-46) |
| Damage, healing or score numbers that pop out of the world and add up | `euc_ui::NumberPops` with a `FloatingNumbers` widget (UI-41; `docs/guide/ui.md`) |
| A banner that enters, holds and leaves, a pulse, a timed UI sequence | `@keyframes` and `animation` in a style sheet, then `UiAction::AnimationEnded` for the next step (UI-42) |
| An inventory, score board, shop or feed: rows that follow a list | a `.mui` template's `each` with a `key`, or `euc_ui::KeyedRows` in code (UI-44; `docs/guide/ui.md`) |
| A card or slot used many times, with a different item each time | a `.mui` template's `parts`, with props and slots (UI-44) |
| A number that counts to its new value; a prize wheel, crate or slot strip | `euc_ui::Counter`; `euc_ui::Reel` with `stop` set to the item the game picked (UI-43) |
| Text at window resolution over a scaled canvas, menus | `euc_ui`, which draws after the canvas |
| Isometric or dimetric projection, picking a ground point at a height | `euc_iso::IsoProjection`, `IsoCamera`, `screen_to_plane` |
| Depth-tested boxes, roofs, spheres, capsules, cylinders and sprites on the CPU | `euc_iso::IsoFrame` with `Draw` and `Prim`; `draw_parallel` over the job pool |
| Shading ramps, dither, sun shadows, edges, ambient occlusion | `euc_iso::Ramp`, `Palette`, `IsoFrame::shade`, `shadows`, `edges`, `ambient_occlusion` |
| Edges that darken or warm an object's own colour, never on the ground | `EdgeStyle::tinted()` with `outline_tint`, `behind_tint`, `rim_toward`, `rim_mix`; `skip_ground`, `with_ground_slope(proj)` |
| Hundreds of animated background people in a 3D world | `euc_char_render`'s `CrowdCharacter` and `Crowds` (atlas from `euc_client::bake_crowd_atlas`, frames from `euc_client::install_crowd_frames`) with `euc_animation::CrowdAnim` (CHAR-07); past 80 m or the LOD2 cap they draw as geometry's impostors: `Crowds::use_impostors` and `set_impostor`, baked from `crowd_posed_mesh` (CHAR-08); they cast shadows as characters do (`CrowdCharacter::cast_shadow`, true by default), and their impostors' shadows reach lighting's maps when lighting takes the same table (`LightingFeature::with_impostors`) (CHAR-25); they dissolve into their impostors over a band past 80 m (`r.char.crowd_fade_pct`) and keep their place under the cap by a margin (`r.char.lod2_cap_margin_pct`) (CHAR-28); one the cap turns or whose tier makes it an impostor fades over `r.char.crowd_switch_frames` frames (CHAR-31); a crowd mesh with parts draws each part in the material its outfit gives (`Crowds::add_part_variants`), and an outfit can have its own impostor bake (`set_outfit_impostor`) (CHAR-32); a crowd mesh part can be alpha-cut (hair cards, lace) with `Crowds::set_part_coverage`, in its shadows and on the promoted character too, with the impostor baked masked (CHAR-35); a pedestrian's skin (its first part) draws with the pre-integrated skin model when its entity has a `CharacterSkin`, as its promoted character does (`Crowds::set_skin` for handle members) (CHAR-33); a pedestrian's clip change can fade instead of cut, with `PhaseOnly::crossfade_to` called by the game (crowd bodies draw the blend, carried by `euc_client::install_crowd_frames`) (ANIM-27); each wears a variant of its archetype picked by its seed: a `CrowdVariantTable` (RON) registered with `Crowds::add_variants` and bound with `set_variants`, the seed in `CrowdCharacter::seed` from `PopulationMember::appearance_seed` in the game's `MemberHooks::spawned`, the mesh's impostor baked white; the promoted character wears it too (CHAR-26); with population, `euc_client::install_population_tiers` gives each pedestrian its LOD table row from `PopulationMember.tier` (a game marks its pawn `CharacterTier::Player`, and pins Minimal pedestrians with `AnimLodPin(AnimLod::PhaseOnly)` in its `MemberHooks` so they stay crowd bodies) (CHAR-29) |
| A soft round shadow under a character, a crowd member or any object, without lights or shadow maps | `Crowds::set_blob_shadow` per crowd mesh, `Characters::set_blob_shadow` or the `CharacterBlobShadow` component, `CharacterFeature::blob_shadows` for anything else; `r.char.blob_shadows`, `r.char.blob_shadow_distance_m` (CHAR-37); `r.char.crowd_cast_shadows` off drops crowd bodies out of shadow maps for cheap builds (CHAR-38); see [Draw a crowd](guide/draw-a-crowd.md) |
| A modelled character's colour, metal-rough and emissive textures | `Characters::set_part_maps` per part with `PartMaps` (CHAR-39); `Crowds::set_part_maps` per crowd mesh part (CHAR-40); see [Draw a crowd](guide/draw-a-crowd.md#textures-on-a-modelled-character) |
| A 3D character whose locomotion is picked from a large set of clips (motion matching) | `euc_animation`'s `MotionDatabase`, `MotionMatcher` and `MotionGoal`, played by `anim.motion_match` (ANIM-10) |
| Figures posed from bones, with keyed clips and notifies on a frame | `euc_iso::Rig`, `FigureClip`, `ClipPlayer` (`advance` returns the clip's `FigureNotify` ids) |
| Baked static scenery per chunk | `euc_iso::ChunkCache` (`update`, `compose`) |
| Fog of war drawn over an iso frame | `euc_iso::draw_explore_mask` |
| Objects that appear whole when the ground they stand on is seen, with the ground behind showing until then | `Draw::with_anchor`, `IsoFrame::with_under_layer` (or `ChunkCache::with_under_layer`), `reveal_anchors` |
| Leaves and grass that sway in baked chunks; stains added after the bake | `Draw::with_sway` and `ChunkCache::set_flutter_time`; `ChunkCache::add_decal` with a `Decal` |
| Grass tufts on baked ground, and canopies or stalks that bend from their base in a rolling gust | `ChunkCache::with_tufts(Tufts { .. })` (or `GpuChunkCache`'s) with `update_with_ground`; `Sway::bend` / `Sway::reach`; `ChunkCache::set_gust(Some(Gust::new(direction, wavelength)))` |
| Swaying scenery that holds still for players who turn on reduced motion | `ChunkCache::apply_setting` with `ui.reduced_motion` (or `set_reduced_motion`) |
| Softer dither, and figures that read as solid | `IsoShading::dither_amount` (`iso.dither_amount`), `Ramp::with_dither`, `Ramp::solid` |
| Spheres and capsules that read as round: a glint and light bounced on the underside | `Ramp::with_gloss(Gloss::new(level, colour))`, `Ramp::with_bounce(Bounce::new(floor, grow))` |
| A game's own step offset on baked scenery too | `ChunkCache::shade_baked_with` (as `IsoFrame::shade_with` on the frame) |
| Ramps from a style's formula (scale, then mix toward a colour) | `Ramp::from_recipe` with `RampStep`s |
| A figure or creature drawn at another size | `Draw::scaled_about(pivot, k)` |
| A figure standing on a deck or step | `Draw::translated(Vec3::new(0.0, 0.0, height))` |
| A diorama room on paper, framed at a share of the canvas | `IsoFrame::set_paper`, `IsoCamera::fit_box(lo, hi, fill)` |
| A frame saved as a PNG with no GPU | `IsoFrame::to_png(scale)` (feature `png`) |
| Any RGBA8 buffer saved as a PNG | `euc_iso::png::encode(rgba, w, h, scale)` (feature `png`) |
| Textured ground (grass, road, moving water) under everything | `IsoFrame::draw_ground` with `GroundPaint`, `repaint_animated`; `ChunkCache::update_with_ground` |
| Roofs thinning round the player, a silhouette through walls | `IsoFrame::cut_near` / `CutAway`, `IsoFrame::xray` with `XRay` |
| A keyed clip on the arms over procedural legs | `blend_poses` with a `BoneMask` (`Rig::subtree_mask`), `FigureClip::sample_over` |
| Night: an ambient colour and pools of light round the player and flares | `euc_iso::IsoLights` with `PointLight`s, `IsoFrame::light` (or `light_parallel`); `light_rgba` for figures drawn without depth |
| A night or mood grade over the whole scene, with lamp glass left bright | `IsoLights::with_grade(SceneGrade::new(mul, add).keeping([lamp_ramp_code]))` |
| The same grade on a frame a game lights itself, without `IsoLights` | `IsoFrame::grade(&grade)` (`IsoGpuPasses::grade` on the GPU) |
| A roof's gable ends or a box's walls in another paint | `Draw::with_side_paint` |
| Shadows only on the ground, or added to shadows already marked | `IsoFrame::shadows_with` with `ShadowPass` and `ShadowReceivers::Ground`, `ShadowPass::keeping` |
| Long shadows from a low sun without stripes on the walls it grazes | `Sun::with_slope_bias(1.0)` (live and baked shadows, CPU and GPU) |
| Coloured shadows, shadows on flat ground and flat props | `Sun::with_tint(ShadowTint::new(rgb))`, `ShadowTint::with_ramps` for ramp texels too |
| A cool shadow on the ground that leaves walls and trunks their own hue | `ShadowTint::with_ground(rgb)` |
| Shadows longer or flatter than the face light, and a dark spot under each caster | `Sun::with_shadow_offset(per_metre)`; `IsoFrame::contact_marks` with `ContactMark`s (`IsoGpuLight::set_contact_marks` on the GPU) |
| Shadows of static scenery without drawing every caster each frame | `ChunkCache::with_baked_shadows`, then `shadows_with(.., keeping())` for the moving casters |
| `compose` over the job pool | `ChunkCache::compose_parallel` |
| Moving water recoloured over the job pool | `IsoFrame::repaint_animated_parallel` |
| `shade` over the job pool | `IsoFrame::shade_parallel`, `shade_with_parallel` |
| A still sun's shading worked out once per chunk, not every frame | `ChunkCache::shade_baked` (or `shade_baked_parallel`) after each `update`; `shade` then only shades what was drawn this frame |
| Planks, tile courses and bark in ramp shading | `Ramp::with_grain` and `Grain`; `IsoFrame::shade_with` for a game's own offset |
| Falling through to ground when the layer under is hidden too | `IsoFrame::with_ground_layer`, `ChunkCache::with_ground_layer` |
| The same frame on the GPU | `euc_iso::IsoGpu` and `GpuChunkCache`; switch when the CPU frame no longer fits the budget |
| A character's expressions and other shapes from a glTF file | Nothing to convert: they import by name (APIPE-56); `euc_client::morph_targets_from_ir` for the GPU, `MorphTargets::index_of("smile")` for a shape's index |
| A low-resolution 3D look: big pixels or a soft old-display blur | `r.post.upscaler` `nearest` or `bilinear` with `r.post.scale` 0.5 (or `PostHandle::force_render_scale` for a fixed picture height); no TAA, jitter or sharpening runs (POST-35) |
| A picture style that is the game's, not the player's: set at start and never undone by the settings | `PostHandle::force_upscaler(Some("nearest"))`, `force_color_limit` and `force_render_scale` (POST-37). A change through `PostHandle::update` is put back when the player's settings are applied, which happens after the game starts; make one that should follow them in `Client::on_settings_applied` |
| A final picture smaller than a very sharp screen, enlarged at the end | `r.post.max_output_height` |
| Fewer colours with a dither over the 3D picture, not the UI | `r.post.color_levels` (32 is 15-bit colour) and `r.post.color_dither` (POST-35) |
| A placed model's own moving parts: a door, a lever, a drawer, a machine | `SceneInstance::pose(scene, "open", seconds)` for a clip in the file, `set_node` for one part from code (KERN-54) |
| Where a model's empty node is, to hold a tool or start an effect | `SceneInstance::node_place("grip")` (KERN-54) |
| Clips kept in files of their own, with no mesh or skin | `AnimClip::from_scene(&file, "walk", &skeleton)`, matched by joint name (ANIM-34) |
| Surfaces lit by a painted sky's own colours, warm toward a sunset | Nothing: `AnalyticSky::directional_ambient` is on by default (ENV-31) |
| Hundreds of animated 3D characters on screen | `euc_char_render::Characters::set_mesh_lods` (a lighter mesh by distance, capped near the camera); [Hordes](guide/hordes.md) |

## 3D games

Start from [Start a 3D game](guide/start-3d.md) and its example,
`engine/crates/core/euc_client/examples/third_person.rs`.

| Need | Use |
|---|---|
| Hundreds of sparks, coins, numbers or tracers from one sheet | `euc_renderer::Cards` through `WorldFeatures::cards` (guide: [Shapes from code](guide/shapes.md#many-small-pictures-cards)) |
| A mesh whose vertices change every frame | `GpuScene::update_mesh` (guide: [Shapes from code](guide/shapes.md#bend-a-shape-every-frame)) |
| Leaves lit the same from both sides, or glowing with the sun behind | `Material::keep_normal`, `Material::light_through` (guide: [3D lighting](guide/lighting-3d.md#leaves-and-other-thin-things)) |
| A shader over the finished 3D picture, under the UI; marking things for it | A `RenderFeature` reading `euc_post::POST_GRADED`; `FLAG_USER_0` to `FLAG_USER_2` (guide: [3D lighting](guide/lighting-3d.md#change-the-finished-picture)) |
| A character beside a menu without a turned view | `Camera::with_shift` |
| A character that walks, sprints, crouches, slides, jumps, vaults and climbs | `euc_gameplay::spawn_player` and `MovementParams`, steered by a `ControllerInput` each tick (guide: [3D characters](guide/characters-3d.md)) |
| Bound keys and sticks turned into what the character does | `euc_gameplay::intent_from_actions` with `IntentBindings` |
| Mouse look that reaches the screen in one frame | `euc_input::LookLatch` in `client.input.runtime.look`; `add_turn` for stick look |
| A third-person or first-person camera that stays out of walls | `CameraRig` on the controller, `AimRig` on the pawn, drawn from `CameraView` (guide: [3D camera](guide/camera-3d.md)) |
| Camera shake, cuts, blends between cameras | `CameraRig::start_shake`, `CameraRig::cut`, `ViewCandidate` and `ViewArbiter` |
| Smooth drawing between fixed ticks | `euc_physics::TickRecorder`, `euc_gameplay::PresentationRecorder` and `FramePresenter`, `publish_tick_alpha` (guide: [the frame](guide/start-3d.md#the-frame)) |
| A first level out of boxes, ladders and checkpoints | `euc_gameplay::harness::GreyboxBuilder` (colliders; draw them yourself) |
| A model file's scenery, with its materials | `Client::spawn_scene` (skinned meshes are left out, and named in `skipped`) |
| An animated character from a model file | `Skeleton::from_scene`, `AnimClip::from_ir`, `Characters::add_mesh`, then `SkinnedCharacter`, `AnimGraphInstance` and `ModelFacing` on the pawn, with `install_character_poses`; plain material colours only, no textures yet (CHAR-39) |
| Idle, walk and run blended by speed, jumps, one-shot moves | An `AnimGraph` (`.magraph`); gameplay sets `speed`, `falling` and the rest; `play_montage` |
| Feet on slopes, heads that turn, things held in a hand | `FootIk`, `LookAt`, `SocketFollower` |
| The sun and lamps | `client.features.world()?.lighting.set_light` with a `LightDesc`, in lux and lumens (guide: [3D lighting](guide/lighting-3d.md)) |
| Sky, fog, clouds, exposure, bloom, grading | `WorldFeatures::environment` and `post` |
| Solid ground, trees and rocks in a streamed world, and an axe for them | `euc_terrain`'s feature `physics`: `TerrainColliders`, `FoliageColliders`, `StreamedFoliage` and `remove_foliage` (guide: [Streamed 3D ground](guide/ground-3d.md)) |
| Paths round a 3D level | `euc_nav_build::bake_level` from a `PhysicsSource`, then `NavMesh::find_path` and `PathCorridor` (guide: [3D navigation](guide/navigation-3d.md)) |
| Many agents that keep out of each other's way | `euc_nav::Crowd` with `PathRequests`; the game steers each pawn by its agent |
| Moving things that block paths | `euc_nav_build::TileCache` obstacles |
| Enemies that see, hear, decide and take cover | `euc_behavior` brains, run on pawns by `euc_gameplay::BotsPlugin` |
| Sending a player back to a checkpoint | `Checkpoint` on a sensor collider, `RespawnRequest` on the pawn |
| Health, damage, effects, pickups and doors | `euc_gameplay::CombatPlugin` with `AttributeSet`, `DamageTaker`, `Interactor`, `Interactable`; guns in `euc_gameplay_weapons` |

## Sound

| Need | Use |
|---|---|
| Sound made while the game plays, or a decoder of your own | `AudioEngine::load_live_sound`, `load_sound_source` (guide: [Audio](guide/audio.md)) |
| Playing on a sound device of your own, or a stand-in for a test | `OutputHost` with `AudioEngine::open_host` |
| Checking what a run sounds like | `--hear FILE.wav@SECONDS` |
| Players talking to each other: a team, or one speaker to everyone | `euc_voice::VoiceServerPlugin` on the server, `euc_voice_client::VoiceChat` on the client (guide: [Live voice](guide/voice.md)) |
| A server browser, lobbies, invites and "Join game" | `PlatformServices::find_servers`, `make_lobby`, `set_joinable` (guide: [Find and join a game](guide/joining.md)) |
| Players on a server with no online services, known by their store account | `euc_direct_join::{DirectJoin, DirectJoinPlugin}` with `steam::SteamServer` |
| A server that players download and run | `euc_server::hosted::HostedServer` and `xtask package --hosted-server` (guide: [A server your players can host](guide/hosted-server.md)) |
| Sound from a microphone | `euc_audio::MicStream` |
| Chip-tune music built in code | `euc_audio_chip::ChipSong` and `load_song` (looping media) |
| Sound effects made on the chip at start, no files | `ChipSynth::render_frames` (a closure writes the registers each frame) and `euc_audio_chip::load_effect` |
| Play media louder or quieter, panned left or right, at another pitch | `AudioEngine::play_media_with` with `PlayOptions` |
| Sounds placed in the world, quieter with distance, with variation | load the media under a name (`load_media` or `load_effect`), name it in a `SoundEvent` of a `SoundBank`, `post` it on an emitter; `ListenerPose::overhead` for a top-down or iso listener |
| Music that follows the game: states, layers by intensity, changes on the beat or bar, stingers | `Audio::load_music` with a `MusicSet`, then `engine.music_mut()`: `request`, `set_intensity`, `stinger` ([Audio](guide/audio.md#music-that-follows-the-game)) |
| Crossfading music | `AudioEngine::stop(instance, fade_ms)` and a second `play_media` |
| An echo that music and sounds share (a delay, feedback, a low-pass in the loop) | `AudioEngine::set_bus_echo` with an `Echo` on a bus; play everything that shares it on that bus or buses under it |
| Softer chip music: a sine whistle with glide and vibrato, a saw through a resonant low-pass, a triangle bass, a woodblock | `ChipEvent::Voice(Some(SoftVoice::..))` on a track (song version 2), then notes, `Vibrato`, `PitchSlide` and `NoteType` as on a pulse channel; `ChipSynth::set_soft_voice` for effects made in code |
| Chip music through that echo | `euc_audio_chip::load_song`, then `play_media` on the echo bus (or a bus of its own under `music`, made with `add_named_bus`, so the music volume still applies) |

## Input

| Need | Use |
|---|---|
| The letters and pictures of the player's own pad | `euc_input::InputGlyphs`, `GlyphSet::make`, `Input::pad_make()` |
| A player's controls in a vehicle, and swapping them on getting in and out | `euc_input::{driving_actions, ControlModes}`, then `euc_gameplay::VehicleIntent` (feature `vehicles`): [Driving](guide/driving.md) |
| The same time of day and weather for everybody online, late joiners too | `euc_gameplay_net::NetWeatherPlugin` beside `euc_weather::WeatherPlugin` (guide: [Weather in a networked game](guide/time.md#weather-in-a-networked-game)) |
| Photo mode: stop the game and fly a camera that stays out of walls | `TimeFlow::pause` and `euc_gameplay::{add_photo_camera, open_photo_mode, update_photo_mode}`; the camera alone is `FreeCamera` (guide: [3D camera](guide/camera-3d.md#photo-mode)) |
| A race: a grid, a countdown that holds everybody, wrecks and false starts, back to the last gate | `euc_narrative::race::start_race` (feature `race`): [Races](guide/races.md) |
| Watching a recorded match or race: a time line, following anyone, flying round it | `euc_gameplay_replay::ReplayViewer`: [Watching replays](guide/replays.md) |
| Recording a match or race that has no network, to watch it again | `euc_replication::{ReplicationRecorder, RecorderPlugin}` with `euc_gameplay_net::SessionRecordPlugin`: [Record a game that is not networked](guide/replays.md#record-a-game-that-is-not-networked) |
| Streets full of cars that follow the lanes and stop at signals | `euc_population::{TrafficVehicles, TrafficDensity, population_tick_on_lanes}` (guide: [Traffic](guide/traffic.md)) |
| Putting a pawn or a vehicle somewhere else, standing | `euc_gameplay::{place_pawn, standing_place}`, `euc_vehicles::place_vehicle` |
| Actions bound to keys and pads, contexts with priorities | `euc_input` actions and `ContextDef` (RON) |
| Fire once on press | `Trigger::Pressed` |
| Repeat while held: a menu cursor, auto-fire | `Trigger::Repeat { delay_secs, interval_secs }` (a key-repeat delay), `Trigger::Pulse` (one interval from the press) |
| Hold to charge (a cast that goes further the longer it is held) | `ActionState::held_secs` on any binding, mouse buttons included |
| Hold, tap, double tap | `Trigger::Hold`, `Tap`, `DoubleTap` |
| Taps and drags on a phone or tablet working as the mouse | Nothing: the first finger moves the cursor and presses the left button (PLAT-37); `Input::pointer_kind()` says whether a mouse or a finger moved it last |
| Every finger, with ids | `RawInputKind::Touch { id, phase, x, y, primary }` in the raw events |
| On-screen controls for a phone: a floating stick, buttons, hold to charge, drag to aim | `TouchLayout` on the action map (`Input::set_touch_layout`), bound as `Control::TouchStick(id)`, `TouchButton(id)` and `TouchAim(id)`; draw `Input::touch_view()` (INPUT-19) |
| Facing kept after the stick is let go | `TouchStickView::facing` in `touch_view()` |
| Labels that change with a mode (build mode, say) | `TouchUi::set_buttons(ui, looks)` relabels in place; no new screen (UI-24) |
| A button shown only in some states | `client.input.set_touch_button_hidden(TouchButtonId(i), true)`: it takes no fingers and is not drawn (INPUT-20) |
| Tap to walk as well as the stick | Bind `Control::TouchTap(TouchStickId(0))` with `Trigger::Pressed`: a quick touch on the stick that never pushed it (`input.touch_tap_secs`, 0.25 s); `touch_view().sticks[0].tap` is where (INPUT-20) |
| Thicker or thinner rings | `TouchOverlay { stroke-width: 3; }` in a style sheet (UI-26) |
| Touch controls in a 2D game without linking the UI | `euc_client::TouchCanvas::new(&canvas, looks)` once, then `paint(&mut frame, &client.input.touch_view(), client.size(), client.ui_scale())` after the game's quads; it draws the turn prompt too (KERN-48) |
| Drawing those controls (stick, buttons with labels, the aim while dragging) | `euc_ui::TouchUi::new(ui, looks)` once, then `update(ui, &client.input.touch_view(), w, h)` each frame; `TouchButtonLook::aiming` for a drag-to-aim button (UI-23) |
| A stick and N buttons laid out for two thumbs | `euc_ui::thumb_layout(&ThumbLayout { buttons, scale, .. }, w, h)`, passed to `Input::set_touch_layout` again on resize |
| Asking the player to turn the phone | `TouchUi` shows its "turn your phone" prompt while the window is upright and touch is in use (`landscape`, on by default; `force_prompt` asks with no touch too, UI-25); by hand, `euc_input::turn_to_landscape(width, height)` with `Client::size()` |
| No zoom, scroll, pull to refresh or long-press menu on the web page | Nothing: the page `xtask web` writes blocks them (UI-23) |
| A web game that stops while its tab is hidden | Nothing: the client pauses its sound and holds its clock (`ClientDesc::pause_when_hidden`, on by default) and the first frame back is one step; `Client::page_hidden()` says whether the page is hidden |
| A right-button hold or long press in a browser without the page's menu | Nothing: the menu is cancelled over the canvas (`ClientDesc::canvas_context_menu` lets it open) |
| Lighter 3D on phones and tablets | Nothing: a first launch there starts on the Phone preset (SET-20) |
| Lower quality while frames run slow, and back when they recover | `settings.auto_quality` (on at Phone); `Client::set_quality_ladder` with your own `QualityStep`s, and `Client::auto_quality().is_on(name)` for what only the game can lower (SET-21) |
| Cheap shadows on a map made while playing | `r.shadow.keep_still` (on at Phone): still things are drawn into the shadow maps once (LGT-60) |
| A phone page that stays in landscape | `ClientDesc::lock_landscape`: the screen is held in landscape while the page is fullscreen; where a browser cannot (Safari on iPhone), the touch controls' turn-your-phone prompt stays |

## Saving and files

| Need | Use |
|---|---|
| Achievements, cloud files, leaderboards and the overlay, on Steam or without it | `euc_platform::PlatformServices`, with `LocalStore` or `steam::SteamStore` (guide: [Stores](guide/stores.md)) |
| The player's save, config, cache or screenshot folder on each OS | `euc_platform::known_dir(app, KnownDir::Saves)` (and `Config`, `Cache`, `Screenshots`, `Logs`) |
| Writing a save safely against a crash mid-write | `euc_platform::write_atomic` |
| Loading it, starting fresh if it is missing or broken, keeping the broken file | `euc_platform::load_or_quarantine` (a file that does not parse becomes `<name>.bad`) |
| A small profile in RON | `serde` and `ron` in the game, through the two calls above; put a version field in the struct |
| Whole-world saves of entities | `euc_gameplay`'s save system (3D stack) |
| "This belongs to that" links between entities (an item and its holder, a rider and a mount) that a world snapshot, a restore and a plugin swap keep | `euc_ecs`'s `Relation<R>` over your own `RelationKind`, with `World::register_relation::<R>()` in setup beside the components: a restore refuses a kind the world has not registered |

## Threads and time

| Need | Use |
|---|---|
| A fixed tick | `euc_kernel::TickClock` |
| Split work over the job pool | `JobSystem::parallel_for`, `parallel_chunks_mut` (one slice), `parallel_rows` (several per-pixel buffers in step) |
| Screenshots after playing for a while, replayed input | `--shot PATH@N`, `--replay FILE`, `--record FILE` (KERN-20) |
| Pictures of an animation or a whole scripted run | `--film DIR@FROM-TO/EVERY` (KERN-51), instead of a flag of your own |

## Building for the web

| Need | Use |
|---|---|
| A game built into a folder a browser plays, and served on loopback | `cargo run -p xtask -- web --manifest-path <game>/Cargo.toml --out <dir> [--serve]` (BUILD-30); add `--package <dir>` for the hashed, precompressed release (PKG-24) |
| Playing that build in headless Chromium, failing on any console error | `xtask web ... --smoke [shot.png]` (VER-31) |
| Checking that build where there is no browser: every wasm import provided by the JS, every export the JS calls in the wasm | `xtask web ... --smoke --no-browser` (with `--package` for the release; VER-55), instead of a script of your own |
| Checking a game's own page against that build: its imports, the names it takes from the module and reads off the wasm's exports, the files it names and the wasm it loads | `xtask web ... --smoke --no-browser --page <page.html>` (or with the browser smoke; VER-57), instead of a script of your own |
| Building a game whose folder cannot run programs (a mount without exec) | nothing: `xtask web` builds an outside game under the engine's `target/web-games/` (VER-58); `--target-dir <dir>` or `CARGO_TARGET_DIR` picks another |
