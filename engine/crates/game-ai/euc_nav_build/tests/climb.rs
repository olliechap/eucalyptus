//! Climb links and agents knocked off links (NAV-25): the bake finds walls with somewhere to
//! stand behind them, crowd agents go up, over and down without cutting the corner, each at its
//! own speed, and a knocked agent falls on its own side of the wall and tries again.

use euc_kernel::JobSystem;
use euc_math::{DVec3, Vec3, WorldPos};
use euc_nav::*;
use euc_nav_build::*;

const L: NavLayer = NavLayer(0);
const DT: f32 = 1.0 / 60.0;
const NEAR: Vec3 = Vec3 {
    x: 0.5,
    y: 0.6,
    z: 0.5,
};

fn wp(x: f64, y: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, y, z))
}

fn v(x: f32, y: f32, z: f32) -> Vec3 {
    Vec3::new(x, y, z)
}

fn climbs() -> AutoLinkConfig {
    AutoLinkConfig {
        climbs: true,
        ..AutoLinkConfig::default()
    }
}

fn config(auto_links: AutoLinkConfig) -> NavBuildConfig {
    NavBuildConfig {
        voxel_size_m: 0.2,
        tile_size_m: 16.0,
        auto_links,
        ..NavBuildConfig::default()
    }
}

fn bake(g: NavGeometry, links: AutoLinkConfig) -> NavMesh {
    let input = NavInput {
        geometry: g,
        ..NavInput::default()
    };
    bake_level(
        &input,
        WorldPos::ORIGIN,
        &AgentProfile::default(),
        &config(links),
    )
    .unwrap()
    .into_mesh()
    .unwrap()
}

fn of_kind(mesh: &NavMesh, kind: NavLinkKind) -> Vec<NavLink> {
    mesh.links()
        .filter(|l| l.2 && l.1.kind == kind)
        .map(|l| l.1.clone())
        .collect()
}

/// A 4 m block across the middle of a yard, its west face at x = 10.
fn block() -> NavGeometry {
    let mut g = NavGeometry::default();
    g.add_floor(0.0, 0.0, 30.0, 14.0, 0.0);
    g.add_box(v(10.0, 0.0, 0.0), v(20.0, 4.0, 14.0));
    g
}

/// A crowd of one and what it needs.
struct One {
    mesh: NavMesh,
    crowd: Crowd,
    requests: PathRequests,
    id: CrowdAgentId,
    events: Vec<CrowdEvent>,
}

impl One {
    fn new(mesh: NavMesh, params: CrowdAgentParams, from: WorldPos, to: WorldPos) -> Self {
        let mut crowd = Crowd::new(CrowdConfig::default());
        let id = crowd.add_agent(&mesh, from, params).unwrap();
        crowd.set_target(id, MoveTarget::Point(to)).unwrap();
        Self {
            mesh,
            crowd,
            requests: PathRequests::deterministic(),
            id,
            events: Vec::new(),
        }
    }

    fn agent(&self) -> &CrowdAgent {
        self.crowd.agent(self.id).unwrap()
    }

    fn step(&mut self, dt: f32) {
        self.requests.update(&self.mesh, &PathBudget::default());
        self.crowd.update(&self.mesh, &mut self.requests, dt);
        self.events.extend(self.crowd.drain_events());
    }

    fn phase(&self) -> Option<LinkPhase> {
        self.agent().link_motion().map(|m| m.phase)
    }

    /// Steps until `done`, and returns how many steps that took.
    fn until(&mut self, what: &str, done: impl Fn(&Self) -> bool) -> usize {
        for n in 0..3000 {
            if done(self) {
                return n;
            }
            self.step(DT);
        }
        panic!("never: {what}; {:?} {:?}", self.agent(), self.events);
    }

    fn arrived(&self) -> bool {
        self.events
            .iter()
            .any(|e| matches!(e, CrowdEvent::Arrived { .. }))
    }

    fn landed(&self) -> Option<(f32, f32)> {
        self.events.iter().rev().find_map(|e| match e {
            CrowdEvent::Landed {
                fell_m, speed_mps, ..
            } => Some((*fell_m, *speed_mps)),
            _ => None,
        })
    }

    fn up_to(&mut self, y: f64) {
        self.until("climbs that high", |s| {
            s.phase() == Some(LinkPhase::Up) && s.agent().position().0.y >= y
        });
    }
}

