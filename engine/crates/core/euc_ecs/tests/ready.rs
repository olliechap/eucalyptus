//! The ready-queue executor (ECS-12d): a system starts as soon as what it must follow has
//! finished, at its own kernel priority, and the world it leaves is the one Deterministic mode
//! leaves at any worker count and any finish order.

// `World::entities` lists every live entity for the digest below.
#![allow(deprecated)]

use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

use euc_ecs::{
    Component, Entity, ExecutorMode, IntoSystem, Query, Res, ResMut, Resource, ScheduleLabel,
    SpawnCommands, System, World, WorldDesc,
};
use euc_kernel::{JobMode, JobSystem, ProfilerHooks, TaskPriority};
use euc_math::{Rng, StreamId};

/// Two parties meet here or the test fails after 5 s: it never hangs.
struct Meeting {
    arrived: Mutex<u32>,
    met: Condvar,
}

impl Meeting {
    const fn new() -> Self {
        Self {
            arrived: Mutex::new(0),
            met: Condvar::new(),
        }
    }

    fn meet(&self, who: &str) {
        let mut arrived = self.arrived.lock().unwrap();
        *arrived += 1;
        self.met.notify_all();
        let (arrived, timeout) = self
            .met
            .wait_timeout_while(arrived, Duration::from_secs(5), |arrived| *arrived < 2)
            .unwrap();
        assert!(
            !timeout.timed_out() || *arrived >= 2,
            "{who} waited 5 s for its partner: c did not start while b still ran, so the \
             executor waited for b's wave"
        );
    }
}

static MEETING: Meeting = Meeting::new();

#[derive(Default)]
struct Ra(u32);
impl Resource for Ra {}
#[derive(Default)]
struct Rb(u32);
impl Resource for Rb {}
#[derive(Default)]
struct Rc(u32);
impl Resource for Rc {}

fn a(mut ra: ResMut<Ra>) {
    ra.0 += 1;
}

fn b(mut rb: ResMut<Rb>) {
    MEETING.meet("b");
    rb.0 += 1;
}

fn c(ra: Res<Ra>, mut rc: ResMut<Rc>) {
    MEETING.meet("c");
    rc.0 += ra.0;
}

#[test]
fn a_ready_system_starts_before_its_wave_mates_finish() {
    let mut world = World::new(WorldDesc::default());
    world.insert_resource(Ra::default());
    world.insert_resource(Rb::default());
    world.insert_resource(Rc::default());
    // A and B have no order and no conflict; C follows only A. The waves are {a, b} and {c},
    // so the wave executor starts C only after B, which waits for C.
    world.add_fn_system(a).unwrap();
    world.add_fn_system(b).unwrap();
    world.add_fn_system(c.into_system().after("a")).unwrap();
    world.set_executor(ExecutorMode::Parallel);
    world.set_job_system(Arc::new(JobSystem::new(3)));
    world.run_schedule();
    assert_eq!(world.resource::<Rc>().unwrap().0, 1);
    assert_eq!(world.resource::<Rb>().unwrap().0, 1);
}

// The generated schedule: values mixed in an order-sensitive way, so two writers of one value
// that ran in the other order leave another number.

trait Val: Component + Resource + Default {
    fn get(&self) -> u64;
    fn set(&mut self, value: u64);
}

macro_rules! values {
    ($($name:ident),*) => {$(
        #[derive(Clone, Copy, Debug, Default, PartialEq)]
        struct $name(u64);
        impl Component for $name {}
        impl Resource for $name {}
        impl Val for $name {
            fn get(&self) -> u64 { self.0 }
            fn set(&mut self, value: u64) { self.0 = value; }
        }
    )*};
}

values!(C0, C1, C2, C3, C4, C5, R0, R1, R2, R3);

fn mix(into: u64, from: u64) -> u64 {
    into.wrapping_mul(0x9E37_79B9_7F4A_7C15).rotate_left(7) ^ from.wrapping_add(1)
}

fn comp_from_comp<A: Val, B: Val>(mut rows: Query<(&mut A, &B)>) {
    for (into, from) in rows.iter_mut() {
        into.set(mix(into.get(), from.get()));
    }
}

fn res_from_comp<R: Val, A: Val>(mut into: ResMut<R>, rows: Query<&A>) {
    let sum = rows
        .iter()
        .fold(0u64, |sum, row| sum.wrapping_add(row.get()));
    let mixed = mix(into.get(), sum);
    into.set(mixed);
}

