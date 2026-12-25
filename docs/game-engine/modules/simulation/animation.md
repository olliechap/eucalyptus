# Animation (`euc_animation`)

| | |
|---|---|
| Created | 2026-10-14 |
| Author | Grok 4.7 Extra High |
| Last updated | 2026-10-15 |
| Updated by | Claude Code |
| Review date | — |
| Reviewed by | — |
| Status | Draft |

| Field | Value |
|---|---|
| Group | simulation |
| Layer | L3 World and systems |
| Crate(s) | `euc_animation` |
| Depends on | [physics](physics.md), core/* ([kernel](../core/runtime-kernel.md), [memory](../core/memory.md), [math](../core/math.md), [ecs](../core/ecs.md), [reflection](../core/reflection.md), [diagnostics](../core/diagnostics.md)), [asset-pipeline](../assets/asset-pipeline.md), [asset-database](../assets/asset-database.md), [io-streaming](../assets/io-streaming.md) |
| Used by | [behavior](../game-ai/behavior.md), [gameplay-framework](../gameplay/gameplay-framework.md), [narrative-cinematics](../gameplay/narrative-cinematics.md) (starts lipsync with `LipsyncLine`), graph-tools (studio). Via data, no crate edge: [vfx](../rendering/vfx.md) (socket followers' `WorldTransform`; notifies through gameplay), [geometry](../rendering/geometry.md) (skinning matrices reach the GPU scene's joint palettes), [character-rendering](../rendering/character-rendering.md) (cooked clip layout, facial weights, crowd phase), [replication](../networking/replication.md) and [prediction-lag-compensation](../networking/prediction-lag-compensation.md) (`AnimNetState` and `AnimGraphInstance`, registered by gameplay) |
| Phase first needed | P2 (v1 skeletal playback and graphs), net sync by P3, v2 motion matching and crowd LOD by P5, v3 by P7 |
| Status | Design |

## Implementation status

**Done.** `Skeleton` comes from the importer's skin (`from_ir`, `from_scene`) with parents, rest pose, inverse binds and a content hash. `AnimClip` maps an imported clip onto a skeleton with step, linear and cubic keys, or reads the pipeline's compressed clip (`from_compressed`, `cook`). Sampling writes local TRS into a `Pose` without allocating. `Pose` keeps a flag per bone and writes the `SkinningPalette`: `[Mat3x4]` world times inverse bind, camera-relative, current and previous. `AnimGraph` is a versioned RON asset with float, bool, int and event parameters. A float parameter can ease (`ease_s`): the graph reads a value that follows the one set, closing 1 - 1/e of the gap in `ease_s` seconds, in its blend spaces, weights, speed sync and conditions (ANIM-D9). Its nodes are clips, 1D and 2D blend spaces, lerp, additive and layered blends with a bone mask, and state machines. Transitions have conditions and timed crossfades, and an interrupted crossfade fades out of a frozen pose. `AnimGraphInstance::evaluate` is a pure function of graph, parameters, phases and `dt`. In-place clips follow the capsule through speed-synced playback. Root-motion clips hold their root joint in place and publish a `RootMotionDelta`. Notifies (`Footstep`, `ActionFinished`, named cues) fire once per crossing, from the state being entered. `TwoBoneIk` is analytic. `FootIk` plants both feet on ground hits, lowers the pelvis and tilts the feet to the ground. A `SoleClamp` (`FootIkSettings::sole`) lifts a planted foot until the ball of the foot (`FootIk::with_balls`) and the ankle are each at least their height over the ground found. A `FootSupport` (`FootIk::support`, a line in world space and a half width) brings each foot in across the line until its ankle and ball are within it, easing in and out over `support_ease_s`, and its probe looks under where the foot goes. Both are off by default. `AnimationPlugin` runs `anim.evaluate` after physics on the fixed tick: it raycasts foot probes through `SceneQuery`, spends `anim.ik_budget_per_tick` in entity order, and sends notify events. A game orders a system that writes parameters before `EVALUATE` and one that adjusts the evaluated pose after it (`World::add_system_after`). `anim.palette` writes palettes in extract. Gameplay writes graph parameters from movement and adds root motion inside its movement step (`euc_gameplay::anim`). Pose and palette hashes match across 0, 1, 2 and 4 workers. `anim.root_motion`, `anim.ik_budget_per_tick` and `anim.deterministic` are read. The phase 1 scalar `Clip`, `blend`, `AnimMachine` and `foot_reach` remain. The `anim_*` surface lives in `euc_animation` behind its `tools` feature and reaches a session through `euc_agent_surface`'s session access; `euc_engine_mcp` registers it (ANIM-15).

**Done (ANIM-01).** Gameplay applies root-motion yaw as well as translation: `gameplay.root_motion` adds the delta's yaw to `RootMotion::yaw`, and movement turns the pawn by it after the move (not during a mantle). `anim.evaluate` gathers every entity's foot probes inside the IK budget and casts them as one batch (`cast_foot_probes`): the probes that share a filter go to one `SceneQuery::batch_raycast` on kernel jobs, with results in request order that match single raycasts. Each character's filter excludes its own body, so characters with bodies are still a group each. A state can set `reset_on_enter: true` to put every machine under its node back in its default state, with its clips at the start, when the state is entered; it defaults to false, which keeps a nested machine where it was. Pose hashes still match across worker counts.

**Done (ANIM-02).** `AnimGraphInstance::state_view` gives the instance's state as reflected data (`AnimGraphState`: the graph's name, each parameter's value as set and what an eased float reads, and each machine's state, time in state and crossfade weight); `ParamValue` derives `Reflect`. It is made on request, so `evaluate` allocates nothing more. `anim.evaluate` opens a profiler zone per step on the simulation job pool (`euc.animation.evaluate`, `euc.animation.foot_probes`, `euc.animation.ik`) through the kernel's new `JobSystem::zone`, which the Tracy profiler records. Each foot IK solve leaves its model-space ankle targets in an `IkGoals` component. `draw_skeleton` draws a line from each joint to its parent and `draw_ik_goals` a cross at each goal, as `DebugDraw` lines. The engine MCP server's `anim_*` tools add the animation systems and a neutral fixture biped to a session (`anim_spawn_demo`), list animated entities, read a graph's state, set a parameter, dump a pose with its hashes and return the debug lines.

**Done (LOD update rates, ANIM-07).** `anim.evaluate` gives each character a rate: its `AnimLodPin` when it has one, else its distance to the `AnimLodViewer` (the camera; `euc_gameplay` sets it in offline worlds and on clients, ANIM-18, ANIM-22) against `anim.lod_distances_m.full`, `half` and `quarter` (live; 8, 25 and 80 m). With no viewer every character is Full, so a server evaluates every hit-relevant bone at full rate (a listen server's server world has no viewer either). Half and Quarter characters carry an `AnimLodState`: the graph runs every 2nd or 4th tick, staggered by entity, with all the time owed since its last turn, so graph time and notifies match a full-rate character exactly and none is lost; the ticks between blend from the previous evaluation toward the latest (the pose shows up to three ticks late). Foot IK runs only at Full, and root motion comes out on the evaluated tick. A character with a graph never drops below Quarter; returning to Full hands the graph the time it was owed. `PhaseOnly` is the crowd form without a graph (a clip, a phase and a rate), advanced each tick. `AnimStats` counts characters at each rate and the blended ones. Tests: `lod_rate_interpolates` (Half and Quarter against a full-rate twin: every pose is the blend of the matching full-rate poses, the last tick of a period is the full-rate pose itself, the same footsteps), `rates_follow_the_viewer_and_pins`, `distances_come_from_settings` and `phase_only_crowds_advance_without_a_graph`; `bench_phase_only` times 1,000 crowd phases (the precursor row; no baseline is recorded yet).

**Done (sockets and retargeting, ANIM-05).** A `SkeletonRig` is the authored RON half of a `.mskel`: sockets (a name, a joint by name, and a translation, rotation and scale in that joint's space) and a humanoid map from slot to joint name. `Skeleton::apply_rig` checks it: it refuses unknown joints, slots outside `HUMANOID_SLOTS`, one joint in two slots, duplicate socket names and non-finite offsets, and changes nothing on an error. Sockets and the map are not part of the skeleton's hash. `Skeleton::socket_model` gives a socket's model-space transform from a pose's model transforms, and `socket_world` gives its world position and rotation for a placement. `Retarget::new` pairs two skeletons' maps by slot, and its proportion scale is the destination's hip height over the source's. `Retarget::apply` moves a pose across: each mapped joint keeps its rotation and scale relative to its rest, and its translation from rest times the scale; unmapped joints keep the destination's rest pose. `AnimClip::retarget` bakes a clip for the destination for use at cook time (the cook step is ANIM-17) as linear keys at a chosen rate, with its notifies, so the runtime only samples clips made for its own skeleton. Root travel scales with the legs. Tests: `socket_world_transform`, `retargeted_clip_matches_on_same_proportions` (every joint and the root motion within 0.1 mm, deterministic bake), `retarget_scales_by_hip_height_and_keeps_unmapped_joints_at_rest`, `skeleton_rig_round_trips_and_refuses_bad_maps` and `retarget_refuses_mismatches`. Socket followers (ANIM-19), and IK retargeting when proportions differ by more than 15%, are still to come.

**Done (montages and slot nodes, ANIM-03).** A `Slot` node plays its input with the montage on its slot over it, on its mask joints (each with its subtree; none is the whole body). A graph's `montages` list declares each montage: a clip, a slot, a rate, `blend_in` and `blend_out` seconds (0.2 by default), `root_motion`, notifies, and sections (a name, a start, and where to go at the end: the following section, a named one, itself to loop, or the end). Binding refuses an unknown slot, clip or section, sections out of order or not starting at 0, two slot nodes with one name and duplicate montages. Gameplay calls `AnimGraphInstance::play_montage`, `stop_montage` (blend out from where it is), `jump_to_section`, `montage`, `montage_weight` and `montage_section`. A montage advances after the graph each tick: through its sections, firing its clip's and its own notifies once per crossing at any tick length, and starting its blend out when the end is `blend_out` seconds away (never while a section loops). It ends with an `ActionFinished` tagged with its name; one cut off by another montage on the same slot is reported finished too, and the new one blends in from the slot's last pose. A root-motion montage replaces the graph's root motion by its weight and holds the root joint. The `MontageState` per slot is part of the evaluated state: `set_montage` restores it and the same pose follows, for net sync later. `state_view` lists the montages playing. Tests: `montage_blends_in_and_out`, `montage_section_jump`, `montage_notifies_fire_once`, `montage_root_motion_replaces_the_graphs`, `montage_state_is_deterministic_and_restores` and `bad_montages_are_refused`. An `anim_play_montage` tool is still to come.

**Done (ragdolls from skeletons, PHYS-05).** A `RagdollProfile` (RON) lists the joints that get a capsule: where the capsule ends (another joint or an offset), a radius, a mass, and swing and twist limits. `RagdollRig::new` binds it to a skeleton, with each bone hanging from its nearest listed ancestor. `spawn_state` gives each bone's world transform for a pose and placement, and its velocity from the pose a tick earlier. `spawn` calls physics' `spawn_ragdoll`. `write_pose` reads the bodies back into a pose: the ragdoll joints take the bodies' rotations (and the root's position), flagged `Physics`, and the other joints follow their parents.

**Done (aim offsets, look-at and hand IK, ANIM-04, done).** Three layers run on an evaluated pose, pure and allocation-free once built, with no physics calls, so they fit inside the animation job; a game runs them in a system ordered after `EVALUATE`. `AimOffset` holds aim poses on a plane of yaw and pitch (radians, up to `MAX_AIM_POINTS`, one at (0, 0)), blends them with the same gradient-band weights as `BlendSpace2D` (now one shared function), and adds the blend's difference from the (0, 0) pose on the pose, scaled by a weight; at (0, 0) it adds nothing. `LookAt` turns one joint so an axis of it points at a model-space target, by at most `max_angle` from where the animation pointed it (the spec's clamped slerp), with a weight, and reports the turn and whether it was clamped. `HandIk` keeps the off hand on a rig socket (such as a fore grip under the other hand): two-bone IK to the socket's position, then the hand takes the socket's rotation, by its weight. The fixture adds `biped_with_arms`. Tests: `aim_offset_at_zero_is_identity`, `look_at_respects_limits` and `hand_ik_reaches_socket_within_1mm`. No ECS components drive them yet, and aim offsets are not a graph node.

**Done (morph weights in clips, CHAR-04, done).** `AnimClip::from_ir` keeps morph-target weight channels instead of skipping them: one track per mesh node, checked like joint tracks (values match the keys, finite, increasing times; two channels on one node are refused). `morph_nodes` lists the nodes and their target counts, and `sample_morph_weights(node, time, out)` writes the weights at a time with glTF's step, linear or cubic sampling, without allocating; character rendering takes them as `CharacterMorphWeights`. `retarget` carries them over, since they belong to meshes, not joints. A compressed clip keeps them too (ANIM-06): `from_compressed` decodes each weight track to linear keys at its frame rate, and refuses a clip whose weight tracks would decode to more than `MAX_MORPH_FLOATS` (2^22) key times and values. Test: `blendshape_weight_round_trip`.

**Done (clip and graph cooking with hot reload, ANIM-06, done).** `cook_clip` is the clip processor: it maps an imported clip onto a skeleton, resolves the clip source's notifies (`NotifyDecl`: a footstep names its foot joint, an action-finished tag, a cue), compresses it with the pipeline's range quantisation and writes a `.mclip`: the 32-byte header as documented above (magic `MCLP`, version 1, skeleton hash, duration, rate, flags, root track and payload sizes, little-endian), the `MANI` payload of every track (joints and morph weights), the root-motion joint's tracks again as a second `MANI` clip, and the notifies (time, kind, value). Flags mark the range-quantised codec (always set until ACL is decided), a root track and notifies. The same inputs give the same bytes. `MclipHeader::read` checks the header alone, for character rendering's cook; `Mclip::parse` reads everything, and refuses a short or overlong file, unknown flags, a duration over 60 s, a rate over 1000 Hz, a frame count that does not match, and notifies out of range or order. `AnimClip::from_mclip` refuses another skeleton's clip and footsteps on joints it does not have, and keeps the notifies, which fire like a graph's. `AnimGraph::cook` is the graph processor: it checks a `.magraph` without a skeleton or clips (every node, machine, state, parameter and slot named exists with the right parameter kind; every transition's `from`, or `"*"`, and `to` are states of its machine, and its default one of them; no cycles), writes canonical RON with its hash, lists the clips it needs and the states no transition reaches. `AnimGraphInstance::hot_reload` swaps in an edited graph between ticks and keeps what still matches by name: parameters by name and kind (with eased values), each machine's state with its time in state and crossfade, node phases, montages by slot, montage and section, the poses fades start from (unless the skeleton changed), the tick and root motion. A machine whose current state is gone goes back to its default, cut from the pose it last showed. `HotReloadReport` lists what was dropped. In the ECS, an `AnimGraphReload` component is applied by the next `anim.evaluate` before it evaluates, leaving an `AnimHotReloaded` report (`AnimStats::hot_reloads` counts them). The asset pipeline has no processor interface yet and `euc_asset_pipeline` sits below this crate, so the two processors are functions a cook tool calls. Tests: `mclip_error_within_half_a_millimetre` (worst joint in model space against the keyed clip over a cycle), `mclip_layout_notifies_and_golden` (header bytes, deterministic cook, notifies and root track, and a golden hash of a clip from exact keys), `mclip_refuses_mismatches`, `mclip_keeps_morph_weights`, `morph_weights_decode_within_the_budget` (a small crafted payload of constant weights is refused without a large allocation), `mclip_random_bytes_never_panic` (random bytes, every truncation and byte changes), `graph_cook_checks_and_canonicalises`, `graph_hot_reload_keeps_state` (a reloaded instance mid-crossfade goes on exactly like its twin; a removed state falls back to the default) and `graph_reload_swaps_between_ticks`. The golden is a hash pinned in the test, not a file under `goldens/`.

**Done (net state in the animation crate, ANIM-08 part 1, review).** `AnimGraph::bind_net` binds a graph for networked instances and refuses what the net state cannot carry, saying why: more than two machines, more than one slot, more than four networked parameters (a float parameter's `net: Some((min, max))`; a bool, int or event, or an empty range, is refused), a state whose node is not a clip, a blend space or a machine (its clips would not be locked to the state's phase), a clip or blend space the root reaches outside a machine state, and a `StateTime` condition (time in state is not on the wire). `AnimNetState` is each machine's state and the 16-bit phase of the state's node, the networked parameters as the graph reads them (the eased value) as `i16` over their range, and the slot's montage, section and 16-bit clip time; an absent machine, parameter or montage is `None`. Instances of a net-bound graph keep those values on the wire's grid every tick, so `AnimGraphInstance::restore(state, graph_hash, fade_s)` gives an instance whose `net_state()` equals the sender's bit for bit at every later tick with the same inputs, and whose pose is within 1 mm of the sender's outside a blend. `restore` refuses, changing nothing, a state for another graph (`BoundGraph::net_hash`: 64-bit FNV-1a over the canonical RON, the skeleton's hash and each clip's name, skeleton, duration and rate) or a machine, state, parameter, montage or section the graph does not have; an equal state changes nothing. A restore never cuts the pose: for `fade_s` seconds (`anim.net_restore_fade_s`, 0.25) `evaluate` crossfades from the instance as it was before the restore, which keeps animating with the same parameters and fires nothing, and a machine that was fading keeps fading from the pose it last showed. A restore inside a running fade fades from what is drawn: the copy keeps its own copy, whose blend holds where it was (so only one fade moves the pose at a time), and the new fade drops anything older. `evaluate_replay` is a tick re-simulated after a restore: no notifies, and the fade neither advances nor applies. `follow` drives a remote instance to the state drawn for it, and keeps driving it until `release`: its transitions do not run, also on a tick with no new state, a machine whose state changed crossfades locally over the graph's transition time between the two states (`BoundGraph::transition_duration`), its phases are pinned to the drawn ones after they advance, so its notifies fire as it plays, and a montage that appears blends in and one that goes blends out. An eased networked parameter whose easing would round back to the same grid step moves one step instead, so it reaches its target's step. `AnimGraph::content_hash` is now FNV-1a over the canonical RON instead of the `Debug` output. Tests (`tests/net.rs`): `the_net_state_round_trips_and_a_restored_instance_carries_on_exactly`, `restore_refuses_a_state_the_graph_does_not_have`, `bind_net_refuses_what_the_net_state_cannot_carry`, `the_graph_hash_is_stable_and_follows_skeleton_and_clips`, `a_restore_fades_from_the_drawn_pose_within_the_bound` (against an uncorrected twin, steady, mid-crossfade and out of a frozen pose, a 0.3 m/s misprediction caught after 12 ticks: at most 7.4 mm and 0.68 degrees over the twin per tick, against 3 to 10.6 cm cut) `restore_fade_sweep` (larger corrections, each held to the scaled bound: at most 1 cm or 30% of the cut's excess, and 2 degrees or 30% of the cut's angle), `a_restore_inside_a_fade_fades_from_what_is_drawn` (a second correction 2 to 6 ticks into the first fade, held to the same bound: at most 8.2 mm), `an_eased_networked_param_reaches_its_target`, `replayed_ticks_fire_no_notifies` and `a_remote_follows_the_drawn_state_and_crossfades_locally` (machines and parameters equal to the drawn state every tick, every state change crossfaded, the pose within 1 mm of the server's outside a blend, footsteps within one of the server's, and a driven instance running no transitions until released). The `NetAnim` mirror in gameplay networking is part 2.

**Done (networked animation in `euc_gameplay_net`, ANIM-08 part 2, review).** `NetAnimPlugin { side }` is opt-in. It registers `NetAnim` (the net state as a snapshot component, at most 23 bytes, priority 0.5 below `NetPawn`'s) and `NetAnimGraph` (the graph's `net_hash` and a 4-bit generation, on the event stream), and makes `NetAnim` interpolate-only. A server and client that disagree on registering it are refused at connection by the schema hash. It works on any networked entity with a net-bound `AnimGraphInstance`:
- **Server.** `gameplay_net.publish_anim` sets each entity's `NetAnimGraph`, whose generation moves when the graph does, and its `NetAnim`.
- **Every side.** `gameplay_net.anim_from_mirrors` writes a networked pawn's graph parameters from its mirrors, so both sides evaluate a tick from the same movement. It runs between `gameplay.anim_params` and `anim.evaluate`, which every world runs after `physics.sync_out`, and so after the server's pawn step (ANIM-21; the server-only anchor after `netcode.server.after` is gone).
- **Client.** `gameplay_net.follow_anim` binds each entity to the graph its `NetAnimGraph` names, from `NetAnimLibrary`. If this client lacks that graph, it counts `graph_mismatch` once, logs it, animates locally and applies nothing. A remote entity is driven by `follow` from `Drawn<NetAnim>`, whose phases interpolate forward; a state for another generation is counted and skipped. The owner's pawn is pinned at Full and is never driven from its drawn state. (Its ring of net states, restored and replayed against the server's, was replaced by ANIM-20b's prediction: see below.)

Root motion is off on networked pawns through `GameplayNetPlugin` (`gameplay_net.no_root_motion`), with or without `NetAnimPlugin`. Tests:
- Unit: the mirror is lossless and fits `MAX_BITS`; phases interpolate forward; a graph mismatch or a generation race is counted, never applied; the owner is never driven from its drawn state.
- `tests/anim.rs`, in a full session: each owner's `NetAnim` is the server's at the entity's state tick, under loss and a tight budget, and owners restore no more often than their movement rolls back. An owner restores once as it starts, then once for a montage only the server plays, and agrees with the server afterwards. A remote pawn passes through the server's machine states, crossfading into each. A connection is refused when only the server registers the plugin. A root-motion montage moves no networked pawn.

**Done (predicted root motion, the animation side, ANIM-20a, done).** The pieces gameplay's prediction step needs to step a networked pawn's graph with its movement, so its root motion can be predicted; the networked pawn itself is ANIM-20b, below.
- **The step split in two.** `AnimGraphInstance::advance_logic(dt, notifies) -> RootMotionDelta` is the logic half of a tick: easing, transitions, phases, crossfades and montages, the net grid, notifies, and root motion from the same walk of the blend weights (only root tracks of root-motion clips are sampled). `pose(out)` writes the pose of the current logic state and changes no logic state. `evaluate` is the two in sequence, bit for bit as before for every entity that does not predict.
- **`AnimExternalStep`.** On an entity that carries it, `anim.evaluate` does not advance the graph and writes no `RootMotionDelta` or notifies: it poses the instance from its current logic state with `pose_drawn` (the pose, then any correction fade), always at Full whatever its pin or distance, then runs foot IK, the previous pose and `anim.sockets` as usual.
- **The stored state.** `predicted_state()` gives an instance's `AnimNetState` and an `AnimNetMotion`: per machine the state fading out with a bit for whether there is one, its phase on the unit grid, the index of the transition that began the fade (so its length is the graph's exact value), `from_frozen`, the fade's ticks and the ticks in state; the montage's blend-in ticks, blend-out length and ticks, `stopped` and `from_frozen`; and the tick's root delta (`NetRootDelta`). `load_predicted(state, motion, dt)` puts an instance in predicted mode and sets exactly those fields, by `restore`'s rules for each, starting no fade; a state equal to the instance's own changes nothing. It refuses, changing nothing, what `restore` refuses and anything `predicted_state` never stores (a fade with no transition, a transition into another state, blends with no montage). In predicted mode `advance_logic` keeps every carried field on its grid after each tick: the seconds as whole ticks of the tick's `dt` (`u16`, saturating), the fading state's phase on the unit grid, and the root delta on 2^-14 m and 2^-16 rad steps (±2 m and ±0.5 rad a tick), clamping out-of-range motion and saying so (`root_motion_clamped`, counted as `anim.root_motion_clamped` by gameplay). Storing and loading then changes nothing, and an instance loaded at any tick carries on exactly as the one that stored it. `fade_from(before, fade_s)` starts the correction fade on the drawn pose from an earlier copy of the instance, as `restore` does. `AnimNetMotion::BITS` is 246 (30.75 bytes), checked at compile time against 32 bytes.
- **`bind_net` refuses more.** A graph with root-motion content (a root-motion clip or montage) and an eased float that is not `net`: its eased value would be local state a predicted correction cannot restore. And a machine with more than 256 states or 256 transitions, since the stored state carries those indices in 8 bits. R1's refusals stand.

Tests (`tests/predicted.rs`): `the_split_is_bit_identical_for_entities_that_do_not_predict` (pose hash, root motion bits and notifies every tick over 420 ticks of crossfades, interrupted crossfades, a nested machine and montages, plain and net-bound; the offline goldens and pose hashes in the other test files are unchanged), `load_predicted_after_advance_logic_round_trips_every_field` (a fresh instance loaded from each tick's stored state stores the same back and carries on with the same state, root delta, notifies, time in state and weights; every stored field takes a non-default value in the run), `a_predicted_instance_reloaded_at_any_tick_matches_one_that_was_never_reloaded`, `load_predicted_refuses_what_is_never_stored`, `bind_net_refuses_an_eased_float_that_is_not_networked_on_a_root_motion_graph`, `root_motion_out_of_the_grid_is_clamped_and_reported` and `anim_evaluate_only_poses_an_entity_whose_logic_steps_elsewhere`.

**Done (predicted root motion on the networked pawn, ANIM-20b, done).** In `euc_gameplay_net`; no change to netcode's `Prediction` API (R15).
- **Predicted state.** `NetAnim` is predicted with exact `matches` and still interpolated (`Drawn<NetAnim>` drives remotes as before). `NetAnimMotion` is `AnimNetMotion` as an owner-only snapshot component (priority 0.5, at most 32 B, a compile-time check), predicted with exact `matches`. Netcode's history rolls both back; the instance is never snapshotted.
- **`gameplay_net.anim_predict`,** registered by `NetAnimPlugin::register` in the prediction list after the physics step, on both sides: every `Predicted` pawn with a net-bound instance (on a client, once its `NetAnimGraph` matches) gets `AnimExternalStep`, then each tick loads the two mirrors (`load_predicted`; on a first-time tick only when netcode changed them, so a montage a world system started on one side plays there until a correction), writes the graph's parameters from the tick's pawn mirrors, runs `advance_logic` and stores the mirrors back. A pawn with no stored state enters predicted mode from its own (`AnimGraphInstance::begin_predicting`). Notifies go out on first-time ticks only. The first re-simulated tick of a correction keeps a copy of the instance; back at the present the drawn pose fades from it (`anim.net_restore_fade_s`) only when the animation state differs, root delta aside. Counts in `NetAnimStats`: `predicted_ticks`, `resimulated_ticks`, `corrections`, `correction_fades`, `root_motion_clamped`.
- **Root motion.** The pawn step of tick T+1 applies the delta stored on tick T (`root_motion_of`: turned by `ModelFacing`, then by the pawn's rotation) and adds its yaw to the facing, except while mantling. `gameplay_net.no_root_motion` still drops what `anim.evaluate` makes, which no longer includes predicted pawns.
- **`ModelFacing` agrees on both sides.** It is a local component a game sets per world, and `root_motion_of` reads it: a server and a client that give a predicted pawn different values mispredict every tick.
- **A snapped correction cuts the pose.** When netcode snaps a server state instead of re-simulating (outside the history, or newer than the newest prediction), the first-time tick loads the new mirrors with nothing to fade from, and the pose cuts.
- **Compatibility.** `NetAnimMotion` changes the schema hash of every app with `NetAnimPlugin`: builds from before and after ANIM-20b refuse each other, and older replays do not load.
- **Hand-over.** `gameplay_net.anim_release`, before `anim.evaluate` on both sides, takes `AnimExternalStep` off a pawn no longer `Predicted` and ends predicted mode, so `anim.evaluate` steps it on from where prediction left it. `NetAnimRing`, `gameplay_net.record_anim` and the owner branch of `follow_anim` are gone. A client starts predicting from the last state it was sent, a few ticks old, so its first confirmed tick corrects it once.

Tests: `tests/anim_predict.rs` (`a_clean_link_predicts_root_motion_bit_for_bit`, `corrections_mid_crossfade_and_mid_blend_resimulate_exactly`, `a_movement_only_correction_starts_no_fade`, `a_server_only_montage_is_corrected_with_a_fade`, `a_hand_over_from_bot_to_player_to_bot_is_continuous`, `remote_pawns_still_get_a_drawn_net_anim`, `owners_match_the_server_under_loss_and_a_tight_budget`, and the ignored `bench_anim_predict_64`), `networked_pawns_move_by_root_motion_only_when_predicted` in `tests/anim.rs`, the unit `the_motion_mirror_is_lossless_and_fits_32_bytes`, and `begin_predicting_puts_a_stepped_instance_on_the_predicted_grid` here.

**Done (poses drawn between ticks, ANIM-16, done).** A drawn character's limbs move every frame, as its root does (REND-17). `record_poses`, called first in `anim.evaluate`, keeps the previous tick's local pose in a `PreviousPose` (sparse, not reflected, so in no hash or snapshot) for every entity with a `Pose` and a `SkinningPalette` and no `NoTickInterpolation`; one that loses its palette or gains the opt-out loses it. Palettes are written only in `Extract`, so servers, bots and determinism runs keep none. `anim.palette` writes from `drawn_pose`: the previous pose blended toward the current one at physics' `TickAlpha` (`Pose::blend_toward`: lerped translation and scale, nlerped rotation), placed at `drawn_placement_of` (`drawn_transform` turned by `ModelFacing`). At alpha 1 or with no alpha it draws the current pose at the tick's placement bit for bit, and at alpha 0 the previous pose at the previous root. `PreviousPose` keeps the `drawn_snaps` count each of its poses was made at; when the root has snapped since the previous pose, the current pose is drawn until a tick makes a new pair, and `SkinningPalette::snaps` drops the joints' motion (`previous = current`) on the frame that draws the snap (REND-28). Tests (`tests/pose_rows.rs`, through physics' `TickRecorder` and `publish_tick_alpha` at 60 ticks and 240 frames a second): `a_walking_limb_moves_every_frame`, `alpha_one_draws_todays_pose_bit_for_bit`, `a_snap_draws_the_current_pose`, `only_drawn_characters_keep_a_previous_pose` and `the_record_changes_no_simulation`.

**Done (animation after the tick's movement, ANIM-21, done).** `anim.evaluate` is anchored after `physics.sync_out` and `gameplay.anim_params` between the two, in every world (offline, server, client), whatever order the plugins are installed in, so a tick's graph reads that tick's movement and physics. `NetAnimPlugin` no longer anchors the server's `gameplay_net.anim_from_mirrors` after `netcode.server.after`; it sits between `gameplay.anim_params` and `anim.evaluate` on both sides. Which tick's pose a reader sees: a collider posed from a bone or socket at `physics.pose_colliders` on tick T reads tick T−1's pose, the same on servers and clients. Tests: `animation_runs_after_physics_sync_out` (both install orders, and a system added later between the step and sync out, as netcode's server step is, which put evaluation before sync out without the anchor), `a_pawn_that_starts_walking_has_speed_on_that_tick`, and `the_server_evaluates_after_the_tick_moves` in `euc_gameplay_net`, unchanged.

**Done (LOD viewer on clients, ANIM-18, done).** The camera's owner writes `AnimLodViewer`: `euc_gameplay` sets it from the active camera (the `CameraView` of the first rig, in entity order, that follows one of `CameraLodViewer::focus`, else the first `CameraView`; with none the viewer is removed), from `gameplay.camera` under `CameraPresentation::Tick` and from the frame presenter under `Frame`, in place. Only a world with a `CameraLodViewer` gets a viewer; since ANIM-22 `GameplayPlugin` gives every world one, and `GameplayNetPlugin` takes it away on a server. On a client `gameplay_net.anim_lod_pin` pins every predicted character with a graph and no pin of its own at Full (`AnimLodPin`), so its root motion and net state come out on the same ticks as the server's, and `gameplay_net.anim_lod_focus` names the predicted pawns as the viewer's focus; neither reads anything from the camera. A pin it set goes when the character is no longer predicted; a game's own pin on a predicted pawn, at any rate (Half, say), stands: the engine neither replaces nor removes it, and `follow_anim` does not pin the client's pawn. A pawn whose graph prediction steps (`AnimExternalStep`, ANIM-20) is posed at Full whatever its pin, so its root motion and net state stay on the server's ticks; any other predicted pawn a game pins below Full evaluates at that rate, the game's choice and its risk of mispredicting root motion. The pin runs before `anim.evaluate`; naming the focus is its own system, `gameplay_net.anim_lod_focus`, before `gameplay.camera`. A server never sets a viewer. The viewer comes from presentation data: under `Frame` it follows the frame rate, so a client's choice of rate for remote characters can change between ticks. That is cosmetic: remote pawns make no root motion and are driven by the server's state, and state hashes are taken from `Tick` worlds (GAME-29). Under `Tick` it is written by `gameplay.camera`, which runs before `anim.evaluate`. Tests: `a_predicted_pawn_stays_at_full_while_a_remote_as_far_drops_to_half` (`euc_gameplay_net`, camera 20 m above the predicted pawn: the pawn stays at Full with root motion every tick, the remote 6 m beside it runs at Half with root motion every 2nd tick), `the_viewer_follows_the_predicted_pawns_rig_and_pins_come_and_go_with_prediction`, `an_offline_world_with_a_camera_gets_a_viewer_and_pins_its_pawns` (rewritten by ANIM-22 from `an_offline_world_with_a_camera_gets_no_viewer`) and `the_lod_viewer_follows_the_camera_only_where_a_world_opts_in` (`euc_gameplay`, its no-opt-in case rewritten by ANIM-22). `tests/anim_lod_pin.rs` in `euc_gameplay_net`: `the_lod_pin_runs_before_anim_evaluate`, `a_games_own_pin_on_a_predicted_pawn_stands` and `a_pawn_prediction_steps_is_posed_at_full_under_a_games_pin`.

**Done (LOD viewer offline, ANIM-22, done).** `GameplayPlugin` inserts a `CameraLodViewer` in every world, so an offline world gets an `AnimLodViewer` from its camera and far cosmetic characters run at Half or Quarter. It is always on, with no setting: the opt-out is removing the `CameraLodViewer` (before the first tick, or with the `AnimLodViewer` already written), as on a client, and `anim.lod_distances_m.*` tune it. An offline viewer changes no simulated state: `gameplay.anim_lod_pin` (`euc_gameplay::ANIM_LOD_PIN`), between `gameplay.anim_params` and `anim.evaluate` and so after every engine system that can start root motion or a montage (root motion, warped moves, riders, warped starts), pins at Full (`AnimLodPin`) every character with a graph that `gameplay.movement` steps (by the step's own test, `stepped_by_movement`: movement, a transform and no `ExternalStep`; this covers root motion and melee owners, whose notifies open the hit window) and every character a `HitZoneCollider` is posed from (its `owner`, and the zone's `ChildOf` parent). Only characters that are neither run at a reduced rate. A pin it set is marked (`OfflineLodPin`) and goes when the character no longer needs it, so it drops to its distance rate; a character with a game's own `AnimLodPin`, at any rate, is left alone and its pin is never removed. A game system that reads another character's pose, notifies or root motion pins it with its own `AnimLodPin`. The system keeps its queries and scratch lists across ticks, sorted by `to_bits`. In a networked world `GameplayNetPlugin` inserts `NetworkedAnimLod` on both sides and the offline pins stand down (removing any they set): a server, dedicated or listen, removes the `CameraLodViewer`, or never gets one when `GameplayNetPlugin` is installed first (GAME-56, done), and evaluates every character at Full, and on a client `gameplay_net.anim_lod_pin` owns the pins. No type is registered for reflection or replication, so no schema hash changes, and the schedule order of every other system is unchanged. Tests (`euc_gameplay_weapons/tests/anim_lod_offline.rs`): `pinned_characters_simulate_the_same_wherever_the_camera_is` (600 ticks of a swinging root-motion pawn and its animated target with a head zone: the pawn's movement, the `Damaged`, `ShotImpact` and `WeaponFired` events and both characters' notifies and `AnimNotifyEvent`s are bit-identical with no viewer, the camera at 20 m and at 60 m; a cosmetic character runs at Full, Half and Quarter) and `a_character_that_loses_its_hit_zones_loses_its_pin_but_a_games_pin_stays` (also a pawn given `ExternalStep` loses its pin and gets it back); `a_server_world_with_a_camera_gets_no_viewer` (`euc_gameplay_net`).

**Done (socket followers, ANIM-19, done).** `SocketFollower { attach: SocketAttach::SocketName(name) | SocketAttach::Joint(index), offset }` on a `ChildOf(character)` entity. `anim.sockets` runs after `anim.evaluate` on every side, declares `TRANSFORM_ACCESS` as a write, and writes each follower's `WorldTransform`: the character's placement, the joint's model transform in the tick's `Pose`, the socket's offset and the follower's offset (scale dropped), building each character's model transforms once. It keeps its queries and scratch lists across ticks, reads each follower by reference and looks its socket up by name without cloning, so a steady tick allocates nothing. A follower with no character pose or graph, or a socket or joint the skeleton lacks, keeps its last transform and counts in `AnimStats::socket_errors` with the reason in `last_error`. `SocketFollower` is registered for neither replication nor reflection, so followers are never replicated or saved. Tests: `follower_tracks_socket`, `follower_with_missing_socket_keeps_last_transform_and_counts_an_error`, `followers_hash_the_same_across_worker_counts` (0, 1 and 4 workers), and `effect_follows_animated_socket` in `euc_vfx` (animation is a dev-dependency there only), within 0.1 mm of `Skeleton::socket_world`. Test: `tests/socket_alloc.rs` (a counting allocator, 16 followers over 240 ticks).

**Done (rigs and retarget bakes in the cook, ANIM-17, done).** `SkeletonRig::read_mskel` reads a `.mskel` (UTF-8 RON) and `Skeleton::from_scene_with_mskel` builds a skin and applies the `.mskel` beside it (`mskel_path` names it: the source's stem with `MSKEL_EXTENSION`); the hash is unchanged by a rig. `cook_clip_with(ir, skeleton, settings, notifies, ClipCookOptions { retarget: Some(RetargetBake { source, rate_hz }) })` maps the clip onto the source skeleton, bakes it onto the cook's skeleton through `Retarget::new` and `AnimClip::retarget`, turns the baked clip back into IR (`AnimClip::to_ir`) and cooks it as usual, so the `.mclip` names the target skeleton and the runtime samples only clips made for its own skeleton. A footstep naming a source joint lands on the target joint that fills the same humanoid slot (or one of the same name), and one with neither is refused. `cook_clip` is `cook_clip_with` with default options. Tests: `mskel_applies_to_the_imported_skeleton` and `clip_cook_bakes_a_retargeted_clip` (deterministic bytes; refused on the source skeleton; the cooked clip's joints within 5 mm of the source clip's in model space; footsteps moved to the target's joints). The clip and graph processors still wait for the pipeline's processor interface, so nothing in the pipeline calls them yet.

**Done (the drawn pose in the character draw, CHAR-18, done).** `model_placement_of(world, entity)` is a pose's placement in its entity's own space: the origin turned by `ModelFacing`. A palette written there relative to the origin is in model space, what character rendering's `CharacterPose` takes; `euc_client`'s `client.character_poses` (in `Extract`, after `anim.palette`) writes it from `drawn_pose` for animated `SkinnedCharacter`s. Animation gains no output of its own (rule 3): the rows are character rendering's component. See the character-rendering spec.

**Done (mounts, warp targets and FABRIK, ANIM-09, done).** The animation side of mounts, vaults and doors, and the chain solver.
- **`FabrikIk`.** A chain of 2 to `MAX_FABRIK_JOINTS` (16) joints, root to tip (`new`, `from_names`; a tip not under the root is refused), reaches a model-space target by backward and forward passes (`max_iters`, 8 by default; `tolerance_m`, 0.1 mm), with a `weight` and an optional `pole` that turns each inner joint about the line through its neighbours toward it. An unreachable target straightens the chain toward it; a straight chain is bent slightly toward the pole (or a fixed side) before it folds. Each bone turns by the shortest arc from its animated direction, so lengths and twist are kept; the tip's local rotation is unchanged. Fixed arrays, no allocation, and only `+ - * /` and `sqrt`, so the result has the same bits on every platform. `FabrikReport` gives the passes, the error and whether it reached.
- **`MotionWarp`.** A component naming a root-motion montage, a window of its clip in seconds and a `WarpTarget` (a world position for the entity's feet and, optionally, the entity's yaw). `anim.evaluate` takes the target into the entity's model frame before the job and, after evaluating, calls `AnimGraphInstance::warp_root_motion`, which bends the tick's `RootMotionDelta` with `warp_delta`: what is left of the authored motion (the tick's delta, then the clip's root motion to the window's end) is mapped onto what is left to the target, horizontally by the turn and uniform scale that take it there (within `max_scale`, 4 by default, the rest added by time), in height and yaw by the tick's share of the window's remaining time. The loop is closed: the window's last tick has nothing after it and lands on the target, whatever earlier ticks did or movement changed. A montage that ends inside its window lands on that tick. `is_done` says when gameplay can remove it. Not applied to an entity with `AnimExternalStep`: a predicted pawn's warp is `NetMotionWarp` (ANIM-26).
- **`RiderSeat` and `anim.mounts`.** `anim.mounts` runs between `anim.evaluate` and `anim.sockets` on every side. For each rider in entity order it puts the rider's model frame on the seat (`seat_placement`: the mount's placement, the socket or joint in the mount's evaluated pose, then `offset`) and writes the rider's `WorldTransform`, undoing its `ModelFacing`; from insertion it eases from where the rider stood over `blend_s` (0.2 s by default; a linear blend and `nlerp`). A mount without a pose, graph or that socket keeps the rider where it was and counts in `AnimStats::mount_errors`. Mounting and dismounting are a gameplay montage warped to `seat_placement` or beside the mount, then inserting or removing the seat; the rider's capsule and movement while seated are gameplay's (ANIM-25).
- **`RiderLean`.** A pose layer on up to `MAX_LEAN_JOINTS` (8) joints with shares, applied by `anim.mounts` to a seated rider's evaluated pose: the mount's acceleration from its last three positions, in the rider's model frame, gives a level tilt of `roll_per_g` (0.35 rad) sideways and `pitch_per_g` (0.15 rad) forward per g, limited to `max_angle` (0.35 rad), eased over `ease_s` (0.15 s) with `det::exp`, and applied parent first about the axis that tilts the top toward it (`det::sin`, `det::cos`).

Tests: `tests/fabrik.rs` (`fabrik_reaches_target_within_1mm`, `fabrik_keeps_bone_lengths`, `fabrik_straightens_toward_an_unreachable_target`, `fabrik_pole_picks_the_bend_side`, `fabrik_weight_zero_leaves_the_pose`, `fabrik_refuses_bad_chains`, `fabrik_arm_from_the_spine_reaches_and_repeats_bit_for_bit`), `tests/warp.rs` (`warp_lands_on_the_target_at_window_end`, `warp_without_a_yaw_keeps_the_authored_turn`, `warp_beyond_max_scale_still_lands`, `a_montage_warps_onto_a_world_target`, `warp_is_deterministic_across_worker_counts`, `a_warp_on_another_montage_or_outside_its_window_changes_nothing`), `tests/mount.rs` (`rider_follows_the_seat_socket`, `rider_blends_onto_the_seat`, `rider_leans_into_a_turn`, `a_mount_error_keeps_the_rider_and_counts`, `mounts_are_deterministic_across_worker_counts`, `lean_refuses_bad_joints`).

**Done (warped vaults and doors in gameplay, ANIM-24, done).** `euc_gameplay`'s warped moves play a root-motion montage with a `MotionWarp` and move the pawn by the warped root motion in `MovementMode::External`, collision-checked with no gravity or ground snap: a vault or mantle the movement step plans lands on the plan's landing point (`TraversalMontages`), and an `Interactable` with a `WarpedUse` is approached to a point in front of its handle, facing it, and used on the montage's cue. The gameplay framework spec has the details. `BoundGraph::montage_root_delta`, `montage_duration` and `montage_slot` read a montage's authored root motion, clip length and slot. Predicted pawns are refused (ANIM-26).

**Done (mount and dismount in gameplay, ANIM-25, done).** `euc_gameplay`'s `Mountable` and `gameplay.riders` seat a pawn on a mount with these pieces: the rider's mount montage is a warped move onto `seat_placement`, then `RiderSeat` (and a `RiderLean` per seat) go on; while seated the rider's capsule and body are out of the physics scene, it is `External` with foot IK off and its input drives the mount; a dismount removes the seat and warps the dismount montage to a free point beside the mount, where the capsule comes back. A despawned or dead mount throws its rider off the same way, and saves keep the seat. The gameplay framework spec has the details. Nothing in `euc_animation` changed.

**Built (replicated mounts and predicted warps, ANIM-26, done).** In `euc_gameplay_net`, beside `NetAnimPlugin` (both registered by `NetAnimPlugin::register_replication`). **Seats:** `NetRiderSeat` (snapshot, `All`) carries a rider's `RiderSeat`: the mount's `NetEntity`, the seat as a socket index of the mount's skeleton or a joint, the offset and `blend_s`, every number raw. `gameplay_net.publish_seats` (server, after `anim.mounts`) writes it on a networked rider whose mount is networked, only on a change, and removes it when the seat goes; `gameplay_net.follow_seats` (client, before `anim.evaluate`) gives each replicated rider it does not predict the `RiderSeat` its mirror names once the mount and its graph are there, so `anim.mounts` seats it on the frame the snapshot arrives, and takes it off when the mirror goes. Both systems keep their queries and lists across ticks, so a steady tick allocates nothing (`tests/seat_alloc.rs` counts it), and `follow_seats` finds each mount by binary search among the replicated entities that play a graph. The mirror can name a mount outside the client's interest: it reveals the mount's id, not its position, and the rider waits unseated until the mount arrives. **Warps:** `AnimGraphInstance::advance_logic_warped` bends a tick's root motion by a `WarpStep` (a `MotionWarp` with its montage by index and its target already in the model frame) after the logic step and before a predicted instance quantises the root delta; `advance_logic` is it with no warp, bit for bit. A predicted pawn's warp is `NetMotionWarp` (predicted, `OwnerOnly`): `gameplay_net.anim_predict` puts its target in the frame of the pawn's `NetPawn` (the frame the next pawn step applies the delta in) and makes it inactive once its window is over. It is always present on a pawn the step drives (inactive by default) because a snapshot without a tracked component removes the owner's newer, predicted one. A game sets it in the prediction list on the tick it starts the montage (`NetMotionWarp::capture`). **Lean:** `RiderLean` stays out of the predicted state and off the wire: it is cosmetic. **Wire:** the animation registry's `schema_hash` moves from `0x504d5543e78ff7a5` to `0xfded86c9d4f17b2b` (the gameplay registry without animation and the class table do not move). Cost: 1 bit a tick per seated rider (every client) and per owned pawn (its owner) while the mirror does not change; a seating sends `NetRiderSeat`'s 305 bits (about 39 B) once, a new seat on a held mirror 11 bits of field mask and the changed fields; a new warp at most 10 + 242 bits (about 32 B), and its end 11 bits. At 60 Hz the steady cost is 60 bits/s (under 8 B/s) per mirror, against the 64 KB/s per-client budget. Tests: `euc_animation/tests/warp.rs` `the_logic_step_warps_onto_a_target`; `euc_gameplay_net/tests/anim_ride_warp.rs` (`a_remote_client_seats_a_rider_within_one_snapshot`, `a_networked_vault_with_a_warp_predicts_bit_for_bit`, `a_networked_vault_corrects_without_a_pop_under_loss`); `riders.rs` and `anim.rs` round trips and costs; `tests/delta_bits.rs` `the_mount_and_warp_mirrors_move_the_anim_schema_hash`.

**Done (`anim_predict` allocates nothing in steady state, ANIM-23, done).** `gameplay_net.anim_predict` keeps a cached query and scratch lists in its system state, writes `AnimNotifies`, its `NetAnimPredict` record and `NetAnimStats` in place, and inserts each only once. `write_anim_params` checks a parameter's kind before it writes, so a movement parameter the graph does not declare costs no error string. In steady state the system's only allocations are the ECS event box of each `AnimNotifyEvent` it sends; a correction still clones the instance once (R9). Test: `euc_gameplay_net/tests/anim_predict_alloc.rs`, counting between probe systems on either side of it.

**Built (aiming at a target, ANIM-35, review).** `AimLayers` is a component that aims a character's upper body at targets gameplay sets (`AimTarget`: a point, a direction or an entity). Each `ArmAim` has its own target, `ArmLimits`, raise and lower times and turn speed, and an `AimGrip` that says where the weapon's barrel and muzzle are in the hand; the line from the muzzle runs through the target. `AimSpine` takes a share of the raised arms' mean turn, `HeadLook` drives a `LookAt`, and `hold` keeps the off hand on a socket. `anim.aim` runs between `anim.mounts` and `anim.sockets`, so a weapon follows the aimed hand on the same tick; the joints it changed are put back before the next `anim.evaluate`. No aiming pose is needed. `on_target` says when a shot would go where the arm points. A character whose layers fail keeps its animated pose and counts in `AnimStats::aim_errors`. Targets are not replicated. Tests: `tests/aim.rs`.

**Built, in review (crowd PhaseOnly at scale, ANIM-11).** A crowd character carries a `CrowdAnim` (the graph it gets when close, the node of that graph whose phase is the crowd phase, the clip and rate it plays without a graph, and the parameter values the graph starts with; it holds the shared `BoundGraph`, never an instance). `anim.evaluate` moves it between its two forms first thing each tick, on the calling thread: within `anim.lod_distances_m.quarter` (80 m) it gets a graph, built by `CrowdAnim::instance_at` with its parameters set at once (an eased float starts eased) and its node seeked (`AnimGraphInstance::seek_node`) to the phase from before this tick's advance; the graph step then evaluates it that tick on the ordinary path, so its pose is the clip at the phase a phase-only twin reaches. Its rate then follows the LOD policy (a promotion at 79 m runs at Quarter). It goes back to a `PhaseOnly` only past the quarter distance plus `anim.crowd_demote_margin_m` (16 m) and only once its graph is settled (every machine in its default state with no crossfade, no montage, not driven, predicted or externally stepped); the phase takes the node's phase plus the time a reduced-rate character still owes, and the graph's components (`AnimGraphInstance`, `Pose`, `AnimLodState`, `PreviousPose`, `SkinningPalette`, `AnimNotifies`, `RootMotionDelta`, `IkGoals`, `AnimHotReloaded`) go. `AnimLodPin(PhaseOnly)` keeps a crowd character a phase at any distance (population's Minimal tier, through the game's hooks); any other pin gives it a graph and keeps it. With no viewer (a server) nothing moves by distance. At most `anim.crowd_promotions_per_tick` (8) are promoted a tick, nearest first; `AnimStats` counts promotions, demotions, deferred promotions and waiting demotions. The step keeps cached queries and scratch lists, so a steady tick allocates nothing per character. For a crowd renderer, `PhaseOnly` offers `clip_key` (`crowd_clip_key`, below) and `drawn_phase(alpha)`, read in extract with no crate edge, and `sample_pose`, the CPU reference of what an animation texture draws; its clip is private (`clip()`, `set_clip`). Ruling: `reviews/p5/anim11-ruling.md`. Tests: `tests/crowd.rs` (promotion inside the quarter distance; no pop at Full and Quarter for three start phases; the band and the kept phase on demotion; no flips while swinging between 70 and 95 m; demotion waits for the default state; the cap, nearest first; pins and no viewer; 1,000 characters for 600 ticks build no graph; identical per-tick hashes on 0, 1, 2 and 4 workers and deterministic mode with at least 50 promotions and demotions; `CrowdAnim` refusals; `seek_node`; `drawn_phase`; the clip key; the settings) and `tests/crowd_alloc.rs` (1,000 characters allocate what one does); `bench_phase_only` times a tick of 1,000 crowd characters through the system.

**Built, in review (crowd clip crossfades, ANIM-27).** `PhaseOnly::crossfade_to(clip, phase, time_s)` fades a crowd character from the clip it plays to another without a graph: the outgoing clip keeps its phase, rate and drawn step and plays on, and its weight falls linearly from 1 to 0 over `time_s` (computed from the elapsed time, so 1/64 s ticks over 0.25 s give exactly `1 − n/16`); the fade ends the tick after the weight reaches 0. Back to the outgoing clip mid-fade the two swap and the weight becomes `1 − weight`; to a third clip the oldest is dropped (changed by ANIM-36, below); a time that is not a positive finite number cuts, as `set_clip`, which clears any fade. The fade lives inline in `PhaseOnly` and allocates nothing. `fade_clip`, `fade_weight` and `drawn_fade(alpha)` (a `DrawnClipFade`: the outgoing key, its phase the way it played and its weight between ticks) sit beside `clip_key` and `drawn_phase`. The crowd step advances fades in both of its phase loops; a demotion starts no fade, and a promotion drops one. `AnimStats::crowd_fading` counts PhaseOnly characters fading after the tick's advance and `crowd_fades_dropped` the fades a promotion dropped. Who calls `crossfade_to` is the Open question below; nothing in the engine does. Character rendering draws the blend (its ANIM-27 paragraph), carried by `euc_client`'s crowd glue as `CrowdClipFade`. Measured: the fade hashes are identical on 0, 1, 2 and 4 workers and in deterministic mode; no joint moves more in a tick than its share (`max(Δout, Δin) + Δw × |out − in|`), the worst tick 0.0609 m against a cut's 0.7338 m; the crowd's palette mix is at most 0.0607 m from animation's pose blend, 0.102 of the two clips' difference. Provisional on ANIM-11, CHAR-07 and CHAR-33 (in review). Ruling: `reviews/p5/anim27-expansion-ruling.md`. Tests: `tests/crowd_clip_fades.rs` (the start, the linear weights and the end, between ticks, the cases, the crowd step with a drop on promotion and a clean demotion, worker counts) and `euc_client`'s `tests/crowd_frames.rs`.

**Built (crowd crossfades a game can call at any time, ANIM-36, review).** Asking `crossfade_to` for the clip already playing does nothing, whatever the phase and time, so a game may ask every tick; `set_clip` still restarts it. A third clip during a fade fades out of whichever of the two shows more, so the picture jumps by at most half the difference between them (the clip played, at an equal share). Once a fade's weight has reached 0, going back to the old clip is a new fade from the phase given. Rulings: `reviews/engine-feedback-3-ruling.md`, `reviews/engine-feedback-4-ruling.md`. Tests: `tests/crowd_clip_fades.rs`.

**Built, in review (motion matching core, ANIM-10).** In `euc_animation` (`motion.rs`, `matcher.rs`). A `MotionDatabase` is built at load from a skeleton's clips (`MotionClip`: an `AnimClip` and whether it loops) and a `MotionDbDesc` (the left foot, right foot and hips joints, `sample_hz` 10 to 120, default 30, and one `MotionWeights` weight per feature group). Each row holds 31 features in the character frame at its time: both feet's positions (root held, as a graph holds it) and velocities, the hips' velocity (velocities as the world sees them, root motion included), where the root was 0.2 s ago and its facing then, and the root's position and facing 0.2, 0.5 and 1.0 s ahead, following the loop of a looping clip and clamped in a one-shot. Every looping row is a candidate, and a one-shot row only if its whole trajectory is inside the clip. Rows are normalised per dimension mean and per group scale (the mean deviation over the group, divided by its weight), summed in `f64` in row order, so two builds are bit-identical (`hash`). Bad input is refused with `AnimError::Motion` before sampling where the counts allow (no clips, another skeleton, an unknown joint, a bad rate or weight, over 2^18 rows, no candidate). The search is exact: candidates in boxes of 16 and 64 with per-dimension bounds summed in the cost's own order, rows stopped once they reach the best, ties to the lower row, so `query` returns `query_brute`'s row and cost to the bit; it allocates nothing. On a generated 2-minute set it fully costs a mean 2.49% of the candidates. A `MotionMatcher` (component) plays one clip and time: it searches when `search_interval_s` (0.1 s) has passed, or must when its one-shot has under 0.2 s left; its query is the playing row's current-state half plus the game's `MotionGoal` (component, the desired trajectory in the model frame; `MotionGoal::steady` extrapolates a velocity and turn rate). It keeps a hit within 0.2 s of the playing time in the playing clip, and otherwise switches only when the hit costs at most 90% of the current row, or when forced. A switch crossfades linearly over 0.2 s, fading out of a frozen pose when it interrupts a fade, and ends on the incoming clip's sample to the bit; with `anim.root_motion` every clip's root goes to `RootMotionDelta`, blended by the fade weight. `anim.motion_match` runs between `anim.evaluate` and `anim.mounts`: it plays every matched character and searches for at most `anim.motion_queries_per_tick` (8, now live) Full-rate ones a tick, forced first, then the longest waiting, then entity order; `AnimStats` counts matched characters, queries, switches and deferred queries. A matcher beside an `AnimGraphInstance` is refused (counted in `errors`) and the graph runs. `anim.palette` draws matched characters, taking the skeleton from the database, and they are drawn between ticks like any other. Weights are tuned per database. With every group at 1, the current state outweighs the goal and a character tends to stay in its clip; the tests weight the future trajectory 2 to 3× and velocities 0.5×. Differences from this spec: foot contacts are carried by foot positions and velocities, not flags; the past has one point; the database is built at load, with no `.mmatch` yet; transitions crossfade rather than inertialise; there is no graph node, so a matched character has no graph, notifies, foot IK or reduced update rate; matched characters are not networked. Rulings: `reviews/p5/anim10-ruling.md`, `reviews/p5/anim10-crossfade-weights-ruling.md`. Tests: `tests/motion.rs` (features against their definition, candidates, bit-identical builds, refusals, the bounded search against brute force on 1,000 queries, pruning, the 10% gate, following goals, crossfades without pops, root motion, the cap and nobody starving, Full-rate only, the graph refusal, drawing, identical hashes on 0 and 4 workers and deterministic mode, the setting; `bench_motion_query`, ignored) and `tests/motion_alloc.rs`.

**Built (files with only animation, ANIM-34, review).** A file that holds joints and clips but no mesh and no skin loads. `Skeleton::from_scene(scene, 0)` on a scene with no skins, or `Skeleton::from_nodes` on any scene, makes the skeleton from the nodes: the smallest subtree that holds every node a clip moves, with `origin` from the nodes above it (as a skin under an armature node has), or the whole trees when the moved nodes share no parent; the inverse binds make the nodes' rest pose the bind pose. `AnimClip::from_scene(scene, "walk", &skeleton)` takes a clip from any file for a skeleton from another, matching tracks to joints by name; tracks with no joint are counted in `skipped_tracks`, and a clip that moves no joint, or a name the file lacks, is an error that says so. `Skeleton::matched_to(scene)` is the step under it, for `from_compressed` and `cook_clip`: the same skeleton and hash with `nodes` pointing at the other scene's nodes (`NO_NODE` where it has none). Names are matched exactly and nothing is retargeted: rigs with another rest pose or other names go through `Retarget`. Tests: `tests/clip_files.rs` (a skinless glTF, separate trees, a clip file with other node numbers sampled bit for bit as the skeleton's own clip and within tolerance once compressed, the errors); `a_file_of_only_animation_cooks_and_loads` (`euc_asset_pipeline`: the same from a folder and a cooked package).

**Still to do.** Blending from a ragdoll back into animation. The `anim_play_montage` tool. IK retargeting (copying hand and foot goals) for proportions more than 15% apart. ACL variable bit rate (needs a person's decision on a C++ binding). Registering the clip and graph processors with the asset pipeline once it has a processor interface, and the studio's graph editor calling hot reload. Remote pawns' poses between ticks (they are `NoTickInterpolation`). Motion matching in graphs (ANIM-29), inertialised transitions (ANIM-28), the `.mmatch` cook (ANIM-30), networked matching (ANIM-31), its debug view and tool (ANIM-32), goals from gameplay movement (ANIM-33); foot-contact flags as features, matched characters at reduced update rates, and searching on kernel jobs. FABRIK joint limits and full-body IK; a component that drives aim offsets from gameplay, and an aim offset graph node. Physical animation, facial weights and lipsync. Who chooses a crowd character's clip (the Open question below), and crowd clip fades blended in pose space. Mount and dismount in gameplay (ANIM-25). Seating a predicted pawn, and the lean of remote riders from a client's own mount data (after ANIM-26). An in-game debug view that draws the skeleton and goal lines.

## Purpose and scope

Animation turns authored motion into a pose each tick: compressed clips, graphs, motion matching,
IK, ragdoll blend, root motion, facial weights and a network state small enough to replicate.
It does not skin meshes and it does not draw them.

The pose is computed on the fixed tick (default 60 Hz client, 60/128 Hz server). The renderer
interpolates between the last two ticks. Root motion is applied once per tick so prediction stays
aligned with [gameplay-framework](../gameplay/gameplay-framework.md).

**In scope**

- `Skeleton`, compressed `AnimClip` (ACL-class), sampling and blending.
- `AnimGraph` / `AnimGraphInstance`: blend trees, state machines, slots for montages.
- `MotionDatabase` and motion matching, including a learned index at v3.
- `IkSolver`: two-bone, FABRIK, look-at, full-body.
- Physical animation: drive a physics ragdoll toward the animated pose and blend back.
- Root motion, warp targets, and notifies (footsteps, action-finished).
- Facial blendshape weights and the lipsync driver: narrative starts it with a `VisemeClip` and the line's start time (`LipsyncLine`); the driver samples the clip, writes the `VisemeFrame` component (defined here) and maps it to face channels.
- LOD: budgeted update rates, and phase-only updates for crowd characters.
- `AnimNetState`: replicated state id, phase and a few parameters. Not a full pose.
- Retargeting between humanoid skeletons.
- `SkinningPalette`: the `[Mat3x4]` buffer [geometry](../rendering/geometry.md) asked animation to name.

**Out of scope (owned elsewhere)**

- GPU skinning, blendshape application on vertices, hair, crowds drawing: [geometry](../rendering/geometry.md) and [character-rendering](../rendering/character-rendering.md).
- Ragdoll bodies, joints, motors and `ClothSim`: [physics](physics.md). This crate calls `spawn_ragdoll` and `set_ragdoll_drive_targets`.
- Graph canvas: editor/graph-tools. Its L6 adapter maps `AnimGraph` to `GraphModel`.
- NPC decisions that *choose* a stance or aim target: [behavior](../game-ai/behavior.md). They write graph parameters.
- Viseme timing authoring: [audio-engine](../audio/audio-engine.md) exports `{phonemes: [(t_ms, viseme_id)]}`. Choosing the line and its start time: [narrative-cinematics](../gameplay/narrative-cinematics.md), which hands this crate the line's `VisemeClip`. This crate samples the clip and maps visemes to weights.
- Hitboxes and rewind: [physics](physics.md) `RewindBuffer`. Animated hitbox poses are written by gameplay from this pose.

## What to build

1. **`Skeleton`**: bones, parent indices, bind pose, sockets, retarget map (humanoid chain names).
2. **`AnimClip` cook**: ACL uniform and variable-bit-rate tracks, scale optional, root track stored separately so root motion can be stripped at sample time.
3. **Sampler**: decompress a pose at a time in seconds. Output is local-space `Transform` per bone. Deterministic for the same time and clip hash.
4. **`Pose`**: SoA local transforms plus a flag per bone (animated, ik, physics). Methods write the `SkinningPalette`.
5. **`SkinningPalette`**: contiguous `[Mat3x4]` in bind-pose-inverse × global order, camera-relative translation, current and previous tick. This is the name geometry should bind to.
6. **Blend nodes**: lerp, additive, layered (bone mask), frozen pose. All fixed-point-friendly: weights are `f32` but the blend order is a stable node order, not a hash map.
7. **`AnimGraph`**: state machines (states, transitions with duration and conditions), blend trees, slot nodes for montages, parameter block (`f32`, `bool`, `u32`, event).
8. **`AnimGraphInstance`**: per-entity runtime. Parameters are the only input from gameplay and behaviour. Tick evaluation is a pure function of `(graph, params, phase, dt)`.
9. **Montages**: one-shot clips on a slot, with a blend-in/out and a section name. Used by abilities (reload, vault).
10. **Notifies**: `AnimNotify` events emitted when a clip cursor crosses a marker. Includes `Footstep`, `ActionFinished { tag }` (behaviour's request) and generic named cues.
11. **Root motion**: extract the root delta each tick and publish `RootMotionDelta` (metres, radians). Gameplay applies it inside the predicted movement step. The animated root bone stays in place unless a cvar says otherwise.
12. **Motion matching**: `MotionDatabase` of trajectories (past and future positions and facing, 0.2 s / 0.5 s / 1.0 s) and pose features (foot contacts, hip velocity). Query picks a clip and time. Search is a bounded nearest neighbour, at most 8 full queries per tick.
13. **Learned motion matching (v3)**: a small projection (Holden et al., "Learned Motion Matching", SIGGRAPH 2020) so the database stays resident when the set exceeds about 30 minutes of motion.
14. **`IkSolver`**: `TwoBone` (analytic), `Fabrik` (Aristidou and Lasenby), `LookAt` (clamped slerp), `FullBody` (damped least squares, ≤ 16 iterations, ≤ 20 joints). Foot IK raycasts through physics `SceneQuery`.
15. **Physical animation**: on a blend weight, spawn or reuse a `Ragdoll`, set motor targets from the animated local pose, read body transforms back, blend into `Pose` per bone.
16. **Facial and lipsync**: 52 blendshape channels (ARKit-compatible names). A viseme table (15 visemes) maps the `VisemeFrame` (viseme id and weight) to channels. Look-at of the eyes is a parameter, not a shader.
17. **LOD policy**: Full (every tick), Half (every 2nd), Quarter, PhaseOnly (advance `phase`, no graph). Distances are 8, 25 and 80 m (`anim.lod_distances_m`), set by animation's own budget rather than by population's tier distances. A Minimal pedestrian is PhaseOnly at any distance. Characters the simulation reads from their animation (pawns movement steps, hit-zone owners) are pinned at Full in an offline world, so the viewer never changes simulated state (ANIM-22).
18. **`AnimNetState`**: `graph_hash: u64`, `state: u16`, `phase: u16` (0..65535 around the state), up to four `i16` parameters. Remote characters interpolate phase. The owning client predicts by re-simulating the graph.
19. **Retarget**: bone-map plus proportion scale for v1; IK retarget (copy hand and foot goals onto the destination skeleton) for v2 when proportions differ by more than 15%.
20. **Cook and hot reload**: clip and graph processors; graph edit swaps at the next tick boundary without resetting phase if the state id still exists.
21. **Debug**: pose overlay, graph active state, motion-matching feature view, IK goals. Spans `euc.animation.*`.

## How it works

### Tick order

```text
Tick start
  read parameters (movement, aim, montage requests, behaviour stance)
  AnimGraphInstance::evaluate  -> local Pose
  motion matching may replace the locomotion sample before evaluate commits
  IkSolver stack (foot, hand, look-at) writing Pose bones marked Ik
  physical blend: motors toward Pose, read bodies, blend
  root motion delta published; root bone zeroed
  notifies whose times fall in (prev, now]
  write AnimNetState from the active state id and phase
Extract (frame, not tick)
  drawn pose: previous tick's pose blended toward this tick's at TickAlpha (ANIM-16)
  Pose::write_palette at the drawn transform -> SkinningPalette[current]
  previous palette kept one frame for motion vectors; a root snap drops it
  facial weights copied to a component character-rendering already routes
```

```mermaid
flowchart LR
    IN[Parameters and montages] --> G[AnimGraphInstance]
    DB[MotionDatabase] --> G
    G --> P[Pose]
    IK[IkSolver] --> P
    PHY[Ragdoll motors] --> P
    P --> RM[RootMotionDelta]
    P --> NT[AnimNotify]
    P --> NET[AnimNetState]
    P --> PAL[SkinningPalette]
```

### Compression and sampling

Clips cook through the Animation Compression Library method (Frechette): per-track variable
quantisation of rotation (smallest-three quaternion) and translation, with a residual against the
previous key. Sample reconstructs local transforms. The root track is stored twice, once inside
the pose and once as a stripped root-motion curve, so gameplay can apply motion without a second
decompress. Times are seconds (`f32` inside a clip, `f64` on the clock). Clip length over 60 s is
rejected at cook; cinematics use a sequence of clips.

### Motion matching

A query is the current pose features plus the desired trajectory from the movement model (speed,
facing). The database returns `(clip, time)`. Hysteresis: a new match must beat the current clip's
cost by 10% or the remaining clip time is under 0.2 s, otherwise the current clip continues. That
keeps the search off the hot path most ticks. Only Full-LOD characters run a query, and at most
eight per tick; the rest keep their clip and advance phase. v3 adds the learned projection when
a database exceeds 30 minutes, because a linear scan of features no longer fits the 50 µs query budget.

As built (ANIM-10): a row is 31 features in the character frame at its time: both feet's
positions and velocities, the hips' velocity, the root 0.2 s ago (position and facing), and the
root 0.2, 0.5 and 1.0 s ahead (positions and facings). A query takes its current-state half from
the database row being played, not the live pose, and its goal half from a `MotionGoal`. The
search is exact: boxes of 16 and 64 rows are skipped by a lower bound summed in the cost's own
dimension order, so it returns the brute-force answer to the bit.

### Prediction and replication

Owned pawns do not replicate poses. They replicate `AnimNetState` plus the inputs that already
replicate (movement, ability keys). On mispredict, the reconciler restores the graph instance
from the snapshot (parameters, state, phase) and re-evaluates with the input history. Remote
pawns interpolate `phase` and the four parameters; they do not run the graph. This is the
contract [prediction-lag-compensation](../networking/prediction-lag-compensation.md) describes
when it says animation state is interpolated like any other component.

Resolution (delegated review, 2026-11-25): predicted root motion (`reviews/p4m-b5-pr695-review-b.md`, "ANIM-20 ruling", R12). A predicted pawn's graph logic steps in the prediction list (`gameplay_net.anim_predict`, after the pawn and physics steps), and `anim.evaluate` only poses it (`AnimExternalStep`, at Full). The instance's step splits into `advance_logic` and `pose`; `step` stays the two in sequence for every other entity. The pawn step on tick T+1 applies the root delta stored on tick T, and `gameplay_net.no_root_motion` lifts only for bound pawns that carry `AnimExternalStep`, which comes and goes with `Predicted`.

Resolution (delegated review, 2026-11-25): what is predicted (R13). `NetAnim` (23 B) and an owner-only `NetAnimMotion` (at most 32 B) are the predicted state, rolled back by netcode's history; the `AnimGraphInstance` itself is never snapshotted. Each predicted tick loads them (`load_predicted`), writes the parameters from the mirrors, advances the logic and stores them. Seconds on this path are counted in ticks. Poses, the restore ghost, `followed` and `driven`, the cut list, parameters neither net nor eased, and the tick counter stay local. `bind_net` refuses an eased float that is not `net` on a graph with root-motion content. A correction fades the pose only when the logic state at the present differs after re-simulation. `NetAnimRing`, `gameplay_net.record_anim` and the owner branch of `follow_anim` go.

Resolution (delegated review, 2026-11-25): the grids (R14). The root delta is on 2^-14 m (±2 m) and 2^-16 rad (±0.5 rad) a tick, in the character's frame, clamped and counted (`anim.root_motion_clamped`); phases stay on the unit grid; not `NetPawn`'s 2^-10 m grid.

### Crowds

PhaseOnly LOD does not allocate a graph instance. The entity carries `clip`, `phase` and `rate`.
Character rendering's animation texture uses that phase directly. Promotion gives the character a
graph instance from its archetype (`CrowdAnim`) seeked to `phase`, so the pose does not pop; the
graph then runs at the rate the LOD policy gives (Full, Half or Quarter by distance or pin). A
crowd character is promoted within the quarter-rate distance and returns to PhaseOnly past it plus
`anim.crowd_demote_margin_m`, once its graph is back in its default states; promotions are capped
per tick (`anim.crowd_promotions_per_tick`), nearest first. A crowd renderer reads
`PhaseOnly::clip_key` and `PhaseOnly::drawn_phase` from the entity in extract (ANIM-11). `PhaseOnly::crossfade_to`
fades from one clip to another without a graph: the outgoing clip keeps its phase and rate and
its weight falls linearly to 0, a demotion starts no fade and a promotion drops one; a renderer
reads `drawn_fade` beside `drawn_phase` (ANIM-27).

### Memory and jobs

Poses are pooled (4 KB per 128-bone skeleton, SoA). Graphs evaluate in parallel jobs, one
character per job, batch size 32, no locks. IK raycasts are gathered and submitted as one
`SceneQuery::batch_raycast` before the IK job, not inside it. `#![forbid(unsafe_code)]`.


## Public API sketch

Signatures only. Canonical names: `Skeleton`, `AnimClip`, `AnimGraph`, `AnimGraphInstance`,
`Pose`, `MotionDatabase`, `IkSolver`, `AnimNetState`.

```rust
/// Bone parents, bind pose, sockets. Retarget chains are named humanoid slots.
#[derive(Clone, Debug, Reflect)]
pub struct Skeleton {
    pub id: AssetId,
    pub names: Vec<SmolStr>,
    pub parents: Vec<i16>,                 // -1 = root
    pub bind_local: Vec<Transform>,
    pub sockets: Vec<Socket>,
}

/// Cooked clip. Sample does not allocate; caller provides the pose.
#[derive(Clone, Debug, Reflect)]
pub struct AnimClip {
    pub id: AssetId,
    pub skeleton: AssetRef<Skeleton>,
    pub duration_s: f32,
    pub sample_rate_hz: f32,
    pub root_motion: bool,
    pub compression: ClipCompression,      // AclUniform | AclVariable
}

impl AnimClip {
    pub fn sample(&self, time_s: f32, out: &mut Pose) -> Result<(), AnimError>;
    pub fn root_delta(&self, t0_s: f32, t1_s: f32) -> RootMotionDelta;
}

/// Local-space transforms, SoA. `flags[i]` records who last wrote the bone.
#[derive(Clone, Debug)]
pub struct Pose {
    pub skeleton: AssetId,
    pub translation: Vec<Vec3>,
    pub rotation: Vec<Quat>,
    pub scale: Vec<Vec3>,
    pub flags: Vec<BoneFlag>,              // Animated | Ik | Physics
}

impl Pose {
    /// Bind-pose-inverse × global, camera-relative, packed as 3×4 rows.
    /// `previous` is the last tick's palette; pass `None` on the first frame.
    pub fn write_palette(&self, camera: WorldPos, previous: Option<&SkinningPalette>,
                         out: &mut SkinningPalette);
}

/// The extract buffer geometry binds. Contiguous, one palette per skinned instance.
#[derive(Clone, Debug, Default)]
pub struct SkinningPalette { pub current: Vec<Mat3x4>, pub previous: Vec<Mat3x4> }

#[derive(Clone, Copy, Debug, Default)]
pub struct RootMotionDelta { pub translation_m: Vec3, pub yaw_rad: f32 }

/// Blend tree + state machines. graph-tools adapts it to `GraphModel` in L6.
#[derive(Clone, Debug, Reflect)]
pub struct AnimGraph {
    pub id: AssetId,
    pub skeleton: AssetRef<Skeleton>,
    pub parameters: Vec<ParamDecl>,
    pub machines: Vec<StateMachine>,
    pub nodes: Vec<GraphNode>,
}

#[derive(Component, Clone, Debug)]
pub struct AnimGraphInstance {
    pub graph: AssetRef<AnimGraph>,
    pub params: ParamBlock,
    pub state: StateId,
    pub phase_s: f32,
}

impl AnimGraphInstance {
    /// Pure in `(self, dt)` aside from notifies pushed into `out`.
    pub fn evaluate(&mut self, dt_s: f32, out: &mut Pose, notifies: &mut Vec<AnimNotify>) -> Result<(), AnimError>;
    pub fn net_state(&self) -> AnimNetState;
    pub fn restore(&mut self, net: &AnimNetState, params: &ParamBlock);
}

/// Replicated. Not a pose. Phase is a 16-bit fraction of the current state.
#[derive(Component, Clone, Copy, Debug, Reflect)]
pub struct AnimNetState {
    pub graph_hash: u64,
    pub state: u16,
    pub phase: u16,
    pub params: [i16; 4],
}

#[derive(Clone, Copy, Debug)]
pub enum AnimNotify {
    Footstep { bone: u16 },
    ActionFinished { tag: AnimTag },
    Generic { id: u32 },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct AnimTag(pub u32);

/// Cooked viseme timings for one voiced line: audio's `(t_ms, viseme_id)` record, as data.
#[derive(Reflect, Clone, Debug)]
pub struct VisemeClip { pub keys: Vec<(u32, u8)> }

/// The one lipsync entry point. Narrative inserts it on the speaker when a voiced line starts;
/// the lipsync driver samples `clip` from `start_s` and writes `VisemeFrame`.
#[derive(Component, Clone, Debug)]
pub struct LipsyncLine { pub clip: AssetRef<VisemeClip>, pub start_s: f64 }

/// Active viseme on a speaking character. Written by the lipsync driver here; the facial driver
/// maps it through the viseme table.
#[derive(Component, Reflect, Clone, Copy, Debug)]
pub struct VisemeFrame { pub viseme: u8, pub weight: f32 }

/// Feature database for motion matching. Query is allocation-free.
pub struct MotionDatabase { /* clips, features, optional learned projection */ }
impl MotionDatabase {
    pub fn query(&self, q: &MotionQuery) -> Option<MatchHit>; // clip, time_s, cost
}