fn on_block() -> One {
    One::new(
        bake(block(), climbs()),
        CrowdAgentParams::default(),
        wp(4.0, 0.0, 7.0),
        wp(15.0, 4.0, 7.0),
    )
}

#[test]
fn a_wall_is_climbed_up_and_then_over() {
    let mut one = on_block();
    let links = of_kind(&one.mesh, NavLinkKind::Climb);
    assert!(links.len() > 6, "both faces: {}", links.len());
    for l in &links {
        assert_eq!(
            (l.anim_tag.as_deref(), l.bidirectional),
            (Some("climb"), false)
        );
        assert!(
            (l.end.0.y - l.start.0.y - 4.0).abs() < 0.3 && l.lip_m < 0.11,
            "{l:?}"
        );
        assert!(
            l.cost > 0.5,
            "the way up and over is longer than the line: {l:?}"
        );
    }
    let mut phases = Vec::new();
    while !one.arrived() {
        one.step(DT);
        let p = one.agent().position().0;
        assert!(p.x < 9.9 || p.y > 3.9, "inside the wall at {p:?}");
        if let Some(m) = one.agent().link_motion() {
            let straight = matches!(m.phase, LinkPhase::Up | LinkPhase::Down);
            assert!(!straight || m.facing.x > 0.99, "{m:?}");
            if phases.last() != Some(&m.phase) {
                phases.push(m.phase);
            }
            assert!(matches!(one.agent().state(), AgentState::OnLink { .. }));
        }
        assert!(phases.len() < 9);
    }
    phases.retain(|p| *p != LinkPhase::Approach);
    assert_eq!(phases[..2], [LinkPhase::Up, LinkPhase::Over]);
    // An agent told not to climb has no way up.
    let f = QueryFilter::default().without_link(NavLinkKind::Climb);
    assert!(one
        .mesh
        .find_path(L, wp(4.0, 0.0, 7.0), wp(15.0, 4.0, 7.0), NEAR, &f)
        .is_err());
}

#[test]
fn parapets_and_fences_are_passed_over() {
    // A roof with a 0.8 m parapet along its west edge.
    let mut g = block();
    g.add_box(v(10.0, 4.0, 0.0), v(10.4, 4.8, 14.0));
    let mesh = bake(g, climbs());
    let west: Vec<NavLink> = of_kind(&mesh, NavLinkKind::Climb)
        .into_iter()
        .filter(|l| l.start.0.x < 10.0)
        .collect();
    assert!(!west.is_empty());
    assert!(
        west.iter().all(|l| (l.lip_m - 0.8).abs() < 0.25),
        "{west:?}"
    );
    let mut one = One::new(
        mesh,
        CrowdAgentParams::default(),
        wp(4.0, 0.0, 7.0),
        wp(15.0, 4.0, 7.0),
    );
    let mut top = 0.0f64;
    let mut down = false;
    while !one.arrived() {
        one.step(DT);
        top = top.max(one.agent().position().0.y);
        down |= one.phase() == Some(LinkPhase::Down);
    }
    assert!(down && (4.7..5.1).contains(&top), "{top}");

    // A 2.4 m fence across level ground, and one on a slope: both can be crossed both ways.
    for rise in [0.0f32, 4.0] {
        let mut g = NavGeometry::default();
        g.add_quad(
            v(0.0, 0.0, 0.0),
            v(0.0, 0.0, 14.0),
            v(20.0, rise, 14.0),
            v(20.0, rise, 0.0),
        );
        g.add_box(v(9.9, 0.0, 0.0), v(10.1, rise * 0.5 + 2.4, 14.0));
        let mesh = bake(g, climbs());
        let y = |x: f64| x / 20.0 * f64::from(rise);
        for (a, b) in [(5.0, 15.0), (15.0, 5.0)] {
            let (from, to) = (wp(a, y(a), 7.0), wp(b, y(b), 7.0));
            let mut one = One::new(mesh.clone(), CrowdAgentParams::default(), from, to);
            one.until("over the fence", One::arrived);
            assert!(one.agent().position().distance(to) < 0.6);
        }
    }
}

