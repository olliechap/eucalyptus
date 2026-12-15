//! ECS-32: a parallel wave never runs a system before its ordering predecessors, or before a
//! system it conflicts with that comes earlier in the schedule, so the two executor modes
//! leave the same world.

use std::sync::{Arc, Mutex};

use euc_ecs::{ExecutorMode, IntoSystem, Res, ResMut, Resource, World, WorldDesc};
use euc_kernel::JobSystem;

#[derive(Default)]
struct X(u64);
impl Resource for X {}

#[derive(Default)]
struct Y(u64);
impl Resource for Y {}

#[derive(Default)]
struct Z(u64);
impl Resource for Z {}

/// The order systems ran in.
#[derive(Default)]
struct Log(Mutex<Vec<&'static str>>);
impl Resource for Log {}

fn a(mut x: ResMut<X>, log: Res<Log>) {
    x.0 += 1;
    log.0.lock().unwrap().push("a");
}

fn b(x: Res<X>, mut y: ResMut<Y>, log: Res<Log>) {
    y.0 = y.0 * 10 + x.0;
    log.0.lock().unwrap().push("b");
}

fn c(y: Res<Y>, mut z: ResMut<Z>, log: Res<Log>) {
    z.0 = z.0 * 100 + y.0;
    log.0.lock().unwrap().push("c");
}

fn world(mode: ExecutorMode) -> World {
    let mut world = World::new(WorldDesc::default());
    world.insert_resource(X::default());
    world.insert_resource(Y::default());
    world.insert_resource(Z::default());
    world.insert_resource(Log::default());
    world.set_executor(mode);
    world.set_job_system(Arc::new(JobSystem::new(4)));
    world
}

fn ran(world: &World) -> Vec<&'static str> {
    world.resource::<Log>().unwrap().0.lock().unwrap().clone()
}

/// A writes `x`, B reads `x` and writes `y`, C reads `y`. Before ECS-32, C (no conflict with
/// A) joined A's wave and ran before B.
#[test]
fn a_reader_of_a_later_write_waits_for_it() {
    let mut results = Vec::new();
    for mode in [ExecutorMode::Deterministic, ExecutorMode::Parallel] {
        let mut world = world(mode);
        world.add_fn_system(a).unwrap();
        world.add_fn_system(b).unwrap();
        world.add_fn_system(c).unwrap();
        // The executors' own order of pairs nothing orders is under test (ECS-12e).
        world.allow_ambiguity("a", "b");
        world.allow_ambiguity("b", "c");
        for _ in 0..3 {
            world.run_schedule();
        }
        assert_eq!(ran(&world)[..3], ["a", "b", "c"], "{mode:?}");
        if mode == ExecutorMode::Parallel {
            assert_eq!(world.last_plan(), [vec!["a"], vec!["b"], vec!["c"]]);
        }
        results.push((
            world.resource::<Y>().unwrap().0,
            world.resource::<Z>().unwrap().0,
        ));
    }
    assert_eq!(results[0], results[1], "the modes leave the same world");
}

fn first(log: Res<Log>) {
    log.0.lock().unwrap().push("first");
}

fn second(log: Res<Log>) {
    log.0.lock().unwrap().push("second");
}

/// An anchored pair with no conflicting access still runs in its anchor's order.
#[test]
fn a_system_added_after_another_runs_in_a_later_wave() {
    let mut world = world(ExecutorMode::Parallel);
    world.add_fn_system(first).unwrap();
    world
        .add_fn_system(second.into_system().after("first"))
        .unwrap();
    for _ in 0..20 {
        world.run_schedule();
    }
    assert_eq!(world.last_plan(), [vec!["first"], vec!["second"]]);
    let log = ran(&world);
    for pair in log.chunks(2) {
        assert_eq!(pair, ["first", "second"]);
    }
}

fn free(log: Res<Log>) {
    log.0.lock().unwrap().push("free");
}

/// A system with no predecessor and no conflict still joins the first wave.
#[test]
fn an_unconstrained_system_keeps_its_parallelism() {
    let mut world = world(ExecutorMode::Parallel);
    world.add_fn_system(a).unwrap();
    world.add_fn_system(b).unwrap();
    world.add_fn_system(free).unwrap();
    world.run_schedule();
    assert_eq!(world.last_plan(), [vec!["a", "free"], vec!["b"]]);
}