pub trait IkSolver: Send + Sync {
    fn name(&self) -> &'static str;
    fn solve(&self, pose: &mut Pose, goal: &IkGoal, ctx: &IkCtx) -> Result<(), AnimError>;
}

pub struct TwoBoneIk;
pub struct FabrikIk { pub max_iters: u8 }          // default 8
pub struct LookAtIk;
pub struct FullBodyIk { pub max_iters: u8 }        // default 16, hard cap 16

#[derive(thiserror::Error, Debug)]
pub enum AnimError {
    #[error("clip skeleton {clip:?} != pose skeleton {pose:?}")]
    SkeletonMismatch { clip: AssetId, pose: AssetId },
    #[error("graph state {0} missing after hot reload")]
    StateMissing(u16),
    #[error("ik did not converge")]
    IkDiverged,
}
```

`IkCtx` carries the precomputed foot raycast hits (`SceneQuery` results). Solvers do not call
physics themselves.

Foot IK takes its tuning and what it carries between ticks on the `FootIk` component:

```rust
pub struct FootIk {
    pub pelvis: u16,
    pub legs: [LegChain; 2],                // hip, knee, ankle, ball (optional)
    pub settings: FootIkSettings,           // probes, raise and drop, follow, tilt, sole, support ease
    pub weight: f32,                        // 0 in the air: no ground following
    pub support: Option<FootSupport>,       // set by the game while the character is on one
    // offsets, lifts and the support's weight, carried between ticks
}

