# Gameplay framework (`euc_gameplay`)

| | |
|---|---|
| Created | 2026-10-14 |
| Author | Claude Opus 5.5 (high) |
| Last updated | 2026-10-17 |
| Updated by | Claude Code |
| Review date | — |
| Reviewed by | — |
| Status | Draft |

| Field | Value |
|---|---|
| Group | gameplay |
| Layer | L4 Gameplay |
| Crate(s) | `euc_gameplay` (sub-crates: `euc_gameplay_grid` for grid movement in tile games, `euc_gameplay_topdown` for free top-down movement in metres over the tilemap's collision grid and navigation's grid paths, `euc_gameplay_stamina` for the stamina meter both use (L3, serde only; GAME-51), `euc_gameplay_abilities`, `euc_gameplay_weapons`, `euc_gameplay_save`, `euc_gameplay_camera` for camera rigs and the free camera (L4; photo mode, which needs pawns, is in euc_gameplay; euc_gameplay depends on it as a peer and re-exports its rig types; it never depends on euc_gameplay), `euc_gameplay_net` for the networked declarations: wire mirrors of pawn, aim and weapon state, prediction keys, and one registration for the server and the client's prediction (L4; it depends on euc_gameplay and euc_gameplay_weapons as peers, never the reverse, and never on euc_gameplay_camera), `euc_gameplay_replay` for the replay viewer (L4, client side; it depends on euc_gameplay and replication, never on euc_gameplay_net, and no gameplay crate depends on it)) |
| Depends on | core/* ([ecs](../core/ecs.md), [reflection](../core/reflection.md), [math](../core/math.md), [runtime-kernel](../core/runtime-kernel.md), [memory](../core/memory.md), [platform](../core/platform.md) (`PlatformFs::write_atomic` for saves), [diagnostics](../core/diagnostics.md)), [asset-database](../assets/asset-database.md), [input](input.md), [physics](../simulation/physics.md), [tilemap](../world/tilemap.md) (`euc_gameplay_topdown`'s collision grid), [animation](../simulation/animation.md), [vehicles](../simulation/vehicles.md), [destruction](../simulation/destruction.md), [navigation](../game-ai/navigation.md), [behavior](../game-ai/behavior.md), [population](../game-ai/population.md), [world-partition](../world/world-partition.md), [time-weather](../world/time-weather.md) (`WindField` sampling), [environment](../rendering/environment.md) (`WaterQuery` from `euc_env_water` only), [replication](../networking/replication.md), [prediction-lag-compensation](../networking/prediction-lag-compensation.md); [audio-engine](../audio/audio-engine.md) through the server-safe `euc_audio_types` only (`SoundEventId`, `GameplayLoudness`); [vfx](../rendering/vfx.md) `SpawnVfx` events behind the `client` feature only |
| Used by | [scripting](scripting.md), [ui-runtime](ui-runtime.md) (via ECS data), [narrative-cinematics](narrative-cinematics.md), [anti-cheat](../networking/anti-cheat.md), [online-services](../networking/online-services.md) (data contracts), editor-shell (studio), [verification](../ai-tooling/verification.md) |
| Phase first needed | P1 (stub), v1 by P2, v2 by P5, v3 by P7 |
| Status | Design |

## Implementation status

**Done.** `PlayerController`, `Pawn`, `possess` and `unpossess`, and a `GameMode` trait with a `FreeRoam` default. Each tick a controller holds one plain `MoveIntent`. `intent_from_actions` builds it from `euc_input` actions; bots, replays and tests write it directly. `CharacterMovement` is a kinematic capsule controller over physics scene queries. Its modes are walk, sprint, crouch, slide, jump and fall (with coyote time and a jump buffer), vault and mantle, climb and ladder. Climbing drains stamina. With no stamina left the pawn hangs and does not fall, and it climbs again after a rest. It climbs over the top edge of a wall. Ladders snap the pawn on, go up and down, and let it off at the top and the bottom. A game can make ladders drain stamina too (`ladder_drain_moving`, `ladder_drain_idle`); the pawn then hangs on the ladder when it runs out. `MovementMode::External` hands a pawn to another system, such as a game's own fall model or a lift it rides: movement leaves it where that system puts it until the system sets the next mode. A grounded pawn rides the kinematic body under it: each tick it moves and turns with how that body moved in the last physics step, swept so a wall holds it while the body slides on. Its walking velocity is relative to that body; a jump or a walk off the edge keeps the body's velocity, and landing on a moving body takes it away again. Saves leave the ground body out. Releasing the stick stops the pawn within `stop_time`, and a stick against the motion brakes at twice the acceleration rate. Every feel number is a field of `MovementParams`, loaded from a `.move.ron` file through `euc_reflect`, tunable by `gameplay.move.<field>` cvars, with step height also a setting. The values in `templates/default.move.ron` are template defaults (climb at 1.5 m/s). `RootMotion` adds a per-tick displacement; `gameplay.root_motion` feeds it the animation runtime's `RootMotionDelta` before movement (its translation, and its yaw, which turns the pawn after the move outside a mantle), and `gameplay.anim_params` writes the animation graph's parameters and the foot IK weight from `CharacterMovement` after `physics.sync_out` and before `anim.evaluate`, so a tick's graph reads that tick's movement in every world (ANIM-21). The third-person camera (3.2 m back, 0.55 m off the shoulder, no rotational lag by default) and the optional first-person mode live in `euc_gameplay_camera` (GAME-12), which `euc_gameplay` re-exports as its `camera` module and runs on each controller's pawn in `gameplay.camera`. The older root paths (`euc_gameplay::CameraRig` and the other five camera types) are deprecated aliases that warn (GAME-22). A game that renders faster than it ticks puts `CameraPresentation::Frame` in the world and calls `present_cameras` each frame from its own `LateLatch` callback (order above 0, so after `input.late_latch` and before `Extract`) with `LookLatch::latched` and the frame's `dt`: the rigs then run their lag and collision pull-in at the frame's `dt`, and the local player's rig looks along input's latched view, while simulation keeps the tick's view. A rig update with no time passed holds its lag; `CameraRig::started = false` is the cut (GAME-24). A game can shift the camera's pivot with `CameraRig::pivot_offset`, for a lead or a sway. The camera's sweep hits only the layers in `CameraParams::collision_layers`, so a game can let it pass through an open lattice or a fence whose collider is its solid outline. Checkpoint trigger volumes set a pawn's `RespawnPoint`. Pawns respawn on `RespawnRequest` or below the kill height. `SaveGame` files are versioned, migrated, checksummed with blake3 and written to a temporary file that is then renamed. Damaged, truncated and newer files are refused with an error. `Saves` runs requests, autosave and checkpoint saves at the end of the tick. `harness` is a public scripted-input harness with a greybox builder. Movement runs on the job system, and replays match across 0, 1, 2 and 4 workers.

**Done (missions in the game, GAME-11, done).** Missions run in `euc_narrative::mission`, since narrative depends on this crate and not the other way round. `start_mission` puts a `MissionDirector` (the graph and its `FailRule`s) and a started `MissionJournal` in the world, and makes `MissionMode` the game mode. The `narrative.mission` system applies the last tick's `QuestEvent`s, fails the mission when a rule matches a `Killed` event (`PlayerKilled` for any possessed player pawn, `Lost(entity)` for an escort), sends the journal's effects as events, asks `Saves` for a checkpoint save at a quest checkpoint, and sends `MissionEnded` (with whether it can retry), ending the match. `retry_mission` follows the mission's `FailurePolicy`. `Checkpoint` loads the checkpoint save when it holds the mission under way: the world and the journal come back together as they were after the checkpoint's tick, and only the mission's layer load is sent. Without a checkpoint save the journal rewinds with `restore` over a world that keeps what the mission did to it. `Restart` starts the journal again over the same world. In both of those cases only effects that are safe to apply twice go out (`QuestEffect::is_idempotent`: tags, layers and checkpoint markers), never an item, sequence, override or failure a second time. `JournalSaves` filters the effects of a load that falls back to a checkpoint or the start the same way. `Abandon` refuses. Players are revived to the health they had at that checkpoint (or the start) and get a `RespawnRequest`. Tests: `euc_narrative/tests/mission.rs` (`fail_then_retry_restores_checkpoint`, the escort rule and each policy, no effect applied twice on a retry with and without a checkpoint save, and the bot playing the sample heist to the end through the world). Not done: down-but-not-out rules, co-op retries (each player votes), a retry delay or UI, and timers on objectives.

**Done (a driver's input, INPUT-10, done).** With the feature `vehicles` (off by default), `VehicleIntent` and `VehicleBindings` make a vehicle's `VehicleInput` of a player's `InputFrame`. `read_for` also lets the brake of a standing automatic back it (`VehicleIntent::backs`). `euc_gameplay_net` calls it on the server and in the client's prediction. Ruling: `reviews/input10-ruling.md`.

**Done (vehicle seats, GAME-15, done).** `seats_of` makes a `Mountable` of a `VehicleDesc`'s seats, and `riding` does the rest: seats on the mount's own frame (`MountSeat::on_entity`), the free seat with the nearest door or the wheel first, `change_seat`, `Mountable::max_speed_mps`, `bail_out`, and exits level or on top of a vehicle that lies on its side. With the feature `vehicles`, `gameplay.vehicle_seats` throws riders off at `RiderEjected` and `Destroyed`, lets a two-wheeler that lost its driver at speed fall and leaves a parked vehicle braked; `drive_seated` writes the drivers' `VehicleInput`, and `control_mode` says which controls a pawn has. The follow camera frames the seat by its `camera_offset`. Ruling: `reviews/game15-ruling.md`.

**Done (seats over the network, GAME-73, review).** The server runs the same seats on its networked vehicles, from each player's own `use`; the client predicts neither getting in nor out. `NetSeat` on every networked pawn names the vehicle and the seat (snapshot stream, everybody). A seated pawn's `NetPawn` stands still, both sides have it on its seat, also in a tick that is simulated again, and `NetRelevancyParent` keeps it with its vehicle. Whoever takes the wheel is given the vehicle and loses it as they leave it; a vehicle the game gave away keeps its owner and its wheel. Interest, views and `ServerMotion` go by the seat. On a client the rider has no body, has a `Riding` that nothing there steps, and is drawn on the vehicle as that is drawn (`euc_physics::DrawnOn`), 0.2 s on its way. A seated pawn's weapon had no trigger until GAME-78. Tests: `euc_gameplay_net/tests/vehicle_rides.rs`, `vehicle_ride_feel.rs`, `vehicle_alloc.rs`. Not built: montages in and out online, players on skeleton mounts (GAME-72). Ruling: `reviews/game73-ruling.md`.

**Done (replay viewer, GAME-77, review).** `euc_gameplay_replay::ReplayViewer` watches a file that replication's `ReplayPlayer` plays, in a world with gameplay's client side and no netcode. A pause, a step and a seek are all in the ticks it lets a frame run (`ticks`): none stops the whole world and not only what the file holds, and a seek runs two (`LANDING_TICKS`), the file held after the first, since a rider's body and seat come a tick after its vehicle's. It follows an id of the file (`NetEntity`), so a seek, which makes every entity anew, keeps whom it follows; a rider is seen with the seat's camera; while the id is not there the view holds. `fly` starts GAME-75's camera from the view drawn now, stopped only by what is static (`QueryFilter::static_only`). `ReplayReader::last_tick` ends the time line. Also from it: a networked entity that nothing predicts and that is drawn between ticks is drawn at once where a `NetTeleport` put it; a replayed RPC is in its inbox for the tick that delivers it only. Tests: `euc_gameplay_replay/tests/viewer.rs` (the gate is that a seek shows what playing to there showed) and `tests/alloc.rs`. Guide: `docs/guide/replays.md`. Not built: kill-cams during a match, a view through a player's eyes (their look is not recorded). Ruling: `reviews/game77-ruling.md`.

**Done (recording without a server, GAME-79, review).** A game with no network writes the file that `ReplayViewer` plays, in its own world. `euc_replication::RecorderPlugin` gathers at the end of every `Tick`; `SessionRecordPlugin` (`euc_gameplay_net`) adds one system, `gameplay_net.session_record`, after the tick's damage, respawns and `race.follow`, that copies the pawns and vehicles named by `record_pawn` and `record_vehicle` into a server's mirrors, and only while a file is written. It writes nothing the game reads, so the game is bit for bit the same with and without it (`a_game_plays_the_same_while_it_is_recorded`, against a server's side, which differs). Left out: what only prediction needs (`NetPawnMotion`, the wheels, the rules), weapons and shots. A jump is found and stamped in `NetTeleport`: a snap, a move in a tick over 2 m further than twice the speed, or getting out of a vehicle. A file's first tick has everybody in their seats; a pawn in a vehicle made during the tick, or despawned during it, is on foot in that tick. `bench_session_record` (16 driven cars, 40 pawns, 40 registered types, a cloud container): 0.145 ms a tick (target 0.15, limit 0.4), 0.04 of it the mirrors; a keyframe's tick 0.22 ms; 3 MB a minute. Tests: `euc_gameplay_net/tests/session_record.rs` and `session_record_alloc.rs`, `euc_gameplay_replay/tests/session.rs`. Rulings: `reviews/next2-ruling.md`, `reviews/game79-review.md`.

**Done (shots at vehicles, GAME-80, review).** Networked vehicles are recorded for rewound shots, and a rider's hit zones are recorded and drawn on the vehicle of the same tick, so a shot at a passing car or at its driver hits what the shooter saw.

**Done (weapons from a vehicle's seat, GAME-78, review).** A seat says whether it may shoot and how far round (`MountSeat::shoot`, `SeatFit::driver_shoots`, `passengers_shoot`; `Never` for a vehicle unless the game says so), and `may_shoot` closes the trigger. A shot goes through the shooter's own vehicle and whoever sits in it (`ShotPasses`). Online a passenger shoots from the seat on the vehicle as drawn, and the server judges that on the vehicle at the shot's view time; a driver shoots from the predicted one. Tests: `euc_gameplay_weapons/tests/seats.rs`, `euc_gameplay_net/tests/seat_shots.rs`. A weapon's `inherits` adds the seat's velocity to its projectiles (GAME-81, review). Not built: turrets. Ruling: `reviews/game78-ruling.md`.

**Done (free camera and photo mode, GAME-75, review).** `euc_gameplay_camera::FreeCamera` flies by `FreeCameraInput` in real seconds: a ball that is swept and slides, inside a `FreeCameraRange` (sphere or box), with limits on pitch, lean and field of view; with its ball partly in something it may only move along it or out. `euc_gameplay::photo` is photo mode: `add_photo_camera` makes its entity (a `ViewCandidate` of kind `Photo`, off) as the world is set up, so a photo adds no entity; `open_photo_mode` starts it at the `ActiveView` and refuses by name (a networked world, no arbiter, outside the range, inside a solid, outranked and so on); `update_photo_mode` flies it once a frame with no tick; `close_photo_mode` gives the view back. The `PhotoMode` resource is there while it is open, for a HUD to hide by. The pause is `TimeFlow::pause` (KERN-52). The photo camera is never animation's viewer. Tests: `euc_gameplay_camera/tests/free.rs`, `euc_gameplay/tests/photo.rs`, and one from the wheel in `tests/vehicle_seats.rs`. Not built: a picture file from a running game, filters, depth of field, poses. Ruling: `reviews/game75-ruling.md`.

**Done (race starts, GAME-74, review).** `euc_narrative::race` (feature `race`, off by default) is the race's game-mode side over NARR-08's run: `start_race` puts pawns, vehicles and ridden mounts on the grid, all or none; `race.hold` and `race.hold_vehicles` keep them still until "go"; `race.follow` writes each `Racer` and puts out by `RaceRules` (a false start, a wreck, off for too long, gone); `reset_racer` puts one back at the last gate it took; `resume_race` goes on after a load. Here it uses `place_pawn` (what `gameplay.respawn` does), `standing_place`, `may_sit` and `seat_at_once`; in `euc_vehicles`, `place_vehicles`. Ruling: `reviews/game74-ruling.md`. Races, weapons and vehicles have one order in every kind of world, networked or not (GAME-84, review; `euc_gameplay::order`): before it a world with vehicles and `WeaponsPlugin`, or a race and either `WeaponsPlugin` or `GameplayNetPlugin`, panicked at its first tick.

**Done (what vehicles sound like, AUD-07, done).** With the same feature, `VehicleSounds` turns the `VehicleTelemetry` of the nearest vehicles (`gameplay.vehicle_sounds_max`, 24) into sound events by id through `euc_audio_types::SoundSink`: engine, rolling, skidding, horn and gear changes, as the model's `VehicleSoundSet` (RON) names them, with the ground as the switch `surface`. It links no mixer, runs on a client's frame and writes only `AudioEmitter`. Ruling: `reviews/aud07-ruling.md`.

**Done (grid movement).** `euc_gameplay_grid` (L4, its own crate since GAME-01 so the core framework has no genre code) moves a pawn on a grid for top-down tile games: `GridMover` steps a cell at a time in four directions (`Dir4`) on the fixed tick, turns in place when a new direction is tapped, bumps into what blocks it, jumps ledges, and keeps walking without a pause while a direction is held; the game says what each cell allows through a callback (`Enter`). It reports `GridEvent`s and gives pixel offsets, jump heights and step counts for drawing. `Wander` picks seeded directions for a pawn that strolls near a home cell on chosen axes. A 2D game's player and townsfolk moved with it.

**Done (agent surface, GAME-03).** `scenario` reads `.scenario.ron` assets: a lane of the standard traversal course, idle ticks to settle, intents held for a number of ticks or until the pawn reaches an x or a mode, and expectations (`ReachesMode`, `NeverMode`, `EndsInMode`, `EndsGrounded`, `EndsPastX`, `ReachesHeight`, `StaysBelow`, `EndsNear`). `run_scenario` runs one headless on the fixed tick with jobs inline and reports each expectation with what happened, the modes visited, the end state and the trace's hash, which is the same on every run and, with strict maths, on every platform (GAME-48). `validate_gameplay_assets` parses and checks `.move.ron` and `.scenario.ron` files. Engine-mcp serves them as `gameplay_validate_assets` (`asset.read`) and `gameplay_run_scenario` (`session.manage`; the scenario runs in a world of its own, and its `seed` is only recorded because nothing in a movement scenario is random yet).

**Done (tags and attributes, GAME-02).** `TagRegistry` interns hierarchical tags (`State.Stunned`, `Damage.Fire`) to `TagId(u16)`: a `tags.ron` table (`TagTable`) numbers its tags and their parents in name order, a tag registered later is appended so no id changes, and a redirect keeps an old name pointing at a renamed tag. `TagSet` (a component) holds 256 tags inline as bits and the rest in a sorted list, with the added tags and, beside them, all their parents, so `has`, `has_all` and `has_any` match a tag's children in a bit test (`has_exact` asks for the tag itself). `AttributeSet` (a component) is laid out by an `AttributeSetDef` (`.attributes.ron`: names, defaults, optional clamps) and holds each attribute's `base` and `current`. `AttributeModifier`s (`Add`, `Multiply`, `Override`, with a priority and a source) aggregate additive, then multiplicative, then override (highest priority, then source, wins), each group combined in sorted order, so the current value has the same bits in any modifier order; `remove_source` takes off everything one source added. Both derive `Reflect`. Effects, abilities, attribute replication and clamps that read another attribute are not built.

**Done (controller actions, GAME-04).** `MoveIntent` carries `PawnActions` (fire, aim, reload, use, melee) beside movement, so one `ControllerInput` holds everything a controller asks of its pawn, and `gameplay.controllers` copies it to the pawn's `PawnInput` whoever wrote it. `intent_from_actions` and `intent_from_frame` read the actions through `IntentBindings`. A bot or NPC brain writes a `PawnCommand` (a world move direction, a point to look at, stance and actions) and `PawnCommand::to_intent` turns it into the same intent a player's input makes; `look_angles` is the shared view convention. `PawnActions::pressed_since` gives press edges against last tick. There is no bot-only path into movement or weapons. `BotsPlugin` (`src/bots.rs`, BEH-04) adds `gameplay.bot_controllers` before `gameplay.controllers`: it turns a brain's `BrainActions` on a `Bot` or `NpcBrain` pawn into that `PawnCommand` and its intent, reports `Reached` and `Blocked` back to the brain, and turns `Damaged` events on perceiving pawns into perception stimuli. Weapons write the held weapon's recoil offset to the pawn as `ViewKick`, and a bot's controller turns its view against the share its brain asks for (`BrainActions::recoil_comp`, BEH-07), as a player's hand does.

**Done (effects, GAME-05).** `GameplayEffect` assets (`.effect.ron`) are data: a duration (`Instant`, `Duration`, `Infinite`, `Periodic`), attribute modifiers by name, granted, required and blocking tags, and a stacking policy (`Aggregate` up to a count, `Refresh`, `Independent` up to a count). `EffectLibrary` (a resource) checks them against the `TagRegistry` resource. `apply_effect` changes bases once for an instant effect; a lasting one becomes an `ActiveEffect` in the target's `ActiveEffects`, its modifiers on the `AttributeSet` under the source `EFFECT_SOURCE_BIT | handle` and its tags on the `TagSet`. `remove_effect` takes it off, keeping tags another effect still grants. `CombatPlugin` installs `gameplay.effects`, which moves the `GameplayClock` on and, in entity order, fires periods (which change bases) and ends effects whose ticks run out. Durations are whole ticks, so an effect lasts the same ticks everywhere. `EffectEvent`s report applies, stacks, periods and ends. Attribute-based and curve magnitudes, and the sparse-set storage the spec names, are not built.

**Done (damage, GAME-06).** One pipeline for players, bots and the world: `send_damage` queues a `DamageRequest` (instigator, target, amount, damage-type tag, `HitZone`, impulse, `DamageSource`) and `gameplay.damage`, after `gameplay.effects`, applies the tick's requests sorted by `(target, instigator, shot)`. A `DamageTaker` component names the health and armour attributes, zone multipliers (head ×2 by default), resistances by damage-type tag (the closest listed ancestor wins) and an optional downed health. Amount → resistance → armour (`× 100 / (100 + armour)`) → zone → health base; then `Damaged`, and `Downed` or `Killed` when health reaches zero (downed first if allowed; a downed target dies when its downed health reaches zero, which may take several hits). The dead take no more until `revive`. Every application goes to the `DamageLog` ring. `HitZoneCollider` on a collider entity names its owner and zone, and `resolve_hit` turns a query hit into both. Distance falloff is the weapon's to apply before it sends the request; destructibles' `DamageEvent` waits for destruction.

**Done (effects through the damage pipeline, GAME-46, done).** An instant effect, or a period of a periodic one, whose `Add` modifier lowers the health attribute of a target with a `DamageTaker` sends a `DamageRequest` (`DamageSource::Effect`, the effect context's instigator, `HitZone::Body`, no impulse) for that amount instead of changing the base, so resistance, armour, `Damaged`, `Downed`, `Killed` and the `DamageLog` apply. The effect asset's optional `damage_type` names the tag resistances match; `EffectLibrary::add` refuses an unknown one, and without it the damage is untyped (`TagId::NONE`, which no resistance matches). A period's damage lands in the same tick's `gameplay.damage`; an instant effect applied outside the tick lands in the next. Heals, `Multiply` and `Override`, other attributes, lasting modifiers and targets without a `DamageTaker` change attributes as before. Tests: `tests/damage.rs` (`a_burning_effect_is_halved_by_fire_resistance_and_logged` and four more).

**Done (interaction and pickups, GAME-10).** A pawn with an `Interactor` focuses the enabled `Interactable` it looks at most directly within reach (eye height, reach and a focus cone; ties to the nearer, then the lower id). Pressing use in its `PawnInput`, or holding it for the interactable's `hold_secs`, sends a `UseRequest` (`request_use` sends one directly). `gameplay.interaction`, after damage, handles requests in `(target, user)` order: range and required tags are checked again, `Toggle` flips, `Pickup` moves items into the user's `Carried` (counts per item id with optional limits) and leaves what does not fit, an emptied pickup is despawned, and `Use` is the game's to answer; each sends `Interacted`. The prompt is a `LocKey`. Line-of-sight checks and inventory proper (GAME-17) are not built.

**Built (items, inventory and loot, GAME-17, review).** `ItemDef` (`.item.ron`: a string id of `[a-z0-9_.:-]`, a `LocKey` name, an optional category tag, `max_stack`, `weight_kg`, an optional equipment slot tag) is gathered into an `ItemCatalog` resource that sorts the ids, refuses duplicates and interns them to `ItemId`s, a runtime index never saved or sent, and exposes a content hash. Weights become whole grams when the catalog is built, so capacity checks are exact integers. An `Inventory` component sits on an `InventoryLayout` (`.inventory.ron`: ordered `General` and `Equipment(tag)` slots and an optional weight capacity), one `Stack` per slot. Every change is an `InventoryTxn` (at most 16 ops: `Move`, `Split`, `Equip`, `Drop`, `Consume`, `Pickup`) checked on a copy and committed all at once or refused with the failing op (`InventoryError`): `apply_txn` runs one, `submit_txn` queues one for `gameplay.interaction`, which applies the queue after its use requests in `(owner, txn_id)` order and sends `InventoryTxnResult`. `Equip` moves a whole stack into a matching equipment slot and sends `ItemEquipped`; `Drop` spawns a pickup at the owner's feet; `Consume` removes items and sends `ItemConsumed` for the game to answer (no `use_ability`: that is GAME-18's); `Pickup` uses interaction's own reach and required-tag check. `give` and `take` are for authority code. A pickup used by a pawn with an `Inventory` fills it; one without keeps filling `Carried`, which stays the plain counter (weapons draw ammo from it). Loot tables (`.loot.ron`) roll `rolls.0..=rolls.1` times, each a weighted pick (integer weights, a 128-bit multiply, no float) of an item count range, a nested table or nothing, with a rarity tier and required tags per entry; `LootTables` refuses unknown items and tables, cycles and nesting past `MAX_LOOT_DEPTH` (8, a format constant); `loot_rng` keys the stream by world seed, the container's `EntityGuid` and the roll index. Agent surface: `gameplay_simulate_loot` and `gameplay_validate_assets` for the three new kinds. Gates: 50,000 random transactions over whole worlds (inventory plus pickups) conserve every item, never pass a stack or weight limit, and change nothing when refused; 1M rolls match the declared weights (χ², p > 0.01). Not built, and deviations from the sketch: the `Replicated` derive and a client-predicted `submit` (networked inventory, GAME-62), inventories in saves (GAME-63), `gameplay.give_item` (GAME-64), grid layouts with footprints, and containers that stream with cells. Ruling: `reviews/p5/game17-ruling.md`.

**Built (abilities, GAME-18, review).** Abilities are a module of `euc_gameplay` (the spec's `euc_gameplay_abilities` split is deferred; ruling `reviews/p5/game18-ruling.md`). `AbilityDef` (`.ability.ron`: an id of `[a-z0-9_.:-]`, `ability_tags`, `required_tags`, `blocked_by_tags`, an optional cost (an `Instant` effect of `Add` modifiers only), an optional cooldown (a `Duration` effect that grants a tag), `granted_tags_while_active`, `cancel_abilities_with_tags`, a stored `net_policy` and a linear list of tasks: `WaitSecs`, `WaitSignal` (a tag, an optional timeout), `ApplyEffect` (to the owner or the activation's target, optionally until the end), `RemoveEffect`, `TraceTarget` (GAME-66) and `End`) is checked into an `AbilityLibrary` sorted by id against the `TagRegistry` and `EffectLibrary`; the while-active tags become a synthesized `Infinite` effect `ability:<id>:active`. An owner with an `AttributeSet` is granted up to 32 abilities in its `AbilitySystem` and runs up to 8 at once, one instance of each. `try_activate(world, owner, ability, target)` checks granted, already active, too many, required tags, blocked tags, cooldown tags and cost in that order (`ActivationFailure`), cancels the owner's abilities its cancel tags match, pays the cost as a direct base change (never through the damage pipeline), applies the cooldown and while-active effects, sends `AbilityActivated` with an `ActivationKey` (the gameplay tick and the ability's granted slot) and runs tasks to the first wait. `gameplay.abilities` (after `gameplay.effects`, before `gameplay.damage`) delivers the last run's `AbilitySignal`s (a signal matches a wait on its tag or a tag above it; one nothing waits for is dropped), counts waits down in whole ticks and resumes what finished; it allocates nothing while abilities only wait. Abilities end as `Completed`, `Cancelled` (`cancel_ability`, `revoke_ability`, cancel tags) or `Interrupted` (a target gone when a task needs it, an owner that lost its `AbilitySystem`), with their while-active and until-end effects removed and `AbilityEnded` sent. Custom logic (`AbilityLogic`: on activate, on each task event, on end) is registered per ability in `AbilityLogicRegistry`, holds no state of its own, and its end, cancel and activate requests run after it returns. An active ability is plain `Copy` data, so restoring `AbilitySystem`, `ActiveEffects`, `AttributeSet`, `TagSet` and `GameplayClock` replays it exactly. An item's `use_ability` is used by `InventoryOp::Use { slot }` (one per transaction): it uses up one and activates the ability on the owner after the commit, sending `ItemUsed`, or refuses the whole transaction with the `ActivationFailure`. `gameplay_validate_assets` checks `.ability.ron`, `.effect.ron` and `tags.ron` and cross-checks costs, cooldowns, task effects, tags and items' `use_ability`. Tests: `tests/abilities.rs` (every failure and end reason, tasks, logic, load errors, item use, 500 seeded runs twice, a snapshot restore), `tests/abilities_alloc.rs`, and `Use` in the inventory conservation gate. Not built: prediction (GAME-65), `gameplay.activate_ability` (GAME-64), `bench_ability_activate`, active abilities in saves.

**Done (hitscan weapons, GAME-07).** `euc_gameplay_weapons` (L4, a sub-crate with a peer edge to `euc_gameplay`) holds `WeaponDef` assets (`.weapon.ron`: fire mode `Single`, `Burst` or `Auto`, rpm, `Hitscan` delivery with a range, a `DamageProfile` with base, damage-type tag, distance falloff points and impulse, magazine size, reload time and the `Carried` item reloads draw from) and a `WeaponLibrary` that resolves damage types. A `Weapon` entity belongs to an owner pawn and fires only as the owner's `ActiveWeapon`, from the owner's `PawnInput` actions and view (`aim_of`: the `PawnEye` eye height and the look angles), so bots and players share the path. `WeaponsPlugin` installs `gameplay.weapons` before `gameplay.effects`: in entity order, reloads count down in whole ticks, an empty pull or the reload action starts one when there is reserve, and the trigger fires on the shot interval with the fraction of a tick carried while it is held, so the rate averages to the asset's rpm. `trace_hitscan` traces through the physics query snapshot, skipping the shooter's body and its hit-zone colliders; a hit on a damageable entity becomes a `DamageRequest` with the shot's sequence number. `WeaponFired` (origin, direction, hit) and `WeaponEvent` (reload started, reloaded, dry fire) are the events VFX, audio and UI read. `examples/neutral.weapon.ron` is the engine's neutral example.

**Done (one pawn eye, GAME-26, done).** A pawn has one eye: `eye_of` is its feet plus `PawnEye::eye_height_m` (default 1.6 m), less `AimRig::crouch_drop` (the default rig's 0.7 m without one) while crouched, a pure function of replicated pawn state. The first-person camera (in both tick and frame presentation), every weapon delivery (`look_from_eye`, so hitscan, projectiles and melee) and bots' aim start from it, so a first-person shot lands under the crosshair standing and crouched. `CameraParams::eye_height` is now only for camera targets that are not pawns, so a pawn's first-person view sits at 1.6 m, 5 cm lower than before. Weapons' `AimOrigin` is a deprecated alias of `PawnEye` that warns on every use; it now also moves the first-person camera and drops when crouched, and bots aim from `PawnEye` rather than `Perception`'s height. Interaction focus and bots' perception keep their own heights (GAME-27).

**Done (interaction and bots' sight from the pawn's eye, GAME-27, done).** Interaction focus and reach start at `eye_of`, so a crouched pawn focuses what is under its crosshair at its crouched eye; `Interactor::eye_height_m` is deprecated and not read (it stays so saved and authored interactors load). `BotsPlugin` adds `gameplay.bot_eyes` (`sync_bot_eyes`) before behaviour's `ai.perceive`: each perceiving pawn's `Perception::eye_height_m` follows `eye_of`, since behaviour sits below gameplay and cannot read `PawnEye`; a perceiver that is not a pawn keeps its own height. Tests: `a_crouched_pawn_focuses_what_its_crosshair_is_on`, `a_crouched_bot_behind_a_low_wall_does_not_see_beyond_it` (standing, the same bot sees over the 1.2 m wall) and `a_perceiver_that_is_not_a_pawn_keeps_its_eye`.

**Done (the follow target between ticks, GAME-28, done).** Where the world draws between ticks (REND-17's `TickAlpha`), `frame_rig` frames the pawn at its drawn position and blends its crouch drop, aim blend and shoulder side from `PreviousAimPose`, which `record_presentation` keeps as each tick begins: from a kernel `Tick` callback at `RECORD_PRESENTATION_ORDER`, just after physics' record and before netcode's prediction steps the local pawn (`euc_gameplay_net` asserts the order at compile time), never from the world's schedule. At alpha 1, or with no `TickAlpha`, the view is the tick's bit for bit. `gameplay.respawn` calls `PreviousTransform::snap`; a teleport (on a client, netcode's correction past the snap distance) and a change of the rig's target cut the rig instead of blending, at any alpha, and after a change of target the rig frames the tick's values until the next record. `PreviousAimPose` and the rig's last target are sparse, never reflected and never replicated, so they are in no snapshot and no state hash. `reticle` solves the cosmetic third-person reticle from the simulated eye along the latched look and writes nothing; shots and hit claims still use `eye_of`, `PawnInput` and the simulated world.

**Done (engine-driven frame presentation, GAME-29, done).** `FramePresentationPlugin` gives a windowed client's world a camera view on every rendered frame with no game code: it installs physics' `TickInterpolationPlugin` when the app lacks it, sets `CameraPresentation::Frame`, registers `record_presentation` as each tick begins, and in `LateLatch` at `PRESENT_ORDER` (after `input.late_latch`) calls `present_frame` with the frame's `dt` and the look input latched this frame. It copies the latch out of the input runtime and releases it before it locks the world. `look_rig` maps the look player's slot to a rig: the local human controllers in `PlayerId` order. A world without the plugin stays on `Tick`: servers, bots, scenarios and agent sessions. `CameraRig` and `CameraView` are reflected and so are in `snapshot_ron`; under `Frame` their lag state depends on the frame rate, so state hashes and determinism checks are taken from worlds without the frame driver (ECS-24 will leave cosmetic components out of a state-hash view). `PresentWatch` counts ticks under `Frame` with no present and logs one warning after a second of them. The client's frame is still the window's redraw, so until `euc_client` runs the kernel's `FrameLoop` a client calls `present_frame` itself once a frame. Since GAME-52 (done) a steady presented frame allocates nothing: the plugin presents through a `FramePresenter` (cached queries and scratch lists), `PresentWatch` and `CameraClock` are written in place, and `SceneQuery::sweep` of a sphere no longer allocates. A client presenting itself keeps a `FramePresenter`.

**Done (camera shake, GAME-30, done).** `euc_gameplay_camera` has additive shake as data: a `Shake` (rotation and translation amplitudes, frequency, decay, length, seed) runs on a rig as a `RunningShake` and is a seeded continuous function of the time since it started (`shake_offset`, built on `det::sin` and `det::exp`). `CameraRig::update_shaken` turns the view after the look and, in third person, moves the point the collision sweep starts from, so a shaken camera stays out of walls; a first-person camera only turns. The engine names no game event: a game registers in `ShakeTriggers` a function per event type that maps an event to a `ShakeAt` (a rig, an entity rigs frame such as a pawn, or every rig), and `gameplay.camera_shake` starts last tick's shakes at the `CameraClock`, which `gameplay.camera` advances by the tick and `present_cameras` by the frame. The player's `gameplay.camera.shake_scale` (0 to 2) and `ui.reduced_motion` reach the rigs through a `ShakeSettings` resource the game builds with `ShakeSettings::from_resolved`; without it shakes draw at 1. Since GAME-52 (done), under `FramePresentationPlugin` the plugin's `ShakeSettingsFeed` writes it: a client publishes the player's values into the feed from `Client::on_settings_applied`, and the next presented frame draws at them. Shake writes only the rig and its view. Tests in `tests/shake.rs`: `presents_at_60_and_240_hz_show_the_same_shake` (within 1e-5, and the rig drops a finished shake), `shake_never_reaches_movement_or_input` (traces and `PawnInput` bit-identical), `scale_zero_and_reduced_motion_give_none`, and `a_shake_aimed_at_a_pawn_moves_only_rigs_that_frame_it`.

**Done (the active view and its blends, GAME-23, done).** `euc_gameplay_camera::view` chooses one camera to draw from. Every camera that may be the view is an entity with a `CameraView` and a `ViewCandidate` (kind `Gameplay`, `Cinematic`, `Photo`, `Spectator`, `Replay` or a game's `Custom(u16)`, a priority defaulting by kind from 0 for gameplay to 400 for photo, `enabled`, an optional `blend_in`, and a cut count). A game puts a `ViewArbiter` resource in the world; `gameplay.view`, after `gameplay.camera`, runs `ViewArbitration` over the candidates: the enabled one with the highest priority wins, ties to the lower entity id whatever the iteration order, and a change of winner starts a blend looked up in the arbiter's `ViewBlends` table (most specific rule first: both kinds, the target kind, the source kind, then the default; half a second of smooth step by default, cuts into and out of photo mode, which pauses the clock blends run on) at the arbiter's clock, which moves only by the tick's `dt`. A blend of length 0 is a cut. That choice is the simulation side and reads only candidates and `dt`, so it is the same to the bit in two runs. `resolve_views` evaluates the blend at the drawn time (the tick's, or between the last two ticks at physics' `TickAlpha`, so at alpha 1 it is the tick's view) and writes the `ActiveView` resource: on the tick under `CameraPresentation::Tick`, after the rigs in `present_cameras` under `Frame`. The outgoing camera keeps moving while it blends out; a blend that interrupts one starts from the mix it reached, frozen; an outgoing camera that cuts or goes is held at its last view. Positions mix in `f64`, rotations by a normalised lerp the short way (no transcendental, so the same everywhere), the field of view linearly, the mode at half way. `ActiveView::cuts` counts the view's discontinuities, after REND-28's `drawn_snaps`: a cut switch, `CameraRig::cuts` (`CameraRig::cut`, and `note_followed`, which `frame_rig` calls so a rig's new target or a `drawn_snaps` change of it counts once, on the first frame that draws it, however many ticks the frame ran) and `ViewCandidate::cuts` (`ViewCandidate::cut`, for a sequence's hard cut). A blend is never a cut; a cut of the camera being blended into drops the blend. The drawer keeps the count it last drew (`ActiveView::cut_since`) and draws a changed one as a camera cut, in `euc_client` with `renderer.reset_history()` and the world features' `post.reset_history()`, so the frame has no camera motion and TAA starts afresh. `CameraView::looking_at` turns narrative's `CinematicCamera` (`position`, `look_at`, `fov_deg`) into a view in game code, so narrative gets no edge to the camera crate. Nothing authoritative reads the view; the arbiter is not reflected, and `ViewCandidate` is registered as `euc_gameplay::ViewCandidate`. Tests: `euc_gameplay_camera/tests/view.rs` (priority and order, the table's matching and RON-style data round trip, curves, a blend from a moving rig, cut switches, a snap that drops a blend, a held outgoing camera, an interrupted blend with no jump, frames between ticks equal to the tick at alpha 1, a seeded 600-tick schedule bit-identical across runs and candidate orders, `looking_at`) and `euc_gameplay/tests/view.rs` (rig to camera and back through `gameplay.view`, a snapped pawn one cut on its first frame and once for a two-tick frame, views bit-identical across runs and movement and `PawnInput` identical with and without the arbiter). Not built: the spectator and replay cameras themselves (photo mode is GAME-75), a networked view (spectating, kill-cams), and one arbiter per split-screen viewer.

**A followed remote pawn's teleport (NETC-26, done).** `gameplay.camera` snaps a rig (`started = false`) whenever `note_followed` counts a cut on it: a change of target, or a change of the target's `drawn_snaps`, which now includes physics' `DrawnCuts` on a remote pawn netcode draws by interpolation. A rig following another player's pawn cuts when it respawns or is warped, instead of sweeping to it.

**Done (networked pawn, GAME-13, done).** `euc_gameplay_net` holds gameplay's networked declarations; the gameplay crates stay net-free. A networked pawn's state is its wire mirrors: `NetPawn` (pose carrier: position, yaw and velocity quantised; mode and flags exact), owner-only `NetPawnMotion` (stamina, timers, ground normal, press edges, grips and mantle, all lossless), `NetAimStance` and the replicated configuration `NetPawnRig` (`PawnEye` and `AimRig`). The mirrors are `#[replicated(owner_exact)]` and store exact values: the owner gets them bit-exact and other clients on the codec's grid (REPL-25, done), which replaced GAME-13's interim of storing them on the grid. `GameplayNetPlugin::register` adds the predicted mirrors and one pawn step to the `Prediction` both sides' netcode plugins take: it loads the mirrors into `CharacterMovement` and `AimStance`, probes the ground body (world-local, never sent), advances the stance, runs `step_movement` with the owner's `InputFrame` and stores the result, with the transform, movement state and `PawnInput` as caches the rest of gameplay reads. `install` adds the server's hand-over and publishing (a pawn is predicted while it has an owner; one with none, a bot or a player who left, is stepped by `gameplay.movement` and its mirrors follow) or the client's pawn following (gameplay components for replicated pawns, proxies at their newest state). `make_networked` turns a `spawn_player` pawn into a networked one; `ExternalStep`, which snapshots do not keep, keeps `gameplay.movement` and the controllers off an owned one. A pawn's movement params are replicated when they change (GAME-40). Tests in `euc_gameplay_net/tests/pawn.rs`: a 600-tick course through sprint, jump, crouch, ladder and mantle with no rollbacks on a clean link, a lossy link that converges, a server push corrected, camera shake leaving predicted state bit-identical, owner-only state kept from other clients, an unowned pawn stepped by gameplay, zero staying exactly zero, and the gameplay crates net-free.

**Done (no root motion on networked pawns, ANIM-08; predicted root motion, ANIM-20b).** `GameplayNetPlugin` installs `gameplay_net.no_root_motion` on both sides, before `gameplay.root_motion`. It drops the root motion a networked pawn's graph made, so the capsule alone moves the pawn. While a pawn has an owner, its prediction step ignores root motion, so `RootMotion` would otherwise pile up and land on the pawn all at once when the owner left. Without an owner, the server alone would apply it. A pawn that prediction steps is the exception (ANIM-20a and ANIM-20b, done): its graph's logic steps in the prediction list, `anim.evaluate` makes no root motion for it, and the pawn step of the next tick applies the stored root delta and its yaw on both sides. Networked animation itself, `NetAnimPlugin`, is in the animation spec.

**Done (predicted projectiles and swings, GAME-39, done).** A weapon def may fire several `pellets` a shot, each with its own spread draw (pellet 0 is the shot as before). A networked projectile weapon's projectiles are predicted spawns: the weapon step spawns one per pellet through netcode's `PredictionContext::spawn` on both sides, keyed by the input tick, the slot and the pellet's place in the tick, and each carries `NetProjectile` (everyone, the pose carrier: position, velocity, age, pellet) and `NetProjectileSpec` (def, weapon, shot sequence). `gameplay_net.projectiles` flies them after the physics step with the same batched sweep as offline (`fly_projectiles`); the server's hits damage, a client's are cosmetic, and either side despawns a spent projectile through netcode. The server's projectile replaces the client's under its key, and a shot the server never fires leaves its projectiles to expire. Melee weapons are networked: a swing's start and length are predicted in `NetWeapon`, its hits are the server's (and shown at once by the client since GAME-86). Tests in `euc_gameplay_net/tests/projectile.rs`: rockets, an 8-pellet shotgun and a swing match the server's spawns and states; a rejected burst's projectiles go and never return; ten live projectiles and three idle weapons all reach their owner within REPL-24's cap.

**Done (projectile lag compensation and the cover rule, NETC-07, done).** `euc_gameplay_weapons::fly_projectiles_seen` sweeps each projectile as its shooter saw the world (`ProjectileSight`: live, `Rewound` on a server for a client's shot, `Drawn` on the client predicting it); `fly_projectiles` is it with every shot live. A networked projectile weapon aims in the shooter's view as hitscan does, and its projectiles carry their shot's rewind on the server (`euc_gameplay_net::ProjectileRewind`). `HitscanView::cover` (a `CoverTest`) lets the server refuse a hitscan hit before damage, marking its `HitscanTrace` `covered`; `hit_owner` gives what a hit is on (a hit zone's owner, else the entity). See [prediction and lag compensation](../networking/prediction-lag-compensation.md).

**Done (drawn traces of hit-relevant bodies, NETC-17, done).** `DrawnBodies::of` keeps only bodies with a hit-relevant collider, which the server rewinds; a door or prop that is not hit-relevant is traced at its simulated pose on the client, as the server traces it live. The rule for games: anything a player can shoot and that moves is hit-relevant (`hit_zone_collider`); doors and props are hit-relevant only if they must stop shots exactly as drawn. A hit-relevant NPC registered with netcode's `interpolate_only` is rewound on the server and counts against `physics.rewind_max_colliders`.

**Done (replicated movement params, GAME-40).** A networked pawn's `MovementParams` reach its owner and every other client when the server changes them (a buff, a class change, a mode's settings). `NetMovementParams` mirrors every field exactly, is sent only when it changes, and is predicted, so the owner's history holds each tick's params: a change is one correction, and a rollback across it re-simulates each tick with its own. The server's `MovementParams` stays the source; a client's pawn step and pawn following load the mirror into the pawn's `MovementParams`, re-shaping the capsule when its size changed, and use `NetPawnParams` until the first arrives. Tests in `euc_gameplay_net/tests/pawn.rs`: a jump-height change at the owner's predicted jump is one rollback and matches the server after it, and unchanged params are sent once over the whole course.

**Done (interest management from the networked pawn, GAME-41, done).** A networked game gets REPL-06's spatial relevancy with no setup of its own. On the server, `gameplay_net.publish_interest` runs after `physics.sync_out` and writes each replicated entity's `NetOrigin` from its `WorldTransform` (a projectile with none from its shot's position, a weapon with none from its carrier's), only when it moved. Each owning client's view in `NetViews` is its pawn's eye (`eye_of`) looking along the pawn's look (`look_of`), both from replicated pawn state, so no view or origin comes from the client; a client with no pawn keeps its last view. A client's team is its pawn's `NetTeam`: gameplay has no `TeamId` yet, so a game puts `NetTeam` on its pawns. There is no spectator view yet. `euc_gameplay_net`'s test harness runs in spatial mode, without its `Everyone` override; a replicated weapon on a client now always carries `ExternalStep`, since a rollback to before it arrived could clear it and let the offline weapons step fire it.

**Done (anti-cheat validation data, GAME-14, done).** On the server, `gameplay_net.publish_limits` (before `gameplay.movement`, so before netcode's prediction systems and anti-cheat's validators) fills netcode's `ValidationLimits` from the same assets the game uses: the fire limits of every weapon in the `WeaponLibrary`, keyed by the weapon id `NetWeaponBinding` carries, and a movement envelope per mode (`mode_code`, the wire `NetMode`) from the default params. Each networked pawn's `NetValidation` comes from its own `MovementParams`. Any change (a weapon added, a def edited, a buff, a tick-rate change) is refilled in the same tick and bumps the generation. A decrease is held for the movement's stop time plus one tick. Every bound is lenient: tick counts round down, acceleration is the fastest of speeding up, braking and turning round, and `External` is unbounded. `validation_coverage` tells a match start which modes or weapons lack limits. Nothing is replicated or put in a client world. Weapon instances cannot change their own rate or spread yet, so limits are per def.

**Done (predicted fire, GAME-38, done).** `euc_gameplay_weapons::step_weapon` is the weapons' fire, reload and recoil step as a pure function of the weapon's state, its def, the owner's actions, the reserve and the clock (recoil and spread only from `shot_rng(seed, shot_seq)`); `apply_weapon_step` carries a step out with authority (traces, damage, projectiles, reserve, events), and `gameplay.weapons` is the two together, skipping weapons with `ExternalStep`. In `euc_gameplay_net`, a networked weapon (`make_networked_weapon`; ranged only) is an entity whose `Owner` follows its pawn's, with `NetWeaponBinding` (everyone: pawn, slot 0 to 6, def), `NetWeaponSeed` (owner only) and `NetWeapon` (owner only, predicted: state, ammo, shot sequence, burst, last actions and spray index exact, cooldown as its bits, recoil and bloom quantised on power-of-two grids with zero on them); the pawn's predicted `NetLoadout` names the slot it fires, chosen by held slot buttons (`NetIntent::slots`). `gameplay_net.weapons` steps owned weapons after the pawn on both sides: the server applies the step with authority, and a client plays the shot's cosmetic `WeaponFired` only on a tick's first prediction, records it under its `PredictionKey` (`SpawnKey::pack(input_tick, weapon_slot << 5 | pellet)`) in `PredictedEffects`, and queues a `HitClaim` (key, shot sequence, origin, direction, target) for NETC-06 to send; it never applies damage. A key is decided by the server's state for its weapon at or after its tick (`ServerStateTick`): confirmed when that state matched the prediction, and otherwise by the state's bit for the key's tick (`NetWeapon::fired`, the last 64 ticks' shots; `GameplayNetPlugin::check_prediction` refuses a prediction ring longer than that) or, further back, its shot sequence. A rejected key's effects are cancelled with `PredictedFireCancelled`; keys of a gone weapon or older than 512 ticks are rejected, and the ledger and `HitClaims` keep 512 ticks. A melee swing now starts without a look. Tests in `euc_gameplay_net/tests/fire.rs`: a three-weapon loadout fires, reloads and swaps over 600 ticks with no rollbacks on a clean link; a shot the server never fires is rejected, its effects cancelled and the weapon back at the server's state; and a resimulation over a confirmed shot plays its effect once. Unit tests drive the ledger on a synthetic world: a shot at or before a rollback's restored tick decided by the server's bit, a rejection that survives an earlier pawn correction, a match, a snap, the shot-sequence fallback, a gone weapon, a stale key, and ten minutes of fire staying bounded.

**Done (recoil and spread, GAME-08).** A `WeaponDef` may carry a `RecoilPattern` (one `(pitch, yaw)` kick in degrees per shot of a spray, the last repeating, seeded noise, and a recovery rate) and a `SpreadModel` (a cone that starts at `base_deg`, blooms by `per_shot_deg` to `max_deg`, recovers at a rate, and narrows by `aim_multiplier` while aiming); both default to none. Each `Weapon` has a `RecoilState` and a `seed`; shot `n`'s noise and cone point come from `shot_rng(seed, n)`, and `shot_direction` turns the view by the accumulated recoil and picks a point uniform over the cone's cap, with `euc_math::det` trigonometry so strict mode gives the same bits everywhere. Recoil and bloom hold while the trigger is held and recover once it is released, and the spray restarts when the view is back. Two worlds with the same seed fire identical directions (`spread_seeded_same_on_both_sides`); the example rifle's sprays from seed 42 are a pinned golden.

**Done (projectiles and melee, GAME-09).** `Delivery::Projectile` (speed, gravity scale on the physics world's gravity, linear drag, radius, lifetime) spawns a `ProjectileShot` entity; `gameplay.weapons` then moves every projectile in flight with one batched `SceneQuery::sweep_projectiles` a tick, in entity order, stepping velocity and displacement with `step_ballistic` (exact for constant gravity without drag). A hit goes through the damage pipeline with the shot's sequence number and distance flown and sends `ShotImpact`; a projectile that outlives its lifetime sends `ProjectileExpired`. `Delivery::Melee` (reach, radius, swing length, hit window) starts a swing on a fire press with no ammo; while the window is open a sphere is swept from the eye along the view, and each target is hit once a swing. The window follows the owner's `melee.open` and `melee.close` animation notifies when it has `AnimNotifies`, and the asset's timing otherwise, so a bot without an animation graph still swings. A shooter never hits itself or its own hit zones. Client and server use the same sweep code, and replaying the inputs offline registers the same hits to the bit (`hit_registration_offline`).

**Built (a swing hits what the attacker sees, GAME-86, review).** A client's swing is swept on the server in the world rewound to what that client drew, tick by tick while its window is open, with hitscan's cap and cover rule. The client shows its hits at once as `ShotImpact`s with no `target`, for sounds and effects; damage and `HitConfirmed` are the server's. `Delivery::Melee { max_targets }` (1 to 16, 4 by default) says how many one swing hits, all on the tick it meets them, where they came one a tick before: a wide blade in a crowd lands its hits sooner, a change of feel for weapons that leave it out. The first thing that takes no damage stops that tick's sweep, and the next open tick sweeps again. In the crowd scene at 100 players 86% of the hits shown are given, which is not README's 99% for shots (NETC-63). Whose a weapon is and what is in a slot no longer cost a walk over every player (GAME-85, review).

**Done (camera crate and converging aim, GAME-12).** `euc_gameplay_camera` holds the rigs and knows nothing of pawns: `CameraRig::update` frames a `CameraPose` (the shoulder point, the eye, the look and an aim fraction), so spectator, replay and photo cameras can reuse it. Authoritative aim is gameplay's, after the delegated review of 2026-10-23 (see Risks and open questions): `AimRig` on a pawn holds the pivot height, crouch drop, shoulder offset, an optional aimed `AimPose` (0.7 m off the shoulder by default), the blend and swap times (0.12 s and 0.15 s) and a sideways probe that keeps the shoulder point out of walls. `AimStance` is the replicated stance (which shoulder, how far across, how far into the aim), advanced on the tick from the pawn's aim action before movement, weapons and the camera read it; a game swaps with `AimStance::swap`. `solve_aim` finds the target point where the shoulder line along the look meets the world and fires from the eye toward it, so third-person shots land on the reticle instead of 0.55 m left of it; weapons' `aim_of` uses it (recoil turns the look first, spread applies last), projectiles fly toward the target point, melee swings from the eye along the look (`look_from_eye`), and bots look with `look_angles_to` so their aim line passes through what they aim at. A pawn without `AimRig` aims from the eye as before. The camera sits `follow_distance` behind the shoulder on the aim line (1.4 m and 55° while aimed when `CameraParams::aim` is set), with its own sweep, lag and field of view; without `aim` the rig never zooms, so existing games keep their camera, and rigs saved before these fields load. Tests: `euc_gameplay/tests/aim.rs` (shots hit the reticle point at 2, 10 and 50 m where the eye ray missed by 0.55 m, a wall at the shoulder, a corner that takes the shot, the solve bit-equal across two worlds, the stance timing, bots' look) and `euc_gameplay_camera/tests/rig.rs` (goldens per mode, the camera on the aim line, walls and offsets, validation, the old-rig load); the moved camera tests pass in `euc_gameplay`. `CameraError` is the crate's own error, which `GameplayError::InvalidCamera` wraps, and the rig types keep their reflected names `euc_gameplay::CameraRig` and `euc_gameplay::CameraView` (gameplay registers them under the old names). Source change: `CameraParams::{shoulder_offset, pivot_height, crouch_drop}` moved to `AimRig` with the same defaults. A game that set them by name sets them on the pawn's `AimRig`. Rigs saved before GAME-12 still load, but those three values are ignored. `gameplay.aim.shoulder_offset_m` and `gameplay.aim.blend_s` are declared, not read yet. Not yet: vehicle and mount chase, death cam, spectator, the replay viewer and photo mode.

**Done (agent surface in this crate, GAME-25).** The `gameplay_*` tools (`gameplay_validate_assets`, `gameplay_run_scenario`) live in `GameplaySurface` behind the `tools` feature, over `euc_agent_surface` without `host`, and `euc_engine_mcp` only registers it. Names, schemas and versions are unchanged, and a build without `tools` links none of it.

**Done (top-down movement, GAME-33, done).** `euc_gameplay_topdown` (L4, shared, beside `euc_gameplay_grid`) moves bodies freely in metres (x right, y down) through any `TopDownWorld`, the trait of the queries movement asks (move a circle, ground speed), with `TopDownGrid` adding the planning cells and their costs for the path follower; the tilemap's `CollisionWorld` implements it, and a game that collides another way implements it for its own world (GAME-34, done). `Dir8` gives eight facings from vectors by comparisons against tan 22.5° (no `atan2`) and from headings through `det` trig. `Walker` steps on the fixed tick: an `axis2d` wish toward a target velocity scaled by the ground's speed, accelerating or braking at its rates, moving with `move_circle`, removing velocity into contacts and clamping it to the displacement made, so it slides along walls and comes to rest in corners; its facing snaps to eight directions and its aim is kept apart. `ArcadeCar` is a kinematic genre car with a heading apart from its velocity: it yaws by forward speed, splits velocity on the new heading so slip builds, accelerates, brakes, reverses and drags by the rules in GAME-33, and loses grip under the handbrake, so it drifts; it is not the vehicles module. `FollowCamera2d` runs on the frame clock with a dead zone, smoothing and map bounds, and gives a floored pixel origin; `world_to_px` snaps by the same rule. `GridPathFollower` plans with navigation's `find_grid_path` over `path_cost` (the start cell always enterable, a blocked goal falling back to its nearest enterable neighbour), smooths with a radius sweep through `move_circle` rather than `line_of_sight`, passes points it reaches or overshoots, slides off contacts and re-plans early, at most once a cadence, when pinned. Bad parameters count as zero, a non-positive or non-finite `dt` does nothing, and long moves are split. A strict-mode test checks recorded bits.

**Done (nearest reachable goal, GAME-35, done).** `GridPathFollower::plan_near(world, from, to, radius, max_expansions, max_ring)` replaces a goal cell that cannot be entered with the enterable cell nearest `to` within `max_ring` rings of it. Ties go to the cell nearest the walker, then to ring order. `plan` is `plan_near` with a ring of 1. A goal in the middle of a crate, a car or a building is therefore reached at its edge, not `Unreachable`. Once a ring has a candidate, the search goes on to ring ⌊(r + 1)√2⌋, because a cell straight out in a later ring can be nearer than a corner of this one.

**Done (a walk's arrival and giving up, GAME-57, done).** `GridPathFollower::status()` is a `FollowStatus`: `Idle` before a plan, `Walking`, `Arrived` once `steer` passes the last point of a `Found` plan, and `Stuck` when the plan is `Unreachable` or after `with_give_up(n)` `steer` calls in a row leave the body pinned (re-plans toward the same goal keep the count; a new goal or a free step resets it). A new `plan` resets it. Counts are of calls, no clock.

**Done (stamina and perception for top-down games, GAME-36 and GAME-37, done).** `euc_gameplay_topdown` has `Stamina` (drain, regen after a delay, exhausted until a recovery fraction, one-off `spend`) and `Walker::step_scaled` for a sprint. The 3D movement keeps its own climb stamina. Since GAME-51 (done) the meter lives in `euc_gameplay_stamina`, which both crates re-export, and a 3D pawn with the optional `SprintStamina` component sprints only while that meter grants it (`gameplay.movement` steps it before the move); a pawn without it moves as before. It is not in snapshots. Networked prediction steps it since GAME-53 (below). `Perception` tracks one target for one NPC: sight by range, cone and `TopDownSight::line_of_sight` (implemented for `CollisionWorld`), a near ring, `SoundEvent`s heard within a radius, a reaction delay from `Noticing` to `Aware`, and a last-known position whose confidence fades over the memory time; `heard_by` lists who heard a sound.

**Built (predicted sprint stamina, GAME-53, done).** A networked pawn that carries `SprintStamina` has its meter predicted, so sprint is limited online as it is offline. `euc_gameplay_net` adds two predicted mirrors, both `OwnerOnly` since only the owner predicts the meter (every other client takes the pawn's mode from `NetPawn`): `NetSprintParams` (the five `StaminaParams`, raw `f32`, written by the server only when the pawn's params differ, so sent only on a change, as `NetMovementParams` is; `capture` and `load` name every field with no `..`) and `NetSprint` (the meter's `value`, `since_use_s` and `exhausted`, lossless, so a rested meter's `INFINITY` travels exactly). `euc_gameplay_stamina`'s `Stamina::from_parts` and `parts` carry the meter without opening its fields; `from_parts` holds the value at 0 or above as `step` does. `gameplay_net.pawn` gates the intent through `SprintStamina::gate` after loading the pawn's movement state and before `step_movement`, the same call at the same point as `gameplay.movement` offline; the step takes the gated intent and `PawnInput` keeps the owner's, as offline. The meter is stored back in `NetSprint` and in the pawn's `SprintStamina` on both sides. On the server `SprintStamina` is the source of the params, and `gameplay_net.hand_over` captures `NetSprint` from `SprintStamina` each time prediction takes a pawn over and removes it each time prediction gives the pawn back, so a bot's meter carries on to a player and back with no stale meter on a second hand-over; a pawn that loses `SprintStamina` loses both mirrors. On the owner's client both mirrors at the simulated tick are the source, so a correction restores the meter. A pawn without `SprintStamina` gets neither mirror and steps exactly as before. The one-time warning is gone: `gameplay_net.stamina_unpredicted`, `STAMINA_UNPREDICTED` and the public `SprintStaminaUnpredicted` are removed. **Wire:** the two new replicated types change `ReplicationRegistry::schema_hash` (the gameplay registry's moves from `0x97c362d6996e446e` to `0xd0643df1100146b2`; the class table hash does not move), so builds before and after GAME-53 refuse each other's `Hello` with `SchemaMismatch`. **Cost:** per owned pawn per tick, on its owner's snapshot only, 2 bits of changed mask while neither mirror changes, 38 bits (about 5 B) while one meter field moves (sprinting, or resting after a use, since `since_use_s` keeps counting) and at most 71 bits (about 9 B) while the meter refills; at 60 Hz that is at most about 0.53 KB/s, under 1% of the 64 KB/s per-client budget (1.8% at 128 Hz). The params' 160 bits go once and on each change. Tests: `tests/sprint_stamina.rs` (drain, exhausted walk and recovery equal on both sides tick by tick with no rollback; a perturbed client meter corrected; bot, player, bot, player hand-overs; no meter without `SprintStamina`), mirror round trips including `INFINITY` and their delta sizes, `Stamina` part round trips, and `tests/delta_bits.rs`'s schema-hash refusal.

**Done (gameplay loudness, GAME-42, done).** `emit_loudness` is the one entry point for a `GameplayLoudness` noise (stamped with the physics tick), which NPC hearing, audio and anti-cheat's visibility policy read. `gameplay.loudness` makes footsteps (one each `stride_m` of grounded travel, with the gait's radius from `MovementParams`: walk 12 m, sprint 25 m, crouch 4 m, slide 15 m) and landings (`landing_m` above `landing_min_speed`) from each pawn's committed state, in entity order, at most one a pawn a tick, with no noise on a pawn's first tick, a respawn, an `External` tick or a warp; ladders and climbing are silent. `euc_gameplay_weapons` gives each def a `noise` (`Gunshot`, `Suppressed` or `Silent`; a gunshot with no radius carries `gameplay.weapons.default_shot_noise_m`, 120 m) and `gameplay.weapon_loudness` sends each shot as a noise from its owner. Explosions are API only. `movement_noise_radius` is a pawn's gait radius while it moves on the ground, which the server records as `ServerMotion::noise_radius_m` so anti-cheat hears a walker continuously. The radii are content: a game that raises them widens what its clients are sent. Tests: `tests/loudness.rs`, and `euc_gameplay_net`'s `tests/visibility.rs` end to end through anti-cheat's hearing.

**Done (sight-blocking volumes, GAME-32, done).** A `SightBlocker` holds a smoke volume's `SmokeSpawn`: its centre, a sphere or box at full size, its core depth, and its start, grow, hold and fade ticks. `smoke_volume(spawn, tick)` turns that into the tick's `SightVolume` with only + − × ÷, so every side gets the same bits. The volume grows at full density, holds, then thins at full size. `gameplay.sight_blockers` writes the tick's volumes, by entity, into `euc_behavior::SightBlockers` before `ai.perceive`; either `GameplayPlugin` or `BotsPlugin` adds it. Bots' perception and the EQS line-of-sight test then see through smoke only below the blocking depth, and server line of sight asks `sight_blocked`. A sight line is blocked when its summed optical depth τ reaches −ln(1 − `gameplay.sight_block_opacity`) (0.9 by default), which is where the opacity VFX draws at `vfx.competitive_smoke_floor` 1, 1 − exp(−τ), reaches that setting. `euc_gameplay_net` replicates the spawn once as `NetSightBlocker` (every field at full precision; `make_networked_smoke` on the server, which spawns the blocker through the cap since VFX-25), and a client's `gameplay_net.follow_sight_blockers` gives the entity its `SightBlocker`. A client's volume at a tick is therefore the server's bit for bit, and its size is never sent. For drawing, `smoke_volumes_at(world, tick)` gives each blocker's entity and volume; a client sets that volume as the occluder of the `Occluding` `euc_vfx::Emitter` on the entity each frame. Gameplay is a shared crate and may not depend on VFX, which is client only, so `euc_client`'s `gameplay-vfx` feature does it: `install_smoke_occluders` adds the frame system `client.smoke_occluders` (GAME-44, done). Tests: `tests/sight.rs` (`a_bot_behind_smoke_does_not_see_its_target_until_it_thins`, `the_threshold_line_matches_the_opacity_vfx_draws_at_floor_one`, `a_volume_grows_holds_and_thins_by_tick`, `a_smoke_emitter_follows_its_volume`) and `euc_gameplay_net`'s `tests/sight.rs` (`server_and_client_volumes_are_bit_equal_at_a_tick`).

**Done (one sight-blocker cap, VFX-25, done).** At most `euc_math::MAX_LIVE_SIGHT_BLOCKERS` (64, VFX's occluder bound) blockers are live at once; a blocker is live from its spawn to its `end_tick`, including before it starts. `SightBlocker`'s field is private: the authority spawns one with `spawn_sight_blocker` (networked: `euc_gameplay_net::make_networked_smoke(world, entity, spawn, class)`), which refuses an invalid spawn, one starting before the sight tick and one past the cap, logs the refusal and counts it in `SightBlockerStats`; a client copies the authority's with `follow_sight_blocker`. `sight_blockers_at` and `smoke_volumes_at` count only the first 64 live blockers, ordered by the spawn data alone, so sight and drawing agree. A finished blocker no longer holds VFX's occluding slot: the client removes its emitter when the volume ends.

**Done (saves keyed by guid, GAME-31, done).** A save's entity identity is the entity's `EntityGuid`. `Persistent` is now a marker and its `save_id` is gone. `capture_save` writes each persistent entity's guid (sorted by guid) and the world's `GuidMinter` state in the same save, and refuses a persistent entity with no guid (`SaveError::NoGuid`). `restore_save` finds each saved entity with `World::guid_entity` and patches it, spawns a missing one with its saved guid and `Persistent`, despawns a live persistent entity the save's minter gave a guid that the save does not hold (spawned after the save; authored and derived guids are left alone), and returns `Restored { patched, spawned, despawned }`. The minter resumes from the saved state, or from the live one when that is further on, so a load never hands out a guid a live entity holds. `persist` marks an entity spawned in play and gives it a runtime guid from the world's minter (`SAVE_MINTER_ID`, 0, added when absent); the saves system runs `persist_unidentified` before each save. `SAVE_SCHEMA` is 2, and `MIGRATE_SAVE_IDS_TO_GUIDS` (in `engine_migrations`, which `SaveCodec::default` carries) maps an old `save_id` to `EntityGuid(save_id)`, refusing 0 and an id with bit 63 set as damaged. Tests in `tests/save_guids.rs`: `old_save_ids_migrate_to_guids`, `load_patches_live_entity_by_guid`, `spawned_persistent_entity_round_trips_with_minted_guid`, `minter_resumes_after_load_without_reuse` and `quickload_removes_entities_spawned_after_the_save`.

**Done (save tombstones, GAME-43, done).** `destroy(world, entity)` despawns an entity and, when it is `Persistent` with an authored or derived guid, records the guid in the `Tombstones` resource; a runtime guid, no guid or no `Persistent` is only despawned, and unloading a streamed cell is not destroying. `capture_save` writes the sorted list as `global.tombstones` (guid bits; a 0 or runtime guid in a file is refused as damaged). `restore_save` replaces the world's `Tombstones` with the save's and despawns the live entities they name (`Restored::tombstoned`). `apply_tombstones(world)` does the same for a level or streamed cell loader after it spawns authored content and before the content activates. The canonical load is to reload the level, then `restore_save`. Loading in place brings back an entity destroyed after the save only as the save holds it, so `Restored::dropped_tombstones` counts those, and the load warns once. `SAVE_SCHEMA` is 3; `MIGRATE_ADD_TOMBSTONES` (in `engine_migrations`) gives a schema 2 save an empty list. Tests in `tests/save_tombstones.rs`: `destroyed_authored_entity_stays_gone_after_reload`, `tombstones_skip_runtime_guids` and `old_saves_load_with_no_tombstones`.

**Built (cell deltas in saves, GAME-45, done).** A streamed world's saves hold each cell's changes. A game registers a `CellStore` on `Saves::cells`, as it registers participants; `capture_save_with` and `restore_save_with` take one (`capture_save` and `restore_save` take none). With the `world` feature, `save_world::PartitionCells` is the store over the `WorldPartition` the stream plugin holds (it turns persistence on, and takes the partition with `try_lock`, so a busy partition fails the request with `SaveError::Cells`), and `save_partition_cells` / `load_partition_cells` serve a game that holds its partition another way. A save fills `cells` with each cell's `euc_world::CellDelta` bytes, ascending by cell; `global.tombstones` keeps only what no cell's delta holds (the world's tombstones and the partition's unplaced ones, less every guid a cell lists as removed); persistent entities a live cell owns are saved in the cell, not as pawns. A load hands the cells and the global list (as unplaced tombstones) to the partition before the world changes; a partition with live cells refuses, so a streamed world loads into a fresh world and partition and then streams. `SAVE_SCHEMA` is 4; `MIGRATE_CELL_TOMBSTONES` leaves a schema 3 payload as it is, whose list each cell takes as it streams in. Tests: `tests/save_cells.rs` (feature `world`).

**Built (compressed saves, migration corpus, round trip and stress, GAME-16, review).** `SAVE_FORMAT` is 2: the JSON payload is stored as independent zstd frames (level 3, through `euc_compress`) over 64 KiB chunks, after its decoded length and a table of frame lengths, under the blake3 hash, which is checked before anything is decompressed. The decoded length is capped at 256 MiB (`MAX_SAVE_PAYLOAD`), every frame must state its chunk's size and the table must add up before anything is allocated; anything else is `Corrupt`. Format 1 files still load; nothing writes them. This is one compressed payload, not the spec's zstd sections, which come with the reflect-binary payload (GAME-61). `tests/save_corpus/` holds a file for every schema (1 to 4, format 1) and for the current schema in format 2, each with the JSON it must load to; a test fails when `SAVE_SCHEMA` or `SAVE_FORMAT` rises without a corpus file. 300 seeded worlds round-trip through a file and a fresh world to equal saves and bytes (`tests/save_roundtrip.rs`), and saves taken every few ticks while a player wanders between two streamed cells, some with a cell part-way through streaming, each load into a fresh world and partition as they were (`tests/save_cells.rs`); the stress gate is correctness only, and the 2 ms snapshot with the encode and write on jobs is GAME-60. Ruling: `reviews/p5/game16-ruling.md`.

**Built (raw sections and a game's own save schema, GAME-61, review).** `SAVE_FORMAT` is 3. The payload is a JSON head (header, global, and each subsystem's and cell's length) followed by their bytes as they are, in place of one JSON payload with the bytes as number lists; the 64 KiB zstd frames and the closing hash are GAME-16's. The global part stays JSON: it is small, and one shape serves every migration. The file also holds the game's own schema number: `SaveCodec::with_game(schema, steps)` runs a game's steps after the engine's, so a rise in `SAVE_SCHEMA` never collides with a game's number (a game used to count on from it). A migration sees the same JSON whatever the file's format, with a `section` in place of each entry's bytes. A head whose lengths do not fill the payload exactly, or a `section` used twice, is `Corrupt`; a newer game schema is `NewerGameSchema`. Formats 1 and 2 still load, at game schema 0. The corpus lists the pairs of schema and format that builds wrote. Ruling: `reviews/saves-batch-ruling.md`.

**Built (inventories in saves, GAME-63, review).** `SAVE_SCHEMA` is 5. A saved pawn holds its `Inventory` (`PawnSave::items`: filled slots by string id and slot index, never `ItemId`) and its `Carried` counts. A load fills the live entity's bag over the live layout, in place of what it held: each item into its old slot first, then the rest wherever a pickup would go, so slot kinds, stack limits and the weight capacity hold. What the catalog no longer knows, or the bag has no room for, stays on the entity as `SavedItems::Left`; with no bag or no catalog the whole record is `SavedItems::Waiting`. Both go into the next save, `place_saved_items` tries again, `Restored::items_left` counts the entities, and the load warns once. A save from before schema 5 leaves the live bag alone. A bag that holds an item no catalog names fails the save (`SaveError::Items`). Entities that a streamed cell owns, and dropped pickups, are not covered (GAME-82). Ruling: `reviews/saves-batch-ruling.md`.

**Built (ability target trace, GAME-66, review).** The task `TraceTarget` makes what the owner aims at the activation's target (ruling `reviews/game66-ruling.md`). It looks from `eye_of` when it runs: with an `AimRig` where `solve_aim_with` points, the aim line traced on the task's layers, and otherwise along `look_of`. It casts a ray of `reach_m` and, only when that finds no target, a ball of `radius_m` along the same line, both with `ShotPasses::sweep`, so the owner, its hit zones, its mount and those aboard are passed. The first thing met decides. A target is the entity hit, or the owner of the hit zone, alive, with an `AttributeSet` or a `TagSet`, with all of `required_tags` and none of `blocked_by_tags`. `on_miss` ends the ability (the default), keeps the target, clears it or takes the owner; the cost stays paid. Without physics, a transform or a `PawnInput` it is a miss. `AbilityTaskEvent::Traced(TargetTrace)` tells the logic the target and the point met, after the target is set; `preview_target` runs an ability's first trace and changes nothing. `gameplay.abilities` now declares that it reads physics and transforms, and `CombatPlugin` orders it before `anim.evaluate` and after the vehicles' systems. It traces the live world: predicted abilities and rewinding are GAME-65. Tests: `tests/ability_trace.rs`.

**Built (a save's cost does not grow with the world's history, GAME-83, review).** On the tick a save takes a pointer for each cell that is not live and reads the values of the live entities (`Activation::read_deltas`). `DeltaRead::finish` compares them, and `CapturedSave::finish` encodes, on the save thread. A cell's delta is a `SharedDelta`: encoded once, by the first save after the cell unloads, and copied only when the cell comes back while a save still holds it. A loaded save brings its bytes with it. `CellStore::read_cells` is the store's part, with a default for stores that have only `save_cells`. `bench_save_snapshot` takes 0.35 ms in a container (85 ms before), 0.73 ms with 10,000 stored cells, and 0.68 ms with 40 registered types and four components on each entity. The nightly `gate.perf_save` judges it. Save files are byte for byte as before. Ruling: `reviews/game83-ruling.md`.

**Built (background saves, GAME-60, review).** A requested save costs the tick its capture (`Saves::capture`). A thread of the service's own, `euc-saves`, encodes, compresses and writes it, one save at a time in the order asked. `save_now`, `load_now`, a requested load, `read_slot` and a mission retry wait for the saves asked for their slot. At most four saves wait; a fifth makes the tick wait. Dropping the world, or `Saves::finish`, finishes what waits. With no job workers, as in a browser, or in an ordered job mode, a save is written in its own tick. Ruling: `reviews/game60-ruling.md`. Guide: `docs/guide/saving.md`.

**Done (server bot fill, BEH-10).** `frame_from_intent` writes a `MoveIntent` as the `InputFrame` that `intent_from_frame` reads back, quantised as a client's frame is. `euc_gameplay_net`'s `BotSeatsPlugin` adds `gameplay_net.bot_frames` between `gameplay.bot_controllers` and netcode's first server prediction system: each pawn owned by a server seat gets its bot controller's intent as the seat's frame (`BOT` set, device `Mouse` by default), so netcode's server step moves and fires it as a client's pawn. `seat_bot`, `unseat_bot`, `hand_to_client` and `hand_to_seat` move a pawn between a seat and a client. The server paths that meant "a remote client owns it" by an `Owner` (hitscan rewind, claim judging, unmatched counts, projectile rewind and cover, `NetViews`) skip a seat.

**Done (pushes, ACHT-11).** `pawn_capsule` marks the capsule as a character's (`Collider::character`). `CharacterMovement::pushed_out` is how far the last `step_movement` pushed the pawn out of other characters, summed over the step's moves, and `pushed_by_mover` says it was pushed out of a kinematic door or platform. A push out of level geometry or a dynamic prop is in neither. Both are outputs of the step: the step clears them first, saves leave them out, and the server's motion record reads them and clears them. `euc_gameplay_net`'s motion record reads a networked pawn's feet from its `NetPawn` mirror.

**Done (moving before posing, NETC-20, done).** `gameplay.movement` runs before `physics.pose_colliders`, and `gameplay.hit_zones` between it and `physics.sync_in`. The rule for a game: pose a collider from a pawn (a hit zone, a socket, an attached volume) after `physics.pose_colliders` and before `physics.sync_in`, with `add_system_between`, on every side; then it is posed from the pawn's pose for the tick, whether movement, netcode's server step or a client's follow moved the pawn.

**Done (capped gameplay reads, GAME-50, done).** The `gameplay_*` tools read only `.move.ron` and `.scenario.ron` files of at most 1 MiB, read the canonical path they checked, and do not walk into linked folders.

**Done (checked checkpoint save, GAME-49, done).** A mission retry checks the checkpoint save's mission and checkpoint before it loads it.

**Done (one smoke validity rule, GAME-47, done).** Smoke spawns share one validity rule, with sizes bounded at 100 km, so an invalid one neither blocks nor draws, and the blocking depth uses `det::ln`.

**Done (movement on the tick through `euc_math::det`, GAME-48, done).** Movement, intents, look angles, interaction's view direction, the rotations the tick writes from a yaw and effects' multiply stacking use `det::sin`, `det::cos`, `det::atan2` and `det::pow`, so in strict mode (`math.strict`) predicted and simulated movement are the same bits on every platform; outside it nothing changes. A strict-mode scenario's trace hash is pinned, and a test fails on any platform transcendental in `euc_gameplay`. The tick's rotations from a yaw use `Quat::from_axis_angle`, which is on `det` itself since MATH-14 (done).

**Done (an animation LOD viewer offline, ANIM-22, done).** `GameplayPlugin` inserts a `CameraLodViewer` in every world, so `gameplay.camera` and the frame presenter write the `AnimLodViewer` offline too; it is always on, and a game that wants none removes the `CameraLodViewer`. `gameplay.anim_lod_pin` (`ANIM_LOD_PIN`), between `gameplay.anim_params` and `anim.evaluate`, pins at Full every animated pawn `gameplay.movement` steps (the same `stepped_by_movement` test the step's job list now uses) and every animated character a `HitZoneCollider` is posed from, and removes only the pins it set, when the character stops needing one; a game's own `AnimLodPin` is never touched. It keeps cached queries and scratch lists. `GameplayNetPlugin` inserts `NetworkedAnimLod` on both sides, so the offline pins stand down, and on a server it removes the `CameraLodViewer` (and any `AnimLodViewer`), dedicated or listen; a client keeps its viewer and `gameplay_net.anim_lod_pin` keeps its pins. Since GAME-56 (done) `GameplayPlugin` gives a world already marked `NetworkedAnimLod` no `CameraLodViewer`, so a server has none whichever plugin is installed first, and a steady offline tick of `gameplay.anim_lod_pin` allocates nothing (`anim_lod_pin_alloc`, `a_server_world_that_installs_gameplay_net_first_gets_no_viewer`). Tests: `pinned_characters_simulate_the_same_wherever_the_camera_is`, `a_character_that_loses_its_hit_zones_loses_its_pin_but_a_games_pin_stays` (`euc_gameplay_weapons`), `a_server_world_with_a_camera_gets_no_viewer`, `an_offline_world_with_a_camera_gets_a_viewer_and_pins_its_pawns` (`euc_gameplay_net`) and `the_lod_viewer_follows_the_camera_only_where_a_world_opts_in` (`euc_gameplay`).

**Done (warped vaults, mantles and door approaches, ANIM-24, done).** A warped move plays a root-motion montage on the pawn's graph with `euc_animation`'s `MotionWarp` and owns the pawn as `MovementMode::External` says: `gameplay.warped_moves` (after `gameplay.root_motion`, before `gameplay.movement`) moves it by its root motion each tick with `move_and_slide` at the free settings (no gravity, no ground snap, collision-checked), and `gameplay.movement` turns it by the root motion's yaw. The move ends when its montage stops playing (`Finished`), when it has lost more than `block_tolerance_m` (2 cm) of its motion to collision (`Blocked`: the montage is stopped where the pawn stands, nothing passes through), or when something else takes the pawn (`Interrupted`, such as a respawn); it hands the pawn back `Falling` (with a vault's exit velocity when it finished) and sends `WarpedMoveEnded`. `start_warped_move` starts one and refuses (`WarpRefusal`) a pawn stepped by prediction, one without a graph, an unknown montage or one without root motion, a window outside the clip, and a target the window's level motion cannot reach within `1/max_scale..=max_scale`. Vaults and mantles: a pawn with `TraversalMontages` whose step has just planned a vault or mantle gets a warped move to the plan's landing point (`Mantle::to`) facing the way it vaulted (`gameplay.warped_starts`, after movement and before `physics.pose_colliders`, puts the feet back at the plan's start first); when the warp is refused it keeps the planned path. Uses: an `Interactable` with a `WarpedUse` answers a use with `InteractOutcome::Approaching` and a warped move to `use_stand_point` (`stand_off_m` in front of the handle on the user's side, at the user's feet height, facing the handle); the use acts on the montage's cue notify, or when the montage finishes without one, with the same checks as an immediate use, and a second `Interacted` says what it did (`Refused` when the approach was blocked). A user the warp refuses uses at once, as before. `WarpedMove` is saved with the pawn; a world loaded mid-move has no montage playing, so the move ends on its first tick.

**Done (mount and dismount, ANIM-25, done).** A `Mountable` (on the mount: seats on sockets or joints of its skeleton with an offset, a driving flag and an optional lean; exits as feet points in its frame; the rider's mount and dismount montages; the seat blend) is ridden by a pawn. `start_mount`, or a use of a `Mountable` `Interactable`, takes the first free seat and refuses (`MountRefusal`) a rider that already rides or warps, a predicted rider or mount, a dead mount and a full one. It takes the rider's `Collider` and `RigidBody` off (kept on its `Riding`), so its body leaves the scene, and plays the mount montage as an ANIM-24 warped move (`WarpedMoveKind::Mount`) onto `seat_placement`, the mount's body left out of the move's collision; when the move finishes the rider is seated (`RiderSeat`, and `RiderLean` when the seat has one), stays `MovementMode::External` with foot IK off, and `Mounted` is sent. Without a montage it is seated at once and eases on. A use answers `Approaching`, then `Used` (or `Refused` when the climb was stopped). `gameplay.riders` (after `gameplay.controllers`, before `gameplay.movement`) writes a driving rider's input (bar use) into the mount's `PawnInput`, gets the rider off on a use press, throws it off a mount that is despawned or dead, stands it up where it is when something else takes the pawn (a respawn), and keeps its facing and velocity with the seat and the mount. `request_dismount` takes the asked exit, else the first in order, where a standing capsule dropped from the rider's height lands straight down and overlaps nothing (`dismount_point`; `DismountRefusal::NoSpace` otherwise), takes the seat off and plays the dismount montage warped there (`WarpedMoveKind::Dismount`); the capsule and body come back where it ends, and `Dismounted` is sent. Riders focus and use nothing. Saves keep the seat by the mount's guid (`PawnSave::riding`, written only for riders): a load seats a saved rider on its mount and stands up a live one the save has standing. Replicated mounts are ANIM-26.

**Built (places, GAME-58, done).** `euc_gameplay_topdown::Places<P>` (`places.rs`) keeps one
`P` per place (a game's collision world, chunk cache and ground functions), the active
`PlaceId`, and a transition: `go(to, secs)` or `take_exit(&ExitZone, secs)` starts one (ignored
for the active place, an unknown one, or while one runs), `tick(dt)` returns the `PlaceChange`
(from, to, and the exit's arrival point) once, at the midpoint, when the active place changes,
and `fade()` rises from 0 to 1 and back over it. `ExitZone` is a rectangle with a destination
and an arrival point (`contains`, `find`). Ticks only, no clock; no renderer or iso type.

**Built (places beside a move, GAME-59, done).** `Places::set_active(id)` puts the player in a
place at once (a loaded save, a test) and drops a running transition. `go_to(to, secs, Arrival)`
and `hop(secs, arrive)` move within the active place too: a hop fades and reports a `PlaceChange`
with `from == to` (`is_hop`) at its midpoint. `fade_in(secs)` fades from 1 to 0 with no move (a
first frame, the start of a day). `cancel()` before the midpoint fades back with no change and
returns true; from the midpoint it is too late (false) and the move runs on. `ExitZone` and
`PlaceChange` carry an optional arrival `facing` (radians from +x toward +y) and a game's `u32`
`tag`; `ExitZone::new` builds a zone without them, and `Arrival` carries the same three for
`go_to`.

**Built (script API, SCRIPT-22, done).** `register_script_api` adds the gameplay framework's first script API items to a `TypeRegistry`, all `Experimental`, with the world as host context: `euc_gameplay::damage::health` (the health attribute a `DamageTaker` names), `is_alive` and `revive` (the existing function, marked in place), and `euc_gameplay::attributes::current` and `base` (by attribute index), plus the script types `Attribute`, `AttributeId`, `AttributeModifier` and `ModOp`. Spawn, effects, abilities, inventory and sending damage are not marked yet.

**Built (a shaken camera frame allocates nothing, GAME-54, done).** `frame_rig` takes the `CameraRig` out of the world after its last early return and puts it back through a fresh `get_mut`, instead of cloning it, so a frame with running shakes allocates nothing; a frame whose follow fails (its target despawned) leaves the rig untouched. The rig's output is unchanged. Tests: `present_record_alloc`'s shaken case (600 presented frames with shakes running, one ending inside the run: zero allocations) and `a_rig_whose_target_is_gone_keeps_its_shakes`. Since ANIM-23, `write_anim_params` checks a parameter's kind before it writes, so a movement parameter a graph does not declare costs no allocation. A predicted pawn's `SprintStamina` meter follows the server's `NetSprint`, so a direct refill has no effect until hand-back (stated in its docs); a server-side way to set it is GAME-55.

**Built (a server-side refill of a predicted sprint meter, GAME-55, done).** `SetSprintMeter(Stamina)` sets a pawn's sprint meter before its next step, a pickup's refill say, whether the pawn is predicted or not. It is inserted on the server, or offline. The stepper reads it once, puts the meter in the pawn's `SprintStamina` before the step gates the intent, and removes it: `gameplay.movement` does this for a pawn it steps, and `gameplay_net.pawn` for a predicted pawn. On a predicted pawn the step stores the meter in `NetSprint`, so the owner gets it as a correction like any other server state. A pawn without `SprintStamina` drops the request. A client removes one unread before `gameplay.movement` (`gameplay_net.drop_sprint_requests`), so a request inserted on a client never sets the owner's meter. Writing `SprintStamina.meter` directly still has no effect on a predicted pawn, as its docs say. No wire change. Tests: `euc_gameplay`'s `tests/sprint_stamina.rs` (an exhausted pawn refilled offline sprints on its next step, the request is read once, and a pawn without stamina drops it) and `euc_gameplay_net`'s (an owned pawn's server refill reaches its owner within a round trip on a clean link with exactly one correction, after which the meters agree tick for tick; a bot's refill sets its meter and sends nothing; a request inserted on the owner's client is dropped unread and leaves the meter as it was).

**Built (surfaces, volumes and pushes, GAME-67 and GAME-68, review).** `surroundings` tells movement what a pawn stands on and in. **Surfaces:** the `SurfaceMovement` resource gives each physics `SurfaceType` a `SurfaceResponse`: a speed factor, a grip (the most the feet can change the velocity, m/s²), a jump factor and a bounce. **Volumes:** a `MovementVolume` on a sensor collider's entity carries (`flow`, in the entity's frame), slows, changes jumps and gravity, drags or launches a pawn inside it, growing in with depth when `full_depth_m` is set; volumes that overlap combine in entity order. **Pushes:** a `MovementPush` on the pawn is a steady `flow` or a one-time `impulse` that the game works out, such as wind or a blast. All act on a pawn that walks, slides, falls or swims. Surfaces and volumes add nothing to what an owner is sent, except what is left of a sideways throw (GAME-71): the step works them out from the pawn's position, so an owner predicts them as long as the server and the client hold the same level data; a server's impulse reaches the owner as a correction and a client's own is dropped. A flow that changes with the tick or the place is set from a prediction system. A carried or thrown pawn's motion record is stamped as a discontinuity (`CharacterMovement::moved_by_surroundings`). A world with none of them moves its pawns bit for bit as before. A slide after a long sprint no longer ends on its first tick. Tests: `tests/surroundings.rs` in `euc_gameplay` and `euc_gameplay_net`.

**Built (swimming, diving, breath and throws that carry, GAME-69 and GAME-71, review).** Two movement modes. A pawn swims where water covers `swim_depth` of its standing height: water is a `MovementVolume` with `swim`, or a surface height the game puts in `MovementPush::water` from `WaterQuery`. At the surface it floats at `swim_float` and swims level; crouch dives; under water it goes where it looks, jump rises and crouch sinks. It climbs out over a bank or a dock with jump and over steps by swimming at them, and wades out where the water is shallow. A flow carries it. `Breath` counts seconds under water and leaves what happens at zero to the game. **Throws:** a launch or an impulse carries the pawn for `carry_s`, in which it changes its velocity by no more than `thrown_accel`. **Carried pawns:** `CharacterMovement::carried` is the flow in the velocity; animation parameters and footsteps use `own_velocity()`, and `NetCarried` gives it to clients that do not own the pawn. Movement and throws are predicted; `Breath` is counted on each side and not sent. Tests: `tests/surroundings.rs` in `euc_gameplay` and `euc_gameplay_net`.

**Built (how pawns meet, PHYS-37, review).** `MovementParams` has three more fields: `contact_group`, `contact_same` and `contact_other` say how a pawn meets its own group and everyone else: 0 solid (the default), 1 soft (they push each other apart, at most 1.5 m/s for all neighbours together), 2 walk through. The softer of two pawns' choices holds for both. `MovementParams::pawn_filter` is the filter of a pawn's own moves and probes; shots, cameras and aim still meet every pawn. A change reaches the pawn's capsule on its next step, offline and on a server, and every client through `NetMovementParams`, whose schema hash moved, so a client and a server must be the same build. Before making overlapping pawns solid again, make them soft and wait for `contact_clear`. Physics' side is in [physics](../simulation/physics.md), "A choice per pair".

**Still to do.** Pulling a pawn down a slippery slope. Prone, parachute, freefall, ragdoll and custom movement modes. Prediction and reconciliation. Riding a moving wall or ladder while climbing it. Predicted abilities (GAME-65); active abilities in saves; `bench_ability_activate`. Networked inventories (GAME-62), items of streamed entities and dropped items in saves (GAME-82), grid layouts and streamed containers. Attribute replication. Teams and spectating. A thumbnail in saves. Unloaded cells' deltas compressed in memory. Smoke volumes that drift or that the wind moves (a `SmokeSpawn` is fixed in place). Anti-cheat's visibility policy does not treat smoke as cover, so a wallhack sees through it (anti-cheat Risks). A finished `SightBlocker` stays on its entity until the game despawns it (it no longer counts toward the cap or holds a VFX slot). Networked smoke is drawn only by clients it is relevant to, so its `NetClass` must reach as far as anyone can see it; nothing checks that yet. Loading a save into a running streamed world (a fresh world and partition are needed: GAME-45). A debug check for an authored `Persistent` guid that vanished without a tombstone (a plain `despawn` instead of `destroy`). An entity a load spawns is bare (its guid, `Persistent`, transform, movement and respawn point): it needs a template or prefab reference in the save to come back whole. A walker's noise radius (`movement_noise_radius`) drops to 0 while it is airborne, so anti-cheat's hearing can drop a jumping walker mid-jump; later, carry the last grounded gait radius through a short airborne spell. The session-world commands of the agent surface (`gameplay.spawn_pawn`, `possess`, `movement_trace`, `save` and the rest); `gameplay.run_scenario` covers movement on the standard course only. Pots and stakes are game content and do not live here.

**Built (shooter feel on the follow camera, GAME-70, review).** `CameraParams::feel` (`CameraFeel`) holds five options, all off by default: `StepSmoothing` (the camera catches up with grounded feet over 0.08 s), `LandingDip` (deeper from a faster fall), `KickFeel` (what `CameraRig::kick` may do), `SpeedFov` (wider with speed over the ground, faded out by aim) and `TallScreen` (a least view from side to side, and further back, on a screen taller than it is wide). `CameraRig::update_frame` takes a `CameraFrame` (seconds, shake, the followed thing's `CameraMotion`, the screen's aspect, the motion scale); with no feel its view is bit for bit `update_shaken`'s. The springs and eases use exact solutions, so every frame rate follows one curve. `frame_rig` feeds it the drawn pawn's feet, `CharacterMovement`'s velocity and ground state (a followed body's velocity otherwise) and the `ViewAspect` resource; `ShakeTriggers::kick_on` maps a game's shot event to a `KickAt`. The dip, the kick and the widening are drawn at `ShakeSettings::effective`, so reduced motion turns them off, and a cut clears everything. The camera stops short of a ceiling, a floor or a wall. It writes only the rig and `CameraView`, and allocates nothing a frame.

## Purpose and scope

`euc_gameplay` is the set of reusable game rules every Eucalyptus game builds on: who the players
are, what they control, how characters move, how abilities, damage and weapons work, what can be
picked up and carried, and how a single-player world is saved. It is the layer where competitive
responsiveness meets open-city breadth: the same ability, weapon and movement code must be predicted on
a client at 128 Hz against a server-authoritative simulation, and also drive a 200 km² single
player world with hundreds of interactable systems. Everything is ECS data and systems; there is
no actor class hierarchy.

**In scope**

- Game modes and rules (`GameMode`): match flow state machine, spawn rules, scoring, teams, win conditions; single-player "free roam" mode.
- Player model: `PlayerController` (who is playing, local or remote, human or bot), `Pawn` (what they control), possession and spectating.
- Camera rigs and modes (planned `euc_gameplay_camera`): follow, over-shoulder, first person, vehicle and mount chase; spectator and replay viewer (scrub, free camera) over [replication](../networking/replication.md)'s `ReplayLog`; photo mode (paused world, collision-bounded free camera, HUD hidden).
- Character movement (`CharacterMovement`): walk, sprint, crouch, slide, prone, jump, mantle/vault, climb, ladder, swim, dive, parachute/freefall, ragdoll handoff; predicted and reconciled.
- Abilities, effects and attributes (GAS-class): `Ability`, `GameplayEffect`, `Attribute`, gameplay tags, cooldowns, costs, prediction keys.
- Weapons (`Weapon`): hitscan, projectile and ballistic weapons, fire modes, recoil patterns and spread, attachments, ammo, reload, ADS, melee, throwables.
- Damage model: damage types, hit zones, armour, falloff, friendly-fire rules, death and downed states.
- Inventory and items (`Inventory`, `Item`): stacks, slots, equipment, loot tables, world pickups, containers, shops and economy hooks.
- Interaction system: prompts, focus selection, hold-to-interact, doors, vehicles and mounts enter/exit, NPC talk triggers.
- Mounts: a P4 ridden mount is this crate's `riding` (ANIM-25), on the character controller, with its rider camera and enter/exit. It is no vehicle (`reviews/input10-ruling.md`, B).
- Crime and wanted-heat rules (`ReportIncident`); [population](../game-ai/population.md) runs the response.
- Save/load and persistence (`SaveGame`): single-player world state across a streamed world, checkpoints, autosave; online persistence via data contracts.
- Progression/economy hooks: XP, unlocks, currencies as typed events for [online-services](../networking/online-services.md) and save data.

**Out of scope (owned elsewhere)**

- Widgets and HUD rendering: [ui-runtime](ui-runtime.md) (binds to this crate's ECS data).
- Missions, objectives, dialogue, cinematics: [narrative-cinematics](narrative-cinematics.md). Replay recording: [replication](../networking/replication.md) (`ReplayLog`); this crate only views it.
- Player screenshot files: [renderer](../rendering/renderer.md) writes them to [io-streaming](../assets/io-streaming.md)'s screenshots write mount, on the global `Screenshot` action. Photo mode sets up the shot; it does not link the renderer.
- Sockets, replication mechanics, rollback buffers and lag compensation algorithms: [transport](../networking/transport.md), [replication](../networking/replication.md), [prediction-lag-compensation](../networking/prediction-lag-compensation.md). This crate *declares* what is replicated and predicted.
- Vehicle dynamics and seat data: [vehicles](../simulation/vehicles.md). This crate runs enter/exit and vehicle weapons.
- NPC decision-making: [behavior](../game-ai/behavior.md). NPC brains drive pawns through the same controller interface as players.
- Animation graphs and IK: [animation](../simulation/animation.md). Movement provides parameters; animation provides root motion where used.
- Hit effects and sounds: [vfx](../rendering/vfx.md), [audio-engine](../audio/audio-engine.md) via events (`SpawnVfx`, `SoundEventId` cues).
- Server-side cheat detection: [anti-cheat](../networking/anti-cheat.md) (consumes this crate's validation data).
- Backend persistence storage, matchmaking and economy ledgers: [online-services](../networking/online-services.md).

## What to build

1. **Game mode framework**: `GameMode` trait plus a data-driven `GameModeDef` asset (teams, spawn rules, scoring, timers, win conditions); match state machine (`WaitingForPlayers → Warmup → Live → Overtime → PostMatch`) as an ECS resource; server-only authority, replicated summary.
2. **Player controller**: `PlayerController` component linking a player identity (`PlayerId`), controller kind (`LocalHuman`, `RemoteHuman`, `Bot`, `NpcBrain`), possessed pawn, camera rig, and `InputFrame` source.
3. **Pawn and possession**: `Pawn` component with possession rules and the spectator pawn. Cameras are item 25.
4. **Character movement**: `CharacterMovement` component and a fixed-tick movement pipeline built on physics character-controller primitives; movement modes as a state machine; ground detection, step-up, slope limits, moving platforms; deterministic, allocation-free, predicted.
5. **Advanced traversal**: mantle/vault (forward shape casts against ledge features), climb (authored climb surfaces plus procedural ledges), swim/dive with `WaterQuery`, parachute/freefall with simple aerodynamic model, slide and tactical sprint.
6. **Gameplay tags**: hierarchical interned tags (`State.Stunned`, `Damage.Fire`) with a compact bitset container (`TagSet`) for fast queries in abilities, effects and AI.
7. **Attribute system**: `Attribute` values (base + current) on an `AttributeSet` component (health, armour, stamina, speed multipliers), with ordered modifier aggregation (add, multiply, override) and replication.
8. **Gameplay effects**: `GameplayEffect` assets (instant, duration, infinite, periodic) that modify attributes and grant tags; stacking rules; immunity via tags; predicted application with rollback.
9. **Abilities**: `Ability` assets plus Rust ability systems; activation conditions (tags, costs, cooldowns), phases (activate, commit, active, end, cancel), targeting tasks, prediction keys for client-predicted activation with server confirm/reject.
10. **Weapons framework**: `Weapon` component + `WeaponDef` asset; fire modes (single, burst, auto, charge), hitscan with sub-tick fire time, projectiles (pooled, CCD), ballistics (gravity, drag, bullet drop, travel time, penetration), recoil patterns (deterministic per-shot pattern + seeded noise), spread/bloom, ADS, attachments that modify stats, ammo and reload state machines.
11. **Hit pipeline**: client-side predicted fire (tracers, muzzle, sound immediately) → `HitClaim` sent via netcode → server rewind validation → `HitVerdict` → damage application; single-player uses the same path without the network.
12. **Damage model**: `DamageEvent`-style pipeline (from this crate's `DamageRequest` to applied damage): hit zones from physics collider tags, falloff curves, armour, resistances, downed/revive, death; feeds [destruction](../simulation/destruction.md) via `DamageEvent` for destructibles.
13. **Inventory and items**: `Item` definitions (data), `Inventory` component with slot layouts (grid, list, equipment slots), stacking, weight/capacity, equip/unequip flows; server-authoritative transactions with client prediction for move/equip.
14. **Loot tables**: weighted, nested, seeded tables with rarity tiers and conditions; deterministic from `Rng` streams for replays; world pickups and containers that stream with world cells.
15. **Interaction system**: `Interactable` component with prompt text key, hold duration, conditions; focus selection by view cone + distance + priority; server validation of range and line of sight.
16. **Vehicle and mount usage**: enter/exit animations and validation against [vehicles](../simulation/vehicles.md)' seats (vehicles owns the seat data; `Riding` says who sits where), weapon mounts, input context swap (`euc_input::ControlModes`, INPUT-10), `VehicleInput` writer from `InputFrame` (`VehicleIntent`, feature `vehicles`, INPUT-10). A P4 ridden mount is `riding`'s, on the character controller; how it behaves is game rules on top.
17. **NPC pawn bridge**: NPC brains from [behavior](../game-ai/behavior.md) produce synthetic `InputFrame`s or high-level move/aim/fire commands consumed by the same movement and weapon code as players. A `Drive` request in `BrainActions` (behavior's driver task) becomes `VehicleInput` here, the same writer players use; behavior has no vehicles edge.
18. **Save/load**: `SaveGame` model for single-player: global state (player, inventory, progression, mission flags from narrative), per-cell deltas for streamed world (world-partition records and applies its persistence patch log; this crate stores it), checkpoint and autosave policies, versioned migrations.
19. **Progression and economy hooks**: XP, levels, unlock trees, currencies, as typed events and components; online persistence through [online-services](../networking/online-services.md) data contracts.
20. **Spawn system**: spawn points with scoring (enemy proximity, line of sight, team, recency), drop-in spawning (parachute), respawn waves; streaming-aware (requests cell activation before spawn).
21. **Prediction declarations**: mark predicted components (`#[predicted]`) and replicated components (`#[replicated]`) on all gameplay state, with quantisation hints, so netcode can roll back and replicate them.
22. **Server validation hooks**: per-system validation data for [anti-cheat](../networking/anti-cheat.md) (movement speed envelopes, fire rate, reload timing, interaction range).
23. **Debug and tuning tools**: weapon test range scene, ability timeline visualiser, movement trace recorder, damage log, cvars for every tunable.
24. **Agent surface**: spawn pawns, give items, apply effects, fire weapons, run test scenarios, read damage logs, save/load (see Agent surface).
25. **Camera rigs, spectator, replays and photo mode** (`euc_gameplay_camera`, planned): rigs per mode (on-foot follow and over-shoulder, first person, vehicle and mount chase, death cam) driven by `VehicleDesc` camera hints for vehicles; spectator cameras; a replay viewer (`euc_gameplay_replay`, GAME-77) that seeks and steps a `ReplayReader` from [replication](../networking/replication.md) into a client world, with scrub and a free camera; photo mode (`euc_gameplay::photo`, GAME-75) over a paused single-player world, with a `PhotoMode` resource the HUD hides by and a free camera bounded by a physics sweep and a range the game gives. Kill-cams and race replays use the same viewer.
26. **Crime and wanted heat**: crime definitions and heat rules as data; gameplay reports crimes as `ReportIncident` with location and severity and calls population's `ResponseDispatcher::set_wanted`; [population](../game-ai/population.md) runs the response.
27. **Replication registration for population**: register population's components and the traffic signal phase vector as replicated state, and add a tier-aware `RelevancyPolicy` that reads `PopulationMember.tier`, so [population](../game-ai/population.md) needs no replication edge.
28. **Top-down movement** (`euc_gameplay_topdown`): an eight-way walker, a kinematic arcade car, a dead-zone follow camera and a grid path follower for 2D games, over the tilemap's collision grid and navigation's grid paths. Built (GAME-33, done).

## How it works

### Tick pipeline

All gameplay runs in the fixed `Tick` schedule ([ecs](../core/ecs.md)) as system sets in this
order. On a client the predicted subset re-runs during reconciliation; on the server everything
runs once per tick.

```mermaid
flowchart TB
    IN[GameplaySet::Input<br/>read InputFrame per controller<br/>NPC brain commands] --> MV[GameplaySet::Movement<br/>CharacterMovement modes<br/>physics character sweeps]
    MV --> AB[GameplaySet::Abilities<br/>activate, commit, tasks<br/>prediction keys]
    AB --> WP[GameplaySet::Weapons<br/>fire, recoil, projectiles<br/>HitClaim / hit queries]
    WP --> FX[GameplaySet::Effects<br/>GameplayEffect apply/expire<br/>attribute aggregation]
    FX --> DM[GameplaySet::Damage<br/>DamageRequest to applied damage<br/>death, downed]
    DM --> INT[GameplaySet::Interaction<br/>focus, use, pickups, inventory txns]
    INT --> MODE[GameplaySet::Rules<br/>GameMode scoring, spawns, match state]
    MODE --> OUT[GameplaySet::Output<br/>events: SoundEventId cues, SpawnVfx, DamageEvent, UI data]
```

- Predicted sets (`Movement`, `Abilities`, `Weapons` client-side cosmetic + claims, `Effects`
  for predicted effects) are registered with the netcode's re-simulation schedule; they must be
  pure functions of predicted components, `InputFrame`s and the tick's seeded `Rng` stream.
- `Damage`, `Rules`, inventory transactions and loot rolls are server-authoritative; clients
  only predict cosmetic outcomes (hit markers are shown on `HitVerdict`, not on claim, except in
  single-player and listen-server host where they are immediate).
- `Output` emits events consumed by audio, VFX, UI and narrative; no direct calls into those crates.

### Controllers, pawns and possession

```text
PlayerController (entity)                Pawn (entity)
  player_id: PlayerId                     CharacterMovement, AttributeSet, Inventory,
  kind: LocalHuman|RemoteHuman|Bot|Npc     Weapon(s) as child entities, TagSet,
  input: InputFrame source  ── possesses ──►  ContextStack (on local controller),
  camera_rig: Entity                      Replicated + Predicted markers
```

A controller is persistent for the player's session; pawns come and go (death, vehicles,
spectating). Possession changes are server commands replicated to the owning client, which swaps
its prediction ownership. NPC brains use `ControllerKind::NpcBrain` and write the same
`InputFrame` (or a `PawnCommand` struct converted to one), so movement and weapon code has one path.

### Character movement

Movement is a kinematic character controller on top of physics scene queries, run per pawn per tick:

1. Read `InputFrame` (move axis, view, buttons) and current mode.
2. Mode state machine selects `Walking`, `Sprinting`, `Crouching`, `Sliding`, `Prone`, `Falling`,
   `Mantling`, `Climbing`, `Ladder`, `Swimming`, `Diving`, `Parachuting`, `Freefall`, `Ragdoll`, `Seated`.
3. Compute desired velocity (acceleration/friction model per mode, Quake/Source-style ground
   acceleration with configurable air control).
4. Move with physics `sweep` (capsule): collide-and-slide up to 4 iterations, step-up (≤ 0.45 m
   default), slope limit, ground snapping, moving-platform velocity inheritance.
5. Traversal probes: forward + upward shape casts detect ledges for mantle/vault; climbing uses
   authored `ClimbSurface` tags or ledge features baked by [terrain-foliage](../world/terrain-foliage.md) and [world-partition](../world/world-partition.md) level instances.
6. Write `Transform` (`WorldPos` `f64` for the pawn root; physics works in camera-relative `f32` island space per D11), velocity, mode, and animation parameters (speed, lean, ground normal) for [animation](../simulation/animation.md).

Determinism: no wall-clock reads, fixed `dt` from `TickClock`, deterministic float mode in
replays and tests. Each pawn's movement is independent, so the set runs `par_iter_mut` over pawns.
Root motion from animation is opt-in per mode (mantle, climb transitions) and is sampled from the
`AnimGraphInstance` deterministically so prediction stays exact.

### Abilities, effects and attributes (GAS-class)

```mermaid
sequenceDiagram
    participant C as Client (predicting)
    participant S as Server
    C->>C: TryActivate(Ability, PredictionKey k)
    C->>C: check tags/cost/cooldown, apply predicted effects tagged k
    C->>S: InputFrame + AbilityActivate{ability, k}
    S->>S: validate tags/cost/cooldown at same tick
    alt accepted
        S-->>C: AbilityConfirm{k} (+ authoritative effects replicated)
        C->>C: drop predicted copies tagged k as server state arrives
    else rejected
        S-->>C: AbilityReject{k}
        C->>C: roll back effects tagged k, end ability with Canceled
    end
```

- **Attributes** store `base` and `current`; `current` is recomputed from base plus active
  modifiers in a fixed aggregation order: additive → multiplicative → override (highest priority
  wins). Aggregation is a pure function so rollback is just "restore base + effect list".
- **Effects** are data (`GameplayEffect` assets): duration policy, modifiers, granted tags,
  application/ongoing tag requirements, stacking policy (`Aggregate`, `Refresh`, `Independent` up
  to N), periodic execution. Active effects live in a sparse-set component (`ActiveEffects`) to
  avoid archetype churn.
- **Abilities** are `Ability` assets plus an optional Rust system for custom logic. Activation
  runs as a small state machine with **ability tasks** (wait for input release, wait for anim
  notify, target trace, wait N secs) that are resumable data, not async closures, so they can be
  snapshotted for rollback and saves.
- **Prediction keys** (`PredictionKey(u32)`, scoped per controller) tag everything an activation
  predicts. The server echoes the key. This is the Unreal GAS model, adapted to ECS rollback: on
  reconciliation, predicted effects not confirmed by the server snapshot are removed automatically.
- **Tags** are interned at load (`TagId(u16)`, hierarchical by parent table) and stored as
  `TagSet` bitsets (256 bits inline, overflow to sparse) for O(1) has/has-any/has-all checks.

### Weapons and hit registration

```text
Client tick t (sub-tick s):
  Fire edge at s → Weapon state allows shot → compute shot (origin, dir from the aim solve over
  authoritative view angles + deterministic recoil[pattern_index] + seeded spread) → cosmetic: muzzle VFX, sound,
  tracer immediately → hitscan: local SceneQuery for predicted impact decal →
  HitClaim{tick t, sub_tick s, shot_seq, origin, dir, claimed_target?} via euc_netcode

Server tick:
  LagCompensator rewinds colliders to client's view time (t + s − interp_delay)
  → re-trace the shot with the same seed → HitVerdict{shot_seq, hit/miss, zone}
  → DamageRequest → damage pipeline → replicated results + hit marker to shooter
```

- **Hitscan** uses `SceneQuery::batch_raycast` on the server for all shots in a tick (150 players
  can produce > 1,000 shots per second); claims beyond the lag-compensation window (≤ 250 ms) are
  rejected by [prediction-lag-compensation](../networking/prediction-lag-compensation.md).
- **Projectiles** are pooled entities (sparse `Projectile` component) simulated with CCD sweeps
  each tick; server-authoritative with client-predicted visual copies spawned at fire time and
  reconciled by `shot_seq`. Ballistics: gravity, quadratic drag (`F = -k v|v|`), optional wind
  from [time-weather](../world/time-weather.md) `WindField` for sniper modes, penetration by
  physical material thickness tables.
- **Recoil** is a deterministic per-weapon pattern (list of `(pitch, yaw)` kicks per shot index)
  plus seeded noise from the shot's `Rng` stream; recovery is a critically damped spring on view
  offset. Each shot's kick is deterministic from `(seed, shot_seq)`, so no recoil randomness is
  sent; accumulated recoil is owner-only predicted state, because its recovery depends on when the
  shots were fired. **Resolution (delegated review, 2026-11-07):** this replaces "without sending
  recoil state" (`reviews/game13-expansion-review.md`, R2; GAME-38 builds it).
- **Attachments** are child entities whose `WeaponModifier`s aggregate into a computed `WeaponStats`
  (same additive → multiplicative → override order as attributes), recomputed on change only.

### Damage

`DamageRequest {instigator, target, amount, damage_type: TagId, hit_zone, impulse, source}` →
resistances/armour (effects and attributes) → falloff (curve asset by distance) → zone multiplier
→ apply to `Health` attribute → emit `Damaged`, `Downed`, `Killed` events → destructibles receive
a `DamageEvent` (owned by [destruction](../simulation/destruction.md)). Every application
writes a compact entry to the per-match `DamageLog` (server) for kill feeds, replays and anti-cheat.

### Inventory transactions

Inventories are server-authoritative. A client action (move stack, equip, drop, pickup) is sent as
an `InventoryTxn {txn_id, ops}`; the client predicts the result locally tagged with `txn_id`. The
server validates (ownership, capacity, range for pickups, item existence) and applies atomically;
the replicated `Inventory` replaces the prediction. Loot rolls happen only on the server (or the
single-player world) with `Rng` streams keyed by `(world_seed, container_id, roll_index)` so a
replay reproduces the same loot.

### Save/load in a streamed world

```text
SaveGame
 ├─ header {version, game_version, timestamp, playtime, thumbnail}
 ├─ global: player controller, pawn state, inventory, attributes, progression, mode state
 ├─ narrative: mission/quest state blob (owned by euc_narrative, opaque here)
 └─ cells: CellId → CellDelta {spawned persistent entities, destroyed authored entities,
           changed components on persistent entities (reflect Patch)}
```

- Only entities with `Persistent` are saved. Authored world content is *not* saved; only deltas
  against the cooked cell are, so a save for a 200 km² world stays small (target ≤ 8 MB).
- When a cell loads, [world-partition](../world/world-partition.md) streams authored content and
  applies the cell's persistence patch log before the cell activates. `euc_gameplay_save` only
  stores that log in `cells` and hands it back on load.
- A cell that is not loaded keeps its delta in memory, decoded and with its encoded bytes once a save
  has asked for them (GAME-83). Compressing them is still to do: 1,000 cells of 40 changed entities
  keep 7.9 MB of bytes. Saving compares and encodes the changed cells on the save thread (snapshot
  taken in one sync point, ≤ 2 ms).
- Pawns and the header are versioned by `Migration` steps on the save's JSON, the engine's and then
  the game's (GAME-61); cells and subsystems have versions of their own. A cell's components use
  `euc_reflect` migrations per component; unknown components are kept as opaque
  blobs and reported, never silently dropped.

### Threading and memory

- Movement, effect aggregation and weapon fire are `par_iter_mut` over pawns; damage application
  and inventory transactions are single-threaded per tick in deterministic order (sorted by
  `(target, instigator, shot_seq)`).
- Memory tags: `MemTag::Gameplay`; projectiles and effect instances come from `Pool<T>`.
- Server build (`server` feature) drops cosmetic prediction paths. Client builds keep authority
  code because single-player worlds and listen-server hosts run it; it is disabled at runtime
  whenever the client is connected to a dedicated server.

## Public API sketch

Signatures only. Canonical names: `GameMode`, `PlayerController`, `Pawn`,
`CharacterMovement`, `Ability`, `GameplayEffect`, `Attribute`, `Weapon`, `Inventory`, `Item`, `SaveGame`.

```rust
// ---------- Game modes ----------
/// Implemented per game mode; runs only where the world has authority (server or single-player).
pub trait GameMode: Send + Sync + 'static {
    fn id(&self) -> GameModeId;
    fn on_player_joined(&mut self, ctx: &mut ModeCtx, player: PlayerId);
    fn on_player_left(&mut self, ctx: &mut ModeCtx, player: PlayerId);
    fn choose_spawn(&self, ctx: &ModeCtx, player: PlayerId) -> SpawnDecision;
    fn on_killed(&mut self, ctx: &mut ModeCtx, ev: &Killed);
    fn tick(&mut self, ctx: &mut ModeCtx);              // scoring, timers, transitions
    fn state(&self) -> MatchState;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Reflect)]
pub enum MatchState { WaitingForPlayers, Warmup, Live, Overtime, PostMatch, FreeRoam }

/// Data-driven mode (no Rust needed for common modes).
#[derive(Clone, Debug, Reflect)]
pub struct GameModeDef { pub teams: Vec<TeamDef>, pub spawn: SpawnRules, pub scoring: ScoringRules, pub timers: MatchTimers, pub win: WinCondition }

// ---------- Players and pawns ----------
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Reflect)]
pub struct PlayerId(pub u64); // stable for the session; maps to online identity via euc_online

#[derive(Component, Reflect, Replicated)]
pub struct PlayerController {
    pub player: PlayerId,
    pub kind: ControllerKind,           // LocalHuman, RemoteHuman, Bot, NpcBrain
    pub pawn: Option<Entity>,
    pub team: Option<TeamId>,
    pub camera_rig: Option<Entity>,
}

#[derive(Component, Reflect, Replicated)]
pub struct Pawn { pub controller: Option<Entity>, pub kind: PawnKind /* Character, Vehicle, Spectator, Drone */ }

