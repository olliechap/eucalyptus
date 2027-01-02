//! How an agent of a crowd comes to its goal: it brakes in time for one that stands, and keeps up with
//! one that runs (NAV-36).

use euc_math::{det, DVec3, WorldPos};
use euc_nav::*;
use euc_nav_build::*;

fn wp(x: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, 0.0, z))
}

fn bare_floor() -> NavMesh {
    let mut input = NavInput::default();
    input.geometry.add_floor(0.0, 0.0, 48.0, 48.0, 0.0);
    let config = NavBuildConfig {
        tile_size_m: 16.0,
        ..NavBuildConfig::default()
    };
    bake_level(&input, WorldPos::ORIGIN, &AgentProfile::default(), &config)
        .unwrap()
        .into_mesh()
        .unwrap()
}

fn runner(max_speed_mps: f32) -> CrowdAgentParams {
    CrowdAgentParams {
        max_speed_mps,
        // Alone, or as good as: nobody makes way at the goal.
        lod: CrowdLod::None,
        ..CrowdAgentParams::default()
    }
}

/// With a path of its own, a target that it runs straight at, and on a shared field.
#[test]
fn a_fast_agent_stops_at_its_goal() {
    let mesh = bare_floor();
    let (from, goal) = (wp(5.0, 5.0), wp(40.0, 31.0));
    let arrive = f64::from(CrowdAgentParams::default().arrive_radius_m);
    for speed in [1.5, 3.5, 7.0, 10.0] {
        for hz in [30u16, 60] {
            for (many, target) in [
                (1, MoveTarget::Point(goal)),
                (1, MoveTarget::Direct(goal)),
                (40, MoveTarget::Point(goal)),
            ] {
                let mut crowd = Crowd::new(CrowdConfig::default());
                let mut requests = PathRequests::deterministic();
                let ids: Vec<_> = (0..many)
                    .map(|_| {
                        let id = crowd.add_agent(&mesh, from, runner(speed)).unwrap();
                        crowd.set_target(id, target).unwrap();
                        id
                    })
                    .collect();
                let (mut walked, mut at) = (0.0, from);
                let (mut arrived, mut past) = (false, 0.0f64);
                for _ in 0..40 * hz {
                    requests.update(&mesh, &PathBudget::default());
                    crowd.update(&mesh, &mut requests, 1.0 / f32::from(hz));
                    let now = crowd.agent(ids[0]).unwrap().position();
                    walked += now.distance(at);
                    at = now;
                    let left = at.distance(goal);
                    arrived |= left < arrive + 0.05;
                    if arrived {
                        past = past.max(left);
                    }
                }
                let what = format!("{speed} m/s, {hz} ticks, {many} at {target:?}");
                assert_eq!(crowd.agent(ids[0]).unwrap().follows_flow_field(), many > 1);
                assert!(arrived, "{what}: stands at {at:?}");
                assert!(past < arrive + 0.1, "{what}: {past} m past it");
                let times = walked / from.distance(goal);
                assert!(times < 1.03, "{what}: {times} times the way");
            }
        }
    }
}

/// A goal that runs away is not braked for, or a fast chaser would never come near enough to strike.
/// Where it stops dead, its chaser may run on a little, and comes back.
#[test]
fn a_chaser_keeps_up_with_what_it_chases() {
    let mesh = bare_floor();
    // How far behind it may be, by how often it hears of the goal: a little more than before NAV-36.
    for (speed, runs, most) in [
        (3.5, 2.5, [0.66, 0.78, 1.0, 2.7]),
        (7.0, 5.0, [0.65, 0.83, 1.15, 3.75]),
        (7.0, 6.5, [0.82, 1.08, 1.65, 6.35]),
    ] {
        // When the game says where the goal is, in sixtieths of a second: every so many, or two after
        // and then fourteen.
        let heard = [(2, 0), (6, 0), (16, 2), (60, 0)];
        for ((every, offset), most) in heard.into_iter().zip(most) {
            for (hz, direct) in [(30, false), (60, false), (60, true)] {
                let mut crowd = Crowd::new(CrowdConfig::default());
                let mut requests = PathRequests::deterministic();
                let id = (crowd.add_agent(&mesh, wp(30.0, 24.0), runner(speed))).unwrap();
                let (mut sum, mut n) = (0.0, 0);
                let mut set = wp(36.0, 24.0);
                // Round a circle, and it stands from 20 seconds on.
                for tick in (0..1_800i32).step_by(60 / hz) {
                    let turn = tick.min(1_200) as f32 / 60.0 * runs / 12.0;
                    let goal = wp(
                        24.0 + 12.0 * f64::from(det::cos(turn)),
                        24.0 + 12.0 * f64::from(det::sin(turn)),
                    );
                    if tick <= 1_200 && [0, offset].contains(&(tick % every)) {
                        set = goal;
                        let target = if direct {
                            MoveTarget::Direct(goal)
                        } else {
                            MoveTarget::Point(goal)
                        };
                        crowd.set_target(id, target).unwrap();
                    }
                    requests.update(&mesh, &PathBudget::default());
                    crowd.update(&mesh, &mut requests, 1.0 / hz as f32);
                    if (600..1_200).contains(&tick) {
                        sum += crowd.agent(id).unwrap().position().distance(goal);
                        n += 1;
                    }
                }
                let gap = sum / f64::from(n);
                let left = crowd.agent(id).unwrap().position().distance(set);
                let what = format!("{speed} after {runs}, {every}+{offset} {hz}, {direct}");
                println!("{what}: {gap:.2} m behind, {left:.2} m off at the end");
                assert!(gap < most, "{what}: {gap} m behind");
                assert!(left < 0.35, "{what}: {left} m off");
            }
        }
    }
}

/// A goal that ran ahead and stands by the time the agent is there is braked for like any other.
#[test]
fn a_goal_that_ran_and_stands_is_braked_for() {
    let mesh = bare_floor();
    for every in [1, 6, 20] {
        let mut crowd = Crowd::new(CrowdConfig::default());
        let mut requests = PathRequests::deterministic();
        let id = crowd.add_agent(&mesh, wp(3.0, 24.0), runner(7.0)).unwrap();
        let mut past = 0.0f64;
        for tick in 0..600 {
            if tick <= 120 && tick % every == 0 {
                let goal = wp(25.0 + 5.0 * f64::from(tick) / 60.0, 24.0);
                crowd.set_target(id, MoveTarget::Point(goal)).unwrap();
            }
            requests.update(&mesh, &PathBudget::default());
            crowd.update(&mesh, &mut requests, 1.0 / 60.0);
            past = past.max(crowd.agent(id).unwrap().position().0.x - 35.0);
        }
        let at = crowd.agent(id).unwrap().position();
        assert!(at.distance(wp(35.0, 24.0)) < 0.35, "{every}: {at:?}");
        assert!(past < 0.1, "{every}: {past} m past it");
    }
}
