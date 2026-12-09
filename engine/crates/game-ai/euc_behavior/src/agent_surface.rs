//! `ai_*`: the brains in each headless session (BEH-09). List and inspect brains, trace one over
//! a window of ticks, set a blackboard key, emit a stimulus, read a squad, read the AI stats, and
//! validate a brain asset. `ai_spawn_brain`, `ai_spawn_target` and `ai_make_squad` put brains in a
//! session to look at; the first adds behaviour (and its `ai.perceive`, `ai.squads` and
//! `ai.decide` systems) to the session.
//!
//! It lives here behind the `tools` feature (BEH-19) and reaches sessions through the host's
//! [`SessionAccess`] (MCP-15); `euc_engine_mcp` registers it.

use std::sync::Arc;

use crate::{
    inspect_brain, AttackTokens, Awareness, BbDyn, BbType, BehaviorPlugin, Blackboard, Brain,
    BrainActions, BrainAsset, BrainAssetDef, BrainClock, BrainFlags, BrainLibrary, BrainScheduler,
    BrainTrace, BtTaskRegistry, FactionId, Perceivable, Perception, PerceptionMemory,
    PerceptionStats, Squad, SquadMember, Stimulus, StimulusKind, WakeReason,
};
use euc_agent_surface::session::{session_arg, SessionAccess, SessionMut};
use euc_agent_surface::{
    AgentSurface, Args, CallContext, Permission, ToolDesc, ToolError, ToolOutput,
};
use euc_ecs::{Entity, World};
use euc_math::{DVec3, Vec3, WorldPos};
use euc_physics::WorldTransform;
use serde_json::{json, Value};

/// The engine's neutral brains, by asset name.
const BUILTIN_BRAINS: [(&str, &str); 2] = [
    (
        "example_guard",
        include_str!("../examples/neutral.brain.ron"),
    ),
    (
        "example_soldier",
        include_str!("../examples/combat.brain.ron"),
    ),
];

/// The most ticks `ai_trace` steps in one call.
const MAX_TRACE_TICKS: u64 = 3600;

/// Reads and drives each session's brains.
pub struct AiSurface {
    sessions: Arc<dyn SessionAccess>,
}

impl AiSurface {
    pub fn new(sessions: Arc<dyn SessionAccess>) -> Self {
        Self { sessions }
    }
}

fn entity_id(entity: Entity) -> String {
    entity.agent_id()
}

fn parse_entity(world: &World, id: &str) -> Result<Entity, ToolError> {
    let entity = Entity::from_agent_id(id)
        .ok_or_else(|| ToolError::invalid("/entity", "expected an entity id such as `0v1`"))?;
    if !world.is_alive(entity) {
        return Err(ToolError::not_found(
            format!("entity `{id}`"),
            "It was despawned, or belongs to another session. Call ecs_query to list entities.",
        ));
    }
    Ok(entity)
}

fn world_of(session: &mut dyn SessionMut) -> Result<&mut World, ToolError> {
    session.require_mut::<World>("the world", "Open a session.")
}

fn vec3() -> Value {
    json!({ "type": "array", "items": { "type": "number" }, "minItems": 3, "maxItems": 3 })
}

fn entity_arg() -> Value {
    json!({ "type": "string", "description": "An entity id such as `3v1`." })
}

fn triple(args: Args<'_>, key: &str) -> Result<Option<DVec3>, ToolError> {
    let Some(value) = args.get(key) else {
        return Ok(None);
    };
    let mut out = [0.0; 3];
    for (slot, item) in out.iter_mut().zip(value.as_array().into_iter().flatten()) {
        *slot = item
            .as_f64()
            .filter(|v| v.is_finite())
            .ok_or_else(|| ToolError::invalid(format!("/{key}"), "expected finite numbers"))?;
    }
    Ok(Some(DVec3::new(out[0], out[1], out[2])))
}

fn to_value<T: serde::Serialize>(v: &T) -> Result<Value, ToolError> {
    serde_json::to_value(v).map_err(|err| ToolError::failed(err.to_string()))
}

fn failed(err: impl std::fmt::Display) -> ToolError {
    ToolError::failed(err.to_string())
}