pub struct Possession<'w, 's> { /* system param, authority only */ }
impl Possession<'_, '_> {
    pub fn possess(&mut self, controller: Entity, pawn: Entity) -> Result<(), GameplayError>;
    pub fn unpossess(&mut self, controller: Entity);
}

/// High-level command form for NPC brains; converted to an InputFrame-equivalent each tick.
#[derive(Clone, Debug, Reflect)]
pub struct PawnCommand { pub move_dir: Vec2, pub look_at: Option<WorldPos>, pub fire: bool, pub ability: Option<AbilityId>, pub stance: Stance }

// ---------- Movement ----------
#[derive(Component, Reflect, Replicated, Predicted)]
pub struct CharacterMovement {
    pub mode: MovementMode,
    pub velocity: Vec3,
    pub ground: Option<GroundHit>,
    pub params: AssetRef<MovementParams>,
    pub mode_time: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Reflect)]
pub enum MovementMode {
    Walking, Sprinting, Crouching, Sliding, Prone, Falling, Mantling, Climbing, Ladder,
    Swimming, Diving, Parachuting, Freefall, Ragdoll, Seated,
}

/// Custom movement modes register here (e.g. wall-run for a specific game).
pub trait MovementModeHandler: Send + Sync + 'static {
    fn mode(&self) -> CustomModeId;
    fn can_enter(&self, ctx: &MoveCtx) -> bool;
    fn step(&self, ctx: &mut MoveCtx, dt: f32) -> MoveOutcome;
}