#[test]
fn eaves_height_and_open_fronts_refuse_a_climb() {
    let count = |g: NavGeometry, links: AutoLinkConfig| {
        of_kind(&bake(g, links), NavLinkKind::Climb)
            .iter()
            .filter(|l| l.start.0.x < 10.0 && l.start.0.y < 1.0)
            .count()
    };
    assert!(count(block(), climbs()) > 3);
    let mut eaves = block();
    eaves.add_box(v(9.0, 3.6, 0.0), v(10.0, 4.0, 14.0));
    assert_eq!(count(eaves, climbs()), 0, "under the eaves");
    let low = AutoLinkConfig {
        max_climb_m: 3.5,
        ..climbs()
    };
    assert_eq!(count(block(), low), 0, "higher than the limit");
    // A slab on nothing but a kerb: 3.4 m of air is not a wall.
    let mut open = NavGeometry::default();
    open.add_floor(0.0, 0.0, 30.0, 14.0, 0.0);
    open.add_box(v(10.0, 0.0, 0.0), v(20.0, 0.6, 14.0));
    open.add_box(v(10.0, 4.0, 0.0), v(20.0, 4.2, 14.0));
    let onto_slab = of_kind(&bake(open, climbs()), NavLinkKind::Climb)
        .iter()
        .filter(|l| l.end.0.y > 3.0)
        .count();
    assert_eq!(onto_slab, 0);
}

#[test]
fn climbs_leave_other_links_alone_and_cross_tile_lines() {
    let mut g = NavGeometry::default();
    g.add_floor(0.0, 0.0, 32.0, 14.0, 0.0);
    // The wall face lies on the line between two tiles, x = 16.
    g.add_box(v(16.0, 0.0, 0.0), v(24.0, 3.0, 14.0));
    g.add_box(v(4.0, 0.0, 4.0), v(8.0, 1.2, 9.0));
    let others = AutoLinkConfig {
        drops: true,
        mantles: true,
        jumps: true,
        ..AutoLinkConfig::default()
    };
    let with = AutoLinkConfig {
        climbs: true,
        ..others
    };
    let (a, b) = (bake(g.clone(), others), bake(g.clone(), with));
    assert!(of_kind(&a, NavLinkKind::Climb).is_empty());
    // The wider border may cut the floor into other polygons, so links may shift along an edge.
    for kind in [NavLinkKind::Vault, NavLinkKind::Drop, NavLinkKind::Jump] {
        let after = of_kind(&b, kind);
        for l in of_kind(&a, kind) {
            assert!(
                after
                    .iter()
                    .any(|m| m.start.distance(l.start) < 2.0 && m.end.distance(l.end) < 2.0),
                "lost {l:?}"
            );
        }
    }
    let climb = of_kind(&b, NavLinkKind::Climb);
    assert!(climb.iter().all(|l| l.end.0.y > 2.5), "mantles do the rest");
    let west = |m: &NavMesh| {
        of_kind(m, NavLinkKind::Climb)
            .iter()
            .filter(|l| l.start.0.x < 16.0 && l.end.0.x > 16.0)
            .count()
    };
    assert!(west(&b) > 3);

    // The tile cache keeps them through a rebuild on both sides of the line.
    let input = NavInput {
        geometry: g,
        ..NavInput::default()
    };
    let (mut cache, level) = TileCache::build(
        &input,
        WorldPos::ORIGIN,
        &AgentProfile::default(),
        &config(with),
    )
    .unwrap();
    let mut mesh = level.into_mesh().unwrap();
    let before = west(&mesh);
    cache.add_obstacle(Obstacle::Box {
        min: v(17.5, 3.0, 1.0),
        max: v(18.5, 4.0, 2.0),
    });
    assert_eq!(
        cache.dirty_count(),
        2,
        "the tile that looks over the line too"
    );
    cache.update(&mut mesh, 8).unwrap();
    assert_eq!(west(&mesh), before);
}