/// Adds behaviour to the session unless it has it.
fn ensure_behavior(world: &mut World) {
    if world.resource::<BrainLibrary>().is_none() {
        BehaviorPlugin.install(world);
    }
}

/// Cooks `text` against the session's task registry, or the built-in one.
fn cook(world: &World, text: &str) -> Result<BrainAsset, ToolError> {
    let registry = world
        .resource::<BtTaskRegistry>()
        .cloned()
        .unwrap_or_default();
    let def = BrainAssetDef::from_ron(text)
        .map_err(|e| ToolError::invalid("/asset", format!("{e:?}")))?;
    BrainAsset::cook(&def, &registry).map_err(|e| ToolError::invalid("/asset", format!("{e:?}")))
}

fn brain_of(world: &World, entity: Entity) -> Result<Brain, ToolError> {
    world.get::<Brain>(entity).copied().ok_or_else(|| {
        ToolError::not_found(
            format!("brain on `{}`", entity_id(entity)),
            "ai_list_brains lists the entities that have one.",
        )
    })
}

fn brains(world: &mut World) -> Vec<Entity> {
    let mut out: Vec<Entity> = world
        .query::<Entity>()
        .iter(world)
        .filter(|e| world.get::<Brain>(*e).is_some())
        .collect();
    out.sort_by_key(|e| e.to_bits());
    out
}

fn spawn_brain(world: &mut World, args: Args<'_>) -> Result<Value, ToolError> {
    ensure_behavior(world);
    let asset = args.required_str("asset")?;
    let text = BUILTIN_BRAINS
        .iter()
        .find(|(name, _)| *name == asset)
        .map_or(asset, |(_, text)| *text);
    // A file name is not RON text: name what is missing rather than reporting a parse error
    // (MCP-38).
    if text == asset && !asset.contains('(') && asset.ends_with(".ron") {
        let builtins: Vec<&str> = BUILTIN_BRAINS.iter().map(|(name, _)| *name).collect();
        return Err(ToolError::not_found(
            format!("brain `{asset}`"),
            format!(
                "`asset` is a built-in brain ({}) or `.brain.ron` text, not a file path.",
                builtins.join(", ")
            ),
        ));
    }
    let cooked = cook(world, text)?;
    let name = cooked.name.clone();
    let library = world
        .resource_mut::<BrainLibrary>()
        .ok_or_else(|| failed("no brain library"))?;
    let id = match library.id(&name) {
        Some(id) => id,
        None => library.add(cooked).map_err(|e| failed(format!("{e:?}")))?,
    };
    let at = WorldPos(triple(args, "at")?.unwrap_or(DVec3::new(0.0, 0.0, 0.0)));
    let look = triple(args, "look")?.unwrap_or(DVec3::new(1.0, 0.0, 0.0));
    let faction = FactionId(args.u64("faction").unwrap_or(0).min(u64::from(u16::MAX)) as u16);
    let entity = world.spawn();
    let mut brain = Brain::new(id);
    brain.faction = faction;
    brain
        .flags
        .set(BrainFlags::DEBUG_TRACE, args.bool("trace").unwrap_or(false));
    let fail = |err: euc_ecs::EcsError| failed(err);
    world.insert(entity, WorldTransform::at(at)).map_err(fail)?;
    world.insert(entity, brain).map_err(fail)?;
    world
        .insert(entity, BrainActions::default())
        .map_err(fail)?;
    world
        .insert(
            entity,
            Perception {
                faction,
                look_dir: Vec3::new(look.x as f32, look.y as f32, look.z as f32),
                ..Perception::default()
            },
        )
        .map_err(fail)?;
    Ok(json!({ "entity": entity_id(entity), "asset": name }))
}

fn spawn_target(world: &mut World, args: Args<'_>) -> Result<Value, ToolError> {
    ensure_behavior(world);
    let at = WorldPos(triple(args, "at")?.unwrap_or(DVec3::new(0.0, 0.0, 0.0)));
    let faction = FactionId(args.u64("faction").unwrap_or(1).min(u64::from(u16::MAX)) as u16);
    let entity = world.spawn();
    let fail = |err: euc_ecs::EcsError| failed(err);
    world.insert(entity, WorldTransform::at(at)).map_err(fail)?;
    world
        .insert(
            entity,
            Perceivable {
                faction,
                ..Perceivable::default()
            },
        )
        .map_err(fail)?;
    Ok(json!({ "entity": entity_id(entity) }))
}