// ---------- Tags, attributes, effects ----------
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Reflect)]
pub struct TagId(u16);

#[derive(Clone, Default, Reflect)]
pub struct TagSet { /* 256-bit inline + sparse overflow */ }
impl TagSet {
    pub fn has(&self, t: TagId, registry: &TagRegistry) -> bool; // matches children of t
    pub fn has_all(&self, other: &TagSet, registry: &TagRegistry) -> bool;
    pub fn has_any(&self, other: &TagSet, registry: &TagRegistry) -> bool;
}

#[derive(Clone, Copy, Debug, Reflect)]
pub struct Attribute { pub base: f32, pub current: f32 }

#[derive(Component, Reflect, Replicated, Predicted)]
pub struct AttributeSet { /* AttributeId -> Attribute, fixed layout per set asset */ }

impl AttributeSet {
    pub fn get(&self, id: AttributeId) -> Option<Attribute>;
    pub fn set_base(&mut self, id: AttributeId, v: f32);
}

#[derive(Clone, Debug, Reflect)]
pub struct GameplayEffect {
    pub duration: EffectDuration,            // Instant, Duration(secs), Infinite, Periodic{period, duration}
    pub modifiers: Vec<AttributeModifier>,   // op: Add, Multiply, Override; magnitude: const, curve, attribute-based
    pub granted_tags: TagSet,
    pub required_tags: TagSet,
    pub blocked_by_tags: TagSet,
    pub stacking: StackingPolicy,
}