#[test]
fn each_agent_climbs_at_its_own_speed_and_can_be_held() {
    let time_up = |speed: Option<f32>| {
        let mut one = on_block();
        one.crowd.set_climb_speed(one.id, speed).unwrap();
        one.up_to(0.5);
        one.until("the top", |s| s.phase() == Some(LinkPhase::Over)) as f32 * DT
    };
    let (slow, fast) = (time_up(Some(0.5)), time_up(Some(2.0)));
    assert!(
        (slow - 7.0).abs() < 0.4 && (fast - 1.75).abs() < 0.2,
        "{slow} {fast}"
    );
    // The kind's pace without one: 0.3 of 3.5 m/s.
    assert!((time_up(None) - 3.5 / 1.05).abs() < 0.3);

    // Held on the wall and over the top, then on again.
    let mut one = on_block();
    for phase in [LinkPhase::Up, LinkPhase::Over] {
        one.until("that leg", |s| s.phase() == Some(phase));
        one.step(DT);
        one.crowd.set_climb_speed(one.id, Some(0.0)).unwrap();
        let at = one.agent().position();
        (0..90).for_each(|_| one.step(DT));
        assert_eq!((one.agent().position(), one.phase()), (at, Some(phase)));
        assert_eq!(one.agent().velocity(), Vec3::ZERO);
        one.crowd.set_climb_speed(one.id, None).unwrap();
    }
    one.until("arrives", One::arrived);
    for bad in [-1.0, f32::NAN, f32::INFINITY] {
        assert!(one.crowd.set_climb_speed(one.id, Some(bad)).is_err());
        let params = CrowdAgentParams {
            climb_speed_mps: Some(bad),
            ..CrowdAgentParams::default()
        };
        assert!(one
            .crowd
            .add_agent(&one.mesh, wp(4.0, 0.0, 7.0), params)
            .is_err());
    }
}

#[test]
fn a_climber_shot_off_a_wall_falls_and_climbs_again() {
    let mut one = on_block();
    assert!(!one
        .crowd
        .knock_off_link(&one.mesh, one.id, Vec3::ZERO)
        .unwrap());
    one.up_to(3.0);
    let hit = one.agent().position();
    // Pushed into the wall, it still comes down outside it.
    assert!(one
        .crowd
        .knock_off_link(&one.mesh, one.id, v(5.0, 9.0, 0.0))
        .unwrap());
    assert_eq!(one.agent().state(), AgentState::Falling);
    assert!(one.agent().link_motion().is_none());
    assert!(
        !one.crowd
            .knock_off_link(&one.mesh, one.id, Vec3::ZERO)
            .unwrap(),
        "already falling"
    );
    let mut last = hit.0.y;
    while one.landed().is_none() {
        one.step(DT);
        let p = one.agent().position().0;
        assert!(p.x < 9.9 && p.y <= last, "{p:?}");
        last = p.y;
    }
    let (fell, speed) = one.landed().unwrap();
    assert!((f64::from(fell) - hit.0.y).abs() < 0.15, "{fell}");
    assert!((speed - (2.0 * 9.81 * fell).sqrt()).abs() < 0.05, "{speed}");
    let finished = |e: &CrowdEvent| matches!(e, CrowdEvent::LinkFinished { .. });
    assert!(
        !one.events.iter().any(finished),
        "it never finished the link"
    );
    one.until("climbs again and arrives", One::arrived);

    // Pushed away from the wall it lands further out, and a stopped one stays down.
    let mut one = on_block();
    one.up_to(3.0);
    let x = one.agent().position().0.x;
    one.crowd
        .knock_off_link(&one.mesh, one.id, v(-4.0, 0.0, 0.0))
        .unwrap();
    one.crowd.set_target(one.id, MoveTarget::Stop).unwrap();
    assert_eq!(one.agent().state(), AgentState::Falling);
    one.until("lands", |s| s.landed().is_some());
    assert!(one.agent().position().0.x < x - 2.0);
    let at = one.agent().position();
    (0..60).for_each(|_| one.step(DT));
    assert_eq!(
        (one.agent().state(), one.agent().position()),
        (AgentState::Idle, at)
    );
}

#[test]
fn off_the_top_an_agent_falls_the_way_it_is_pushed() {
    for (push, y) in [(-3.0, 0.0), (3.0, 4.0)] {
        let mut g = block();
        g.add_box(v(10.0, 4.0, 0.0), v(10.4, 4.8, 14.0));
        let mut one = One::new(
            bake(g, climbs()),
            CrowdAgentParams::default(),
            wp(4.0, 0.0, 7.0),
            wp(15.0, 4.0, 7.0),
        );
        one.until("half over", |s| {
            s.phase() == Some(LinkPhase::Over) && s.agent().position().0.x > 10.1
        });
        one.crowd
            .knock_off_link(&one.mesh, one.id, v(push, 0.0, 0.0))
            .unwrap();
        while one.landed().is_none() {
            one.step(DT);
            let p = one.agent().position().0;
            assert!(
                !(10.0..10.4).contains(&p.x) || p.y > 4.7,
                "in the parapet: {p:?}"
            );
            assert!(
                !(10.0..20.0).contains(&p.x) || p.y > 3.9,
                "in the block: {p:?}"
            );
        }
        assert!((one.agent().position().0.y - y).abs() < 0.15);
        one.until("arrives", One::arrived);
    }
}

