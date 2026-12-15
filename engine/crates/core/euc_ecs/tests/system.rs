//! Function systems with typed parameters (ECS-03).

use euc_ecs::{
    Commands, Component, EcsError, Entity, Event, EventReader, EventWriter, ExecutorMode, Local,
    Query, Res, ResMut, Resource, SpawnCommands, With, World, WorldDesc,
};

#[derive(Clone, Copy, Debug, PartialEq)]
struct Pos(f32);
impl Component for Pos {}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Vel(f32);
impl Component for Vel {}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Health(i32);
impl Component for Health {}

#[derive(Clone, Copy, Debug, PartialEq)]
struct A(u32);
impl Component for A {}

#[derive(Clone, Copy, Debug, PartialEq)]
struct B(u32);
impl Component for B {}

struct Time {
    dt: f32,
}
impl Resource for Time {}

#[derive(Default)]
struct Log(Vec<String>);
impl Resource for Log {}

#[derive(Clone, Debug, PartialEq)]
struct Hurt(Entity, i32);
impl Event for Hurt {}

fn integrate(mut bodies: Query<(&mut Pos, &Vel)>, time: Res<Time>) {
    for (pos, vel) in bodies.iter_mut() {
        pos.0 += vel.0 * time.dt;
    }
}

fn hurt_the_far(bodies: Query<(Entity, &Pos)>, mut hurt: EventWriter<Hurt>) {
    for (entity, pos) in bodies.iter() {
        if pos.0 > 10.0 {
            hurt.send(Hurt(entity, 5));
        }
    }
}

fn apply_hurt(
    events: EventReader<Hurt>,
    mut health: Query<&mut Health>,
    mut log: ResMut<Log>,
    mut runs: Local<u32>,
) {
    *runs += 1;
    for Hurt(entity, amount) in events.read() {
        if let Some(health) = health.get_mut(*entity) {
            health.0 -= amount;
            log.0.push(format!("run {} hurt {}", *runs, entity.index()));
        }
    }
}

fn world() -> World {
    let mut world = World::new(WorldDesc::default());
    world.insert_resource(Time { dt: 1.0 });
    world.insert_resource(Log::default());
    world
}

#[test]
fn function_system_reads_and_writes() {
    let mut world = world();
    let near = world.spawn();
    world.insert(near, Pos(0.0)).unwrap();
    world.insert(near, Vel(1.0)).unwrap();
    world.insert(near, Health(20)).unwrap();
    let far = world.spawn();
    world.insert(far, Pos(9.0)).unwrap();
    world.insert(far, Vel(2.0)).unwrap();
    world.insert(far, Health(20)).unwrap();
    world.add_fn_system(integrate).unwrap();
    world.add_fn_system(hurt_the_far).unwrap();
    world.add_fn_system(apply_hurt).unwrap();
    // The far ones are hurt where this tick moved them (ECS-12e).
    world.chain(euc_ecs::ScheduleLabel::Tick, &["integrate", "hurt_the_far"]);
    assert_eq!(
        world.system_names().collect::<Vec<_>>(),
        ["integrate", "hurt_the_far", "apply_hurt"]
    );

    world.run_schedule();
    assert_eq!(world.get::<Pos>(far), Some(&Pos(11.0)));
    // Sent this run; readers see it next run.
    assert_eq!(world.get::<Health>(far), Some(&Health(20)));
    world.run_schedule();
    assert_eq!(world.get::<Health>(far), Some(&Health(15)));
    assert_eq!(world.get::<Health>(near), Some(&Health(20)));
    assert_eq!(
        world.resource::<Log>().unwrap().0,
        [format!("run 2 hurt {}", far.index())]
    );
}

fn write_a(mut q: Query<&mut A>) {
    for a in q.iter_mut() {
        a.0 += 1;
    }
}

fn write_a_again(mut q: Query<&mut A, With<B>>) {
    for a in q.iter_mut() {
        a.0 += 10;
    }
}

fn read_a(q: Query<&A>, mut log: ResMut<Log>) {
    log.0.push(format!("{}", q.iter().count()));
}

fn write_b(mut q: Query<&mut B>) {
    for b in q.iter_mut() {
        b.0 += 1;
    }
}

#[test]
fn planner_uses_parameter_access() {
    let mut world = world();
    let e = world.spawn();
    world.insert(e, A(0)).unwrap();
    world.insert(e, B(0)).unwrap();
    world.add_fn_system(write_a).unwrap();
    world.add_fn_system(write_a_again).unwrap();
    world.add_fn_system(read_a).unwrap();
    world.add_fn_system(write_b).unwrap();
    world.set_executor(ExecutorMode::Parallel);
    world.run_schedule();
    let plan = world.last_plan().to_vec();
    let wave_of = |name: &str| plan.iter().position(|wave| wave.contains(&name)).unwrap();
    assert_ne!(
        wave_of("write_a"),
        wave_of("write_a_again"),
        "two writers of A"
    );
    assert_ne!(wave_of("write_a"), wave_of("read_a"));
    // First fit puts `write_b` beside `write_a`; the pair table shows it may share with
    // `read_a` too.
    assert_eq!(wave_of("write_a"), wave_of("write_b"));
    let conflicts = world.conflicts();
    assert!(conflicts.contains(&("write_a", "write_a_again")));
    assert!(!conflicts.contains(&("read_a", "write_b")), "{conflicts:?}");
    assert_eq!(world.get::<A>(e), Some(&A(11)));
    assert_eq!(world.get::<B>(e), Some(&B(1)));
}