fn make_squad(world: &mut World, args: Args<'_>) -> Result<Value, ToolError> {
    let ids = args
        .get("members")
        .and_then(Value::as_array)
        .ok_or_else(|| ToolError::invalid("/members", "required"))?;
    let mut members = Vec::new();
    for id in ids {
        let id = id
            .as_str()
            .ok_or_else(|| ToolError::invalid("/members", "expected entity ids"))?;
        let e = parse_entity(world, id)?;
        brain_of(world, e)?;
        members.push(e);
    }
    let squad = world.spawn();
    for &m in &members {
        let mut b = brain_of(world, m)?;
        b.squad = Some(squad);
        world.insert(m, b).map_err(failed)?;
    }
    world.insert(squad, Squad { members }).map_err(failed)?;
    Ok(json!({ "squad": entity_id(squad) }))
}

fn list(world: &mut World, args: Args<'_>) -> Result<Value, ToolError> {
    let limit = args.u64("limit").unwrap_or(100) as usize;
    let all = brains(world);
    let total = all.len();
    let rows: Vec<Value> = all
        .into_iter()
        .take(limit)
        .filter_map(|e| {
            let i = inspect_brain(world, e)?;
            let aware = world
                .get::<PerceptionMemory>(e)
                .and_then(|m| m.known_targets().map(|r| r.awareness).max())
                .unwrap_or(Awareness::Unaware);
            Some(json!({
                "entity": entity_id(e),
                "asset": i.asset,
                "lod": i.lod,
                "state": i.state,
                "awareness_max": format!("{aware:?}"),
                "squad": world.get::<Brain>(e).and_then(|b| b.squad).map(entity_id),
                "traced": i.traced
            }))
        })
        .collect();
    Ok(json!({ "brains": rows, "total": total }))
}

fn inspect(world: &World, args: Args<'_>) -> Result<Value, ToolError> {
    let e = parse_entity(world, args.required_str("entity")?)?;
    brain_of(world, e)?;
    let i = inspect_brain(world, e).ok_or_else(|| failed("the brain's asset is not loaded"))?;
    let mut v = to_value(&i)?;
    v["entity"] = json!(entity_id(e));
    v["squad"] = json!(i.squad.and_then(Entity::from_bits).map(entity_id));
    Ok(v)
}

fn set_blackboard(world: &mut World, args: Args<'_>) -> Result<Value, ToolError> {
    let e = parse_entity(world, args.required_str("entity")?)?;
    let brain = brain_of(world, e)?;
    let layout = world
        .resource::<BrainLibrary>()
        .and_then(|l| l.get(brain.asset))
        .map(|a| a.layout.clone())
        .ok_or_else(|| failed("the brain's asset is not loaded"))?;
    let key = args.required_str("key")?;
    let index = layout.index(key).ok_or_else(|| {
        let names: Vec<&str> = (0..layout.len() as u16)
            .filter_map(|i| layout.name(i))
            .collect();
        ToolError::invalid(
            "/key",
            format!("no key `{key}`; the brain has {}", names.join(", ")),
        )
    })?;
    let raw = args
        .get("value")
        .ok_or_else(|| ToolError::invalid("/value", "required"))?;
    let bad = || ToolError::invalid("/value", "does not match the key's type");
    let value = match layout.ty(index).ok_or_else(bad)? {
        BbType::Bool => BbDyn::Bool(raw.as_bool().ok_or_else(bad)?),
        BbType::I32 => BbDyn::I32(raw.as_i64().ok_or_else(bad)? as i32),
        BbType::U32 => BbDyn::U32(raw.as_u64().ok_or_else(bad)? as u32),
        BbType::F32 => BbDyn::F32(raw.as_f64().ok_or_else(bad)? as f32),
        BbType::Vec3 => {
            let v = triple(args, "value")?.ok_or_else(bad)?;
            BbDyn::Vec3(Vec3::new(v.x as f32, v.y as f32, v.z as f32))
        }
        BbType::Pos => BbDyn::Pos(WorldPos(triple(args, "value")?.ok_or_else(bad)?)),
        BbType::Entity => BbDyn::Entity(match raw.as_str() {
            Some(id) => Some(parse_entity(world, id)?),
            None if raw.is_null() => None,
            None => return Err(bad()),
        }),
    };
    let mut bb = match world.get::<Blackboard>(e) {
        Some(b) if b.layout() == &layout => b.clone(),
        _ => Blackboard::new(layout.clone()),
    };
    bb.set_dyn(index, value).map_err(|_| bad())?;
    world.insert(e, bb).map_err(failed)?;
    if let Some(s) = world.resource_mut::<BrainScheduler>() {
        s.wake(e, WakeReason::Blackboard);
    }
    Ok(json!({ "ok": true }))
}

