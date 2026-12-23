//! Off-mesh links on baked levels (NAV-04): mantles found by the auto link pass, ladders joined
//! to the floors they connect, door gates that open and shut a way through, link costs from the
//! agent profile, and the traversal events a crowd agent sends on the way.

use euc_math::{DVec3, Vec3, WorldPos};
use euc_nav::*;
use euc_nav_build::*;

const L: NavLayer = NavLayer(0);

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

fn config() -> NavBuildConfig {
    NavBuildConfig {
        voxel_size_m: 0.2,
        tile_size_m: 16.0,
        ..NavBuildConfig::default()
    }
}

/// A 3 m platform east of x = 12 with a ladder on its west face at z 5 to 6, and a ramp up to
/// it along the north edge (z 10 to 12) from x = 0.
fn platform_with_ladder() -> NavInput {
    let mut input = NavInput::default();
    let g = &mut input.geometry;
    g.add_floor(0.0, 0.0, 30.0, 10.0, 0.0);
    g.add_box(v(12.0, 0.0, 0.0), v(24.0, 3.0, 12.0));
    g.add_quad(
        v(0.0, 0.0, 10.0),
        v(0.0, 0.0, 12.0),
        v(12.0, 3.0, 12.0),
        v(12.0, 3.0, 10.0),
    );
    let ladder = NavLadder {
        min: v(11.5, 0.0, 5.0),
        max: v(12.0, 3.0, 6.0),
    };
    g.add_box(ladder.min, ladder.max);
    input.ladders.push(ladder);
    input
}

fn uses(path: &PathCorridor, kind: NavLinkKind) -> bool {
    path.waypoints()
        .iter()
        .any(|w| matches!(w.kind, WaypointKind::LinkStart { kind: k, .. } if k == kind))
}

/// Runs one agent to `to` and returns its events in order, each with its tick.
fn walk(
    mesh: &NavMesh,
    params: CrowdAgentParams,
    from: WorldPos,
    to: WorldPos,
    ticks: usize,
) -> (Vec<(usize, CrowdEvent)>, WorldPos) {
    let mut crowd = Crowd::new(CrowdConfig::default());
    let mut requests = PathRequests::deterministic();
    let agent = crowd.add_agent(mesh, from, params).unwrap();
    crowd.set_target(agent, MoveTarget::Point(to)).unwrap();
    let mut events = Vec::new();
    for t in 0..ticks {
        requests.update(mesh, &PathBudget::default());
        crowd.update(mesh, &mut requests, 1.0 / 60.0);
        events.extend(crowd.drain_events().into_iter().map(|e| (t, e)));
        if events
            .iter()
            .any(|(_, e)| matches!(e, CrowdEvent::Arrived { .. }))
        {
            break;
        }
    }
    (events, crowd.agent(agent).unwrap().position())
}

#[test]
fn bot_path_uses_ladder() {
    let level = bake_level(
        &platform_with_ladder(),
        WorldPos::ORIGIN,
        &AgentProfile::default(),
        &config(),
    )
    .unwrap();
    let mesh = level.into_mesh().unwrap();
    let ladders: Vec<&NavLink> = mesh
        .links()
        .filter(|l| l.2 && l.1.kind == NavLinkKind::Ladder)
        .map(|l| l.1)
        .collect();
    assert_eq!(ladders.len(), 1, "one ladder link, joined at both ends");
    let l = ladders[0];
    assert!(l.bidirectional);
    assert!(
        l.start.0.y.abs() < 0.2 && (l.end.0.y - 3.0).abs() < 0.2,
        "{l:?}"
    );
    assert_eq!(l.anim_tag.as_deref(), Some("ladder"));
    let f = QueryFilter::default();
    let (low, high) = (wp(6.0, 0.0, 3.0), wp(18.0, 3.0, 3.0));
    let up = mesh.find_path(L, low, high, NEAR, &f).unwrap();
    assert!(
        uses(&up, NavLinkKind::Ladder),
        "up the ladder, not round by the ramp"
    );
    let down = mesh.find_path(L, high, low, NEAR, &f).unwrap();
    assert!(uses(&down, NavLinkKind::Ladder), "and down it");
    // Without ladders the ramp is the only way up.
    let ramp = mesh
        .find_path(L, low, high, NEAR, &f.without_link(NavLinkKind::Ladder))
        .unwrap();
    assert!(!uses(&ramp, NavLinkKind::Ladder));
    assert!(ramp.length_m() > up.length_m() + 5.0);

    // A crowd agent climbs it, and its traversal events come in order.
    let (events, at) = walk(&mesh, CrowdAgentParams::default(), low, high, 1800);
    let kinds: Vec<String> = events
        .iter()
        .map(|(_, e)| match e {
            CrowdEvent::PathReady { .. } => "ready".into(),
            CrowdEvent::LinkStarted { kind, anim_tag, .. } => {
                format!("start {kind:?} {}", anim_tag.as_deref().unwrap_or("-"))
            }
            CrowdEvent::LinkFinished { .. } => "finish".into(),
            CrowdEvent::Arrived { .. } => "arrived".into(),
            CrowdEvent::PathFailed { .. } => "failed".into(),
            CrowdEvent::KnockedOff { .. } | CrowdEvent::Landed { .. } => "fell".into(),
        })
        .collect();
    assert_eq!(
        kinds,
        ["ready", "start Ladder ladder", "finish", "arrived"],
        "{events:?}"
    );
    assert!(at.distance(high) < 0.5, "{at:?}");
}

