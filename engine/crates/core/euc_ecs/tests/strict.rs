//! Deterministic mode refuses ambiguities and order cycles (ECS-12e); Parallel mode reports
//! them only; `World::chain` orders systems already added without moving the plan.

use std::panic::{catch_unwind, AssertUnwindSafe};

use euc_ecs::{EcsError, ExecutorMode, ScheduleLabel, SystemDesc, World, WorldDesc};

fn writes(name: &'static str, names: &'static [&'static str]) -> SystemDesc {
    SystemDesc {
        name,
        reads: &[],
        writes: names,
    }
}

/// Two systems that both write `shared` and that nothing orders.
fn ambiguous_world() -> World {
    let mut world = World::new(WorldDesc::default());
    world.add_system_with(writes("left", &["shared"]), |_| {});
    world.add_system_with(writes("right", &["shared"]), |_| {});
    world
}

fn panic_text(run: impl FnOnce()) -> String {
    let payload = catch_unwind(AssertUnwindSafe(run)).expect_err("the run is refused");
    payload
        .downcast_ref::<String>()
        .cloned()
        .or_else(|| payload.downcast_ref::<&str>().map(|s| (*s).to_string()))
        .unwrap_or_default()
}

#[test]
fn deterministic_refuses_an_ambiguity() {
    let mut world = ambiguous_world();
    assert_eq!(world.executor(), ExecutorMode::Deterministic);
    let error = world.check_schedule(ScheduleLabel::Tick).unwrap_err();
    let EcsError::Ambiguous { schedule, pairs } = &error else {
        panic!("{error:?}");
    };
    assert_eq!(*schedule, ScheduleLabel::Tick);
    assert_eq!(pairs.len(), 1);
    assert_eq!((pairs[0].first, pairs[0].second), ("left", "right"));
    assert_eq!(pairs[0].on, vec!["shared"]);
    let text = panic_text(|| world.run_schedule());
    assert_eq!(text, error.to_string());
    assert!(text.contains("left and right (on shared)"), "{text}");
    // Other schedules are not refused for Tick's pairs.
    assert_eq!(world.check_schedule(ScheduleLabel::Frame), Ok(()));
}

#[test]
fn an_allowed_or_ordered_pair_runs() {
    let mut allowed = ambiguous_world();
    allowed.allow_ambiguity("right", "left");
    assert_eq!(allowed.check_schedule(ScheduleLabel::Tick), Ok(()));
    allowed.run_schedule();

    let mut ordered = ambiguous_world();
    ordered.chain(ScheduleLabel::Tick, &["left", "right"]);
    assert_eq!(ordered.check_schedule(ScheduleLabel::Tick), Ok(()));
    assert_eq!(
        ordered.planned_order(ScheduleLabel::Tick),
        vec!["left", "right"]
    );
    ordered.run_schedule();
}

#[test]
fn deterministic_refuses_a_cycle() {
    let mut world = World::new(WorldDesc::default());
    world.add_system_after("b", writes("a", &[]), |_| {});
    world.add_system_after("a", writes("b", &[]), |_| {});
    let error = world.check_schedule(ScheduleLabel::Tick).unwrap_err();
    assert_eq!(
        error,
        EcsError::OrderCycle {
            schedule: ScheduleLabel::Tick,
            cycles: vec![vec!["a", "b"]],
        }
    );
    let text = panic_text(|| world.run_schedule());
    assert!(text.contains("a -> b"), "{text}");
}

#[test]
fn parallel_still_runs_an_ambiguity() {
    use std::sync::atomic::{AtomicU32, Ordering};
    static RAN: AtomicU32 = AtomicU32::new(0);
    let mut world = World::new(WorldDesc::default());
    for name in ["left", "right"] {
        world.add_system_with(writes(name, &["shared"]), |_| {
            RAN.fetch_add(1, Ordering::Relaxed);
        });
    }
    world.set_executor(ExecutorMode::Parallel);
    // Reported, not refused.
    assert_eq!(
        world.schedule_report(ScheduleLabel::Tick).ambiguities.len(),
        1
    );
    assert!(world.check_schedule(ScheduleLabel::Tick).is_err());
    world.run_schedule();
    assert_eq!(RAN.load(Ordering::Relaxed), 2);
}

#[test]
fn a_refused_schedule_runs_once_it_is_fixed() {
    let mut world = ambiguous_world();
    assert!(catch_unwind(AssertUnwindSafe(|| world.run_schedule())).is_err());
    world.chain(ScheduleLabel::Tick, &["left", "right"]);
    world.run_schedule();
}

/// Chain edges that agree with the planned order never move it: the plan is the smallest
/// insertion index first among the systems whose predecessors ran, and that order still
/// satisfies every edge.
#[test]
fn chaining_in_planned_order_keeps_the_plan() {
    let mut world = World::new(WorldDesc::default());
    world.add_system_with(writes("d", &["x"]), |_| {});
    world.add_system_before("d", writes("a", &["x"]), |_| {});
    world.add_system_with(writes("b", &["x"]), |_| {});
    world.add_system_between("a", "b", writes("c", &["x"]), |_| {});
    let before = world.planned_order(ScheduleLabel::Tick);
    assert!(world.check_schedule(ScheduleLabel::Tick).is_err());
    world.chain(ScheduleLabel::Tick, &before);
    assert_eq!(world.planned_order(ScheduleLabel::Tick), before);
    assert_eq!(world.check_schedule(ScheduleLabel::Tick), Ok(()));
}

#[test]
fn a_chain_skips_names_that_name_nothing() {
    let mut world = World::new(WorldDesc::default());
    world.add_system_with(writes("c", &["x"]), |_| {});
    world.add_system_with(writes("a", &["x"]), |_| {});
    world.chain(ScheduleLabel::Tick, &["a", "missing", "c"]);
    assert_eq!(world.planned_order(ScheduleLabel::Tick), vec!["a", "c"]);
    let report = world.schedule_report(ScheduleLabel::Tick);
    assert!(report.unresolved.is_empty(), "{report:?}");
    assert_eq!(world.check_schedule(ScheduleLabel::Tick), Ok(()));
}
