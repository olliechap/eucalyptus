//! Crowds through narrow gaps (NAV-30): walls beside the way do not hold an agent, a wall ahead
//! brakes it however many pieces it is made of, and a corner that was passed stays behind.

use euc_math::{det, DVec3, Rng, StreamId, Vec3, WorldPos};
use euc_nav::*;
use euc_nav_build::*;

const L: NavLayer = NavLayer(0);
const DT: f32 = 1.0 / 60.0;
const NEAR: Vec3 = Vec3 {
    x: 0.5,
    y: 0.6,
    z: 0.5,
};

fn wp(x: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, 0.0, z))
}

fn v(x: f32, y: f32, z: f32) -> Vec3 {
    Vec3::new(x, y, z)
}

fn mesh_of(input: &NavInput) -> NavMesh {
    let config = NavBuildConfig {
        tile_size_m: 16.0,
        ..NavBuildConfig::default()
    };
    bake_level(input, WorldPos::ORIGIN, &AgentProfile::default(), &config)
        .unwrap()
        .into_mesh()
        .unwrap()
}

/// Appends the sides and the top of a box 3 m high round `middle`, turned about up.
fn add_turned(input: &mut NavInput, middle: Vec3, (long, thick): (f32, f32), turn_rad: f32) {
    let (s, c) = (det::sin(turn_rad), det::cos(turn_rad));
    let at = |x: f32, y: f32, z: f32| middle + v(x * c + z * s, y, z * c - x * s);
    let ring = [
        (-long, -thick),
        (long, -thick),
        (long, thick),
        (-long, thick),
    ];
    let ring = ring.map(|(x, z)| (x / 2.0, z / 2.0));
    for k in 0..4 {
        let (a, b) = (ring[k], ring[(k + 1) % 4]);
        input.geometry.add_quad(
            at(a.0, 0.0, a.1),
            at(b.0, 0.0, b.1),
            at(b.0, 3.0, b.1),
            at(a.0, 3.0, a.1),
        );
    }
    let [a, b, c, d] = ring.map(|(x, z)| at(x, 3.0, z));
    input.geometry.add_quad(a, d, c, b);
}

/// A floor 32 by 32 m; with `gap`, a wall across its middle, turned, that has a gap so wide there.
fn walled(gap: Option<f32>, turn_rad: f32) -> NavMesh {
    let mut input = NavInput::default();
    input.geometry.add_floor(0.0, 0.0, 32.0, 32.0, 0.0);
    if let Some(gap) = gap {
        let (s, c) = (det::sin(turn_rad), det::cos(turn_rad));
        for side in [-1.0, 1.0] {
            let long = 22.0;
            let out = side * (gap + long) / 2.0;
            let middle = v(16.0 + out * c, 0.0, 16.0 - out * s);
            add_turned(&mut input, middle, (long, 0.3), turn_rad);
        }
    }
    mesh_of(&input)
}

struct Walk {
    crowd: Crowd,
    requests: PathRequests,
}

impl Walk {
    fn new() -> Walk {
        Walk {
            crowd: Crowd::new(CrowdConfig::default()),
            requests: PathRequests::deterministic(),
        }
    }

    fn add(&mut self, mesh: &NavMesh, at: WorldPos, target: MoveTarget) -> CrowdAgentId {
        let id = (self.crowd)
            .add_agent(mesh, at, CrowdAgentParams::default())
            .unwrap();
        self.crowd.set_target(id, target).unwrap();
        id
    }

    fn step(&mut self, mesh: &NavMesh, dt: f32) {
        self.requests.update(mesh, &PathBudget::default());
        self.crowd.update(mesh, &mut self.requests, dt);
    }

    fn at(&self, id: CrowdAgentId) -> WorldPos {
        self.crowd.agent(id).unwrap().position()
    }
}

