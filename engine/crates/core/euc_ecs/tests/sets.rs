//! System sets, ordering through sets, and the schedule report (ECS-12a).

use euc_ecs::{
    Commands, Component, ExecutorMode, IntoSystem, OrderTarget, Query, ResMut, Resource,
    ScheduleLabel, SystemDesc, SystemSet, World, WorldDesc,
};

/// The planner as it was before sets (`World::ordered` at ECS-35), copied, not re-derived:
/// Kahn's algorithm over one `before` and one `after` anchor per system, the smallest
/// insertion index first, anchors that name nothing ignored, and the systems a cycle leaves
/// appended in insertion order.
fn old_order(anchors: &[(&'static str, Vec<OrderTarget>, Vec<OrderTarget>)]) -> Vec<&'static str> {
    let named = |name: &str| anchors.iter().position(|(n, _, _)| *n == name);
    let target = |list: &Vec<OrderTarget>| -> Option<&'static str> {
        assert!(list.len() <= 1, "the old planner had one anchor each way");
        list.first().map(|target| match target {
            OrderTarget::System(name) => *name,
            OrderTarget::Set(_) => panic!("the old planner had no sets"),
        })
    };
    let nodes: Vec<usize> = (0..anchors.len()).collect();
    let mut indegree = vec![0usize; nodes.len()];
    let mut outgoing: Vec<Vec<usize>> = vec![Vec::new(); nodes.len()];
    for &index in &nodes {
        let (_, before, after) = &anchors[index];
        let edges = [
            target(before).and_then(|name| named(name).map(|later| (index, later))),
            target(after).and_then(|name| named(name).map(|earlier| (earlier, index))),
        ];
        for (first, then) in edges.into_iter().flatten() {
            outgoing[first].push(then);
            indegree[then] += 1;
        }
    }
    let mut ready: Vec<usize> = nodes
        .iter()
        .copied()
        .filter(|i| indegree[*i] == 0)
        .collect();
    ready.sort_unstable();
    let mut out = Vec::new();
    while !ready.is_empty() {
        let index = ready.remove(0);
        out.push(index);
        for next in outgoing[index].clone() {
            indegree[next] -= 1;
            if indegree[next] == 0 {
                ready.push(next);
                ready.sort_unstable();
            }
        }
    }
    for index in nodes {
        if !out.contains(&index) {
            out.push(index);
        }
    }
    out.into_iter().map(|index| anchors[index].0).collect()
}

fn desc(
    name: &'static str,
    reads: &'static [&'static str],
    writes: &'static [&'static str],
) -> SystemDesc {
    SystemDesc {
        name,
        reads,
        writes,
    }
}

fn none(name: &'static str) -> SystemDesc {
    desc(name, &[], &[])
}

fn leak(text: String) -> &'static str {
    Box::leak(text.into_boxed_str())
}

#[derive(Clone, Copy)]
struct Pos(f32);
impl Component for Pos {}
#[derive(Clone, Copy)]
struct Vel(f32);
impl Component for Vel {}
#[derive(Default)]
struct Census(u64);
impl Resource for Census {}
#[derive(Default)]
struct Score(u64);
impl Resource for Score {}

fn integrate(mut q: Query<(&mut Pos, &Vel)>) {
    for (p, v) in q.iter_mut() {
        p.0 += v.0;
    }
}
fn census(q: Query<&Pos>, mut c: ResMut<Census>) {
    c.0 += q.iter().count() as u64;
}
fn respawn(q: Query<&Pos>, mut commands: Commands) {
    let _ = (q.iter().count(), &mut commands);
}