/// Lifts a planted foot until its ball and its ankle are this high over the ground found.
pub struct SoleClamp { pub ball: f32, pub ankle: f32, pub max_lift: f32, pub lift_speed: f32 }

/// A narrow support in world space: the feet stay within `half_width` of the line.
pub struct FootSupport { pub point: WorldPos, pub along: Vec3, pub half_width: f32 }

impl FootIk {
    pub fn with_balls(self, skeleton: &Skeleton, balls: [&str; 2]) -> Result<Self, AnimError>;
    pub fn probes(&self, pose: &Pose, skeleton: &Skeleton, placement: Placement) -> [FootProbe; 2];
    pub fn solve(&mut self, pose: &mut Pose, skeleton: &Skeleton, placement: Placement,
                 ground: &[Option<GroundHit>; 2], dt_s: f32) -> Result<FootIkReport, AnimError>;
}
```

## Data formats and schemas

- **Skeleton (`.mskel`, RON)**: names, parents, bind transforms, sockets, humanoid chain map.
- **Clip (`.mclip`)**: `{magic "MCLP", version u16, skeleton_hash u64, duration_s f32, rate f32,
  flags u16, root_track_bytes u32, acl_bytes u32}` then the ACL payload and the stripped root
  track. Version is the word character-rendering's cook checks. Reject clips longer than 60 s.
- **Graph (`.magraph`, RON)**: parameters (a float may carry `ease_s`), machines, nodes,
  transitions, bone masks. Cook validates that every transition target exists and that the
  default state is reachable.
- **Motion database (`.mmatch`)**: feature rows (quantised i16), clip index, optional learned
  projection matrix (`f16`). Built offline from a clip list and a skeleton.
- **Viseme map (RON)**: 15 viseme ids → weights on the 52 face channels. Audio timings stay in
  the audio asset; this file is only the mapping.
- **Notifies** live in the clip source (time, kind, payload) and survive compression.
- **`AnimNetState` on the wire**: the component as above, quantised already (no further
  quantisation). About 20 bytes before replication's delta encoding.
- **Crowd clip key**: `PhaseOnly::clip_key` is FNV-1a 64 (offset `0xcbf29ce484222325`, prime
  `0x100000001b3`) over the clip's name in UTF-8, one `0x00` byte, then the `.mclip` header's
  `skeleton_hash` as 8 little-endian bytes (`crowd_clip_key`). A render cook computes it without
  linking animation and maps it to its animation-texture row.
- **CVars owned**: `anim.lod_distances_m` ([8, 25, 80]), `anim.crowd_demote_margin_m` (16 m),
  `anim.crowd_promotions_per_tick` (8), `anim.motion_queries_per_tick` (8),
  `anim.ik_budget_per_tick` (32 solvers), `anim.deterministic` (true on server and in replays),
  `anim.root_motion` (true), `anim.physical_blend_default` (0), `anim.face_channels` (52).


## Integration points

| Module | Animation consumes | Animation provides |
|---|---|---|
| [physics](physics.md) | `SceneQuery::batch_raycast` (foot IK, gathered before the job), `Ragdoll`, `spawn_ragdoll`, `set_ragdoll_drive_targets` | Animated pose as motor targets; no collider writes |
| [ecs](../core/ecs.md) | `Component`, schedules, `Events` | `AnimGraphInstance`, `AnimNetState`, `Pose` storage, `AnimNotify` events, `LipsyncLine` and `VisemeFrame` components |
| [asset-pipeline](../assets/asset-pipeline.md) | `Processor`, `CookTarget` | Clip, graph and motion-database processors |
| [geometry](../rendering/geometry.md) | — | `SkinningPalette` (`[Mat3x4]` current and previous) written in extract |
| [character-rendering](../rendering/character-rendering.md) | — | Facial weights, crowd `phase` (`PhaseOnly::clip_key` and `drawn_phase` and `drawn_fade`, read in extract by the client's glue, no crate edge), cooked `.mclip` layout the groom cook parses |
| [behavior](../game-ai/behavior.md) | Stance and aim parameters written by behaviour | `AnimNotify::ActionFinished`, graph parameter block |
| [gameplay-framework](../gameplay/gameplay-framework.md) | Montage requests, movement speed, warp targets | `RootMotionDelta`, notifies, deterministic `evaluate` for prediction |
| [replication](../networking/replication.md) | — (no crate edge; gameplay registers `AnimNetState` for replication) | `AnimNetState` as the replicated animation component |
| [prediction-lag-compensation](../networking/prediction-lag-compensation.md) | — (no crate edge; gameplay registers `AnimGraphInstance` as a predicted component) | `AnimGraphInstance::restore`, deterministic `evaluate` |
| [audio-engine](../audio/audio-engine.md) | The 15 viseme ids of its timing record, as data, cooked into `VisemeClip`; no crate dependency | — |
| [narrative-cinematics](../gameplay/narrative-cinematics.md) | Sequencer track calls `evaluate` at a forced time; a `LipsyncLine` (the line's `VisemeClip` and start time) per voiced line | Pose and facial weights for cinematic characters; `VisemeClip`, `LipsyncLine`, `VisemeFrame` and the one lipsync driver |
| [vfx](../rendering/vfx.md) | — | No crate edge: socket followers' `WorldTransform`; notifies reach VFX as `SpawnVfx` through gameplay's client-side bridge |
| graph-tools (studio) | — (L6 depends on us) | `AnimGraph` data its `GraphModel` adapter wraps |
| [engine-mcp](../ai-tooling/engine-mcp.md) | `AgentSurface` | `anim.*` commands |

**Interface requests**

- **geometry**: bind skinning to `SkinningPalette` (this crate owns the name). Layout is contiguous `[Mat3x4]`, camera-relative, current and previous tick.
- **behavior**: subscribe to `Events<AnimNotify>` and treat `ActionFinished { tag }` as the leaf-resume signal. No polling of `AnimGraphInstance`.
- **physics**: none open. `batch_raycast` takes caller buffers, and `set_ragdoll_drive_targets` takes one local-space rotation per ragdoll bone in skeleton order.
- **audio**: keep the viseme timing record stable (`t_ms: u32`, `viseme_id: u8`, 15 ids). Animation does not link `euc_audio`.
- **narrative-cinematics**: start lipsync by inserting `LipsyncLine` (the line's `VisemeClip` and start time) on the speaker. This crate owns `VisemeFrame`, the sampling and the one facial driver; narrative defines no viseme type.
- **character-rendering**: parse `.mclip` version 1 as documented above; do not call `AnimClip::sample` in-process from that crate.

## Performance budgets

Console baseline and the dedicated-server VM (README §2.1). Animation's share of the ≤ 5 ms
client simulation budget is the "client critical path" row. Motion matching is a city feature
(P5+), not a competitive one.

| Metric | Target | Hard limit | How measured |
|---|---|---|---|
| `evaluate` one 128-bone graph, no IK | ≤ 8 µs | 15 µs | `bench_eval_one` |
| Client critical path, 64 Full-LOD characters, IK on | ≤ 0.80 ms | 1.20 ms | `bench_city_anim` |
| Motion query | ≤ 30 µs | 50 µs | `bench_motion_query` |
| Motion queries per tick | ≤ 8 | 8 | cvar hard cap |
| PhaseOnly advance, P7 (v3) 2,000 pedestrians | ≤ 0.05 ms | 0.10 ms | `bench_phase_only_2k` |
| PhaseOnly advance, P5 (v2) 1,000 pedestrians | ≤ 0.03 ms | 0.06 ms | `bench_phase_only` |
| Palette extract, 64 skeletons | ≤ 0.10 ms | 0.20 ms | Tracy `euc.animation.palette` |
| `AnimNetState` size before delta compression | ≤ 24 B | 32 B | sizeof + schema test |
| Server, 150 players, 60 Hz, graphs only (P6) | ≤ 1.2 ms | 1.8 ms | `bench_server_players` |
| Server, 150 participants, 128 Hz, IK off, P7 (v3) densest pockets | ≤ 0.8 ms | 1.2 ms | same, IK disabled |
| Clip cook, 1 minute of motion | ≤ 2 s | 5 s | cook bench |
| Allocations inside `evaluate` | 0 | 0 | allocation harness |

## Open-source starting points

Verify current versions at implementation time.

| Library | Version line | Tier | What we use it for | Limits at our scale | How we improve or replace it, and why |
|---|---|---|---|---|---|
| ozz-animation | latest stable | 1 | Reference for skeleton sampling, local-space blending and two-bone IK. v1 may wrap the C++ runtime behind `euc_animation` for P2 only | C++ runtime, job system is its own, no motion matching, no `AnimNetState`, FFI across the tick is a hazard | Wrap only the sampler if the in-house sampler misses P2. Delete the wrapper once `bench_eval_one` hits the hard limit without it. MIT |
| Animation Compression Library (acl) | latest stable | 1 | Clip compression (`.mclip` payload) | C++ cook tool; decompression must be bit-stable across platforms | Ship the cook as a tool. Reimplement the decompressor in Rust by P5 if cross-platform hashes diverge. MIT |
| Learned Motion Matching (Holden et al. 2020) | paper | 2 | v3 database projection | Reference code is not a crate and is not licensed for shipping | In-house projection trained offline; runtime is a matrix multiply |
| `bevy_animation` | latest stable | 0, read only | API ideas for clips and players | Tied to another ECS; no graphs, no net state | Do not depend on it |

Nothing permissive covers deterministic graphs, budgeted crowd LOD and lag-compensated state
together. The runtime after P2 is in-house. ACL's licence is MIT; keep the C++ decompressor out
of the shipping tick if the Rust port matches hashes.

## Everything needed to be fully operational

- **Content**: a humanoid skeleton, a locomotion set (idle, walk, run, turn, start, stop) long enough to build a motion database (≥ 10 minutes for P5), a reload montage, a face with 52 channels, a 15-viseme map.
- **Prediction fixture**: a 4-second input recording where reconcile restores phase with no visible pop (used by netcode tests).
- **Preview**: graph-tools character preview (already specified there) driven by `anim.step` and `anim.pose`.
- **Debug draw**: skeleton lines and foot IK targets via [diagnostics](../core/diagnostics.md) `DebugDraw`.
- rustdoc plus crate `AGENT.md` with the evaluate-is-pure rule and the palette layout.

### Definition of done

- [ ] P2: clip sample, graph, root motion, foot IK and `SkinningPalette` drive the player character on the P2 climb.
- [ ] P3: `AnimNetState` replicates; owning client reconciles; 16 players stay inside the client budget.
- [ ] P5 (v2): motion matching, full-body IK, crowd PhaseOnly for 1,000 pedestrians, action-finished notifies.
- [ ] P6: server graph time for 150 players at 60 Hz within the hard limit; IK off in that mode.
- [ ] P7 (v3): learned projection available for databases over 30 minutes; 2,000 PhaseOnly pedestrians; 128 Hz server row met.
- [ ] `evaluate` allocates nothing; `#![forbid(unsafe_code)]`.
- [ ] Cross-platform clip hashes match for the reference set.

