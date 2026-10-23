//! `anim_*`: animated characters in a headless session, their graph state, parameters, poses
//! and debug lines (ANIM-02).
//!
//! `anim_spawn_demo` installs the animation systems in a session (once) and spawns the neutral
//! fixture biped playing the walker graph, so a session without a game's characters still has
//! something to read. The state comes from `AnimGraphInstance::state_view`, the engine's
//! reflected snapshot, so these tools and the inspector read the same data. Step a session
//! with `session_step` to advance its graphs.

use std::sync::Arc;

use euc_agent_surface::{
    AgentSurface, Args, CallContext, Permission, ToolDesc, ToolError, ToolOutput,
};
use euc_animation::fixture::walker;
use euc_animation::{
    draw_ik_goals, draw_skeleton, placement_of, AnimConfig, AnimGraphInstance, AnimationPlugin,
    IkGoals, ParamValue, Pose, SkinningPalette,
};
use euc_diagnostics::DebugDraw;
use euc_ecs::{Entity, World};
use euc_math::{DVec3, Transform, WorldPos};
use euc_physics::WorldTransform;
use euc_reflect::Reflect;
use serde_json::{json, Value};

use crate::sessions::{entity_id, lock, parse_entity, session_arg, SharedSessions};

/// Reads and drives animated characters in sessions.
pub struct AnimSurface(pub SharedSessions);

fn entity_arg() -> Value {
    json!({ "type": "string", "description": "An entity id such as `3v1`, from anim_list." })
}

fn session_entity_schema() -> Value {
    json!({
        "type": "object",
        "properties": { "session": session_arg(), "entity": entity_arg() },
        "required": ["session", "entity"],
        "additionalProperties": false
    })
}

/// The entity, checked to carry a graph.
fn animated(world: &World, id: &str) -> Result<Entity, ToolError> {
    let entity = parse_entity(world, id)?;
    if world.get::<AnimGraphInstance>(entity).is_none() {
        return Err(ToolError::not_found(
            format!("an animation graph on `{id}`"),
            "Call anim_list for the animated entities, or anim_spawn_demo for one.",
        ));
    }
    Ok(entity)
}

fn instance(world: &World, entity: Entity) -> &AnimGraphInstance {
    world
        .get::<AnimGraphInstance>(entity)
        .expect("checked by animated")
}

fn state_json(instance: &AnimGraphInstance) -> Value {
    euc_reflect::patch::to_json(&instance.state_view().to_value())
}

fn vec3(v: euc_math::Vec3) -> Value {
    json!([v.x, v.y, v.z])
}

// `entities_with` is deprecated for typed queries (ECS-02); this crate moves later.
#[allow(deprecated)]
fn list(world: &World) -> Vec<Value> {
    let mut entities = world.entities_with::<AnimGraphInstance>();
    entities.sort_by_key(|e| e.to_bits());
    entities
        .into_iter()
        .map(|e| {
            let view = instance(world, e).state_view();
            json!({
                "entity": entity_id(e),
                "graph": view.graph,
                "states": view
                    .machines
                    .iter()
                    .map(|m| json!({ "machine": m.name, "state": m.state }))
                    .collect::<Vec<_>>()
            })
        })
        .collect()
}

fn set_param(instance: &mut AnimGraphInstance, name: &str, raw: &Value) -> Result<(), ToolError> {
    let current = instance.param(name).ok_or_else(|| {
        let names: Vec<&str> = instance.graph().param_names().collect();
        ToolError::not_found(
            format!("parameter `{name}`"),
            format!("The graph's parameters: {}.", names.join(", ")),
        )
    })?;
    let wrong = |expected: &str| ToolError::invalid("/value", format!("`{name}` takes {expected}"));
    let result = match current {
        ParamValue::Float(_) => {
            let v = raw.as_f64().ok_or_else(|| wrong("a number"))?;
            instance.set_float(name, v as f32)
        }
        ParamValue::Bool(_) => {
            instance.set_bool(name, raw.as_bool().ok_or_else(|| wrong("true or false"))?)
        }
        ParamValue::Int(_) => {
            let v = raw
                .as_u64()
                .and_then(|v| u32::try_from(v).ok())
                .ok_or_else(|| wrong("a whole number from 0"))?;
            instance.set_int(name, v)
        }
        ParamValue::Event(_) => {
            if raw != &Value::Bool(true) {
                return Err(wrong("true, which fires it for the next tick"));
            }
            instance.fire(name)
        }
    };
    result.map_err(|e| ToolError::invalid("/value", e.to_string()))
}