#[test]
fn ladders_come_from_tagged_sources_and_need_two_floors() {
    // A ladder standing in the open joins nothing.
    let mut input = NavInput::default();
    input.geometry.add_floor(0.0, 0.0, 20.0, 10.0, 0.0);
    input.ladders.push(NavLadder {
        min: v(5.0, 0.0, 5.0),
        max: v(5.5, 3.0, 6.0),
    });
    let mesh = bake_level(
        &input,
        WorldPos::ORIGIN,
        &AgentProfile::default(),
        &config(),
    )
    .unwrap()
    .into_mesh()
    .unwrap();
    assert_eq!(mesh.links().count(), 0);
    // A gathered input keeps the ladders that touch the box.
    let source = platform_with_ladder();
    let near = NavInput::gather(
        &[&source],
        euc_math::Aabb::from_min_max(v(0.0, -1.0, 0.0), v(16.0, 5.0, 16.0)),
    );
    assert_eq!(near.ladders.len(), 1);
    let far = NavInput::gather(
        &[&source],
        euc_math::Aabb::from_min_max(v(20.0, -1.0, 0.0), v(30.0, 5.0, 16.0)),
    );
    assert!(far.ladders.is_empty());
}

#[test]
fn mantles_reach_ledges_up_to_the_limit() {
    let mut g = NavGeometry::default();
    g.add_floor(0.0, 0.0, 30.0, 20.0, 0.0);
    // A 1.2 m ledge to climb onto, and a 2.6 m one too high to.
    g.add_box(v(8.0, 0.0, 0.0), v(14.0, 1.2, 8.0));
    g.add_box(v(8.0, 0.0, 12.0), v(14.0, 2.6, 20.0));
    let cfg = NavBuildConfig {
        auto_links: AutoLinkConfig {
            mantles: true,
            drops: true,
            ..AutoLinkConfig::default()
        },
        ..config()
    };
    let input = NavInput {
        geometry: g,
        ..NavInput::default()
    };
    let level = bake_level(&input, WorldPos::ORIGIN, &AgentProfile::default(), &cfg).unwrap();
    let mesh = level.into_mesh().unwrap();
    let mantles: Vec<&NavLink> = mesh
        .links()
        .filter(|l| l.2 && l.1.kind == NavLinkKind::Vault)
        .map(|l| l.1)
        .collect();
    assert!(!mantles.is_empty());
    for m in &mantles {
        assert!(!m.bidirectional);
        assert_eq!(m.anim_tag.as_deref(), Some("mantle"));
        let rise = m.end.0.y - m.start.0.y;
        assert!((1.0..=1.4).contains(&rise), "{m:?}");
    }
    let f = QueryFilter::default();
    let up = mesh
        .find_path(L, wp(3.0, 0.0, 4.0), wp(11.0, 1.2, 4.0), NEAR, &f)
        .unwrap();
    assert!(uses(&up, NavLinkKind::Vault));
    let down = mesh
        .find_path(L, wp(11.0, 1.2, 4.0), wp(3.0, 0.0, 4.0), NEAR, &f)
        .unwrap();
    assert!(uses(&down, NavLinkKind::Drop), "down is a drop");
    assert!(
        mesh.find_path(L, wp(3.0, 0.0, 16.0), wp(11.0, 2.6, 16.0), NEAR, &f)
            .is_err(),
        "2.6 m is past the 2 m mantle limit"
    );
    // The limit is the config's.
    let tall = NavBuildConfig {
        auto_links: AutoLinkConfig {
            max_mantle_m: 3.0,
            ..cfg.auto_links
        },
        ..cfg.clone()
    };
    let mesh = bake_level(&input, WorldPos::ORIGIN, &AgentProfile::default(), &tall)
        .unwrap()
        .into_mesh()
        .unwrap();
    assert!(mesh
        .find_path(L, wp(3.0, 0.0, 16.0), wp(11.0, 2.6, 16.0), NEAR, &f)
        .is_ok());
}

