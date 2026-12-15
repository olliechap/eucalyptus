//! ECS-26: Parallel mode hands out the entity ids Deterministic mode does, applies a wave's
//! commands in schedule order, and leaves no system a no-op after a panic
//! (`reviews/p4m-b6a-plan-ruling.md`, tests T1 to T4 and T6; T5 is in `euc_verify`).

use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::{Arc, Mutex};

use euc_ecs::{
    Commands, Component, ExecutorMode, IntoSystem, Local, Query, Res, ResMut, Resource,
    SpawnCommands, SystemDesc, World, WorldDesc,
};
use euc_kernel::{JobMode, JobSystem};
use serde::{Deserialize, Serialize};

/// A [`JobMode::Shuffle`] seed that runs the second job of a two-job wave first; the probe in
/// each test checks it still does, so a change to the shuffle fails loudly instead of leaving
/// the tests unable to see a wrong order.
const LATER_FIRST: u64 = 1;

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
struct Born(u8, u32);
impl Component for Born {}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
struct Pos(f32);
impl Component for Pos {}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
struct Vel(f32);
impl Component for Vel {}

/// The order systems started in.
#[derive(Default)]
struct Started(Mutex<Vec<&'static str>>);
impl Resource for Started {}

impl Started {
    fn mark(&self, name: &'static str) {
        self.0.lock().unwrap().push(name);
    }
}

fn started(world: &World) -> Vec<&'static str> {
    world
        .resource::<Started>()
        .unwrap()
        .0
        .lock()
        .unwrap()
        .clone()
}

fn world(mode: ExecutorMode) -> World {
    let mut world = World::new(WorldDesc::default());
    world.register_reflected::<Born>("Born");
    world.register_reflected::<Pos>("Pos");
    world.register_reflected::<Vel>("Vel");
    world.insert_resource(Started::default());
    world.set_executor(mode);
    let jobs = match mode {
        ExecutorMode::Parallel => JobSystem::with_mode(0, JobMode::Shuffle { seed: LATER_FIRST }),
        ExecutorMode::Deterministic => JobSystem::new(1),
    };
    world.set_job_system(Arc::new(jobs));
    world
}

fn probe_a(started: Res<Started>, _: Query<&Pos>) {
    started.mark("probe.a");
}

fn probe_b(started: Res<Started>, _: Query<&Vel>) {
    started.mark("probe.b");
}

/// The job order the tests rely on: two systems that share a wave start later-first.
fn later_starts_first() {
    let mut world = world(ExecutorMode::Parallel);
    world.add_fn_system(probe_a).unwrap();
    world.add_fn_system(probe_b).unwrap();
    world.run_schedule();
    assert_eq!(world.last_plan(), [vec!["probe_a", "probe_b"]]);
    assert_eq!(
        started(&world),
        ["probe.b", "probe.a"],
        "seed {LATER_FIRST} no longer runs the later system first; pick another"
    );
}

fn spawn_a(mut commands: SpawnCommands, started: Res<Started>, _: Query<&Pos>) {
    started.mark("spawn.a");
    for k in 0..3 {
        let entity = commands.spawn();
        commands.insert(entity, Born(0, k));
    }
}

fn spawn_b(mut commands: SpawnCommands, started: Res<Started>, _: Query<&Vel>) {
    started.mark("spawn.b");
    for k in 0..3 {
        commands.spawn_with(move |world, entity| world.insert(entity, Born(1, k)).unwrap());
    }
}

fn despawn_some(mut commands: Commands, born: Query<(euc_ecs::Entity, &Born)>) {
    // Frees slots, so later reservations reuse them in order.
    for (entity, born) in born.iter() {
        if born.1 == 1 {
            commands.despawn(entity);
        }
    }
}

fn spawning_world(mode: ExecutorMode) -> World {
    let mut world = world(mode);
    world
        .add_fn_system(spawn_a.into_system().named("spawn.a"))
        .unwrap();
    world
        .add_fn_system(spawn_b.into_system().named("spawn.b"))
        .unwrap();
    world.add_fn_system(despawn_some).unwrap();
    // This file tests the executors' own order of pairs nothing orders, so they are allowed,
    // not ordered (ECS-12e).
    world.allow_ambiguity("spawn.a", "spawn.b");
    world
}