#[test]
fn every_gap_with_a_way_is_walked() {
    let filter = QueryFilter::default();
    // How far a point is past the wall.
    let past = |at: WorldPos, turn: f32| {
        let (dx, dz) = ((at.0.x - 16.0) as f32, (at.0.z - 16.0) as f32);
        dx * det::sin(turn) + dz * det::cos(turn)
    };
    let mut with_a_way = 0;
    for degrees in [0.0f32, 20.0, 45.0] {
        let turn = degrees.to_radians();
        let beside = |past: f32, along: f32| {
            let (s, c) = (det::sin(turn), det::cos(turn));
            wp(
                f64::from(16.0 + past * s + along * c),
                f64::from(16.0 + past * c - along * s),
            )
        };
        let open = walled(None, turn);
        // Ticks until one agent is 5 m past the wall.
        let alone = |mesh: &NavMesh| {
            let mut walk = Walk::new();
            let id = walk.add(mesh, beside(-6.0, 0.0), MoveTarget::Point(beside(7.0, 0.0)));
            (1..=2_000).find(|_| {
                walk.step(mesh, DT);
                past(walk.at(id), turn) > 5.0
            })
        };
        let free = alone(&open).unwrap();
        for step in 0..=14 {
            let gap = 0.9 + 0.05 * step as f32;
            let mesh = walled(Some(gap), turn);
            let way = mesh.find_path(L, beside(-6.0, 0.0), beside(7.0, 0.0), NEAR, &filter);
            // One round the end of the wall is no way through.
            if !way.is_ok_and(|way| way.length_m() < 14.0) {
                continue;
            }
            with_a_way += 1;
            let ticks = alone(&mesh);
            assert!(
                ticks.is_some_and(|t| t * 10 <= free * 13),
                "{gap} m at {degrees}: {ticks:?} ticks, {free} without the wall"
            );
            let mut walk = Walk::new();
            let mut ids: Vec<CrowdAgentId> = (0..20)
                .map(|n| {
                    let at = beside(-4.0 - (n / 5) as f32, (n % 5) as f32 * 1.2 - 2.4);
                    walk.add(&mesh, at, MoveTarget::Point(beside(7.0, 0.0)))
                })
                .collect();
            for _ in 0..3_000 {
                walk.step(&mesh, DT);
                ids.retain(|id| {
                    let is_past = past(walk.at(*id), turn) > 5.0;
                    if is_past {
                        walk.crowd.remove_agent(*id).unwrap();
                    }
                    !is_past
                });
            }
            assert!(ids.is_empty(), "{gap} m at {degrees}: {} stay", ids.len());
        }
    }
    println!("{with_a_way} gaps with a way");
    assert!(with_a_way >= 20, "{with_a_way}");
}

/// The speed of an agent that walks straight from `from` at `to`, by how far it still can go.
fn braking(mesh: &NavMesh, from: WorldPos, to: WorldPos) -> Vec<(f64, f32)> {
    let mut walk = Walk::new();
    let id = walk.add(mesh, from, MoveTarget::Direct(to));
    let speeds: Vec<(WorldPos, f32)> = (0..600)
        .map(|_| {
            walk.step(mesh, DT);
            let agent = walk.crowd.agent(id).unwrap();
            (agent.position(), agent.velocity().length())
        })
        .collect();
    let end = speeds.last().unwrap().0;
    let mut out: Vec<(f64, f32)> = (speeds.iter())
        .map(|(at, v)| (at.distance(end), *v))
        .collect();
    out.truncate(out.iter().position(|(d, _)| *d < 0.05).unwrap());
    out
}

/// The speed at `left` metres from the end.
fn speed_at(all: &[(f64, f32)], left: f64) -> f32 {
    all.iter().find(|(d, _)| *d <= left).unwrap().1
}