#[test]
fn closed_gate_blocks_path() {
    // Two rooms with a solid wall between them and a gated door link through it.
    let mut input = NavInput::default();
    input.geometry.add_floor(0.0, 0.0, 20.0, 10.0, 0.0);
    input
        .geometry
        .add_box(v(9.85, 0.0, 0.0), v(10.15, 3.0, 10.0));
    let mut door = NavLink::new(
        NavLinkKind::Door,
        wp(9.2, 0.0, 5.0),
        wp(10.8, 0.0, 5.0),
        true,
    );
    door.gate = Some(GateId(3));
    door.anim_tag = Some("door".into());
    input.links.push(door);
    let mut mesh = bake_level(
        &input,
        WorldPos::ORIGIN,
        &AgentProfile::default(),
        &config(),
    )
    .unwrap()
    .into_mesh()
    .unwrap();
    let f = QueryFilter::default();
    let (a, b) = (wp(3.0, 0.0, 2.0), wp(17.0, 0.0, 8.0));
    let open = mesh.find_path(L, a, b, NEAR, &f).unwrap();
    assert!(uses(&open, NavLinkKind::Door));
    mesh.set_gate_open(GateId(3), false);
    assert_eq!(
        mesh.find_path(L, a, b, NEAR, &f),
        Err(PathFailure::Unreachable)
    );
    let poly = |p: WorldPos| mesh.nearest_poly(L, p, NEAR, &f).unwrap().0;
    assert!(
        mesh.may_reach(poly(a), poly(b)),
        "a shut door still counts as a way through"
    );
    // An agent sent while the gate is shut is told it cannot get there.
    let (events, at) = walk(&mesh, CrowdAgentParams::default(), a, b, 120);
    assert!(events
        .iter()
        .any(|(_, e)| matches!(e, CrowdEvent::PathFailed { .. })));
    assert!(at.0.x < 9.9, "it stays on its side: {at:?}");
    // The gate opens and the agent goes through the door.
    mesh.set_gate_open(GateId(3), true);
    let (events, at) = walk(&mesh, CrowdAgentParams::default(), a, b, 1200);
    assert!(events.iter().any(|(_, e)| matches!(
        e,
        CrowdEvent::LinkStarted {
            kind: NavLinkKind::Door,
            ..
        }
    )));
    assert!(at.distance(b) < 0.5);
}

#[test]
fn link_costs_come_from_the_profile() {
    let mesh = bake_level(
        &platform_with_ladder(),
        WorldPos::ORIGIN,
        &AgentProfile::default(),
        &config(),
    )
    .unwrap()
    .into_mesh()
    .unwrap();
    let (low, high) = (wp(6.0, 0.0, 3.0), wp(18.0, 3.0, 3.0));
    let profile = |links: &str| {
        AgentProfileAsset::from_ron(&format!(
            "(name: \"Heavy\", radius_m: 0.4, height_m: 1.8, max_step_m: 0.4, \
             max_slope_deg: 45, links: {{{links}}})"
        ))
        .unwrap()
    };
    // A profile that finds ladders dear walks round by the ramp.
    let heavy = profile("\"ladder\": (extra_m: 200.0, pace: 0.4)");
    let path = mesh.find_path(L, low, high, NEAR, &heavy.filter()).unwrap();
    assert!(!uses(&path, NavLinkKind::Ladder));
    // A slower pace on the ladder makes the climb take longer.
    let climb_ticks = |filter: QueryFilter| {
        let params = CrowdAgentParams {
            filter,
            ..CrowdAgentParams::default()
        };
        let (events, _) = walk(&mesh, params, low, high, 3600);
        let start = events
            .iter()
            .find(|(_, e)| matches!(e, CrowdEvent::LinkStarted { .. }))
            .unwrap()
            .0;
        let end = events
            .iter()
            .find(|(_, e)| matches!(e, CrowdEvent::LinkFinished { .. }))
            .unwrap()
            .0;
        end - start
    };
    let quick =
        climb_ticks(profile("\"ladder\": (extra_m: 3.0, pace: 0.4, settle_s: 0.5)").filter());
    let slow =
        climb_ticks(profile("\"ladder\": (extra_m: 3.0, pace: 0.2, settle_s: 0.5)").filter());
    assert!(
        slow > quick + quick / 2,
        "pace 0.2 takes {slow} ticks, pace 0.4 {quick}"
    );
    // Bad entries are refused.
    for bad in [
        "\"rope\": (extra_m: 1.0, pace: 1.0)",
        "\"ladder\": (extra_m: -1.0, pace: 1.0)",
        "\"ladder\": (extra_m: 1.0, pace: 0.0)",
    ] {
        assert!(AgentProfileAsset::from_ron(&format!(
            "(name: \"Bad\", radius_m: 0.4, height_m: 1.8, max_step_m: 0.4, \
             max_slope_deg: 45, links: {{{bad}}})"
        ))
        .is_err());
    }
}