pub struct Effects<'w, 's> { /* system param */ }
impl Effects<'_, '_> {
    pub fn apply(&mut self, target: Entity, effect: AssetRef<GameplayEffect>, ctx: EffectContext) -> Option<ActiveEffectHandle>;
    pub fn remove(&mut self, target: Entity, handle: ActiveEffectHandle);
}

// ---------- Abilities ----------
#[derive(Clone, Debug, Reflect)]
pub struct Ability {
    pub id: AbilityId,
    pub activation_required_tags: TagSet,
    pub activation_blocked_tags: TagSet,
    pub cost: Option<AssetRef<GameplayEffect>>,
    pub cooldown: Option<AssetRef<GameplayEffect>>,
    pub net_policy: AbilityNetPolicy,        // LocalPredicted, ServerInitiated, ServerOnly, LocalOnly
    pub tasks: Vec<AbilityTaskDesc>,         // data tasks; custom logic via AbilityLogic
}

/// Optional custom logic for an ability; must be deterministic for predicted abilities.
pub trait AbilityLogic: Send + Sync + 'static {
    fn on_activate(&self, ctx: &mut AbilityCtx);
    fn on_task_event(&self, ctx: &mut AbilityCtx, ev: AbilityTaskEvent);
    fn on_end(&self, ctx: &mut AbilityCtx, reason: EndReason);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Reflect)]
