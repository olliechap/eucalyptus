//! `physics_*`: the physics world of each headless session (PHYS-01).
//!
//! A session has no physics until `physics_spawn_test_body` first spawns a body: that installs
//! the physics plugin with its deterministic world and its `physics.sync_in`, `physics.step` and
//! `physics.sync_out` systems, so `session_step` and `kernel_step_ticks` then step physics too.
//! The other tools read the world: its stats, a raycast, and every body's state.

use euc_agent_surface::{
    AgentSurface, Args, CallContext, Permission, ToolDesc, ToolError, ToolOutput,
};
use euc_ecs::World;
use euc_math::{DVec3, Vec3, WorldPos};
use euc_physics::{
    BodyKind, Collider, PhysicsPlugin, PhysicsWorld, PhysicsWorldDesc, QueryFilter, Ray, RigidBody,
    ShapeRef, Velocity, WorldTransform,
};
use serde_json::{json, Value};

use crate::sessions::{entity_id, lock, session_arg, SharedSessions, TickRate};

/// Reads each session's physics world and spawns test bodies in it.
pub struct PhysicsSurface(pub SharedSessions);

fn vec3() -> Value {
    json!({ "type": "array", "items": { "type": "number" }, "minItems": 3, "maxItems": 3 })
}

fn session_only() -> Value {
    json!({
        "type": "object",
        "properties": { "session": session_arg() },
        "required": ["session"],
        "additionalProperties": false
    })
}

fn triple(args: Args<'_>, key: &str) -> Result<Option<[f64; 3]>, ToolError> {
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
    Ok(Some(out))
}

fn pos(p: WorldPos) -> Value {
    json!([p.0.x, p.0.y, p.0.z])
}

fn v3(v: Vec3) -> Value {
    json!([v.x, v.y, v.z])
}

fn physics(world: &World) -> Result<&PhysicsWorld, ToolError> {
    world.resource::<PhysicsWorld>().ok_or_else(|| {
        ToolError::not_found(
            "physics world",
            "This session has no physics yet; physics_spawn_test_body adds it.",
        )
    })
}

/// Installs physics on `world` unless it has it: deterministic, at the session's tick rate.
fn ensure_physics(world: &mut World) -> Result<(), ToolError> {
    if world.resource::<PhysicsWorld>().is_some() {
        return Ok(());
    }
    let tick_hz = world.resource::<TickRate>().map_or(60, |rate| rate.0);
    PhysicsPlugin::new(PhysicsWorldDesc {
        deterministic: true,
        tick_hz,
        ..PhysicsWorldDesc::default()
    })
    .install(world)
    .map_err(|err| ToolError::failed(err.to_string()))
}

fn kind_name(kind: BodyKind) -> &'static str {
    match kind {
        BodyKind::Dynamic => "dynamic",
        BodyKind::Kinematic => "kinematic",
        BodyKind::Static => "static",
    }
}