fn emit_stimulus(world: &mut World, args: Args<'_>) -> Result<Value, ToolError> {
    ensure_behavior(world);
    let kind = match args.required_str("kind")? {
        "gunshot" => StimulusKind::Gunshot,
        "footstep" => StimulusKind::Footstep,
        "explosion" => StimulusKind::Explosion,
        "shout" => StimulusKind::Shout,
        other => {
            return Err(ToolError::invalid(
                "/kind",
                format!("unknown kind `{other}`"),
            ))
        }
    };
    let pos = WorldPos(triple(args, "pos")?.ok_or_else(|| ToolError::invalid("/pos", "required"))?);
    let instigator = match args.str("instigator") {
        Some(id) => Some(parse_entity(world, id)?),
        None => None,
    };
    world.send_event(Stimulus {
        kind,
        pos,
        radius_m: args.f64("radius_m").unwrap_or(30.0).clamp(0.0, 1000.0) as f32,
        instigator,
        target: None,
    });
    Ok(json!({ "ok": true }))
}

fn trace(session: &mut dyn SessionMut, args: Args<'_>) -> Result<Value, ToolError> {
    let ticks = args.u64("ticks").unwrap_or(60).clamp(1, MAX_TRACE_TICKS);
    let world = world_of(session)?;
    let e = parse_entity(world, args.required_str("entity")?)?;
    let mut brain = brain_of(world, e)?;
    let was = brain.flags.contains(BrainFlags::DEBUG_TRACE);
    brain.flags.set(BrainFlags::DEBUG_TRACE, true);
    world.insert(e, brain).map_err(failed)?;
    // The trace keeps its last records and drops the oldest, so the window is chosen by the
    // tick it started at, not by how many records there were before.
    let from = world.resource::<BrainClock>().map_or(0, |c| c.tick);
    session.step_ticks(ticks);
    let world = world_of(session)?;
    let records: Vec<_> = world
        .get::<BrainTrace>(e)
        .map(|t| {
            t.records
                .iter()
                .filter(|r| r.tick >= from)
                .cloned()
                .collect()
        })
        .unwrap_or_default();
    if !was && let Some(mut b) = world.get::<Brain>(e).copied() {
        b.flags.set(BrainFlags::DEBUG_TRACE, false);
        world.insert(e, b).map_err(failed)?;
    }
    Ok(json!({ "entity": entity_id(e), "ticks": ticks, "records": to_value(&records)? }))
}

fn squad_info(world: &World, args: Args<'_>) -> Result<Value, ToolError> {
    let s = parse_entity(world, args.required_str("squad")?)?;
    let squad = world.get::<Squad>(s).ok_or_else(|| {
        ToolError::not_found(
            format!("squad `{}`", entity_id(s)),
            "ai_make_squad makes one.",
        )
    })?;
    let tokens = world.resource::<AttackTokens>();
    let members: Vec<Value> = squad
        .members
        .iter()
        .map(|m| {
            let sm = world.get::<SquadMember>(*m).copied().unwrap_or_default();
            json!({
                "entity": entity_id(*m),
                "role": format!("{:?}", sm.role),
                "target": sm.target.map(entity_id),
                "target_visible": sm.target_visible,
                "token": sm.token
            })
        })
        .collect();
    let mut targets: Vec<Entity> = squad
        .members
        .iter()
        .filter_map(|m| world.get::<SquadMember>(*m).and_then(|s| s.target))
        .collect();
    targets.sort_by_key(|t| t.to_bits());
    targets.dedup();
    let held: Vec<Value> = targets
        .iter()
        .map(|t| {
            json!({
                "target": entity_id(*t),
                "holders": tokens.map(|k| k.holders(*t)).unwrap_or_default().into_iter().map(entity_id).collect::<Vec<_>>()
            })
        })
        .collect();
    Ok(json!({ "squad": entity_id(s), "members": members, "tokens": held }))
}