/// The order of a schedule with no sets is the old planner's, on the headless fixture's
/// schedule (its three function systems), on a 500-system schedule with random anchors and on
/// an anchored schedule with a cycle. The engine's gameplay world is checked the same way in
/// `euc_gameplay/tests/schedule_order.rs`.
#[test]
fn no_sets_plan_matches_the_old_order() {
    let mut headless = World::new(WorldDesc::default());
    headless.insert_resource(Census::default());
    headless.add_fn_system(integrate).unwrap();
    headless.add_fn_system(census).unwrap();
    headless.add_fn_system(respawn).unwrap();
    let anchors = headless.system_anchors(ScheduleLabel::Tick);
    assert_eq!(
        headless.planned_order(ScheduleLabel::Tick),
        old_order(&anchors)
    );

    // 500 systems; each anchors, with some odds, before or after a random earlier or later
    // name (some of which never exist), or between two, as the engine's plugins do.
    let mut seed = 0x2545_F491_4F6C_DD1Du64;
    let mut next = |bound: u64| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed % bound
    };
    for round in 0..4 {
        let mut world = World::new(WorldDesc::default());
        for index in 0..500u64 {
            let name = leak(format!("s{index}"));
            let pick = |n: u64| leak(format!("s{n}"));
            match next(6) {
                0 => world.add_system_before(pick(next(560)), none(name), |_| {}),
                1 => world.add_system_after(pick(next(560)), none(name), |_| {}),
                2 => world.add_system_between(pick(next(560)), pick(next(560)), none(name), |_| {}),
                _ => world.add_system_with(none(name), |_| {}),
            }
        }
        let anchors = world.system_anchors(ScheduleLabel::Tick);
        assert_eq!(
            world.planned_order(ScheduleLabel::Tick),
            old_order(&anchors),
            "round {round}"
        );
    }

    let mut cyclic = World::new(WorldDesc::default());
    cyclic.add_system_after("c", none("a"), |_| {});
    cyclic.add_system_after("a", none("b"), |_| {});
    cyclic.add_system_after("b", none("c"), |_| {});
    cyclic.add_system_with(none("d"), |_| {});
    let anchors = cyclic.system_anchors(ScheduleLabel::Tick);
    assert_eq!(
        cyclic.planned_order(ScheduleLabel::Tick),
        old_order(&anchors)
    );
}

const EARLY: SystemSet = SystemSet::new("early");
const LATE: SystemSet = SystemSet::new("late");
const OUTER: SystemSet = SystemSet::new("outer");
const INNER: SystemSet = SystemSet::new("inner");

fn position(order: &[&str], name: &str) -> usize {
    order
        .iter()
        .position(|n| *n == name)
        .unwrap_or_else(|| panic!("{name} in {order:?}"))
}

fn named<M>(system: impl IntoSystem<M>, name: &'static str) -> euc_ecs::System {
    system.into_system().named(name)
}

fn nothing() {}

#[test]
fn set_before_set_orders_every_member() {
    let mut world = World::new(WorldDesc::default());
    // Late members are added first, so only the sets order them after the early ones.
    for name in ["l1", "l2", "l3"] {
        world
            .add_fn_system(named(nothing, name).in_set(LATE))
            .unwrap();
    }
    for name in ["e1", "e2"] {
        world
            .add_fn_system(named(nothing, name).in_set(EARLY))
            .unwrap();
    }
    world.add_system_with(none("e3"), |_| {});
    world.add_to_set(ScheduleLabel::Tick, "e3", EARLY);
    world
        .configure_set(ScheduleLabel::Tick, EARLY)
        .before(OrderTarget::Set(LATE));
    let order = world.planned_order(ScheduleLabel::Tick);
    for early in ["e1", "e2", "e3"] {
        for late in ["l1", "l2", "l3"] {
            assert!(
                position(&order, early) < position(&order, late),
                "{order:?}"
            );
        }
    }
    // Both executors run that order, and the parallel one keeps it across its waves.
    for mode in [ExecutorMode::Deterministic, ExecutorMode::Parallel] {
        world.set_executor(mode);
        world.run_schedule();
        let ran: Vec<&str> = world.last_plan().iter().flatten().copied().collect();
        for early in ["e1", "e2", "e3"] {
            for late in ["l1", "l2", "l3"] {
                assert!(
                    position(&ran, early) < position(&ran, late),
                    "{mode:?} {ran:?}"
                );
            }
        }
        if mode == ExecutorMode::Parallel {
            let wave_of = |name: &str| {
                world
                    .last_plan()
                    .iter()
                    .position(|wave| wave.contains(&name))
                    .unwrap()
            };
            assert!(wave_of("e1") < wave_of("l1"), "{:?}", world.last_plan());
            assert!(wave_of("e2") < wave_of("l3"), "{:?}", world.last_plan());
        }
    }
    assert_eq!(
        world.schedule_report(ScheduleLabel::Tick).unresolved,
        vec![]
    );
}