#[test]
fn a_fall_takes_the_same_time_at_any_tick_rate() {
    let fall = |hz: f32| {
        let mut one = on_block();
        one.up_to(3.0);
        one.crowd
            .knock_off_link(&one.mesh, one.id, v(0.0, -2.0, 0.0))
            .unwrap();
        let mut ticks = 0;
        while one.landed().is_none() {
            one.step(1.0 / hz);
            ticks += 1;
        }
        (ticks as f32 / hz, one.landed().unwrap())
    };
    let ((t30, a), (t60, b)) = (fall(30.0), fall(60.0));
    assert!((t30 - t60).abs() <= 1.0 / 30.0 + 1e-4, "{t30} {t60}");
    assert!(
        (a.0 - b.0).abs() < 1e-3 && (a.1 - b.1).abs() < 0.02,
        "{a:?} {b:?}"
    );
}

#[test]
fn a_new_goal_on_the_way_up_does_not_take_it_off_the_wall() {
    let mut one = on_block();
    one.up_to(1.0);
    // The goal goes back down, then somewhere else on the roof; the climb is finished first.
    for goal in [wp(3.0, 0.0, 3.0), wp(17.0, 4.0, 4.0)] {
        one.crowd
            .set_target(one.id, MoveTarget::Point(goal))
            .unwrap();
        for _ in 0..30 {
            one.step(DT);
            assert!(matches!(one.agent().state(), AgentState::OnLink { .. }));
        }
    }
    let goal = wp(17.0, 4.0, 4.0);
    one.until("arrives there", |s| {
        s.agent().state() == AgentState::Arrived && s.agent().position().distance(goal) < 0.6
    });

    // Given a path of its own, it goes on with it after a fall to where the climb began.
    let mut one = on_block();
    let ticket = one.requests.request(PathQuery::new(
        9,
        L,
        wp(4.0, 0.0, 7.0),
        PathGoal::Point(wp(15.0, 4.0, 7.0)),
    ));
    one.crowd
        .set_target(one.id, MoveTarget::FollowPath(ticket))
        .unwrap();
    one.up_to(2.0);
    one.crowd
        .knock_off_link(&one.mesh, one.id, Vec3::ZERO)
        .unwrap();
    one.until("arrives or says it cannot", |s| {
        s.arrived()
            || s.events
                .iter()
                .any(|e| matches!(e, CrowdEvent::PathFailed { .. }))
    });
    assert!(one.arrived(), "{:?}", one.events);
}

#[test]
fn a_jumper_lands_on_what_is_below_or_at_an_end() {
    // Two 3 m blocks 2 m apart, with floor in the gap or without.
    for floor in [true, false] {
        let mut g = NavGeometry::default();
        if floor {
            g.add_floor(0.0, 0.0, 22.0, 8.0, 0.0);
        }
        g.add_box(v(0.0, 0.0, 0.0), v(8.0, 3.0, 8.0));
        g.add_box(v(11.0, 0.0, 0.0), v(20.0, 3.0, 8.0));
        let mut mesh = bake(g, AutoLinkConfig::default());
        let jump = NavLink::new(
            NavLinkKind::Jump,
            wp(7.4, 3.0, 4.0),
            wp(11.6, 3.0, 4.0),
            false,
        );
        mesh.add_link(L, jump).unwrap();
        let mut one = One::new(
            mesh,
            CrowdAgentParams::default(),
            wp(3.0, 3.0, 4.0),
            wp(17.0, 3.0, 4.0),
        );
        one.until("over the gap", |s| s.agent().position().0.x > 9.2);
        assert_eq!(one.phase(), Some(LinkPhase::Slide));
        one.crowd
            .knock_off_link(&one.mesh, one.id, Vec3::ZERO)
            .unwrap();
        one.until("lands", |s| s.landed().is_some());
        let p = one.agent().position().0;
        if floor {
            assert!(p.y < 0.2 && (8.0..11.0).contains(&p.x), "{p:?}");
        } else {
            assert!(p.y > 2.9 && (p.x - 7.4).abs() < 0.3, "{p:?}");
        }
    }
}