impl AgentSurface for PhysicsSurface {
    fn namespace(&self) -> &'static str {
        "physics"
    }

    fn summary(&self) -> &'static str {
        "Each headless session's physics world: body counts, raycasts, a dump of every body, and test bodies to spawn."
    }

    fn tools(&self) -> Vec<ToolDesc> {
        vec![
            ToolDesc::new(
                "physics_stats",
                "Physics stats",
                "The session's physics bodies by kind, sleeping and awake dynamic bodies against the physics.max_active_bodies limit, colliders, joints, the physics tick and a state hash. `enabled` is false until a body is spawned.",
                Permission::WorldRead,
            )
            .input(session_only()),
            ToolDesc::new(
                "physics_raycast",
                "Cast a ray",
                "Casts one ray through the session's physics world against every solid collider. Returns the nearest hit (position, normal, distance, body, collider and entity) or null.",
                Permission::WorldRead,
            )
            .input(json!({
                "type": "object",
                "properties": {
                    "session": session_arg(),
                    "origin": vec3(),
                    "dir": vec3(),
                    "max_dist": { "type": "number", "exclusiveMinimum": 0, "maximum": 100000 }
                },
                "required": ["session", "origin", "dir", "max_dist"],
                "additionalProperties": false
            })),
            ToolDesc::new(
                "physics_snapshot",
                "Dump the physics state",
                "Every body in the session's physics world in handle order: kind, entity, position, rotation (x y z w), linear and angular velocity and whether it sleeps, with the physics tick and state hash. Equal hashes mean bit-identical physics.",
                Permission::WorldRead,
            )
            .input(session_only()),
            ToolDesc::new(
                "physics_spawn_test_body",
                "Spawn a test body",
                "Spawns an entity with a body and a box or sphere collider; physics_stats and physics_raycast see it after the next step. `size` is the box's half extents or the sphere's radius. The first call adds physics to the session.",
                Permission::WorldWrite,
            )
            .input(json!({
                "type": "object",
                "properties": {
                    "session": session_arg(),
                    "shape": { "enum": ["box", "sphere"] },
                    "size": vec3(),
                    "at": vec3(),
                    "kind": { "enum": ["dynamic", "kinematic", "static"] },
                    "velocity": vec3()
                },
                "required": ["session", "shape", "at"],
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
        let mut sessions = lock(&self.0);
        let id = args.required_str("session")?;
        let session = sessions.session(id)?;
        let world = &mut session.world;
        let value = match tool {
            "physics_stats" => match world.resource::<PhysicsWorld>() {
                None => json!({ "session": id, "enabled": false }),
                Some(physics) => {
                    let stats = physics.stats();
                    json!({
                        "session": id,
                        "enabled": true,
                        "bodies": {
                            "dynamic": stats.dynamic,
                            "kinematic": stats.kinematic,
                            "static": stats.statics,
                            "sleeping": stats.sleeping
                        },
                        "active": physics.active_bodies(),
                        "max_active_bodies": physics.desc().max_active_bodies,
                        "colliders": stats.colliders,
                        "joints": stats.joints,
                        "tick": stats.tick,
                        "hash": format!("{:016x}", physics.state_hash())
                    })
                }
            },
            "physics_raycast" => {
                let physics = physics(world)?;
                let origin = triple(args, "origin")?.unwrap_or_default();
                let dir = triple(args, "dir")?.unwrap_or_default();
                let dir = Vec3::new(dir[0] as f32, dir[1] as f32, dir[2] as f32);
                if dir.length() < 1e-6 {
                    return Err(ToolError::invalid("/dir", "expected a non-zero direction"));
                }
                let max_dist = args.f64("max_dist").unwrap_or(0.0) as f32;
                let ray = Ray::new(
                    WorldPos(DVec3::new(origin[0], origin[1], origin[2])),
                    dir,
                    max_dist,
                );
                match physics.query().raycast(&ray, &QueryFilter::default()) {
                    None => Value::Null,
                    Some(hit) => json!({
                        "position": pos(hit.position),
                        "normal": v3(hit.normal),
                        "distance": hit.distance,
                        "body": format!("{:#x}", hit.body.to_bits()),
                        "collider": format!("{:#x}", hit.collider.to_bits()),
                        "entity": hit.entity.map(entity_id)
                    }),
                }
            }
            "physics_snapshot" => {
                let physics = physics(world)?;
                let bodies: Vec<Value> = physics
                    .bodies()
                    .into_iter()
                    .filter_map(|body| {
                        let (at, rotation) = physics.body_pose(body)?;
                        let (linear, angular) = physics.body_velocity(body)?;
                        Some(json!({
                            "body": format!("{:#x}", body.to_bits()),
                            "kind": kind_name(physics.body_kind(body)?),
                            "entity": physics.body_entity(body).map(entity_id),
                            "position": pos(at),
                            "rotation": [rotation.x, rotation.y, rotation.z, rotation.w],
                            "linear_velocity": v3(linear),
                            "angular_velocity": v3(angular),
                            "sleeping": physics.is_sleeping(body).unwrap_or(false)
                        }))
                    })
                    .collect();
                json!({
                    "session": id,
                    "tick": physics.tick(),
                    "hash": format!("{:016x}", physics.state_hash()),
                    "bodies": bodies
                })
            }
            "physics_spawn_test_body" => {
                let at = triple(args, "at")?.unwrap_or_default();
                let kind = match args.str("kind").unwrap_or("dynamic") {
                    "static" => BodyKind::Static,
                    "kinematic" => BodyKind::Kinematic,
                    _ => BodyKind::Dynamic,
                };
                let shape = match (args.str("shape"), triple(args, "size")?) {
                    (Some("sphere"), size) => ShapeRef::sphere(size.map_or(0.5, |s| s[0] as f32)),
                    (_, size) => {
                        let s = size.unwrap_or([0.5; 3]);
                        ShapeRef::cuboid(Vec3::new(s[0] as f32, s[1] as f32, s[2] as f32))
                    }
                };
                let velocity = triple(args, "velocity")?.unwrap_or_default();
                ensure_physics(world)?;
                let entity = world.spawn();
                let failed = |err: euc_ecs::EcsError| ToolError::failed(err.to_string());
                let transform = WorldTransform::at(WorldPos(DVec3::new(at[0], at[1], at[2])));
                world.insert(entity, transform).map_err(failed)?;
                world.insert(entity, RigidBody::new(kind)).map_err(failed)?;
                world.insert(entity, Collider::new(shape)).map_err(failed)?;
                let linear = Vec3::new(velocity[0] as f32, velocity[1] as f32, velocity[2] as f32);
                world
                    .insert(
                        entity,
                        Velocity {
                            linear,
                            ..Velocity::default()
                        },
                    )
                    .map_err(failed)?;
                json!({ "session": id, "entity": entity_id(entity) })
            }
            _ => return Err(ToolError::failed(format!("`{tool}` has no handler"))),
        };
        Ok(value.into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sessions::{SessionSurface, Sessions};
    use euc_agent_surface::{Grants, Registry};

    fn registry() -> Registry {
        let sessions = Sessions::sandbox();
        let mut registry = Registry::new(Grants::all());
        registry.register(SessionSurface(sessions.clone())).unwrap();
        registry.register(PhysicsSurface(sessions)).unwrap();
        registry
    }

    fn call(registry: &mut Registry, tool: &str, args: Value) -> Result<Value, ToolError> {
        registry
            .call(tool, &args, &CallContext::new("test"))
            .map(|out| out.value)
    }

    #[test]
    fn a_body_falls_onto_the_floor_and_answers_rays() {
        let mut registry = registry();
        call(&mut registry, "session_open", json!({})).unwrap();
        let stats = call(&mut registry, "physics_stats", json!({ "session": "s1" })).unwrap();
        assert_eq!(stats["enabled"], false);
        let err = call(
            &mut registry,
            "physics_snapshot",
            json!({ "session": "s1" }),
        )
        .unwrap_err();
        assert!(err.to_string().contains("physics_spawn_test_body"), "{err}");

        call(
            &mut registry,
            "physics_spawn_test_body",
            json!({ "session": "s1", "shape": "box", "size": [20.0, 0.5, 20.0], "at": [0.0, -0.5, 0.0], "kind": "static" }),
        )
        .unwrap();
        let ball = call(
            &mut registry,
            "physics_spawn_test_body",
            json!({ "session": "s1", "shape": "sphere", "size": [0.5, 0.5, 0.5], "at": [0.0, 3.0, 0.0] }),
        )
        .unwrap();
        call(
            &mut registry,
            "session_step",
            json!({ "session": "s1", "ticks": 120 }),
        )
        .unwrap();

        let stats = call(&mut registry, "physics_stats", json!({ "session": "s1" })).unwrap();
        assert_eq!(stats["enabled"], true);
        assert_eq!(stats["bodies"]["dynamic"], 1);
        assert_eq!(stats["bodies"]["static"], 1);
        assert_eq!(stats["colliders"], 2);
        assert_eq!(stats["tick"], 120);
        assert_eq!(stats["max_active_bodies"], 20_000);

        let snapshot = call(
            &mut registry,
            "physics_snapshot",
            json!({ "session": "s1" }),
        )
        .unwrap();
        assert_eq!(snapshot["hash"], stats["hash"]);
        let bodies = snapshot["bodies"].as_array().unwrap();
        assert_eq!(bodies.len(), 2);
        let dynamic = bodies.iter().find(|b| b["kind"] == "dynamic").unwrap();
        assert_eq!(dynamic["entity"], ball["entity"]);
        let y = dynamic["position"][1].as_f64().unwrap();
        assert!((y - 0.5).abs() < 0.05, "the ball rests on the floor at {y}");

        let hit = call(
            &mut registry,
            "physics_raycast",
            json!({ "session": "s1", "origin": [0.0, 10.0, 0.0], "dir": [0.0, -1.0, 0.0], "max_dist": 50.0 }),
        )
        .unwrap();
        assert_eq!(hit["entity"], ball["entity"]);
        let top = hit["position"][1].as_f64().unwrap();
        assert!((top - 1.0).abs() < 0.05, "{hit}");
        let miss = call(
            &mut registry,
            "physics_raycast",
            json!({ "session": "s1", "origin": [0.0, 10.0, 0.0], "dir": [0.0, 1.0, 0.0], "max_dist": 50.0 }),
        )
        .unwrap();
        assert!(miss.is_null());
        let err = call(
            &mut registry,
            "physics_raycast",
            json!({ "session": "s1", "origin": [0.0, 0.0, 0.0], "dir": [0.0, 0.0, 0.0], "max_dist": 1.0 }),
        )
        .unwrap_err();
        assert!(err.to_string().contains("non-zero"), "{err}");
    }

    #[test]
    fn the_same_spawns_and_steps_give_the_same_physics_hash() {
        let run = || {
            let mut registry = registry();
            call(&mut registry, "session_open", json!({})).unwrap();
            for i in 0..4 {
                call(
                    &mut registry,
                    "physics_spawn_test_body",
                    json!({ "session": "s1", "shape": "box", "at": [f64::from(i) * 0.3, 1.0 + f64::from(i) * 1.1, 0.0], "velocity": [1.0, 0.0, 0.0] }),
                )
                .unwrap();
            }
            call(
                &mut registry,
                "session_step",
                json!({ "session": "s1", "ticks": 60 }),
            )
            .unwrap();
            call(
                &mut registry,
                "physics_snapshot",
                json!({ "session": "s1" }),
            )
            .unwrap()
        };
        let (a, b) = (run(), run());
        assert_eq!(a, b);
        assert_eq!(a["tick"], 60);
    }

    #[test]
    fn engine_registry_lists_the_physics_namespace() {
        let root = std::env::temp_dir().join("euc_engine_mcp_physics_namespaces");
        let mut registry = crate::engine_registry(&root, Grants::all()).unwrap();
        let namespaces = call(&mut registry, "surface_namespaces", json!({})).unwrap();
        let physics = namespaces["namespaces"]
            .as_array()
            .unwrap()
            .iter()
            .find(|namespace| namespace["name"] == "physics")
            .expect("physics is listed");
        assert_eq!(physics["tools"], 4);
        // Read-only grants still read and spawn: sessions live in memory.
        let mut read_only = Registry::new(Grants::read_only());
        read_only
            .register(PhysicsSurface(Sessions::sandbox()))
            .unwrap();
        let err = call(&mut read_only, "physics_stats", json!({ "session": "s9" })).unwrap_err();
        assert!(err.to_string().contains("session_open"), "{err}");
    }
}