fn stats(world: &mut World) -> Value {
    let all = brains(world);
    let mut by_lod = std::collections::BTreeMap::new();
    let mut in_combat = 0;
    for e in &all {
        if let Some(b) = world.get::<Brain>(*e) {
            *by_lod.entry(format!("{:?}", b.lod)).or_insert(0u32) += 1;
            in_combat += u32::from(b.flags.contains(BrainFlags::COMBAT));
        }
    }
    let p = world
        .resource::<PerceptionStats>()
        .copied()
        .unwrap_or_default();
    json!({
        "brains": all.len(),
        "brains_by_lod": by_lod,
        "in_combat": in_combat,
        "perception": {
            "candidates": p.candidates,
            "checked": p.checked,
            "rays": p.rays,
            "deferred": p.deferred,
            "heard": p.heard
        },
        "enabled": world.resource::<BrainLibrary>().is_some()
    })
}

fn validate(args: Args<'_>) -> Value {
    let Some(text) = args.str("asset") else {
        return json!({ "ok": false, "issues": [{ "severity": "error", "message": "`asset` is required" }] });
    };
    let issue = |m: String| json!({ "severity": "error", "message": m });
    match BrainAssetDef::from_ron(text) {
        Err(e) => json!({ "ok": false, "issues": [issue(format!("{e:?}"))] }),
        Ok(def) => match BrainAsset::cook(&def, &BtTaskRegistry::new()) {
            Err(e) => json!({ "ok": false, "issues": [issue(format!("{e:?}"))] }),
            Ok(a) => json!({
                "ok": true,
                "issues": [],
                "name": a.name,
                "keys": a.layout.len(),
                "trees": a.trees.iter().map(|t| json!({ "name": t.name, "nodes": t.node_count() })).collect::<Vec<_>>(),
                "states": a.machine.as_ref().map_or(0, |m| m.states.len())
            }),
        },
    }
}