fn pose_json(world: &World, entity: Entity) -> Value {
    let instance = instance(world, entity);
    let skeleton = Arc::clone(&instance.graph().skeleton);
    let pose = world.get::<Pose>(entity).cloned().unwrap_or_default();
    let n = pose.len().min(skeleton.len());
    let mut model = vec![Transform::IDENTITY; n];
    pose.model_transforms(&skeleton, &mut model);
    let joints: Vec<Value> = (0..n)
        .map(|i| {
            let local = pose.local(i);
            json!({
                "joint": skeleton.names[i],
                "parent": skeleton.parent(i as u16).map(|p| skeleton.names[p as usize].clone()),
                "translation": vec3(local.translation),
                "rotation": [local.rotation.x, local.rotation.y, local.rotation.z, local.rotation.w],
                "scale": vec3(local.scale),
                "model_translation": vec3(model[i].translation)
            })
        })
        .collect();
    let mut palette = SkinningPalette::default();
    pose.write_palette(
        &skeleton,
        placement_of(world, entity),
        WorldPos::ORIGIN,
        &mut palette,
    );
    json!({
        "entity": entity_id(entity),
        "skeleton": skeleton.name,
        "joints": joints,
        "pose_hash": format!("{:016x}", pose.hash()),
        "palette_hash": format!("{:016x}", palette.hash())
    })
}

fn debug_lines(world: &World, entity: Entity) -> Value {
    let instance = instance(world, entity);
    let skeleton = Arc::clone(&instance.graph().skeleton);
    let pose = world.get::<Pose>(entity).cloned().unwrap_or_default();
    let placement = placement_of(world, entity);
    let mut draw = DebugDraw::new();
    draw_skeleton(
        &pose,
        &skeleton,
        placement,
        WorldPos::ORIGIN,
        &mut Vec::new(),
        &mut draw,
    );
    let bones = draw.lines().len();
    if let Some(goals) = world.get::<IkGoals>(entity) {
        draw_ik_goals(goals, placement, WorldPos::ORIGIN, &mut draw);
    }
    let lines = |range: std::ops::Range<usize>| -> Vec<Value> {
        draw.lines()[range]
            .iter()
            .map(|l| json!([vec3(l.a), vec3(l.b)]))
            .collect()
    };
    json!({
        "entity": entity_id(entity),
        "skeleton": lines(0..bones),
        "ik_goals": lines(bones..draw.lines().len())
    })
}