/// T1: two spawning systems with disjoint data never share a wave, and the ids, the
/// snapshot and the change ticks equal Deterministic's under a job order that runs the later
/// system first.
#[test]
fn spawning_systems_take_ids_in_schedule_order() {
    later_starts_first();
    let mut reference = spawning_world(ExecutorMode::Deterministic);
    let mut parallel = spawning_world(ExecutorMode::Parallel);
    for _ in 0..10 {
        reference.run_schedule();
        parallel.run_schedule();
    }
    // The property first, so a regression shows the ids diverging; then the plan behind it.
    assert_eq!(
        parallel.snapshot_ron().unwrap(),
        reference.snapshot_ron().unwrap(),
        "the ids differ between modes"
    );
    let plan = parallel.last_plan();
    let wave_of = |name: &str| plan.iter().position(|w| w.contains(&name)).unwrap();
    assert_ne!(wave_of("spawn.a"), wave_of("spawn.b"), "{plan:?}");
    assert_eq!(parallel.change_tick(), reference.change_tick());
}

fn plain_c(mut commands: Commands, started: Res<Started>, _: Query<&Vel>) {
    started.mark("plain.c");
    commands.push(|_| {});
}

/// T2: a system that only takes `Commands` keeps its parallelism beside a spawner.
#[test]
fn commands_alone_do_not_serialize() {
    let mut world = world(ExecutorMode::Parallel);
    world
        .add_fn_system(spawn_a.into_system().named("spawn.a"))
        .unwrap();
    world
        .add_fn_system(plain_c.into_system().named("plain.c"))
        .unwrap();
    world.run_schedule();
    assert_eq!(world.last_plan(), [vec!["spawn.a", "plain.c"]]);
}

#[derive(Default)]
struct X(u32);
impl Resource for X {}

fn write_x(mut x: ResMut<X>) {
    x.0 += 1;
}

fn r1(mut commands: SpawnCommands, x: Res<X>) {
    let n = x.0;
    commands.spawn_with(move |world, entity| world.insert(entity, Born(1, n)).unwrap());
}

fn r2(mut commands: SpawnCommands) {
    commands.spawn_with(|world, entity| world.insert(entity, Born(2, 0)).unwrap());
}

fn reservers(mode: ExecutorMode) -> World {
    let mut world = world(mode);
    world.insert_resource(X::default());
    world
        .add_fn_system(write_x.into_system().named("a"))
        .unwrap();
    world.add_fn_system(r1.into_system().named("r1")).unwrap();
    world.add_fn_system(r2.into_system().named("r2")).unwrap();
    // This file tests the executors' own order of pairs nothing orders, so they are allowed,
    // not ordered (ECS-12e).
    world.allow_ambiguity("a", "r1");
    world.allow_ambiguity("r1", "r2");
    world
}

/// T3 (with ECS-32): R2 only spawns, but runs after R1, which waits for A's write.
#[test]
fn a_later_reserver_never_runs_in_an_earlier_wave() {
    let mut reference = reservers(ExecutorMode::Deterministic);
    let mut parallel = reservers(ExecutorMode::Parallel);
    for _ in 0..5 {
        reference.run_schedule();
        parallel.run_schedule();
    }
    assert_eq!(parallel.last_plan(), [vec!["a"], vec!["r1"], vec!["r2"]]);
    assert_eq!(
        parallel.snapshot_binary().unwrap(),
        reference.snapshot_binary().unwrap()
    );
}