## Testing and acceptance criteria

| Kind | What | Pass threshold |
|---|---|---|
| Unit | Sample at t and at t+duration wraps; root delta over a closed loop is the authored displacement ± 1 mm | All clips in the fixture set |
| Unit | `ActionFinished` fires once when phase crosses the marker, including a rate change mid-state | Zero double fires in 1k random crossings |
| Property | Blend weights that sum to 1 reconstruct a convex combination of two poses (position error ≤ 1e-4 m) | 1k cases |
| Determinism | 10k ticks of one graph, two worker counts, `anim.deterministic` on | Identical `AnimNetState` and palette hashes |
| Integration | Reconcile: diverge inputs for 20 ticks, restore, re-simulate | Pose matches the server pose within 1 mm |
| Golden | Palette hash for the locomotion fixture at tick 600 | Matches approved hash |
| Perf | Budget table | Hard limits block merge |
| Fuzz | `.mclip` parser | 1 CPU-hour nightly, zero panics |
| Soak | 30 min city with P5 counts | No pose-pool growth after warm-up |

## Implementing with AI

### Task slicing (in order)

1. **Skeleton, Pose, sampler stub** (uncompressed). Gate: sample unit test.
2. **`SkinningPalette` writer**. Gate: known bind pose produces identity-relative matrices.
3. **ACL cook + compressed sample**. Gate: error vs uncompressed ≤ 0.5 mm per joint on the fixture.
4. **Graph runtime** (states, blends, parameters). Gate: determinism test.
5. **Notifies and root motion**. Gate: footstep and `ActionFinished` tests.
6. **`AnimNetState` and restore**. Gate: reconcile integration test.
7. **IK solvers**, raycasts gathered outside the job. Gate: two-bone reaches the goal within 1 mm.
8. **LOD and PhaseOnly**. Gate: PhaseOnly bench.
9. **Motion database**. Gate: query budget, hysteresis test (no switch when the cost gain is under 10%).
10. **Physical blend** against physics ragdolls. Gate: blend 0 and 1 match the pure pose and the simulated pose.
11. **Facial and viseme map**. Gate: 15 visemes produce finite weights in 0..=1.
12. **Agent surface**.