#[test]
fn a_wall_in_pieces_brakes_as_one() {
    let mesh = walled(None, 0.0);
    // The mesh ends in walls. One of them is cut at the tiles' edge, x = 16.
    let edges = mesh.boundary_edges(L);
    let far = |p: WorldPos| p.0.z > 31.0;
    let seam = (edges.iter())
        .filter(|e| far(e.0) && far(e.1))
        .flat_map(|e| [e.0, e.1])
        .filter(|p| (p.0.x - 16.0).abs() < 0.01)
        .count();
    assert_eq!(seam, 2, "two pieces meet there");
    let middle = braking(&mesh, wp(8.0, 24.0), wp(8.0, 37.0));
    let cases = [
        ("the seam", braking(&mesh, wp(16.0, 24.0), wp(16.0, 37.0))),
        ("the corner", braking(&mesh, wp(26.0, 26.0), wp(35.0, 35.0))),
    ];
    for (name, speeds) in cases {
        for left in [1.4, 1.2, 1.0, 0.8, 0.6, 0.4, 0.2] {
            let (one, two) = (speed_at(&middle, left), speed_at(&speeds, left));
            assert!((one - two).abs() < 0.2, "{name}, {left} m: {one} {two}");
        }
        assert!(speed_at(&speeds, 0.2) < 1.0, "{name} brakes");
    }
}

#[test]
fn a_post_beside_the_way_does_not_brake() {
    let mut input = NavInput::default();
    input.geometry.add_floor(0.0, 0.0, 32.0, 32.0, 0.0);
    add_turned(&mut input, v(16.0, 0.0, 16.0), (0.5, 0.5), 0.0);
    let mesh = mesh_of(&input);
    // How far the hole reaches to each side.
    let near = |x: f64| (x - 16.0).abs() < 2.0;
    let edges = mesh.boundary_edges(L);
    let hole = edges
        .iter()
        .map(|e| e.0 .0)
        .filter(|p| near(p.x) && near(p.z));
    let (lo, hi) = hole.fold((16.0f64, 16.0f64), |(lo, hi), p| (lo.min(p.x), hi.max(p.x)));
    for spare in [0.02, 0.05, 0.1, 0.3] {
        for x in [lo - spare, hi + spare] {
            let mut walk = Walk::new();
            let id = walk.add(&mesh, wp(x, 8.0), MoveTarget::Direct(wp(x, 28.0)));
            let mut slowest = f32::MAX;
            for tick in 0..240 {
                walk.step(&mesh, DT);
                if tick > 60 {
                    slowest = slowest.min(walk.crowd.agent(id).unwrap().velocity().length());
                }
            }
            assert!(slowest > 3.4, "{spare} m beside it: {slowest} m/s");
        }
    }
}

#[test]
fn off_a_wall_again() {
    // The floor's own edges are long walls, and those round a post short ones.
    let mut input = NavInput::default();
    input.geometry.add_floor(0.0, 0.0, 32.0, 32.0, 0.0);
    add_turned(&mut input, v(16.0, 0.0, 16.0), (0.5, 0.5), 0.0);
    let mesh = mesh_of(&input);
    let params = CrowdAgentParams::default();
    let needs = (params.max_speed_mps / params.max_accel_mps2 / DT).ceil() as u32 + 2;
    let mut walls = 0;
    for (a, b, out, _) in mesh.boundary_edges(L) {
        let along = b.relative_to(a);
        if along.length() < 0.2 {
            continue;
        }
        walls += 1;
        for from_it in [0.0001, 0.001, 0.02] {
            let at = a.offset(along * 0.5 - out * from_it);
            let mut walk = Walk::new();
            let id = walk.add(&mesh, at, MoveTarget::Direct(at.offset(out * -8.0)));
            for _ in 0..needs {
                walk.step(&mesh, DT);
            }
            let velocity = walk.crowd.agent(id).unwrap().velocity();
            let away = -velocity.dot(out);
            assert!(
                away > params.max_speed_mps - 0.05,
                "{from_it} m from {a:?} {b:?}: {velocity:?}"
            );
        }
    }
    assert!(walls >= 12, "{walls}");
}

fn way_left(mesh: &NavMesh, way: &PathCorridor) -> f64 {
    let (mut at, mut long) = (way.pos(), 0.0);
    for next in way.corners(mesh, 64) {
        long += at.distance(next.pos);
        at = next.pos;
    }
    long
}