impl AgentSurface for AnimSurface {
    fn namespace(&self) -> &'static str {
        "anim"
    }

    fn summary(&self) -> &'static str {
        "Animated characters in a headless session: graph state, parameters, poses and skeleton and foot IK debug lines."
    }

    fn tools(&self) -> Vec<ToolDesc> {
        vec![
            ToolDesc::new(
                "anim_spawn_demo",
                "Spawn a demo character",
                "Installs the animation systems in a session if it has none, and spawns the neutral fixture biped playing the walker graph (a `speed` float and a `still` toggle) with foot IK, at a position (default the origin). Returns the entity. Step the session to evaluate it.",
                Permission::WorldWrite,
            )
            .input(json!({
                "type": "object",
                "properties": {
                    "session": session_arg(),
                    "position": { "type": "array", "items": { "type": "number" }, "minItems": 3, "maxItems": 3 }
                },
                "required": ["session"],
                "additionalProperties": false
            })),
            ToolDesc::new(
                "anim_list",
                "List animated entities",
                "The entities with an animation graph in entity order, with the graph's name and each state machine's current state.",
                Permission::WorldRead,
            )
            .input(json!({
                "type": "object",
                "properties": { "session": session_arg() },
                "required": ["session"],
                "additionalProperties": false
            })),
            ToolDesc::new(
                "anim_get_state",
                "Read graph state",
                "One entity's graph state as reflected data: each parameter with its value as set (and what the graph reads, for an eased float), and each state machine's state, seconds in it and crossfade weight.",
                Permission::WorldRead,
            )
            .input(session_entity_schema()),
            ToolDesc::new(
                "anim_set_param",
                "Set a graph parameter",
                "Sets one parameter of an entity's graph: a number for a float, true or false for a toggle, a whole number for an int, and true to fire an event for the next tick. Returns the graph state; the pose changes on the next step.",
                Permission::WorldWrite,
            )
            .input(json!({
                "type": "object",
                "properties": {
                    "session": session_arg(),
                    "entity": entity_arg(),
                    "name": { "type": "string" },
                    "value": {}
                },
                "required": ["session", "entity", "name", "value"],
                "additionalProperties": false
            })),
            ToolDesc::new(
                "anim_dump_pose",
                "Dump a pose",
                "An entity's last evaluated pose: each joint's name, parent, local translation, rotation and scale, and model-space position, with the pose's hash and the skinning palette's hash relative to the world origin.",
                Permission::WorldRead,
            )
            .input(session_entity_schema()),
            ToolDesc::new(
                "anim_debug_lines",
                "Skeleton and IK goal lines",
                "The debug draw lines for an entity, in world metres: one line per bone from parent to child, and a three-line cross at each foot IK goal from the last solve (none without ground to plant on).",
                Permission::WorldRead,
            )
            .input(session_entity_schema()),
        ]
    }

    fn call(
        &mut self,
        tool: &str,
        args: Args<'_>,
        _: &CallContext,
    ) -> Result<ToolOutput, ToolError> {
        let mut sessions = lock(&self.0);
        let id = args.required_str("session")?;
        let world = &mut sessions.session(id)?.world;
        let value = match tool {
            "anim_spawn_demo" => {
                let position = match args.get("position") {
                    Some(raw) => {
                        let v: Vec<f64> = raw
                            .as_array()
                            .map(|a| a.iter().filter_map(Value::as_f64).collect())
                            .unwrap_or_default();
                        let [x, y, z] = v[..] else {
                            return Err(ToolError::invalid("/position", "expected [x, y, z]"));
                        };
                        WorldPos(DVec3::new(x, y, z))
                    }
                    None => WorldPos::ORIGIN,
                };
                let installed = world.resource::<AnimConfig>().is_none();
                if installed {
                    AnimationPlugin::default().install(world);
                }
                let (graph, foot) = walker();
                let entity = world.spawn();
                let failed = |e: euc_ecs::EcsError| ToolError::failed(e.to_string());
                world
                    .insert(entity, WorldTransform::at(position))
                    .map_err(failed)?;
                world
                    .insert(entity, AnimGraphInstance::new(graph))
                    .map_err(failed)?;
                world.insert(entity, Pose::default()).map_err(failed)?;
                world.insert(entity, foot).map_err(failed)?;
                json!({
                    "session": id,
                    "entity": entity_id(entity),
                    "installed_systems": installed,
                    "state": state_json(instance(world, entity))
                })
            }
            "anim_list" => json!({ "session": id, "entities": list(world) }),
            "anim_get_state" => {
                let entity = animated(world, args.required_str("entity")?)?;
                state_json(instance(world, entity))
            }
            "anim_set_param" => {
                let entity = animated(world, args.required_str("entity")?)?;
                let name = args.required_str("name")?;
                let raw = args
                    .get("value")
                    .ok_or_else(|| ToolError::invalid("/value", "a value is required"))?;
                let instance = world
                    .get_mut::<AnimGraphInstance>(entity)
                    .expect("checked by animated");
                set_param(instance, name, raw)?;
                state_json(instance)
            }
            "anim_dump_pose" => {
                let entity = animated(world, args.required_str("entity")?)?;
                pose_json(world, entity)
            }
            "anim_debug_lines" => {
                let entity = animated(world, args.required_str("entity")?)?;
                debug_lines(world, entity)
            }
            _ => return Err(ToolError::failed(format!("`{tool}` has no handler"))),
        };
        Ok(value.into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sessions::{EcsSurface, SessionSurface, Sessions};
    use euc_agent_surface::{Grants, Registry};

    fn call(registry: &mut Registry, tool: &str, args: Value) -> Result<Value, ToolError> {
        registry
            .call(tool, &args, &CallContext::new("test"))
            .map(|out| out.value)
    }

    fn registry() -> Registry {
        let sessions = Sessions::sandbox();
        let mut registry = Registry::new(Grants::all());
        registry.register(SessionSurface(sessions.clone())).unwrap();
        registry.register(EcsSurface(sessions.clone())).unwrap();
        registry.register(AnimSurface(sessions)).unwrap();
        call(&mut registry, "session_open", json!({})).unwrap();
        registry
    }

    #[test]
    fn params_drive_the_graph_and_state_reads_back() {
        let mut registry = registry();
        let spawned = call(&mut registry, "anim_spawn_demo", json!({ "session": "s1" })).unwrap();
        assert_eq!(spawned["installed_systems"], true);
        let entity = spawned["entity"].as_str().unwrap().to_string();
        assert_eq!(spawned["state"]["graph"], "walker");
        assert_eq!(spawned["state"]["machines"][0]["state"], "moves");

        let listed = call(&mut registry, "anim_list", json!({ "session": "s1" })).unwrap();
        assert_eq!(listed["entities"][0]["entity"], entity.as_str());

        let set = call(
            &mut registry,
            "anim_set_param",
            json!({ "session": "s1", "entity": entity, "name": "still", "value": true }),
        )
        .unwrap();
        assert_eq!(
            set["params"][1]["value"],
            json!({ "variant": "Bool", "payload": { "0": true } })
        );
        call(
            &mut registry,
            "session_step",
            json!({ "session": "s1", "ticks": 3 }),
        )
        .unwrap();
        let state = call(
            &mut registry,
            "anim_get_state",
            json!({ "session": "s1", "entity": entity }),
        )
        .unwrap();
        assert_eq!(state["machines"][0]["state"], "still");
        assert!(state["machines"][0]["crossfade"].as_f64().unwrap() < 1.0);

        let wrong = call(
            &mut registry,
            "anim_set_param",
            json!({ "session": "s1", "entity": entity, "name": "speed", "value": "fast" }),
        )
        .unwrap_err();
        assert!(wrong.to_string().contains("a number"), "{wrong}");
        let missing = call(
            &mut registry,
            "anim_set_param",
            json!({ "session": "s1", "entity": entity, "name": "jump", "value": true }),
        )
        .unwrap_err();
        assert!(missing.to_string().contains("speed, still"), "{missing}");
        let plain = call(&mut registry, "ecs_spawn", json!({ "session": "s1" })).unwrap();
        let err = call(
            &mut registry,
            "anim_get_state",
            json!({ "session": "s1", "entity": plain["entity"] }),
        )
        .unwrap_err();
        assert!(err.to_string().contains("anim_list"), "{err}");
    }

    #[test]
    fn pose_dump_and_debug_lines_follow_the_skeleton() {
        let mut registry = registry();
        let spawned = call(
            &mut registry,
            "anim_spawn_demo",
            json!({ "session": "s1", "position": [2.0, 0.0, 0.0] }),
        )
        .unwrap();
        let entity = spawned["entity"].as_str().unwrap().to_string();
        call(
            &mut registry,
            "anim_set_param",
            json!({ "session": "s1", "entity": entity, "name": "speed", "value": 1.4 }),
        )
        .unwrap();
        call(
            &mut registry,
            "session_step",
            json!({ "session": "s1", "ticks": 10 }),
        )
        .unwrap();
        let pose = call(
            &mut registry,
            "anim_dump_pose",
            json!({ "session": "s1", "entity": entity }),
        )
        .unwrap();
        let joints = pose["joints"].as_array().unwrap();
        assert_eq!(joints.len(), 10);
        assert_eq!(joints[0]["joint"], "root");
        assert!(joints[0]["parent"].is_null());
        assert_eq!(joints[2]["parent"], "pelvis");
        assert_eq!(pose["pose_hash"].as_str().unwrap().len(), 16);
        let again = call(
            &mut registry,
            "anim_dump_pose",
            json!({ "session": "s1", "entity": entity }),
        )
        .unwrap();
        assert_eq!(again["palette_hash"], pose["palette_hash"]);

        let lines = call(
            &mut registry,
            "anim_debug_lines",
            json!({ "session": "s1", "entity": entity }),
        )
        .unwrap();
        let bones = lines["skeleton"].as_array().unwrap();
        assert_eq!(bones.len(), 9);
        // The demo stands at x = 2: its bones are drawn there.
        let x = bones[0][0][0].as_f64().unwrap();
        assert!((x - 2.0).abs() < 0.5, "{x}");
        assert_eq!(
            lines["ik_goals"],
            json!([]),
            "no physics, so nothing to plant on"
        );
    }
}