#[test]
fn nested_sets_inherit_order() {
    let mut world = World::new(WorldDesc::default());
    world.add_fn_system(named(nothing, "after_outer")).unwrap();
    world
        .add_fn_system(named(nothing, "inner_member").in_set(INNER))
        .unwrap();
    world
        .add_fn_system(named(nothing, "outer_member").in_set(OUTER))
        .unwrap();
    world
        .add_fn_system(named(nothing, "before_outer").before_set(OUTER))
        .unwrap();
    world
        .configure_set(ScheduleLabel::Tick, INNER)
        .in_set(OUTER);
    world
        .configure_set(ScheduleLabel::Tick, OUTER)
        .before(OrderTarget::System("after_outer"));
    let order = world.planned_order(ScheduleLabel::Tick);
    for member in ["inner_member", "outer_member"] {
        assert!(
            position(&order, "before_outer") < position(&order, member),
            "{order:?}"
        );
        assert!(
            position(&order, member) < position(&order, "after_outer"),
            "{order:?}"
        );
    }
}

#[test]
fn a_system_in_two_sets() {
    let mut world = World::new(WorldDesc::default());
    world.add_fn_system(named(nothing, "z")).unwrap();
    world
        .add_fn_system(named(nothing, "both").in_set(EARLY).in_set(LATE))
        .unwrap();
    world.add_fn_system(named(nothing, "a")).unwrap();
    world
        .configure_set(ScheduleLabel::Tick, EARLY)
        .after(OrderTarget::System("a"));
    world
        .configure_set(ScheduleLabel::Tick, LATE)
        .before(OrderTarget::System("z"));
    let order = world.planned_order(ScheduleLabel::Tick);
    assert!(
        position(&order, "a") < position(&order, "both"),
        "{order:?}"
    );
    assert!(
        position(&order, "both") < position(&order, "z"),
        "{order:?}"
    );
}

fn add_score(mut s: ResMut<Score>) {
    s.0 += 1;
}
fn double_score(mut s: ResMut<Score>) {
    s.0 *= 2;
}

#[test]
fn ambiguity_is_reported_once_per_pair() {
    let score = std::any::type_name::<Score>();
    let build = || {
        let mut world = World::new(WorldDesc::default());
        world.insert_resource(Score::default());
        world.add_fn_system(named(add_score, "add")).unwrap();
        world.add_fn_system(named(double_score, "double")).unwrap();
        world
    };
    let world = build();
    let report = world.schedule_report(ScheduleLabel::Tick);
    assert_eq!(report.ambiguities.len(), 1, "{report:?}");
    let pair = &report.ambiguities[0];
    assert_eq!(
        (pair.schedule, pair.first, pair.second),
        (ScheduleLabel::Tick, "add", "double")
    );
    assert_eq!(pair.on, vec![score]);
    // Ordered: gone.
    let mut ordered = World::new(WorldDesc::default());
    ordered.insert_resource(Score::default());
    ordered.add_fn_system(named(add_score, "add")).unwrap();
    ordered
        .add_fn_system(named(double_score, "double").after("add"))
        .unwrap();
    assert_eq!(
        ordered.schedule_report(ScheduleLabel::Tick).ambiguities,
        vec![]
    );
    // Allowed (either way round): gone.
    let mut allowed = build();
    allowed.allow_ambiguity("double", "add");
    assert_eq!(
        allowed.schedule_report(ScheduleLabel::Tick).ambiguities,
        vec![]
    );
}

#[test]
fn ordered_through_a_set_is_not_ambiguous() {
    let mut world = World::new(WorldDesc::default());
    world.insert_resource(Score::default());
    world
        .add_fn_system(named(double_score, "double").in_set(LATE))
        .unwrap();
    world
        .add_fn_system(named(add_score, "add").in_set(EARLY))
        .unwrap();
    assert_eq!(
        world.schedule_report(ScheduleLabel::Tick).ambiguities.len(),
        1
    );
    world
        .configure_set(ScheduleLabel::Tick, LATE)
        .after(OrderTarget::Set(EARLY));
    assert_eq!(
        world.schedule_report(ScheduleLabel::Tick).ambiguities,
        vec![]
    );
    let order = world.planned_order(ScheduleLabel::Tick);
    assert_eq!(order, vec!["add", "double"]);
    world.run_schedule();
    assert_eq!(world.resource::<Score>().unwrap().0, 2);
}