#[test]
fn a_corner_is_left_behind() {
    let floor = || {
        let mut input = NavInput::default();
        input.geometry.add_floor(0.0, 0.0, 48.0, 32.0, 0.0);
        input
    };
    let mut walls = floor();
    // Its ends make corners at a tile's edge and in a tile.
    add_turned(&mut walls, v(16.0, 0.0, 6.0), (0.3, 12.0), 0.0);
    add_turned(&mut walls, v(24.0, 0.0, 24.0), (0.3, 16.0), 0.0);
    // An opening at a tile's edge, and what stands behind it a little to the side.
    let mut opening = NavInput::default();
    opening.geometry.add_floor(0.0, 0.0, 48.0, 16.0, 0.0);
    for z in [0.0, 10.0] {
        let (min, max) = (v(15.85, 0.0, z), v(16.15, 3.0, z + 6.0));
        opening.geometry.add_box(min, max);
    }
    opening.obstacles.push(Obstacle::Cylinder {
        center: v(30.0, 0.0, 7.5),
        radius: 0.8,
        height: 1.2,
    });
    let mut holes = floor();
    for (x, z) in [(12.0, 15.0), (16.0, 16.5), (24.5, 14.6), (32.0, 16.0)] {
        holes.obstacles.push(Obstacle::Cylinder {
            center: v(x, 0.0, z),
            radius: 0.8,
            height: 2.0,
        });
    }
    for (name, input) in [("walls", walls), ("opening", opening), ("holes", holes)] {
        let mesh = mesh_of(&input);
        for speed in [1.5, 3.5, 7.0] {
            for hz in [30.0, 60.0] {
                for row in 0..48 {
                    let z = 10.0 + f64::from(row) * 0.25;
                    let (from, to) = match name {
                        "opening" => (wp(4.0, z - 8.0), wp(44.0, 8.0)),
                        _ => (wp(4.0, z), wp(44.0, 28.0 - z)),
                    };
                    let mut walk = Walk::new();
                    let id = (walk.crowd)
                        .add_agent(
                            &mesh,
                            from,
                            CrowdAgentParams {
                                max_speed_mps: speed,
                                ..CrowdAgentParams::default()
                            },
                        )
                        .unwrap();
                    walk.crowd.set_target(id, MoveTarget::Point(to)).unwrap();
                    // Along the way it has itself.
                    let left = |walk: &Walk| {
                        let Some(way) = walk.crowd.agent(id).unwrap().corridor() else {
                            return f64::MAX;
                        };
                        way_left(&mesh, way)
                    };
                    let mut before = f64::MAX;
                    for tick in 0..(60.0 / speed * hz) as u32 {
                        walk.step(&mesh, 1.0 / hz);
                        let now = left(&walk);
                        assert!(
                            now == f64::MAX || now < before + 0.02,
                            "{name}, {speed} m/s, {hz} Hz, row {row}, tick {tick} at {:?}: {before} {now}",
                            walk.at(id)
                        );
                        before = now;
                        if now < 1.0 {
                            break;
                        }
                    }
                    assert!(before < 1.0, "{name}, {speed}, {hz}, {row}: {before} left");
                }
            }
        }
    }
}