pub struct PredictionKey(pub u32);

pub struct Abilities<'w, 's> { /* system param */ }
impl Abilities<'_, '_> {
    pub fn try_activate(&mut self, owner: Entity, ability: AbilityId) -> Result<PredictionKey, ActivationFailure>;
    pub fn cancel(&mut self, owner: Entity, ability: AbilityId);
}

// ---------- Weapons ----------
#[derive(Component, Reflect, Replicated, Predicted)]
pub struct Weapon {
    pub def: AssetRef<WeaponDef>,
    pub stats: WeaponStats,          // aggregated from def + attachments
    pub state: WeaponState,          // Idle, Firing, Reloading, Equipping, Charging
    pub ammo_in_mag: u16,
    pub shot_seq: u32,               // drives recoil index and RNG stream
    pub recoil: RecoilState,
}

#[derive(Clone, Debug, Reflect)]
pub struct WeaponDef {
    pub fire_mode: FireMode,         // Single, Burst{n}, Auto, Charge{secs}
    pub rpm: f32,
    pub delivery: Delivery,          // Hitscan{range}, Projectile{speed, gravity_scale, drag, inherits}, Melee{arc}
    pub damage: DamageProfile,       // base, falloff curve, zone multipliers, penetration
    pub recoil_pattern: AssetRef<RecoilPattern>,
    pub spread: SpreadModel,
    pub mag_size: u16,
    pub reload: ReloadTimings,
    pub attachment_slots: Vec<AttachmentSlot>,
}