#[derive(Default)]
struct Trail(Vec<&'static str>);
impl Resource for Trail {}

fn push_p(mut commands: Commands, started: Res<Started>, _: Query<&Pos>) {
    started.mark("push.p");
    commands.push(|world| world.resource_mut::<Trail>().unwrap().0.push("p"));
}

fn push_q(mut commands: Commands, started: Res<Started>, _: Query<&Vel>) {
    started.mark("push.q");
    commands.push(|world| world.resource_mut::<Trail>().unwrap().0.push("q"));
}

fn hold_x(mut x: ResMut<X>) {
    x.0 += 1;
}

/// Pushes after reading `x`, so it waits a wave for `hold_x` while `push_q` does not.
fn push_p_after_x(mut commands: Commands, _: ResMut<X>) {
    commands.push(|world| world.resource_mut::<Trail>().unwrap().0.push("p"));
}

/// T4: systems push commands that write one resource; they apply in schedule order whatever
/// order the jobs finished in (two in one wave, q finishing first) and whatever wave each
/// landed in (p in a later wave than q, which comes after it in the schedule).
#[test]
fn a_waves_commands_apply_in_schedule_order() {
    later_starts_first();
    let mut results = Vec::new();
    for mode in [ExecutorMode::Deterministic, ExecutorMode::Parallel] {
        let mut world = world(mode);
        world.insert_resource(Trail::default());
        world
            .add_fn_system(push_p.into_system().named("push.p"))
            .unwrap();
        world
            .add_fn_system(push_q.into_system().named("push.q"))
            .unwrap();
        for _ in 0..3 {
            world.run_schedule();
        }
        if mode == ExecutorMode::Parallel {
            assert_eq!(world.last_plan(), [vec!["push.p", "push.q"]]);
            assert_eq!(
                started(&world)[..2],
                ["push.q", "push.p"],
                "q started first"
            );
        }
        results.push(world.resource::<Trail>().unwrap().0.clone());
    }
    assert_eq!(results[0], ["p", "q", "p", "q", "p", "q"]);
    assert_eq!(results[0], results[1]);

    let mut results = Vec::new();
    for mode in [ExecutorMode::Deterministic, ExecutorMode::Parallel] {
        let mut world = world(mode);
        world.insert_resource(Trail::default());
        world.insert_resource(X::default());
        world.add_fn_system(hold_x).unwrap();
        world
            .add_fn_system(push_p_after_x.into_system().named("push.p"))
            .unwrap();
        // The executors' own order of an unordered pair is under test (ECS-12e).
        world.allow_ambiguity("hold_x", "push.p");
        world
            .add_fn_system(push_q.into_system().named("push.q"))
            .unwrap();
        world.run_schedule();
        if mode == ExecutorMode::Parallel {
            assert_eq!(
                world.last_plan(),
                [vec!["hold_x", "push.q"], vec!["push.p"]]
            );
        }
        results.push(world.resource::<Trail>().unwrap().0.clone());
    }
    assert_eq!(results[0], ["p", "q"]);
    assert_eq!(results[0], results[1]);
}

#[derive(Default)]
struct Fuse {
    blow: bool,
    runs: u32,
}
impl Resource for Fuse {}

/// Buffers a command, then panics once: the command must never apply (PR #706 review, S1).
fn fragile(mut fuse: ResMut<Fuse>, mut commands: Commands) {
    fuse.runs += 1;
    commands.push(|world| world.resource_mut::<Count>().unwrap().0 += 10_000);
    if fuse.blow {
        fuse.blow = false;
        panic!("blown");
    }
}

#[derive(Default)]
struct Count(u32);
impl Resource for Count {}

fn steady(mut count: ResMut<Count>, mut commands: Commands) {
    count.0 += 1;
    commands.push(|world| world.resource_mut::<Count>().unwrap().0 += 100);
}

/// Arms [`bad_command`] once.
#[derive(Default)]
struct Gate(Mutex<bool>);
impl Resource for Gate {}

fn bad_command(mut commands: Commands, gate: Res<Gate>) {
    let mut armed = gate.0.lock().unwrap();
    if std::mem::replace(&mut *armed, false) {
        commands.push(|_| panic!("bad command"));
    }
}

/// T6: after a caught panic in a system, a run condition or a command, every system still
/// runs on the next schedule run, in both modes, and a buffered command still applies.
#[test]
fn a_caught_panic_leaves_no_system_a_no_op() {
    for mode in [ExecutorMode::Deterministic, ExecutorMode::Parallel] {
        let mut world = world(mode);
        world.insert_resource(Fuse {
            blow: true,
            runs: 0,
        });
        world.insert_resource(Count::default());
        world.add_fn_system(fragile).unwrap();
        world.add_fn_system(steady).unwrap();
        // A panicking system.
        assert!(catch_unwind(AssertUnwindSafe(|| world.run_schedule())).is_err());
        world.run_schedule();
        assert_eq!(world.resource::<Fuse>().unwrap().runs, 2, "{mode:?}");
        // The panicking run's own command is dropped; `fragile`'s second run adds 10,000.
        // `steady` ran on the second run and its commands applied. In Deterministic mode it
        // never ran on the first (it comes after `fragile`); in Parallel mode the shuffle ran it
        // first, it finished, and what it buffered beside the panic applied too.
        let count = world.resource::<Count>().unwrap().0;
        let expected = match mode {
            ExecutorMode::Deterministic => 10_000 + 101,
            ExecutorMode::Parallel => 10_000 + 202,
        };
        assert_eq!(count, expected, "{mode:?}");

        // A panicking command at the sync point.
        world.add_fn_system(bad_command).unwrap();
        world.insert_resource(Gate(Mutex::new(true)));
        assert!(catch_unwind(AssertUnwindSafe(|| world.run_schedule())).is_err());
        let before = world.resource::<Fuse>().unwrap().runs;
        world.run_schedule();
        assert_eq!(
            world.resource::<Fuse>().unwrap().runs,
            before + 1,
            "{mode:?}"
        );
    }
}

static TRIPPED: Mutex<bool> = Mutex::new(false);

/// T6: a run condition that panics is still in place afterwards.
#[test]
fn a_panicking_run_condition_is_kept() {
    for mode in [ExecutorMode::Deterministic, ExecutorMode::Parallel] {
        *TRIPPED.lock().unwrap() = false;
        let mut world = world(mode);
        world.insert_resource(Count::default());
        world.add_fn_system(probe_a).unwrap();
        world.add_system_when(
            SystemDesc {
                name: "guarded",
                reads: &[],
                writes: &[],
            },
            |_| {
                let first = !std::mem::replace(&mut *TRIPPED.lock().unwrap(), true);
                if first {
                    panic!("condition");
                }
                false
            },
            |world| world.resource_mut::<Count>().unwrap().0 += 1,
        );
        assert!(catch_unwind(AssertUnwindSafe(|| world.run_schedule())).is_err());
        world.run_schedule();
        // The condition said no, so the system did not run: it was not dropped for a
        // system that always runs.
        assert_eq!(world.resource::<Count>().unwrap().0, 0, "{mode:?}");
    }
}

fn legacy_world(mode: ExecutorMode) -> World {
    let mut world = world(mode);
    world.add_system_with(
        SystemDesc {
            name: "l0",
            reads: &[],
            writes: &["x"],
        },
        |_| {},
    );
    world.add_system_with(
        SystemDesc {
            name: "l1",
            reads: &["x"],
            writes: &[],
        },
        |world| {
            let entity = world.spawn();
            world.insert(entity, Born(1, entity.index())).unwrap();
        },
    );
    world.add_system("l2", |world| {
        let entity = world.spawn();
        world.insert(entity, Born(2, entity.index())).unwrap();
    });
    // This file tests the executors' own order of pairs nothing orders, so they are allowed,
    // not ordered (ECS-12e).
    world.allow_ambiguity("l0", "l1");
    world
}

/// T7 (PR #706 review, B1): two systems that take the whole world, with disjoint declared
/// names, keep schedule order in Parallel mode even when the earlier one is held back a wave
/// by a name conflict, so they spawn the ids Deterministic mode gives.
#[test]
fn whole_world_systems_keep_schedule_order() {
    let mut reference = legacy_world(ExecutorMode::Deterministic);
    let mut parallel = legacy_world(ExecutorMode::Parallel);
    for _ in 0..5 {
        reference.run_schedule();
        parallel.run_schedule();
    }
    let plan = parallel.last_plan();
    let wave_of = |name: &str| plan.iter().position(|w| w.contains(&name)).unwrap();
    assert!(wave_of("l1") < wave_of("l2"), "{plan:?}");
    assert_eq!(
        parallel.snapshot_binary().unwrap(),
        reference.snapshot_binary().unwrap(),
        "{plan:?}"
    );
}

/// What the commands in the pending tests applied, in order.
#[derive(Default)]
struct Log(Vec<String>);
impl Resource for Log {}

fn mark(commands: &mut Commands, name: String) {
    commands.push(move |world| world.resource_mut::<Log>().unwrap().0.push(name));
}

fn log_of(world: &World) -> Vec<String> {
    world.resource::<Log>().unwrap().0.clone()
}

fn push_a(mut commands: Commands, mut run: Local<u32>) {
    *run += 1;
    mark(&mut commands, format!("a{}", *run));
}

/// Pushes `cN`, and panics on its first run.
fn push_c(mut commands: Commands, mut run: Local<u32>) {
    *run += 1;
    mark(&mut commands, format!("c{}", *run));
    if *run == 1 {
        panic!("c1");
    }
}

/// PR #706 re-review, R1: commands kept after a panic apply ahead of the next run's, in
/// schedule order, so a function system's later commands never jump a legacy system's earlier
/// change.
#[test]
fn kept_commands_apply_before_the_next_runs() {
    for mode in [ExecutorMode::Deterministic, ExecutorMode::Parallel] {
        let mut world = world(mode);
        world.insert_resource(Log::default());
        world.add_fn_system(push_a).unwrap();
        let run = Arc::new(Mutex::new(0u32));
        world.add_system("l", move |world| {
            let mut run = run.lock().unwrap();
            *run += 1;
            let name = format!("l{}", *run);
            world.defer(move |world| world.resource_mut::<Log>().unwrap().0.push(name));
        });
        world.add_fn_system(push_c).unwrap();
        assert!(catch_unwind(AssertUnwindSafe(|| world.run_schedule())).is_err());
        world.run_schedule();
        assert_eq!(log_of(&world), ["a1", "l1", "a2", "l2", "c2"], "{mode:?}");
    }
}

/// Panics on runs 2 of `p` and 1 of `q`.
fn push_pp(mut commands: Commands, mut run: Local<u32>, _: Query<&Pos>) {
    *run += 1;
    mark(&mut commands, format!("p{}", *run));
    if *run == 2 {
        panic!("p2");
    }
}

fn push_qq(mut commands: Commands, mut run: Local<u32>, _: Query<&Vel>) {
    *run += 1;
    mark(&mut commands, format!("q{}", *run));
    if *run == 1 {
        panic!("q1");
    }
}

/// PR #706 re-review, R1: a finished run's kept commands survive that system panicking on its
/// next run.
#[test]
fn kept_commands_survive_a_second_panic() {
    for mode in [ExecutorMode::Deterministic, ExecutorMode::Parallel] {
        let mut world = world(mode);
        world.insert_resource(Log::default());
        world.add_fn_system(push_pp).unwrap();
        world.add_fn_system(push_qq).unwrap();
        for _ in 0..2 {
            assert!(catch_unwind(AssertUnwindSafe(|| world.run_schedule())).is_err());
        }
        world.run_schedule();
        // Deterministic mode stops at the panic, so `q` never ran on run 2; in Parallel mode
        // both run in one wave and `q`'s second run finished beside `p`'s panic.
        let expected: &[&str] = match mode {
            ExecutorMode::Deterministic => &["p1", "p3", "q2"],
            ExecutorMode::Parallel => &["p1", "q2", "p3", "q3"],
        };
        assert_eq!(log_of(&world), expected, "{mode:?}");
    }
}

/// PR #706 re-review, R2: a deferred change that panics at a sync point leaves the changes
/// after it, and the later systems' commands, pending in order.
#[test]
fn a_panicking_flush_keeps_what_follows_in_order() {
    for mode in [ExecutorMode::Deterministic, ExecutorMode::Parallel] {
        let mut world = world(mode);
        world.insert_resource(Log::default());
        let armed = Arc::new(Mutex::new(true));
        world.add_system("d", move |world| {
            let blow = std::mem::replace(&mut *armed.lock().unwrap(), false);
            world.defer(move |world| {
                // A change deferred while the sync point applies, which then panics.
                world.defer(move |world| {
                    if blow {
                        panic!("flush");
                    }
                    world.resource_mut::<Log>().unwrap().0.push("d".into());
                });
                world.defer(|world| world.resource_mut::<Log>().unwrap().0.push("e".into()));
            });
        });
        world.add_fn_system(push_a).unwrap();
        assert!(catch_unwind(AssertUnwindSafe(|| world.run_schedule())).is_err());
        world.run_schedule();
        assert_eq!(log_of(&world), ["e", "a1", "d", "e", "a2"], "{mode:?}");
    }
}