#[test]
fn a_cut_keeps_off_dear_ground() {
    // A road beside mud, in three stretches, so that each is a polygon and borders the mud. The
    // goals are in the mud, just off the road.
    let mut input = NavInput::default();
    input.geometry.add_floor(0.0, 0.0, 48.0, 5.0, 0.0);
    for (x, z, area) in [((0.0, 48.0), (4.0, 5.0), 3), ((16.0, 32.0), (0.0, 4.0), 4)] {
        input.volumes.push(AreaVolume {
            min: v(x.0, -1.0, z.0),
            max: v(x.1, 1.0, z.1),
            area: AreaId(area),
        });
    }
    let config = NavBuildConfig {
        tile_size_m: 48.0,
        voxel_size_m: 0.2,
        ..NavBuildConfig::default()
    };
    let mesh = bake_level(&input, WorldPos::ORIGIN, &AgentProfile::default(), &config)
        .unwrap()
        .into_mesh()
        .unwrap();
    let filter = QueryFilter::default().with_area_cost(AreaId(3), 5.0);

    let mut longest = 0;
    for z in [1.0, 2.0, 3.0] {
        for x in [33.0, 34.0, 36.0] {
            let mut way = mesh
                .find_path(L, wp(1.0, z), wp(x, 4.4), NEAR, &filter)
                .unwrap();
            let plan = way.polys().to_vec();
            longest = longest.max(plan.len());
            for _ in 0..2_000 {
                let Some(next) = way.corners(&mesh, 2).first().map(|c| c.pos) else {
                    break;
                };
                let to = next.relative_to(way.pos());
                let step = to * (0.05 / to.length().max(0.05));
                way.advance(&mesh, way.pos().offset(step), &filter);
                let at = way.polys()[0];
                assert!(plan.contains(&at), "({z}, {x}): {at:?} is not of the plan");
                assert!(
                    way.polys().len() >= plan.len() - plan.iter().position(|p| *p == at).unwrap(),
                    "({z}, {x}) at {:?}: {:?} of {plan:?}",
                    way.pos(),
                    way.polys()
                );
            }
            assert!(way.pos().distance(wp(x, 4.4)) < 0.3, "({z}, {x})");
        }
    }
    assert!(longest >= 4, "{longest}");
}

/// What is left of each agent's own way never grows.
#[test]
fn many_ways_only_get_shorter() {
    let mut yard = NavInput::default();
    yard.geometry.add_floor(0.0, 0.0, 48.0, 32.0, 0.0);
    let mut wood = yard.clone();
    for z in [0.0, 9.0, 26.0] {
        let end = if z == 9.0 { 23.0 } else { z + 6.0 };
        (yard.geometry).add_box(v(23.85, 0.0, z), v(24.15, 3.0, end));
    }
    let mut rng = Rng::stream(7, StreamId::from_name("crates"));
    for _ in 0..24 {
        let (x, z) = (2.0 + rng.f32() * 44.0, 2.0 + rng.f32() * 28.0);
        if (x - 24.0).abs() > 3.0 {
            (yard.geometry).add_box(v(x, 0.0, z), v(x + 1.2, 1.5, z + 1.2));
        }
    }
    // Trees 2.5 m apart, each a little off its place.
    for n in 0..19 * 12 {
        let (col, row) = ((n % 19) as f32, (n / 19) as f32);
        let mut off = || (rng.f32() - 0.5) * 0.8;
        wood.obstacles.push(Obstacle::Cylinder {
            center: v(1.5 + col * 2.5 + off(), 0.0, 2.0 + row * 2.5 + off()),
            radius: 0.3,
            height: 3.0,
        });
    }
    for (name, input) in [("yard", yard), ("wood", wood)] {
        let mesh = mesh_of(&input);
        let mut walked = 0;
        for n in 0..300 {
            let filter = QueryFilter::default();
            let mut spot = || {
                (mesh.random_point(L, wp(24.0, 16.0), 60.0, &filter, &mut rng))
                    .unwrap()
                    .1
            };
            let (from, to) = (spot(), spot());
            // One at a time: nobody pushes it off its way.
            let mut walk = Walk::new();
            let id = walk.add(&mesh, from, MoveTarget::Point(to));
            let mut before = f64::MAX;
            for tick in 0..1_200 {
                walk.step(&mesh, DT);
                let Some(way) = walk.crowd.agent(id).unwrap().corridor() else {
                    continue;
                };
                let now = way_left(&mesh, way);
                assert!(
                    now < before + 0.02,
                    "{name}, agent {n}, tick {tick} at {:?}: {before} {now}",
                    walk.at(id)
                );
                before = now;
                if now < 1.0 {
                    walked += 1;
                    break;
                }
            }
        }
        assert!(walked >= 290, "{name}: {walked}");
    }
}