/// `add_system*` and exclusive systems are judged by the names they declare, not as
/// conflicting with everything.
#[test]
fn whole_world_systems_report_by_declared_names() {
    let mut world = World::new(WorldDesc::default());
    world.add_system_with(desc("a", &[], &["Thing"]), |_| {});
    world.add_system_with(desc("b", &["Thing"], &[]), |_| {});
    world.add_system_with(desc("c", &["Other"], &[]), |_| {});
    world.add_system_with(none("d"), |_| {});
    world.add_fn_system(|_: &mut World| {}).unwrap();
    world.add_fn_system(named(add_score, "add")).unwrap();
    let report = world.schedule_report(ScheduleLabel::Tick);
    let pairs: Vec<(&str, &str, Vec<&str>)> = report
        .ambiguities
        .iter()
        .map(|a| (a.first, a.second, a.on.clone()))
        .collect();
    assert_eq!(pairs, vec![("a", "b", vec!["Thing"])], "{report:?}");
    // Every pair still conflicts for the planner, which keeps their order.
    assert!(world.conflicts().len() > 1);
}

#[test]
fn unresolved_anchor_is_reported() {
    let mut world = World::new(WorldDesc::default());
    world.add_system_before("nobody", none("a"), |_| {});
    world
        .add_fn_system(named(nothing, "b").after_set(LATE))
        .unwrap();
    world
        .configure_set(ScheduleLabel::Tick, EARLY)
        .before(OrderTarget::System("ghost"));
    world.add_to_set(ScheduleLabel::Tick, "phantom", EARLY);
    let report = world.schedule_report(ScheduleLabel::Tick);
    assert_eq!(
        report.unresolved,
        vec![
            ("phantom", OrderTarget::Set(EARLY)),
            ("a", OrderTarget::System("nobody")),
            ("b", OrderTarget::Set(LATE)),
            ("early", OrderTarget::System("ghost")),
        ]
    );
    // A configured set names something even with no members.
    world.configure_set(ScheduleLabel::Tick, LATE);
    let report = world.schedule_report(ScheduleLabel::Tick);
    assert!(!report.unresolved.contains(&("b", OrderTarget::Set(LATE))));
}

#[test]
fn cycle_is_reported_and_a_parallel_run_still_runs() {
    use std::sync::atomic::{AtomicU32, Ordering};
    static RAN: AtomicU32 = AtomicU32::new(0);
    let mut world = World::new(WorldDesc::default());
    world.add_system_with(none("first"), |_| {
        RAN.fetch_add(1, Ordering::Relaxed);
    });
    world.add_system_after("c", none("a"), |_| {
        RAN.fetch_add(1, Ordering::Relaxed);
    });
    world.add_system_after("a", none("b"), |_| {
        RAN.fetch_add(1, Ordering::Relaxed);
    });
    world.add_system_after("b", none("c"), |_| {
        RAN.fetch_add(1, Ordering::Relaxed);
    });
    world.add_system_after("c", none("downstream"), |_| {
        RAN.fetch_add(1, Ordering::Relaxed);
    });
    // A set ordered before itself through its own member.
    world
        .add_fn_system(named(nothing, "m").in_set(EARLY))
        .unwrap();
    world
        .configure_set(ScheduleLabel::Tick, EARLY)
        .after(OrderTarget::System("m"));
    let report = world.schedule_report(ScheduleLabel::Tick);
    assert_eq!(
        report.cycles,
        vec![vec!["a", "b", "c"], vec!["m", "early"]],
        "{report:?}"
    );
    assert_eq!(
        world.planned_order(ScheduleLabel::Tick),
        vec!["first", "a", "b", "c", "downstream", "m"]
    );
    // A Parallel world runs it; a Deterministic one refuses it (ECS-12e).
    world.set_executor(ExecutorMode::Parallel);
    RAN.store(0, Ordering::Relaxed);
    world.run_schedule();
    assert_eq!(RAN.load(Ordering::Relaxed), 5);
    world.set_executor(ExecutorMode::Deterministic);
    let refused = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| world.run_schedule()));
    assert!(refused.is_err());
}