fn comp_from_res<A: Val, R: Val>(from: Res<R>, mut rows: Query<&mut A>) {
    for into in rows.iter_mut() {
        into.set(mix(into.get(), from.get()));
    }
}

fn res_from_res<R: Val, S: Val>(mut into: ResMut<R>, from: Res<S>) {
    let mixed = mix(into.get(), from.get());
    into.set(mixed);
}

/// Spawns one entity while there are fewer than 48, so the spawn order is part of the world.
fn spawner<A: Val>(rows: Query<(Entity, &A)>, mut commands: SpawnCommands) {
    let (count, sum) = rows.iter().fold((0u64, 0u64), |(count, sum), (_, row)| {
        (count + 1, sum.wrapping_add(row.get()))
    });
    if count < 48 {
        let e = commands.spawn();
        commands.insert(e, C0(sum));
        commands.insert(e, C1(count));
        commands.insert(e, C2(sum ^ count));
    }
}

type Make = fn() -> System;

macro_rules! makers {
    ($shape:ident: $(($a:ty, $b:ty)),* $(,)?) => {
        [$((|| $shape::<$a, $b>.into_system()) as Make),*]
    };
}

fn shapes() -> Vec<Make> {
    let mut out: Vec<Make> = Vec::new();
    out.extend(makers!(comp_from_comp:
        (C0, C1), (C0, C2), (C0, C3), (C1, C0), (C1, C2), (C1, C4), (C2, C0), (C2, C1),
        (C2, C5), (C3, C0), (C3, C4), (C4, C1), (C4, C3), (C5, C2), (C5, C0)));
    out.extend(makers!(res_from_comp:
        (R0, C0), (R0, C3), (R1, C1), (R1, C4), (R2, C2), (R2, C5), (R3, C0), (R3, C1)));
    out.extend(makers!(comp_from_res:
        (C0, R1), (C1, R2), (C2, R3), (C3, R0), (C4, R1), (C5, R2), (C0, R3), (C3, R2)));
    out.extend(makers!(res_from_res: (R0, R1), (R1, R2), (R2, R3), (R3, R0), (R0, R2)));
    out.extend([
        (|| spawner::<C0>.into_system()) as Make,
        (|| spawner::<C3>.into_system()) as Make,
    ]);
    out
}

/// A world of `systems` systems drawn from `seed`: random shapes, so random access, and each
/// system after a random earlier one with probability 1/4.
fn generated(seed: u64, systems: usize) -> World {
    let mut world = World::new(WorldDesc::default());
    let mut rng = Rng::stream(seed, StreamId::from_name("ecs.ready.generated"));
    for i in 0..16u64 {
        let e = world.spawn();
        world.insert(e, C0(i)).unwrap();
        world.insert(e, C1(i * 3)).unwrap();
        if i % 2 == 0 {
            world.insert(e, C2(i * 5)).unwrap();
            world.insert(e, C3(i * 7)).unwrap();
        }
        if i % 3 == 0 {
            world.insert(e, C4(i * 11)).unwrap();
            world.insert(e, C5(i * 13)).unwrap();
        }
    }
    world.insert_resource(R0(1));
    world.insert_resource(R1(2));
    world.insert_resource(R2(3));
    world.insert_resource(R3(4));
    let shapes = shapes();
    let mut names: Vec<&'static str> = Vec::new();
    for at in 0..systems {
        let shape = shapes[rng.range_u32(0..shapes.len() as u32) as usize];
        let name: &'static str = Box::leak(format!("s{at}").into_boxed_str());
        let mut system = shape().named(name);
        if at > 0 && rng.range_u32(0..4) == 0 {
            let earlier = names[rng.range_u32(0..at as u32) as usize];
            system = system.after(earlier);
        }
        world.add_fn_system(system).unwrap();
        names.push(name);
    }
    world
}

