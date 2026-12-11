//! ECS-12a: the gameplay world's schedule, which uses no system sets, plans exactly the order
//! the planner gave before sets existed, with physics and animation installed in either order.

use euc_animation::AnimationPlugin;
use euc_ecs::{OrderTarget, ScheduleLabel, SCHEDULES};
use euc_gameplay::GameplayPlugin;

/// The planner as it was before sets (`euc_ecs`'s `World::ordered` at ECS-35), copied, not
/// re-derived; the same copy is in `euc_ecs/tests/sets.rs`.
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

#[test]
fn no_sets_plan_matches_the_old_order() {
    for animation_first in [false, true] {
        let mut world = euc_ecs::World::new(euc_ecs::WorldDesc::default());
        if animation_first {
            AnimationPlugin::default().install(&mut world);
        }
        euc_physics::PhysicsPlugin::new(euc_physics::PhysicsWorldDesc::default())
            .install(&mut world)
            .unwrap();
        GameplayPlugin::default().install(&mut world).unwrap();
        if !animation_first {
            AnimationPlugin::default().install(&mut world);
        }
        let mut anchored = 0;
        for label in SCHEDULES {
            let anchors = world.system_anchors(label);
            anchored += anchors
                .iter()
                .filter(|(_, before, after)| !before.is_empty() || !after.is_empty())
                .count();
            assert_eq!(
                world.planned_order(label),
                old_order(&anchors),
                "{label:?}, animation first: {animation_first}"
            );
        }
        assert!(
            anchored > 5,
            "the world orders its systems ({anchored} anchored)"
        );
        let report = world.schedule_report(ScheduleLabel::Tick);
        assert!(report.cycles.is_empty(), "{report:?}");
    }
}