/// Planning stays near-linear: doubling the systems at a fixed density of anchors, sets and
/// conflicts does not quadruple the planning time or the pairs examined. Release only:
/// `cargo test -p euc_ecs --release --test sets -- --ignored --nocapture bench_plan`.
#[test]
#[ignore]
// Times planning with the wall clock; nothing here runs on a tick.
#[allow(clippy::disallowed_methods)]
fn bench_plan_5000_systems() {
    let _alone = euc_verify_harness::bench::exclusive();
    let build = |systems: usize| {
        let mut world = World::new(WorldDesc::default());
        let sets: Vec<SystemSet> = (0..systems / 50)
            .map(|k| SystemSet::new(leak(format!("set{k}"))))
            .collect();
        let names: Vec<&'static str> = (0..systems).map(|i| leak(format!("s{i}"))).collect();
        let resources: Vec<&'static [&'static str]> = (0..systems / 10)
            .map(|k| &*Box::leak(vec![leak(format!("r{k}"))].into_boxed_slice()))
            .collect();
        for (i, name) in names.iter().enumerate() {
            let writes = resources[i % resources.len()];
            if i % 3 == 0 && i > 0 {
                world.add_system_after(names[i - 1], desc(name, &[], writes), |_| {});
            } else {
                world.add_system_with(desc(name, &[], writes), |_| {});
            }
            world.add_to_set(ScheduleLabel::Tick, name, sets[i % sets.len()]);
        }
        for pair in sets.windows(2) {
            if pair[0].name().len() % 2 == 0 {
                world
                    .configure_set(ScheduleLabel::Tick, pair[0])
                    .before(OrderTarget::Set(pair[1]));
            }
        }
        world
    };
    let measure = |systems: usize| {
        let world = build(systems);
        // The best of three, so a cold first run does not skew the ratio.
        let mut best = u128::MAX;
        let mut result = None;
        for _ in 0..3 {
            let start = std::time::Instant::now();
            let order = world.planned_order(ScheduleLabel::Tick);
            let report = world.schedule_report_examined(ScheduleLabel::Tick);
            best = best.min(start.elapsed().as_nanos());
            result = Some((order, report));
        }
        let (order, (report, examined)) = result.expect("ran");
        let nanos = best;
        assert_eq!(order.len(), systems);
        println!(
            "bench_plan_{systems}_systems: {:.3} ms, {examined} pairs examined, {} ambiguities",
            nanos as f64 / 1e6,
            report.ambiguities.len()
        );
        (nanos, examined)
    };
    let (small_time, small_pairs) = measure(2_500);
    let (large_time, large_pairs) = measure(5_000);
    assert!(
        large_pairs < 4 * small_pairs,
        "{small_pairs} -> {large_pairs}"
    );
    assert!(
        large_time < 4 * small_time,
        "{small_time} -> {large_time} ns"
    );
}

// ECS-12b: run one set.

const PREDICT: SystemSet = SystemSet::new("predict");
const PREDICT_INNER: SystemSet = SystemSet::new("predict_inner");