pub struct Weapons<'w, 's> { /* system param */ }
impl Weapons<'_, '_> {
    /// Called from gameplay input systems with the sub-tick of the fire edge.
    pub fn fire(&mut self, weapon: Entity, sub_tick: SubTick) -> FireResult;
    pub fn reload(&mut self, weapon: Entity) -> bool;
}

// ---------- Damage ----------
#[derive(Clone, Debug, Reflect)]
pub struct DamageRequest {
    pub instigator: Option<Entity>,
    pub target: Entity,
    pub amount: f32,
    pub damage_type: TagId,
    pub hit_zone: HitZone,
    pub impulse: Vec3,
    pub source: DamageSource,   // Weapon{shot_seq}, Effect, Environment, Fall, Vehicle
}

pub struct Killed { pub victim: Entity, pub killer: Option<Entity>, pub source: DamageSource }

// ---------- Inventory and items ----------
#[derive(Clone, Debug, Reflect)]
pub struct Item {
    pub id: ItemId,
    pub name: LocKey,               // euc_reflect's key; ui-runtime resolves the text
    pub category: TagId,
    pub max_stack: u32,
    pub weight: f32,
    pub equip: Option<EquipDef>,    // weapon, armour, gadget
    pub use_ability: Option<AbilityId>,
}