fn greedy(_a: Query<&mut Pos>, _b: Query<(Entity, &Pos)>) {}

fn double_resource(_a: Res<Time>, _b: ResMut<Time>) {}

#[test]
fn conflicting_params_refused() {
    let mut world = world();
    match world.add_fn_system(greedy) {
        Err(EcsError::SystemConflict { system, ty, how }) => {
            assert_eq!(system, "greedy");
            assert!(ty.ends_with("Pos"), "{ty}");
            assert!(how.contains("&mut"), "{how}");
        }
        other => panic!("expected a conflict, got {other:?}"),
    }
    let err = world.add_fn_system(double_resource).unwrap_err();
    assert!(err.to_string().contains("double_resource"), "{err}");
    assert!(err.to_string().contains("Time"), "{err}");
    assert_eq!(
        world.system_names().count(),
        0,
        "refused systems are not added"
    );
}

fn first(mut commands: Commands, mut log: ResMut<Log>) {
    log.0.push("first ran".into());
    commands.push(|world| {
        world
            .resource_mut::<Log>()
            .unwrap()
            .0
            .push("first 1".into())
    });
    commands.push(|world| {
        world
            .resource_mut::<Log>()
            .unwrap()
            .0
            .push("first 2".into())
    });
}

fn second(mut commands: SpawnCommands, mut log: ResMut<Log>) {
    log.0.push("second ran".into());
    commands.spawn_with(|world, entity| {
        world.insert(entity, A(7)).unwrap();
        world
            .resource_mut::<Log>()
            .unwrap()
            .0
            .push("second 1".into());
    });
}

#[test]
fn commands_apply_in_system_then_submission_order() {
    let mut world = world();
    world.add_fn_system(first).unwrap();
    world.add_fn_system(second).unwrap();
    // Commands apply in system order: first's before second's (ECS-12e).
    world.chain(euc_ecs::ScheduleLabel::Tick, &["first", "second"]);
    world.add_system("old", |world| {
        world.defer(|world| world.resource_mut::<Log>().unwrap().0.push("old 1".into()));
    });
    world.run_schedule();
    assert_eq!(
        world.resource::<Log>().unwrap().0,
        [
            "first ran",
            "second ran",
            "first 1",
            "first 2",
            "second 1",
            "old 1"
        ]
    );
    let mut spawned = world.query::<&A>();
    assert_eq!(spawned.iter(&world).copied().collect::<Vec<_>>(), [A(7)]);
}

fn reader(q: Query<&Pos>, mut log: ResMut<Log>) {
    log.0.push(format!("{}", q.iter().count()));
}

fn other_reader(_q: Query<&Vel>) {}

#[test]
fn exclusive_system_runs_alone() {
    let mut world = world();
    world.add_fn_system(reader).unwrap();
    world.add_fn_system(other_reader).unwrap();
    world
        .add_fn_system(|world: &mut World| {
            let e = world.spawn();
            world.insert(e, Pos(0.0)).unwrap();
        })
        .unwrap();
    world.add_fn_system(other_reader).unwrap();
    world.set_executor(ExecutorMode::Parallel);
    world.run_schedule();
    let plan = world.last_plan().to_vec();
    let exclusive = plan
        .iter()
        .find(|wave| wave.iter().any(|name| name.contains("closure")))
        .unwrap();
    assert_eq!(exclusive.len(), 1, "{plan:?}");
    assert!(
        plan.iter().any(|wave| wave.len() > 1),
        "readers share a wave: {plan:?}"
    );
    world.run_schedule();
    assert_eq!(world.resource::<Log>().unwrap().0, ["0", "1"]);
}

fn mark_changed(mut q: Query<&mut Pos>) {
    for pos in q.iter_mut() {
        pos.0 += 1.0;
    }
}

fn count_changed(q: Query<Entity, euc_ecs::Changed<Pos>>, mut log: ResMut<Log>) {
    log.0.push(format!("{}", q.iter().count()));
}

#[test]
fn systems_see_changes_from_earlier_systems() {
    let mut world = world();
    let e = world.spawn();
    world.insert(e, Pos(0.0)).unwrap();
    world.add_fn_system(count_changed).unwrap();
    world.add_fn_system(mark_changed).unwrap();
    // The counter sees the last run's mark, not this run's (ECS-12e).
    world.chain(
        euc_ecs::ScheduleLabel::Tick,
        &["count_changed", "mark_changed"],
    );
    world.run_schedule();
    world.run_schedule();
    // The first run sees the insert; every later run sees the last run's write.
    assert_eq!(world.resource::<Log>().unwrap().0, ["1", "1"]);
}

/// A system added between two others keeps both edges, whatever the insertion order (NETC-13).
#[test]
fn a_system_between_two_keeps_both_edges() {
    let names =
        |w: &World| -> Vec<&'static str> { w.last_plan().iter().flatten().copied().collect() };
    let desc = |name| euc_ecs::SystemDesc {
        name,
        reads: &[],
        writes: &["x"],
    };
    // Added first, so insertion order alone would run it first.
    let mut w = World::new(WorldDesc::default());
    w.add_system_between("in", "step", desc("mid"), |_| {});
    w.add_system_with(desc("in"), |_| {});
    w.add_system_before("out", desc("step"), |_| {});
    w.add_system_between("step", "out", desc("late"), |_| {});
    w.add_system_with(desc("out"), |_| {});
    w.run_schedule();
    assert_eq!(names(&w), ["in", "mid", "step", "late", "out"]);
}