/// Every value in the world, in entity order, and for each component the tick it last changed
/// at (found by asking `changed` since each tick of the last run).
fn digest(world: &World, last_run: std::ops::Range<u64>) -> Vec<u64> {
    let mut out = vec![world.change_tick()];
    out.extend([
        world.resource::<R0>().unwrap().0,
        world.resource::<R1>().unwrap().0,
        world.resource::<R2>().unwrap().0,
        world.resource::<R3>().unwrap().0,
    ]);
    fn stamp<T: Val>(world: &World, e: Entity, last_run: &std::ops::Range<u64>) -> u64 {
        last_run
            .clone()
            .rev()
            .find(|since| world.changed::<T>(e, *since))
            .map_or(0, |since| since + 1)
    }
    let mut entities: Vec<Entity> = world.entities().collect();
    entities.sort_by_key(|e| (e.index(), e.generation()));
    for e in entities {
        out.push(u64::from(e.index()) << 32 | u64::from(e.generation()));
        macro_rules! each {
            ($($c:ident),*) => {$(
                out.push(world.get::<$c>(e).map_or(u64::MAX, |v| v.0));
                out.push(stamp::<$c>(world, e, &last_run));
            )*};
        }
        each!(C0, C1, C2, C3, C4, C5);
    }
    out
}

#[derive(Clone, Copy, Debug)]
enum Pool {
    Deterministic,
    Threads(usize),
    Shuffle(u64),
}

fn run(make: &dyn Fn() -> World, pool: Pool, ticks: u32) -> Vec<u64> {
    let mut world = make();
    match pool {
        Pool::Deterministic => {
            // The generated schedules leave conflicting pairs unordered, which a Deterministic
            // world refuses (ECS-12e). Chaining the planned order pins the order Deterministic
            // mode ran them in before ECS-12e, which is the order the ready queue must match.
            let order = world.planned_order(ScheduleLabel::Tick);
            world.chain(ScheduleLabel::Tick, &order);
            world.set_executor(ExecutorMode::Deterministic);
        }
        Pool::Threads(workers) => {
            world.set_executor(ExecutorMode::Parallel);
            world.set_job_system(Arc::new(JobSystem::new(workers)));
        }
        Pool::Shuffle(seed) => {
            world.set_executor(ExecutorMode::Parallel);
            world.set_job_system(Arc::new(JobSystem::with_mode(0, JobMode::Shuffle { seed })));
        }
    }
    for _ in 1..ticks {
        world.run_schedule();
    }
    let before = world.change_tick();
    world.run_schedule();
    let after = world.change_tick();
    digest(&world, before..after + 1)
}

fn pools() -> Vec<Pool> {
    let mut pools = vec![Pool::Threads(1), Pool::Threads(2), Pool::Threads(8)];
    pools.extend((1..=8).map(Pool::Shuffle));
    pools
}

#[test]
fn ready_queue_matches_deterministic() {
    for seed in [1u64, 2, 3] {
        let make = move || generated(seed, 200);
        let expected = run(&make, Pool::Deterministic, 6);
        for pool in pools() {
            let got = run(&make, pool, 6);
            assert!(
                got == expected,
                "seed {seed}, {pool:?}: the ready queue left another world than Deterministic \
                 mode (first difference at word {})",
                got.iter()
                    .zip(&expected)
                    .position(|(g, e)| g != e)
                    .unwrap_or(got.len().min(expected.len()))
            );
        }
    }
}

/// Records the priority each system job begins at.
#[derive(Default)]
struct Priorities(Mutex<Vec<(&'static str, TaskPriority)>>);

impl ProfilerHooks for Priorities {
    fn job_begin(&self, name: &'static str, priority: TaskPriority) {
        self.0.lock().unwrap().push((name, priority));
    }
}

#[test]
fn priorities_reach_the_kernel() {
    let mut world = World::new(WorldDesc::default());
    world.insert_resource(R0(0));
    world.insert_resource(R1(0));
    world
        .add_fn_system(
            res_from_res::<R0, R2>
                .into_system()
                .named("urgent")
                .priority(TaskPriority::Critical),
        )
        .unwrap();
    world
        .add_fn_system(res_from_res::<R1, R2>.into_system().named("plain"))
        .unwrap();
    world.insert_resource(R2(5));
    let jobs = JobSystem::new(2);
    let seen = Arc::new(Priorities::default());
    jobs.set_profiler(seen.clone());
    world.set_executor(ExecutorMode::Parallel);
    world.set_job_system(Arc::new(jobs));
    world.run_schedule();
    let seen = seen.0.lock().unwrap();
    assert!(
        seen.contains(&("urgent", TaskPriority::Critical)),
        "urgent ran as {seen:?}"
    );
    assert!(
        seen.contains(&("plain", TaskPriority::Normal)),
        "plain ran as {seen:?}"
    );
}