#[test]
fn ladders_go_up_and_down_beside_the_wall() {
    let mut input = NavInput {
        geometry: block(),
        ..NavInput::default()
    };
    let ladder = NavLadder {
        min: v(9.7, 0.0, 5.0),
        max: v(10.0, 4.0, 6.0),
    };
    input.geometry.add_box(ladder.min, ladder.max);
    input.ladders.push(ladder);
    let mesh = bake_level(
        &input,
        WorldPos::ORIGIN,
        &AgentProfile::default(),
        &config(AutoLinkConfig::default()),
    )
    .unwrap()
    .into_mesh()
    .unwrap();
    for (from, to, vertical) in [
        (wp(4.0, 0.0, 7.0), wp(15.0, 4.0, 7.0), LinkPhase::Up),
        (wp(15.0, 4.0, 7.0), wp(4.0, 0.0, 7.0), LinkPhase::Down),
    ] {
        let mut one = One::new(mesh.clone(), CrowdAgentParams::default(), from, to);
        let mut seen = false;
        while !one.arrived() {
            one.step(DT);
            let p = one.agent().position().0;
            assert!(p.x < 9.7 || p.y > 3.8, "through the wall at {p:?}");
            if one.phase() == Some(vertical) {
                seen = true;
                assert!((p.z - 5.5).abs() < 0.05, "off the ladder at {p:?}");
                assert!(one.agent().link_motion().unwrap().facing.x > 0.99);
            }
        }
        assert!(seen);
    }
}

#[test]
fn a_horde_climbs_and_falls_the_same_at_any_worker_count() {
    let run = |jobs: Option<JobSystem>| {
        let mesh = bake(block(), climbs());
        let mut crowd = Crowd::new(CrowdConfig::default());
        let mut requests = PathRequests::deterministic();
        let ids: Vec<CrowdAgentId> = (0..96u32)
            .map(|i| {
                let at = wp(
                    1.0 + f64::from(i % 8) * 0.9,
                    0.0,
                    1.0 + f64::from(i / 8) * 1.0,
                );
                let params = CrowdAgentParams {
                    climb_speed_mps: Some(1.0 + (i % 5) as f32 * 0.4),
                    ..CrowdAgentParams::default()
                };
                crowd.add_agent(&mesh, at, params).unwrap()
            })
            .collect();
        for id in &ids {
            crowd
                .set_target(*id, MoveTarget::Point(wp(15.0, 4.0, 7.0)))
                .unwrap();
        }
        let (mut events, mut shared, mut knocked) = (Vec::new(), false, 0);
        for t in 0..900usize {
            requests.update(&mesh, &PathBudget::default());
            crowd.update_with(&mesh, &mut requests, DT, jobs.as_ref());
            shared |= ids
                .iter()
                .any(|i| crowd.agent(*i).unwrap().follows_flow_field());
            if t % 20 == 0 {
                let push = v(-2.0, 0.0, (t % 3) as f32 - 1.0);
                let id = ids[(t / 20 * 7) % ids.len()];
                knocked += usize::from(crowd.knock_off_link(&mesh, id, push).unwrap());
            }
            events.extend(crowd.drain_events());
        }
        assert!(shared && knocked > 3, "{knocked}");
        let landed = events
            .iter()
            .filter(|e| matches!(e, CrowdEvent::Landed { .. }))
            .count();
        assert_eq!(landed, knocked);
        let up = ids
            .iter()
            .filter(|i| crowd.agent(**i).unwrap().position().0.y > 3.8)
            .count();
        assert!(up > 80, "{up} of 96 on the roof");
        let at: Vec<WorldPos> = ids
            .iter()
            .map(|i| crowd.agent(*i).unwrap().position())
            .collect();
        (events, at)
    };
    let alone = run(None);
    for workers in [1, 3] {
        assert!(
            run(Some(JobSystem::new(workers))) == alone,
            "{workers} workers"
        );
    }
}