### Invariants

1. `evaluate` is a pure function of graph, parameters, phase and `dt` plus notifies out.
2. No allocation and no physics calls inside `evaluate` or `IkSolver::solve`.
3. `SkinningPalette` is the only skinning output. Do not invent a second matrix buffer.
4. Do not replicate poses. `AnimNetState` is the wire format.
5. `#![forbid(unsafe_code)]`.
6. Clip times are seconds. Do not store frame indices on the wire.
7. Crowd PhaseOnly must not construct an `AnimGraphInstance`.

### Known traps

- Sampling in frame time instead of tick time, so prediction and render disagree.
- Hash-map iteration over bones (order must be skeleton index order).
- Running motion matching for every pedestrian. The cap is 8 queries per tick.
- Calling `batch_raycast` inside the IK job.

### Human review required

`AnimNetState` layout, palette layout, any change to evaluate purity, and ACL decompressor replacements.

## Agent surface

Registered under `anim.` with [engine-mcp](../ai-tooling/engine-mcp.md). Mutations need `world.write`.

| Command | Input | Output | Side effects |
|---|---|---|---|
| `anim.list_graphs` | `{world}` | `[{entity, graph, state, phase}]` | None |
| `anim.set_param` | `{world, entity, name, value}` | `{ok}` | Writes the parameter block |
| `anim.play_montage` | `{world, entity, clip, slot}` | `{ok}` | Queues a montage for the next tick |
| `anim.pose` | `{world, entity}` | `{bones: [{name, t, r}]}` | None |
| `anim.palette_hash` | `{world, entity}` | `{hash}` | None |
| `anim.step` | `{world, entity, dt_s}` | `{state, phase, notifies}` | Evaluates one instance in a paused world |
| `anim.query_motion` | `{database, query}` | `{clip, time_s, cost}` | None |
| `anim.validate_clip` | `{asset}` | `{duration_s, max_joint_error_mm}` | None |