#[derive(Component, Reflect, Replicated)]
pub struct Inventory { pub layout: AssetRef<InventoryLayout>, /* slots, stacks */ }

pub struct InventoryTxn { pub txn_id: u32, pub ops: SmallVec<[InventoryOp; 4]> } // Move, Split, Equip, Drop, Pickup, Consume

pub struct Inventories<'w, 's> { /* system param */ }
impl Inventories<'_, '_> {
    pub fn submit(&mut self, owner: Entity, txn: InventoryTxn) -> Result<(), InventoryError>; // predicted on client
    pub fn give(&mut self, owner: Entity, item: ItemId, count: u32) -> Result<(), InventoryError>; // authority only
}

pub trait LootTable: Send + Sync { fn roll(&self, rng: &mut Rng, ctx: &LootCtx, out: &mut SmallVec<[(ItemId, u32); 8]>); }

// ---------- Interaction ----------
#[derive(Component, Reflect, Replicated)]
pub struct Interactable { pub prompt: LocKey, pub hold_secs: f32, pub range_m: f32, pub required_tags: TagSet, pub action: InteractAction }

// ---------- Save/load ----------
#[derive(Component, Reflect, Default)]
pub struct Persistent; // a marker: a save keys the entity by its EntityGuid (GAME-31)

#[derive(Clone, Debug, Reflect)]
pub struct SaveGame {
    pub header: SaveHeader,
    pub global: GlobalSaveState,
    pub subsystems: Vec<(SubsystemKey, Vec<u8>)>,   // e.g. "narrative" blob, versioned by owner
    pub cells: Vec<(CellId, CellDelta)>,
}

/// L4 peers (narrative) implement this to contribute opaque, versioned blobs. Lower layers cannot
/// implement it, so this crate wraps population's `PopulationSave` and destruction's `CellDestructionState`.
pub trait SaveParticipant: Send + Sync + 'static {
    fn key(&self) -> SubsystemKey;
    fn version(&self) -> u32;
    fn save(&self, world: &World) -> Result<Vec<u8>, SaveError>;
    fn load(&self, world: &mut World, version: u32, data: &[u8]) -> Result<(), SaveError>;
}

pub struct Saves<'w> { /* system param, authority only */ }
impl Saves<'_> {
    pub fn request_save(&mut self, slot: SaveSlot, kind: SaveKind /* Manual, Auto, Checkpoint */) -> SaveTicket;
    pub fn request_load(&mut self, slot: SaveSlot) -> LoadTicket;
}