#[derive(Default)]
struct Log(Vec<&'static str>);
impl Resource for Log {}

fn logger(name: &'static str) -> impl FnMut(&mut World) + Send + 'static {
    move |world: &mut World| world.resource_mut::<Log>().unwrap().0.push(name)
}

/// Members added out of order, ordered through anchors and a nested set, with non-members
/// before, between and after them.
fn logged_world(mode: ExecutorMode) -> World {
    let mut world = World::new(WorldDesc::default());
    world.insert_resource(Log::default());
    world.set_executor(mode);
    world.add_system_with(none("outside_first"), logger("outside_first"));
    world.add_system_with(none("m_late"), logger("m_late"));
    world.add_to_set(ScheduleLabel::Tick, "m_late", PREDICT);
    world.add_system_with(none("outside_between"), logger("outside_between"));
    world.add_system_with(none("m_nested"), logger("m_nested"));
    world.add_to_set(ScheduleLabel::Tick, "m_nested", PREDICT_INNER);
    world.add_system_with(none("m_early"), logger("m_early"));
    world.add_to_set(ScheduleLabel::Tick, "m_early", PREDICT);
    world.add_system_with(none("outside_last"), logger("outside_last"));
    world
        .configure_set(ScheduleLabel::Tick, PREDICT_INNER)
        .in_set(PREDICT);
    // m_early before outside_between, then m_nested, then m_late.
    world
        .configure_set(ScheduleLabel::Tick, PREDICT_INNER)
        .after(OrderTarget::System("outside_between"));
    world
        .configure_set(ScheduleLabel::Tick, PREDICT_INNER)
        .before(OrderTarget::System("m_late"));
    world
        .configure_set(ScheduleLabel::Tick, SystemSet::new("first_half"))
        .before(OrderTarget::System("outside_between"));
    world.add_to_set(ScheduleLabel::Tick, "m_early", SystemSet::new("first_half"));
    world
}

#[test]
fn run_set_runs_only_members_in_full_order() {
    for mode in [ExecutorMode::Deterministic, ExecutorMode::Parallel] {
        let mut world = logged_world(mode);
        world.run_schedule();
        let full = std::mem::take(&mut world.resource_mut::<Log>().unwrap().0);
        let members = ["m_early", "m_nested", "m_late"];
        let expected: Vec<&str> = full
            .iter()
            .copied()
            .filter(|name| members.contains(name))
            .collect();
        assert_eq!(
            expected, members,
            "{mode:?}: the full run's order, {full:?}"
        );
        let tick = world.change_tick();
        for _ in 0..3 {
            world.run_set(ScheduleLabel::Tick, PREDICT);
            let ran = std::mem::take(&mut world.resource_mut::<Log>().unwrap().0);
            assert_eq!(ran, expected, "{mode:?}");
        }
        assert_eq!(
            world.change_tick(),
            tick,
            "{mode:?}: the tick is the caller's"
        );
        // The nested set alone runs its one member.
        world.run_set(ScheduleLabel::Tick, PREDICT_INNER);
        assert_eq!(world.resource::<Log>().unwrap().0, ["m_nested"], "{mode:?}");
        // A set the schedule never named runs nothing.
        world.resource_mut::<Log>().unwrap().0.clear();
        world.run_set(ScheduleLabel::Tick, SystemSet::new("nowhere"));
        assert!(world.resource::<Log>().unwrap().0.is_empty(), "{mode:?}");
        // A full run afterwards still runs everyone.
        world.run_schedule();
        assert_eq!(world.resource::<Log>().unwrap().0, full, "{mode:?}");
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Member(f32);
impl Component for Member {}
#[derive(Clone, Copy, Debug, PartialEq)]
struct Other(f32);
impl Component for Other {}

fn member_add(mut q: Query<&mut Member>) {
    for m in q.iter_mut() {
        m.0 += 1.0;
    }
}
fn member_scale(mut q: Query<&mut Member>) {
    for m in q.iter_mut() {
        m.0 *= 3.0;
    }
}
fn member_spawn(q: Query<&Member>, mut commands: Commands) {
    if q.iter().count() < 6 {
        commands.push(|world| {
            let entity = world.spawn();
            world.insert(entity, Member(0.5)).unwrap();
        });
    }
}
fn other_add(mut q: Query<&mut Other>) {
    for o in q.iter_mut() {
        o.0 += 7.0;
    }
}

fn members_world(mode: ExecutorMode) -> World {
    let mut world = World::new(WorldDesc::default());
    world.set_executor(mode);
    for at in 0..4 {
        let e = world.spawn();
        world.insert(e, Member(at as f32)).unwrap();
        world.insert(e, Other(at as f32)).unwrap();
    }
    world.add_fn_system(named(other_add, "other_add")).unwrap();
    world
        .add_fn_system(named(member_scale, "member_scale").in_set(PREDICT_INNER))
        .unwrap();
    world
        .add_fn_system(named(member_add, "member_add").in_set(PREDICT))
        .unwrap();
    world
        .add_fn_system(named(member_spawn, "member_spawn").in_set(PREDICT))
        .unwrap();
    world
        .configure_set(ScheduleLabel::Tick, PREDICT_INNER)
        .in_set(PREDICT)
        .after(OrderTarget::System("member_add"));
    // Spawning reads the members after this tick's adds and scales (ECS-12e).
    world.chain(ScheduleLabel::Tick, &["member_add", "member_spawn"]);
    world.chain(ScheduleLabel::Tick, &["member_scale", "member_spawn"]);
    world
}

fn members_of(world: &mut World) -> Vec<Member> {
    let mut query = world.query::<&Member>();
    let mut out: Vec<Member> = query.iter(world).copied().collect();
    out.sort_by(|a, b| a.0.total_cmp(&b.0));
    out
}

#[test]
fn run_set_matches_full_run_on_members() {
    let mut results = Vec::new();
    for mode in [ExecutorMode::Deterministic, ExecutorMode::Parallel] {
        let mut full = members_world(mode);
        let mut restricted = members_world(mode);
        for _ in 0..4 {
            full.run_schedule();
            restricted.run_set(ScheduleLabel::Tick, PREDICT);
        }
        let (a, b) = (members_of(&mut full), members_of(&mut restricted));
        assert_eq!(a, b, "{mode:?}");
        // The non-member never ran in the restricted world.
        let mut query = restricted.query::<&Other>();
        let others: Vec<f32> = query.iter(&restricted).map(|o| o.0).collect();
        assert_eq!(others, [0.0, 1.0, 2.0, 3.0], "{mode:?}");
        results.push(b);
    }
    assert_eq!(results[0], results[1], "both executor modes agree");
}