## Evolution path

| Version | Phase | Contents | Trigger to move on |
|---|---|---|---|
| v1 | P2–P4 | Clips, graphs, root motion, IK feet, palette (P2); `AnimNetState` and aim offsets (P3); mount, dismount and rider lean (P4). ozz wrapper allowed only if the sampler misses the P2 date and is deleted before P5 | Motion set too large to blend by hand, or crowd CPU over budget |
| v2 | P5–P6 | Motion matching, crowd PhaseOnly, physical blend, 150-player server graphs at 60 Hz | Database over 30 minutes misses the 50 µs query hard limit |
| v3 | P7 | Learned projection, 2,000 PhaseOnly pedestrians, 128 Hz server row with IK off | — |

## Risks and open questions

- **ACL FFI on the tick.** A C++ decompressor in the hot path fights the unsafe policy and determinism. Mitigation: Rust decompressor before P5; cook may stay C++.
- **Motion matching vs prediction.** A search that depends on thread scheduling will not reconcile. Mitigation: queries run on the owning client and server with the same feature row and a fixed candidate cap; remote clients do not search.
- **52 face channels** may be tight for hero cinematics and wasteful for crowds. Crowds use the face preset index on the render side and ignore channels. Open question: drop to 16 channels for non-hero skeletons at cook.
- **Interface request** already listed: palette name, notify event, viseme record, `.mclip` version.
- **Proposed:** no new module. Retarget stays here.
- **Open question:** should PhaseOnly clips be chosen by population (activity) or by a tiny graph? Current lean: population's archetype names the clip; animation only advances phase.