impl AgentSurface for AiSurface {
    fn namespace(&self) -> &'static str {
        "ai"
    }

    fn summary(&self) -> &'static str {
        "Brains in each headless session: list, inspect, trace over a window, set blackboard keys, emit stimuli, squads, stats, and brain asset validation."
    }

    fn tools(&self) -> Vec<ToolDesc> {
        let session_entity = json!({
            "type": "object",
            "properties": { "session": session_arg(), "entity": entity_arg() },
            "required": ["session", "entity"],
            "additionalProperties": false
        });
        vec![
            ToolDesc::new(
                "ai_list_brains",
                "List brains",
                "Every brain in the session in entity order: its asset, AI LOD, state path, highest awareness of any target, squad and whether it is traced.",
                Permission::WorldRead,
            )
            .output(serde_json::json!({"type": "object", "properties": {"brains": {"type": "array"}, "session": {"type": "string"}, "total": {"type": "integer"}}, "required": ["brains", "session", "total"]}))
            .example("Every brain", serde_json::json!({"session": "s1"}))
            .input(json!({
                "type": "object",
                "properties": {
                    "session": session_arg(),
                    "limit": { "type": "integer", "minimum": 1, "maximum": 10000 }
                },
                "required": ["session"],
                "additionalProperties": false
            })),
            ToolDesc::new(
                "ai_inspect",
                "Inspect a brain",
                "One brain's whole state: asset, LOD, faction, squad, state path, running tree and its running nodes, every blackboard key with its value, what it perceives, the actions it asked for, and its squad role and attack token.",
                Permission::WorldRead,
            )
            .example("An agent's brain", serde_json::json!({"session": "s1", "entity": "3v1"}))
            .input(session_entity.clone()),
            ToolDesc::new(
                "ai_trace",
                "Trace a brain",
                "Turns tracing on for one brain, steps the session `ticks` ticks (at most 3600), and returns a record per think: state, transitions, tree nodes run and their results, actions, perception, role and token. Tracing goes back off afterwards unless it was on.",
                Permission::WorldWrite,
            )
            .example("An agent's recent decisions", serde_json::json!({"session": "s1", "entity": "3v1"}))
            .input(json!({
                "type": "object",
                "properties": {
                    "session": session_arg(),
                    "entity": entity_arg(),
                    "ticks": { "type": "integer", "minimum": 1, "maximum": MAX_TRACE_TICKS }
                },
                "required": ["session", "entity"],
                "additionalProperties": false
            })),
            ToolDesc::new(
                "ai_set_blackboard",
                "Set a blackboard key",
                "Writes one key of a brain's blackboard (a bool, number, [x, y, z] or entity id by the key's type) and wakes the brain.",
                Permission::WorldWrite,
            )
            .example("Point an agent at a target", serde_json::json!({"session": "s1", "entity": "3v1", "key": "target", "value": "5v1"}))
            .input(json!({
                "type": "object",
                "properties": {
                    "session": session_arg(),
                    "entity": entity_arg(),
                    "key": { "type": "string" },
                    "value": {}
                },
                "required": ["session", "entity", "key", "value"],
                "additionalProperties": false
            })),
            ToolDesc::new(
                "ai_emit_stimulus",
                "Emit a stimulus",
                "Sends a gunshot, footstep, explosion or shout that brains within `radius_m` (30 by default) hear next tick.",
                Permission::WorldWrite,
            )
            .output(serde_json::json!({"type": "object", "properties": {"ok": {"type": "boolean"}, "session": {"type": "string"}}, "required": ["ok", "session"]}))
            .example("A gunshot near the origin", serde_json::json!({"session": "s1", "kind": "gunshot", "pos": [4.0, 0.0, 2.0]}))
            .input(json!({
                "type": "object",
                "properties": {
                    "session": session_arg(),
                    "kind": { "enum": ["gunshot", "footstep", "explosion", "shout"] },
                    "pos": vec3(),
                    "radius_m": { "type": "number", "minimum": 0, "maximum": 1000 },
                    "instigator": entity_arg()
                },
                "required": ["session", "kind", "pos"],
                "additionalProperties": false
            })),
            ToolDesc::new(
                "ai_squad_info",
                "Read a squad",
                "A squad's members with their roles, targets and attack tokens, and who holds a token on each target.",
                Permission::WorldRead,
            )
            .example("A squad's members and orders", serde_json::json!({"session": "s1", "squad": "6v1"}))
            .input(json!({
                "type": "object",
                "properties": { "session": session_arg(), "squad": entity_arg() },
                "required": ["session", "squad"],
                "additionalProperties": false
            })),
            ToolDesc::new(
                "ai_stats",
                "AI stats",
                "Brains by AI LOD, how many are in combat, and last tick's perception counts (candidates, sight checks, rays, deferred, heard).",
                Permission::WorldRead,
            )
            .output(serde_json::json!({"type": "object", "properties": {"brains": {"type": "integer"}, "brains_by_lod": {"type": "object"}, "enabled": {"type": "boolean"}, "in_combat": {"type": "integer"}, "perception": {"type": "object", "properties": {"candidates": {"type": "integer"}, "checked": {"type": "integer"}, "deferred": {"type": "integer"}, "heard": {"type": "integer"}, "rays": {"type": "integer"}}}, "session": {"type": "string"}}, "required": ["brains", "brains_by_lod", "enabled", "in_combat", "perception", "session"]}))
            .example("Brain timings", serde_json::json!({"session": "s1"}))
            .input(json!({
                "type": "object",
                "properties": { "session": session_arg() },
                "required": ["session"],
                "additionalProperties": false
            })),
            ToolDesc::new(
                "ai_validate_asset",
                "Validate a brain asset",
                "Parses and cooks `.brain.ron` text against the built-in tasks. Returns its trees, keys and states, or the errors.",
                Permission::AssetRead,
            )
            .output(serde_json::json!({"type": "object", "properties": {"issues": {"type": "array", "items": {"type": "object", "properties": {"message": {"type": "string"}, "severity": {"type": "string"}}}}, "ok": {"type": "boolean"}}, "required": ["issues", "ok"]}))
            .example("Check a behaviour asset", serde_json::json!({"asset": "content/ai/guard.btree.ron"}))
            .input(json!({
                "type": "object",
                "properties": { "asset": { "type": "string" } },
                "required": ["asset"],
                "additionalProperties": false
            })),
            ToolDesc::new(
                "ai_spawn_brain",
                "Spawn a brain",
                "Spawns an entity with a brain, perception and a transform. `asset` is a built-in brain (`example_guard`, `example_soldier`) or `.brain.ron` text. The first call adds behaviour to the session; brains see only with physics in the session.",
                Permission::WorldWrite,
            )
            .output(serde_json::json!({"type": "object", "properties": {"asset": {"type": "string"}, "entity": {"type": "string"}, "session": {"type": "string"}}, "required": ["asset", "entity", "session"]}))
            .example("A built-in guard brain", serde_json::json!({"session": "s1", "asset": "example_guard"}))
            .input(json!({
                "type": "object",
                "properties": {
                    "session": session_arg(),
                    "asset": { "type": "string" },
                    "at": vec3(),
                    "look": vec3(),
                    "faction": { "type": "integer", "minimum": 0, "maximum": 65535 },
                    "trace": { "type": "boolean" }
                },
                "required": ["session", "asset"],
                "additionalProperties": false
            })),
            ToolDesc::new(
                "ai_spawn_target",
                "Spawn a target",
                "Spawns an entity brains can perceive, of `faction` (1 by default).",
                Permission::WorldWrite,
            )
            .output(serde_json::json!({"type": "object", "properties": {"entity": {"type": "string"}, "session": {"type": "string"}}, "required": ["entity", "session"]}))
            .example("A target to perceive", serde_json::json!({"session": "s1"}))
            .input(json!({
                "type": "object",
                "properties": {
                    "session": session_arg(),
                    "at": vec3(),
                    "faction": { "type": "integer", "minimum": 0, "maximum": 65535 }
                },
                "required": ["session"],
                "additionalProperties": false
            })),
            ToolDesc::new(
                "ai_make_squad",
                "Make a squad",
                "Puts brains in a new squad, in the order given (the first leads). The squad coordinator gives them roles and attack tokens from the next tick.",
                Permission::WorldWrite,
            )
            .example("A squad of two", serde_json::json!({"session": "s1", "members": ["3v1", "4v1"]}))
            .input(json!({
                "type": "object",
                "properties": {
                    "session": session_arg(),
                    "members": { "type": "array", "items": entity_arg(), "minItems": 1 }
                },
                "required": ["session", "members"],
                "additionalProperties": false
            })),
        ]
    }

    fn call(
        &mut self,
        tool: &str,
        args: Args<'_>,
        _: &CallContext,
    ) -> Result<ToolOutput, ToolError> {
        if tool == "ai_validate_asset" {
            return Ok(validate(args).into());
        }
        let id = args.required_str("session")?;
        let mut value = self.sessions.with_session(id, |session| {
            Ok(match tool {
                "ai_trace" => trace(session, args)?,
                _ => {
                    let world = world_of(session)?;
                    match tool {
                        "ai_list_brains" => list(world, args)?,
                        "ai_inspect" => inspect(world, args)?,
                        "ai_set_blackboard" => set_blackboard(world, args)?,
                        "ai_emit_stimulus" => emit_stimulus(world, args)?,
                        "ai_squad_info" => squad_info(world, args)?,
                        "ai_stats" => stats(world),
                        "ai_spawn_brain" => spawn_brain(world, args)?,
                        "ai_spawn_target" => spawn_target(world, args)?,
                        "ai_make_squad" => make_squad(world, args)?,
                        _ => return Err(ToolError::failed(format!("`{tool}` has no handler"))),
                    }
                }
            })
        })?;
        value["session"] = json!(id);
        Ok(ToolOutput::new(value))
    }
}
