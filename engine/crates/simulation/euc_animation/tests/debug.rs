//! What tools and debug views see (ANIM-02): reflected graph state, profiler zones around
//! evaluation, and skeleton and IK goal lines.

use std::sync::{Arc, Mutex};

use euc_animation::fixture::walker;
use euc_animation::*;
use euc_diagnostics::DebugDraw;
use euc_ecs::{ExecutorMode, World, WorldDesc};
use euc_kernel::{ProfilerHooks, TaskPriority};
use euc_math::{DVec3, WorldPos};
use euc_physics::{Collider, PhysicsPlugin, PhysicsWorldDesc, ShapeRef, SimJobs, WorldTransform};
use euc_reflect::{FromReflect, Reflect, Value};

#[test]
fn graph_state_reflects() {
    let (graph, _) = walker();
    let mut instance = AnimGraphInstance::new(graph);
    instance.set_float("speed", 1.2).unwrap();
    instance.set_bool("still", true).unwrap();
    let mut pose = Pose::default();
    let mut notifies = Vec::new();
    for _ in 0..6 {
        instance
            .evaluate(1.0 / 60.0, &mut pose, &mut notifies)
            .unwrap();
    }
    let state = instance.state_view();
    assert_eq!(state.graph, "walker");
    assert_eq!(state.params[0].name, "speed");
    assert_eq!(state.params[0].value, ParamValue::Float(1.2));
    assert_eq!(state.params[1].value, ParamValue::Bool(true));
    assert_eq!(state.machines[0].state, "still");
    assert!(state.machines[0].crossfade < 1.0, "a crossfade is running");

    let value = state.to_value();
    let Value::Struct { name, fields } = &value else {
        panic!("a struct: {value:?}");
    };
    assert_eq!(name, "AnimGraphState");
    assert_eq!(fields[0], ("graph".into(), Value::Str("walker".into())));
    assert_eq!(AnimGraphState::from_value(&value).unwrap(), state);
    let info = AnimGraphState::type_info();
    let names: Vec<_> = info.fields.iter().map(|f| f.name).collect();
    assert_eq!(names, ["graph", "params", "machines", "montages"]);
}

/// Records zone opens and closes.
#[derive(Default)]
struct Zones(Mutex<Vec<String>>);

impl ProfilerHooks for Zones {
    fn job_begin(&self, _name: &'static str, _priority: TaskPriority) {}
    fn zone_begin(&self, name: &'static str) {
        self.0.lock().unwrap().push(format!("+{name}"));
    }
    fn zone_end(&self, name: &'static str) {
        self.0.lock().unwrap().push(format!("-{name}"));
    }
}

fn world() -> (World, euc_ecs::Entity) {
    let mut world = World::new(WorldDesc::default());
    world.set_executor(ExecutorMode::Deterministic);
    world.insert_resource(SimJobs::new(0));
    PhysicsPlugin::new(PhysicsWorldDesc {
        deterministic: true,
        ..PhysicsWorldDesc::default()
    })
    .install(&mut world)
    .unwrap();
    AnimationPlugin::default().install(&mut world);
    let floor = world.spawn();
    world
        .insert(
            floor,
            WorldTransform::at(WorldPos(DVec3::new(0.0, -0.5, 0.0))),
        )
        .unwrap();
    world
        .insert(
            floor,
            Collider::new(ShapeRef::cuboid(euc_math::Vec3::new(10.0, 0.5, 10.0))),
        )
        .unwrap();
    let (graph, foot) = walker();
    let actor = world.spawn();
    world
        .insert(actor, WorldTransform::at(WorldPos::ORIGIN))
        .unwrap();
    world.insert(actor, AnimGraphInstance::new(graph)).unwrap();
    world.insert(actor, Pose::default()).unwrap();
    world.insert(actor, foot).unwrap();
    (world, actor)
}

#[test]
fn evaluation_opens_animation_zones() {
    let (mut world, _) = world();
    let zones = Arc::new(Zones::default());
    world
        .resource::<SimJobs>()
        .unwrap()
        .0
        .set_profiler(zones.clone());
    world.run_schedule();
    let seen = zones.0.lock().unwrap().clone();
    let ours: Vec<_> = seen
        .iter()
        .filter(|z| z.contains("euc.animation."))
        .cloned()
        .collect();
    assert_eq!(
        ours,
        [
            "+euc.animation.evaluate",
            "-euc.animation.evaluate",
            "+euc.animation.foot_probes",
            "-euc.animation.foot_probes",
            "+euc.animation.ik",
            "-euc.animation.ik",
        ]
    );
}

#[test]
fn debug_draw_shows_the_skeleton_and_ik_goals() {
    let (mut world, actor) = world();
    world.run_schedule();
    let pose = world.get::<Pose>(actor).unwrap().clone();
    let instance = world.get::<AnimGraphInstance>(actor).unwrap();
    let skeleton = Arc::clone(&instance.graph().skeleton);
    let placement = placement_of(&world, actor);
    let mut draw = DebugDraw::new();
    let mut scratch = Vec::new();
    draw_skeleton(
        &pose,
        &skeleton,
        placement,
        WorldPos::ORIGIN,
        &mut scratch,
        &mut draw,
    );
    // Ten joints, one root: nine bones.
    assert_eq!(draw.lines().len(), 9);
    let head = draw.lines()[8].b;
    assert!(head.y > 1.5, "the head is up: {head:?}");

    let goals = *world.get::<IkGoals>(actor).expect("foot IK left its goals");
    draw_ik_goals(&goals, placement, WorldPos::ORIGIN, &mut draw);
    assert_eq!(draw.lines().len(), 9 + 6);
    for (foot, target) in goals.0.iter().enumerate() {
        assert!(
            target.y.abs() < 0.2,
            "foot {foot} goal near the floor: {target:?}"
        );
    }
}