// ---------- Errors ----------
#[derive(thiserror::Error, Debug)]
pub enum GameplayError {
    #[error("entity {0:?} is not a pawn")]
    NotAPawn(Entity),
    #[error("no authority for this operation in world {0:?}")]
    NoAuthority(WorldId),
    #[error("asset {0:?} invalid: {1}")]
    InvalidAsset(AssetId, String),
    #[error("save error: {0}")]
    Save(#[from] SaveError),
}
```

> **Resolution (delegated review, 2026-10-29).** A save's entity identity is the entity's `EntityGuid`, not a second id. `Persistent` stays the opt-in marker for "saved", and its `save_id` is retired in GAME-31. Saves match entities with `World::guid_entity`. Persistent entities spawned in play get runtime guids from `GuidMinter`, whose state the save carries.

`LocKey(u64)` and its `const` hash come from [reflection](../core/reflection.md) (`euc_reflect`), so this
crate stores keys with no [ui-runtime](ui-runtime.md) edge; ui-runtime owns the string tables and lookup. `Replicated` and `Predicted` derive attributes are owned by
[replication](../networking/replication.md) and [prediction-lag-compensation](../networking/prediction-lag-compensation.md)
(`Replicated` attribute and `PredictedComponent`).

## Data formats and schemas

All definitions are `euc_reflect` types authored as RON assets (or in the editor), cooked to binary.

| Asset | Contents | Notes |
|---|---|---|
| `GameModeDef` (`.mode`) | Teams, spawn rules, scoring, timers, win conditions | Common modes need no Rust |
| `MovementParams` (`.move`) | Per-mode speeds, accelerations, friction, air control, step height, slope limit, mantle heights | Hot-reloadable; changes in a live match require server push |
| `TagRegistry` (`tags.ron`) | Hierarchical tag list | Stable `TagId` assignment sorted by name; adding tags never renumbers existing ones (append + redirect table) |
| `AttributeSetDef` | Attribute IDs, defaults, clamps | Fixed layout for compact replication |
| `GameplayEffect` (`.effect`) | See API | Curves via `euc_math::Spline` |
| `Ability` (`.ability`) | See API; task graph | Visual editing via graph-tools (studio) |
| `WeaponDef` (`.weapon`), `RecoilPattern` (`.recoil`), `AttachmentDef` | Stats, delivery, patterns | Recoil authored in a pattern editor |
| `Item` (`.item`), `InventoryLayout`, `LootTable` (`.loot`) | Items, slots, weighted entries | Loot tables reference items by `ItemId` |
| `DamageProfile`, falloff curves, `HitZone` map per skeleton | Damage data | Hit zones keyed by physics collider tags |

- **Network messages** (carried by [prediction-lag-compensation](../networking/prediction-lag-compensation.md) and [replication](../networking/replication.md) RPCs): `AbilityActivate {ability: u16, key: u32}`, `AbilityConfirm/Reject {key}`, `InventoryTxn {txn_id, ops}`, `InventoryTxnResult {txn_id, ok}`, `HitClaim`/`HitVerdict` (owned by netcode; this crate fills `weapon` (the weapon's `NetEntity`), `sub_tick` and `shot_index`, the low 16 bits of `shot_seq`).
- **Replicated component quantisation**: attributes 16-bit fixed point per set definition (range from clamps); movement velocity 3 × 12 bits; mode 4 bits; weapon ammo 10 bits; tags via changed-bits delta.
- **`SaveGame` file (`.msav`)**: `{magic "MSAV", format u16, schema u32, stored length u64, game_schema u32}`, then independent zstd frames of 64 KiB chunks over one payload: a JSON head (`{game_version, timestamp, playtime_secs, kind}`, the global part, and the length of every section), then each subsystem's bytes (key, version) and each cell's (`CellId`, entity patches) as they are. A `thumbnail_jpeg` is not built. Checksummed with blake3 (a trailing hash of everything before it); committed atomically through [platform](../core/platform.md) `write_atomic`, which owns save storage (the user save folder on PC, the platform container and cloud sync on consoles).
- **`DamageLog` (server)**: per-match ring of `{tick, instigator, target, amount, type, zone, shot_seq}`, flushed into the replay log.
- **CVars owned**: `gameplay.move.*` (overrides per mode for tuning), `gameplay.weapons.debug_draw`, `gameplay.save.autosave_interval_secs` (300), `gameplay.abilities.max_pending_predictions` (32), `gameplay.projectiles.max_active` (4096 client, 16384 server), `gameplay.interaction.focus_cone_deg` (25).

## Integration points

| Module | Gameplay consumes | Gameplay provides |
|---|---|---|
| [ecs](../core/ecs.md) | Schedules, queries, commands, events, sparse storage, snapshots | All gameplay components and system sets (`GameplaySet::*`) |
| [reflection](../core/reflection.md) | `Reflect`, `Migration`, `Patch`, `CVar<T>` | Schemas for all gameplay assets and components |
| [math](../core/math.md) | `WorldPos`, `Transform`, `Rng` (stream splitting), `Spline` | — |
| [input](input.md) | `Actions<A>`, `InputFrame`, `SubTick`, `ContextStack` | `AimAssist` implementation; context push/pop |
| [physics](../simulation/physics.md) | `SceneQuery` (`sweep`, `raycast`, `overlap`, `batch_raycast`), character-controller primitives, `Collider::user_tag` for hit zones (returned in every `RayHit`), `CollisionEvent` | Impulses on hit, ragdoll requests |
| [animation](../simulation/animation.md) | `AnimGraphInstance` parameters, root motion, notifies (footstep, reload frames) | Movement parameters, ability montage requests, ragdoll handoff |
| [vehicles](../simulation/vehicles.md) | `Vehicle` component, `VehicleTelemetry`, seats, camera rig hints in `VehicleDesc` | `VehicleInput` from the driver's `InputFrame` or an NPC's `Drive` request; seat requests |
| [destruction](../simulation/destruction.md) | `DestructibleComponent`, `DestructionEvent`s, `CellDestructionState` for `SaveGame` | `DamageEvent` from weapon/explosion hits; save/load hooks |
| [navigation](../game-ai/navigation.md) | `Crowd::desired_velocity` for NPC `CharacterMovement`; `NavLink` traversal requests | Link traversal (vault, ladder, door) and its completion events |
| [behavior](../game-ai/behavior.md) | `BrainActions` (converted to `PawnCommand`; a `Drive` request becomes `VehicleInput`) | `ActionOutcome` events, registered `BrainActionProvider`s; weapon, footstep, explosion and horn sounds as audio's `GameplayLoudness` only (behavior builds `Stimulus` from it); damage as `Stimulus`; pawn state, `TagSet`, attributes |
| [population](../game-ai/population.md) | `ResponseDispatcher::set_wanted`; `PopulationSave` and notable-agent records for `SaveGame`; `PopulationMember.tier` for relevancy | Crime and wanted-heat rules and crime events (`ReportIncident`); `SaveGame` storage; replication registration of population components |
| [world-partition](../world/world-partition.md) | `CellActivated`/`CellDeactivated` events, `CellId`, `StreamingSource`, the persistence patch log | Player pawns registered as streaming sources; the stored patch log handed back on load |
| [time-weather](../world/time-weather.md) | `WindField` sample | — |
| [environment](../rendering/environment.md) | `WaterQuery` (from `euc_env_water`) for swim and dive | — |
| [replication](../networking/replication.md) | `Replicated` attribute, `Rpc`, `Authority`, `RelevancyPolicy`, `ReplayReader` (`seek`, `step_into`) for the replay viewer | Replicated declarations, relevancy hints (team visibility for fog-of-war); population's components and the signal phase vector registered as replicated state; a tier-aware `RelevancyPolicy` over `PopulationMember.tier` |
| [prediction-lag-compensation](../networking/prediction-lag-compensation.md) | `PredictedComponent`, `InputHistory`, `LagCompensator`, `HitClaim`, `HitVerdict`, `HitResolved` events, `Reconciler` | Predicted system sets for re-simulation; hit claim fields |
| [audio-engine](../audio/audio-engine.md), [vfx](../rendering/vfx.md) | `SoundEventId` (from `euc_audio_types`) | `SoundEventId` cues and, in client builds, `SpawnVfx` events from `GameplaySet::Output`, including the bridge that turns animation notifies into `SpawnVfx` (next to the destruction and vehicle bridges); replicated cosmetic events carry a stable `event_id: u64` for VFX seeding |
| [ui-runtime](ui-runtime.md) | — | ECS components and events that HUD binds to (health, ammo, inventory, kill feed, prompts), and the `PhotoMode` resource that hides the HUD |
| [scripting](scripting.md) | — | Host API surface (spawn, effects, abilities, inventory, damage) exported via `euc_reflect` |
| [narrative-cinematics](narrative-cinematics.md) | `SaveParticipant` implementation | Gameplay events (killed, item acquired, entered area), pawn control for cinematics, authority-only `Inventories::give` for quest item grants |
| [anti-cheat](../networking/anti-cheat.md) | — (neither depends on the other: gameplay stays net-free, `euc_gameplay_net` publishes netcode's `ValidationLimits` and `NetValidation`, and anti-cheat reads them, GAME-14) | Read-only validation data anti-cheat's `ServerValidator`s consume: movement envelopes per mode, fire-rate limits from `WeaponStats`, interaction ranges, `DamageLog` |
| [online-services](../networking/online-services.md) | — (no crate edge either way) | Progression/economy events and inventory state, which the dedicated server binary translates to `MatchResult` and `InventorySnapshot` |
| [engine-mcp](../ai-tooling/engine-mcp.md) | `AgentSurface` | `gameplay.*` commands |

**Interface requests**

- [prediction-lag-compensation](../networking/prediction-lag-compensation.md): answered. `Reconciler::discard_tagged` removes predicted entries tagged with a `PredictionKey`, and `HitClaim` carries `weapon`, `sub_tick` and `shot_index`.
- [physics](../simulation/physics.md): answered. `Collider::user_tag` is returned in every `RayHit` with the physical material, so `batch_raycast` gives the hit zone in one result.

## Performance budgets

Server figures for a 150-participant session at 128 Hz on the dedicated-server reference VM (README §2.1); client
on console baseline.

| Metric | Target | Hard limit | How measured |
|---|---|---|---|
| Server gameplay tick total (all `GameplaySet`s), 150-participant session + 300 NPCs | ≤ 2.0 ms | 3.0 ms (of README's 6 ms server tick) | `bench_server_150_tick`, server telemetry |
| Character movement per pawn per tick | ≤ 6 µs | 12 µs | `bench_movement_1000` |
| Client prediction re-simulation, 8 ticks of local pawn + abilities + weapon | ≤ 0.4 ms | 0.8 ms | `bench_resim_8` |
| Hitscan validation per shot (rewind owned by netcode excluded) | ≤ 3 µs | 8 µs | `bench_hitscan_batch` |
| Active projectiles server | 16k at ≤ 0.6 ms per tick | 1.0 ms | `bench_projectiles` |
| Effect aggregation, 1,000 entities × 8 active effects | ≤ 0.2 ms | 0.4 ms | `bench_effects` |
| Ability activation (check + commit) | ≤ 2 µs | 5 µs | `bench_ability_activate` |
| Inventory transaction validate + apply | ≤ 5 µs | 15 µs | `bench_inventory_txn` |
| Single-player gameplay tick (2,000 active NPC pawns near player, 60 Hz) | ≤ 2.5 ms worker time | 3.5 ms; critical-path share 0.8 ms with scripting and input (README §2.3) | `bench_city_tick` |
| Save snapshot (sync point) | ≤ 2 ms | 4 ms | `bench_save_snapshot` |
| Recording a game without a network, added to a tick (16 driven cars, 40 pawns on foot, 40 registered types) | ≤ 0.15 ms | 0.4 ms | `bench_session_record` |
| Save file size (flagship, 50 h playthrough) | ≤ 8 MB | 32 MB | save size telemetry |
| Load: apply cell delta on cell activation | ≤ 0.3 ms per cell | 1 ms | streaming trace |
| Fire-to-cosmetic-feedback latency (muzzle flash, sound) | same tick as fire edge | +1 tick | latency markers |
| Allocations in movement, weapons and effects hot paths | 0 | 0 | allocation-counting tests |

## Open-source starting points

There is no Rust crate that provides a production gameplay framework at this level, so most of
this crate is in-house. The table lists what we borrow and the references we design from.

| Crate / library | Version line | Tier | What we use it for | Limits at our scale | How we improve or replace it, and why |
|---|---|---|---|---|---|
| Unreal Gameplay Ability System (study, not code) | UE5 docs | Reference | Model for abilities, effects, attributes, tags, prediction keys | C++/UObject based; proprietary licence, so no code reuse | Reimplement the concepts on ECS with rollback-friendly data tasks instead of latent async actions |
| `bevy_tnua`, `bevy_rapier` character controller (study) | latest stable | Reference | Ideas for floating character controllers and slopes | Bevy-coupled; not deterministic across our physics | In-house kinematic controller over `euc_physics` queries from P1 |
| Quake III / Source movement (GPL / SDK study, design only) | — | Reference | Ground/air acceleration feel, strafe behaviour | GPL code cannot be used; study the published maths only | Write our own from first principles; feel is tuned by data |
| `rapier3d` (inside [physics](../simulation/physics.md)) | latest stable | 0 (via physics) | Sweeps and queries for movement and hitscan in P1–P3 | Physics module's concern | Movement only uses `SceneQuery`; swapping physics backends does not touch this crate |
| `rand_pcg` / `rand_xoshiro` (via `euc_math::Rng`) | latest stable | 0 | Seeded streams for recoil, spread and loot | None | Keep behind `Rng` |
| `smallvec`, `arrayvec`, `bitflags` | latest stable | 0 | Inline storage for tags, modifiers, ops | None | Keep |
| `zstd`, `blake3` | latest stable | 0 | Save compression and checksums | None | Keep |
| `proptest`, `criterion`/`divan` | latest stable | 0 | Property tests and benches | Test-only | Keep |

Licences: each Tier 0 crate here offers MIT or Apache-2.0, except `zstd`, which is decided
(BSD-3-Clause, IO-05) and used only through `euc_compress`. GPL engines are studied for design ideas only;
no code, comments or data are copied (agents must be told this explicitly, see traps).

## Everything needed to be fully operational

- **Lower-layer prerequisites**: physics `SceneQuery` with batched raycasts and collider tags; netcode `PredictedComponent`, `Reconciler`, `LagCompensator`, `HitClaim`/`HitVerdict`; replication attributes; world-partition cell events; animation parameter API.
- **Default content library**: template game modes (team session, free roam), default movement params for third-person and first-person, a starter weapon set (pistol, SMG, rifle, shotgun, sniper, launcher, grenade, melee) with recoil patterns, starter effects (heal, damage over time, speed boost, stun), starter item and loot tables.
- **Test levels**: weapon range (distance markers, moving targets, penetration walls), movement gym (steps, slopes, ledges at every mantle height, water, climb walls, moving platforms), ability arena, inventory sandbox, a save/load stress map spanning 64 cells.
- **Editor tools** (in editor crates, using this crate's agent surface): ability timeline editor and visualiser, effect inspector on selected entities, recoil pattern editor with spray preview, loot table simulator (10k rolls histogram), movement trace recorder/scrubber, damage log viewer, game mode rule editor.
- **Bots**: [verification](../ai-tooling/verification.md) playtest bots that exercise movement, weapons and inventory through `InputSource` (no special hooks).
- **Docs**: designer guide (make a weapon, an ability, a game mode with no Rust), rustdoc with examples, `AGENT.md` with invariants.
- **CI gates**: unit, property, determinism, prediction-consistency, perf benches, save migration tests.

### Definition of done (S at P1, v1 at P2, v2 at P5)

- [ ] P1 (S): a game mode and a saved result behind the final API. Scores and currencies are game content, not this crate.
- [ ] P2: `PlayerController`, `Pawn`, the feel-spec movement modes (walk, jump, vault, climb, ladder, slide), checkpoints and save/load.
- [ ] P3: weapons framework (hitscan, projectiles, recoil) for the P3 mission's melee and ranged weapons; damage; prediction keys; full hit pipeline via netcode; the mission's fail and retry; all budgets at hard-limit level at 16 players.
- [ ] P4: a ridden mount and enter/exit (GAME-15), race rules (GAME-74) and photo mode (GAME-75); P4m: seats over the network (GAME-73) and the race replay viewer (GAME-77).
- [ ] P5: items and inventory, interaction system, crime and wanted heat, world-state saves.
- [ ] Prediction-consistency test passes (client prediction equals server result for honest input).
- [ ] Every asset type editable in the editor inspector and creatable through the agent surface.
- [ ] Designer guide walkthrough completed by a non-programmer reviewer without Rust.

v3 (P7) adds: 150-participant and 2,000-NPC budgets at target, streamed-world saves for 200 km²,
online persistence contracts.

## Testing and acceptance criteria

| Kind | What | Pass threshold |
|---|---|---|
| Unit | Movement modes and transitions, attribute aggregation order, effect stacking, tag hierarchy queries, ability phases, inventory ops, loot weights | All variants covered; line coverage ≥ 85% |
| Property | Attribute aggregation equals a naive reference model for random modifier sets | Zero divergences, 50k cases |
| Property | Inventory: random txn sequences never duplicate or lose items (conservation), never exceed capacity | Zero violations, 50k cases |
| Property | Loot tables: empirical distribution over 1M rolls matches declared weights | χ² test p > 0.01 |
| Determinism | 10k-tick scripted match (bots, weapons, abilities) replayed with 1 and 14 workers | Identical state hashes every tick |
| Prediction consistency | Client predicts with recorded inputs; server runs authoritative; compare predicted components at each confirmed tick with zero simulated latency and no loss | Bit-identical for movement, attributes, weapon state |
| Misprediction rate | 16-player bot match at 100 ms RTT, 1% loss | ≤ 0.5% of ticks reconcile local pawn by > 1 cm |
| Hit registration | Scripted shooter vs strafing target at 0–250 ms RTT with jitter | ≥ 99% of client-visible hits confirmed by server; zero hits confirmed beyond rewind window |
| Golden | Movement traces in the movement gym (positions per tick) | Match approved goldens within 1 mm |
| Golden | Weapon spray patterns (first 30 shots, fixed seed) | Exact match |
| Save/load | Round-trip every persistent component; load saves from all previous schema versions (migration corpus) | Equal by reflection compare; 100% of corpus loads |
| Save stress | Save during heavy streaming (driving at 300 km/h) | No hitch > 2 ms on main thread; save valid |
| Fuzz | `InventoryTxn` and `AbilityActivate` decode/validation, `.msav` parsing | 1 CPU-hour nightly, zero panics |
| Perf | Bench suite in Performance budgets | Hard limits block merge; > 5% regression blocks unless approved |
| Soak | 1-hour 150-participant city session with bots on a dedicated server (the P6 soak) | No budget violations, no memory growth > 1% after warm-up |

## Implementing with AI

### Task slicing (in order)

1. **API skeleton** for all sub-crates (`euc_gameplay`, `_abilities`, `_weapons`, `_save`). Gate: compiles; `xtask check-deps` passes.
2. **Controllers, pawns, possession, game mode (data-driven)**. Context: ECS, input specs. Gate: P1 sample mode runs.
3. **Movement core** (walk, sprint, crouch, jump, fall) on physics sweeps. Gate: movement gym goldens, perf.
4. **Tags and attributes**. Gate: aggregation property test.
5. **Effects**, then **abilities with data tasks** (two tasks). Gate: unit + determinism.
6. **Interaction, items, inventory, loot** (one task each). Gate: conservation property test.
7. **Damage pipeline and hit zones**. Gate: unit + golden damage scenarios.
8. **Save/load with cell deltas** (needs world-partition events). Gate: round-trip + migration corpus + stress.
9. **(P3) Prediction declarations and prediction keys**, paired with the netcode owner. Gate: prediction-consistency test.
10. **(P3) Weapons framework**: hitscan → recoil/spread → projectiles/ballistics → attachments (four tasks). Gate: spray goldens, hit-registration test.
11. **(P3) Anti-cheat validation data**, then the **spawn system** (P5). Gate: bot matches.
12. **Advanced traversal**: vault, climb, ladder and slide at P2 (feel spec); vehicle enter/exit and a ridden mount at P4; swim/dive and parachute/freefall when a phase needs them (one task each).
13. **Editor tools** (editor crates), **designer guide** (docs task reviewed by a human designer).
14. **Cameras** (`euc_gameplay_camera`): follow rigs at P2; photo mode at P4 and the race replay viewer at P4m; spectating a race at P6. Gate: camera goldens per mode and a replay seek test.

### Context to give agents

- This doc; ECS and reflection API sections; input `InputFrame`/`Actions<A>`; physics `SceneQuery`;
  netcode `PredictedComponent`/`Reconciler`/`LagCompensator` sections for any predicted feature;
  world-partition cell lifecycle for saves; the test level descriptions above.

### Invariants to put in every prompt

1. Predicted systems are pure functions of predicted components, `InputFrame`s and seeded `Rng` streams; no wall clock, no `HashMap` iteration, no reading non-predicted mutable state.
2. Authority-only effects (damage, loot, inventory commit, scoring) never run on a client connected to a dedicated server.
3. Every gameplay component derives `Reflect` and declares replication and prediction explicitly (even if "not replicated").
4. Attribute aggregation order is additive → multiplicative → override, always.
5. Inventory operations conserve items (no duplication, no loss) and are atomic per transaction.
6. Movement, weapons and effects hot paths do not allocate.
7. NPCs and players share the same movement and weapon code path.
8. Saves contain only `Persistent` entities and deltas; never authored cell content.
9. No GPL code, comments or data copied from studied engines.

### Known traps for agents

- Implementing ability logic as `async` closures (cannot be snapshotted or rolled back).
- Using `Time::now()` for cooldowns instead of tick counts from `TickClock`.
- Applying damage on the client "for responsiveness" (only cosmetic feedback is predicted).
- Rolling recoil with an unseeded RNG (client and server diverge).
- Copying Source/Quake movement code from memory (GPL); write from the described maths.
- Saving the whole world instead of deltas; performance and file size blow up at P5+.
- Assigning `TagId`s by registration order (renumbers when tags are added).
- Making hit validation depend on client-reported hit position rather than server re-trace.

### Human review required

- Weapon and movement feel changes for shipped modes (game design sign-off).
- Prediction/authority boundaries (networking area).
- Save format and migration changes (player data safety).
- Economy and progression rules that touch real-money or persistent online items.

## Agent surface

Registered under `gameplay.`. Mutating commands need `world.write`; `gameplay.run_scenario` also
needs `session.manage`. All are audited. Commands work in headless sessions and PIE worlds.

| Command | Input | Output | Side effects |
|---|---|---|---|
| `gameplay.list_modes` / `gameplay.mode_state` | `{world}` | Modes / `{state, scores, timers}` | None |
| `gameplay.set_mode` | `{world, mode_asset}` | `{ok}` | Restarts match in world |
| `gameplay.spawn_pawn` | `{world, controller_kind, pawn_template, at?: WorldPos, team?}` | `{controller, pawn}` | Spawns |
| `gameplay.possess` | `{world, controller, pawn}` | `{ok}` | Possession change |
| `gameplay.give_item` | `{world, owner, item, count}` | `{ok, inventory}` | Inventory change |
| `gameplay.apply_effect` | `{world, target, effect_asset, level?}` | `{handle}` | Effect applied |
| `gameplay.activate_ability` | `{world, owner, ability}` | `{result, prediction_key?}` | Ability runs |
| `gameplay.fire_weapon` | `{world, weapon, shots, aim_at?: WorldPos}` | `{shots: [{hit, target, zone, damage}]}` | Fires (via injected input) |
| `gameplay.damage_log` | `{world, since_tick?, entity?}` | `[DamageLog entry]` | None |
| `gameplay.attributes` | `{world, entity}` | `{attributes, tags, active_effects}` | None |
| `gameplay.movement_trace` | `{world, pawn, ticks}` | Per-tick position, velocity, mode | Records |
| `gameplay.simulate_loot` | `{table, rolls, seed}` | Histogram | None |
| `gameplay.save` / `gameplay.load` | `{world, slot}` | `{ok, size_bytes, hash}` | Writes/reads save |
| `gameplay.validate_assets` | `{asset_kinds?}` | Findings (missing refs, invalid curves, tag typos) | None |
| `gameplay.run_scenario` | `{scenario_asset, seed}` | Pass/fail with assertions report | Runs headless scenario |

Invariants exposed: the nine invariants from "Implementing with AI".

## Evolution path

| Version | Phase | Contents | Trigger to move on |
|---|---|---|---|
| v1 | P2–P4 | P2: controllers, pawns, data-driven modes, the feel-spec movement modes, checkpoints, saves. P3: weapons and hit pipeline, attributes/damage, prediction keys, anti-cheat data. P4: a ridden mount and enter/exit, vehicle seats, race rules and photo mode; P4m: networked seats and the race replay viewer | P5 city needs inventory, interaction and world-state saves |
| v2 | P5–P6 | Inventory, interaction, crime and wanted heat, world-state saves, abilities/effects, spawn system, NPC pawn bridge at city scale; P6 session join and leave, crew seats, spectating a race, replication registration of population | P6 150-participant server budget or 2,000-NPC single-player budget missed |
| v3 | P7 | SIMD/batched movement for crowds of pawns, server batch hit validation, online persistence, live-tunable weapon balance via [telemetry-liveops](../build-ops/telemetry-liveops.md) remote config, agent-generated game modes from natural-language specs | — (10-year target) |

10-year notes: agents will generate new abilities, weapons and modes as data from designer
prompts. The data-first design (assets over Rust) and `gameplay.validate_assets` +
`gameplay.run_scenario` exist so those generated assets can be verified without human playtesting.

## Risks and open questions

- **GAS-style complexity overwhelms designers.** Mitigation: templates and a "simple ability" editor mode; designer guide gate in Definition of done.
- **Prediction divergence from non-deterministic code** sneaking into predicted sets. Mitigation: prediction-consistency test in CI; lint that flags non-predicted component writes inside predicted sets.
- **Hit-registration disputes** (shot "hit" on client, rejected on server). Mitigation: kill-cams in the replay viewer show the server view from replication's `ReplayLog`; telemetry on rejection rate by RTT; target ≤ 1% rejection at ≤ 150 ms RTT.
- **Save compatibility across patches** for long single-player games. Mitigation: migration corpus of real saves from every release in CI.
- **Movement feel tuned per game conflicts with shared defaults.** Mitigation: all parameters as data per game; engine defaults only for templates.
- **Huge NPC pawn counts** sharing the player code path may cost too much. Mitigation: NPC LOD in [behavior](../game-ai/behavior.md) and [population](../game-ai/population.md) drops far NPCs to `VirtualAgent`s; near NPCs run full movement within the 2.5 ms budget.
- **Decided (delegated review, 2026-10-23):** Over-the-shoulder aim converges and the camera stays cosmetic. Authoritative aim is a pure function of replicated pawn state in `euc_gameplay` (`AimRig`: pivot height, crouch drop, shoulder side and offset with a lateral sphere probe and probe layers, plus pawn position, stance and look). The aim line runs from the shoulder point along the look. The target point is the first hit along that line, starting from the line's closest point to the pawn's eye (`PawnEye`), or the point at weapon range. The shot fires from the pawn's eye (`PawnEye`) toward that point, so anything between the character and the target takes the hit. Recoil turns the look before this step and spread applies to the final direction. Client, server (rewound), replays and bots run the same code. A pawn without `AimRig` aims from the eye as before. `euc_gameplay_camera` builds its pose from `AimRig` and adds only cosmetic layers (follow distance and its sweep, lag, sway, shake, FOV, zoom). Nothing authoritative reads `CameraView`. The HUD reticle is the projected predicted target point (project review file `reviews/open-questions-aim-cover.md`).
- **Open question**: should the ability task graph be the same runtime as visual scripting `GraphProgram`? Current lean: no for v2 (ability tasks need rollback snapshots), revisit for v3.

## Design decisions

| ID | Decision | Rationale | Alternatives rejected |
|---|---|---|---|
| GAMEPLAY-D1 | ECS components and systems only; no actor/pawn class hierarchy | Data-oriented, rollback-friendly, agent-readable | Unreal-style inheritance (hard to snapshot, deep hierarchies) |
| GAMEPLAY-D2 | GAS-class abilities/effects/attributes with prediction keys | Proven model for predicted abilities in competitive games | Ad-hoc per-ability netcode (inconsistent, buggy) |
| GAMEPLAY-D3 | Ability tasks as resumable data, not async | Snapshot and rollback; saves mid-ability | `async` closures |
| GAMEPLAY-D4 | Deterministic recoil from `(seed, shot_seq)` | Client and server agree without sending recoil state | Random recoil per side (desync), sending recoil (bandwidth) |
| GAMEPLAY-D5 | NPCs drive pawns through the same controller/input path | One movement and weapon implementation; bots test production code | Separate NPC movement (two code paths drift) |
| GAMEPLAY-D6 | Save deltas per cell against cooked content | Small saves for 200 km² worlds; streaming-friendly | Full world serialisation |
| GAMEPLAY-D7 | Server-authoritative inventory with predicted transactions | Item conservation and anti-dupe | Client-authoritative inventory |
| GAMEPLAY-D8 | Sub-crates for abilities, weapons and saves | Smaller agent context, faster builds, independent owners | One large crate |
| GAMEPLAY-D9 | Common game modes are data (`GameModeDef`), Rust only for custom rules | Designers and agents create modes without code | Code-only modes |