## Design decisions

| ID | Decision | Rationale | Alternatives rejected |
|---|---|---|---|
| ANIM-D1 | Pose on the tick, palette in extract | Prediction and render stay decoupled (D10) | Animate in frame time |
| ANIM-D2 | `SkinningPalette` of `[Mat3x4]`, current and previous | Names the buffer geometry asked for; previous frame feeds motion vectors | Dual quaternions on the CPU (geometry already offers that on the GPU) |
| ANIM-D3 | Replicate `AnimNetState`, never poses | Bandwidth stays flat as bone counts grow | Quantised full poses |
| ANIM-D4 | At most 8 motion queries per tick | Keeps matching inside the client budget | Match every Full-LOD character |
| ANIM-D5 | PhaseOnly crowds have no graph instance | 1,000 (P5) and 2,000 (P7) pedestrians cannot each own a machine | Simplified graphs for everyone |
| ANIM-D6 | IK raycasts gathered before the job | Solvers stay pure and parallel | Raycast inside `solve` |
| ANIM-D7 | In-house runtime after P2; ACL for compression | No crate covers graphs, matching and net state together | Depend on ozz permanently |
| ANIM-D8 | `#![forbid(unsafe_code)]` | Not on the README unsafe list | SIMD `unsafe` in the sampler before a measured miss |
| ANIM-D9 | A float parameter eases over its own `ease_s`, and the whole graph reads the eased value | It also smooths a speed that jumps inside one state, not only a state fading out. It is one number per parameter in the instance, with no second parameter source through `advance` and `eval`, and it is the time constant games already wrote by hand. Conditions read it too, so a graph has one meaning per name | A fading-out state keeps the blend weights it had, which fixes only the crossfade and still advances the frozen state's phases at rates its weights no longer match; a smoothing time on each blend space, which every space reading the same speed would repeat |
| ANIM-D10 | The sole clamp and the narrow support are part of `FootIk::solve`, off by default, with the support in world space | They need the foot's target before the two-bone solve and the probes before the raycasts, so a pass after `anim.evaluate` solved each leg twice and could not move a probe; a world-space line is what a game knows about a beam or a ledge | A game's own pass after the schedule; a support in model space, which goes stale as the capsule turns between setting it and the solve |
