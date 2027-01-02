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

/// Mud costs five times as much as the rest.
fn mud_costs() -> QueryFilter {
    QueryFilter::default().with_area_cost(AreaId(3), 5.0)
}

/// A bare floor `side` metres square with `mud` on it, each from its least to its greatest x and z.
fn muddy(side: f32, tile_size_m: f32, mud: &[[f32; 4]]) -> NavMesh {
    let mut input = NavInput::default();
    input.geometry.add_floor(0.0, 0.0, side, side, 0.0);
    for [x0, z0, x1, z1] in mud {
        input.volumes.push(AreaVolume {
            min: v(*x0, -1.0, *z0),
            max: v(*x1, 1.0, *z1),
            area: AreaId(3),
        });
    }
    let config = NavBuildConfig {
        tile_size_m,
        ..NavBuildConfig::default()
    };
    bake_level(&input, WorldPos::ORIGIN, &AgentProfile::default(), &config)
        .unwrap()
        .into_mesh()
        .unwrap()
}

/// What the ground at `p` costs, the cheapest within 0.1 m: a way round mud runs along its edge.
fn ground(mesh: &NavMesh, filter: &QueryFilter, p: WorldPos) -> f64 {
    let costs = [(0.0, 0.0), (0.1, 0.0), (-0.1, 0.0), (0.0, 0.1), (0.0, -0.1)].map(|(x, z)| {
        let (near, size) = (p.offset(v(x, 0.0, z)), v(0.01, 0.6, 0.01));
        mesh.nearest_poly(L, near, size, filter)
            .map_or(f32::MAX, |(poly, _)| filter.cost(mesh.area_at(poly)))
    });
    f64::from(costs.into_iter().fold(f32::MAX, f32::min))
}

/// An agent goes round the mud that its search went round, though nothing blocks the straight line
/// (NAV-33). So do the followers of a shared field, who take a line to their goal at sight.
#[test]
fn a_short_cut_keeps_off_dear_ground() {
    let filter = mud_costs();
    for (tile, mud) in [
        (16.0, [10.0, -1.0, 22.0, 10.0]),
        (16.0, [8.0, -1.0, 26.0, 20.0]),
        (32.0, [10.0, -1.0, 22.0, 20.0]),
    ] {
        let mesh = muddy(32.0, tile, &[mud]);
        for many in [1, 40] {
            let mut walk = Walk::new();
            let params = CrowdAgentParams {
                filter,
                // Forty who keep clear of each other push each other into the mud at its corner.
                lod: CrowdLod::None,
                ..CrowdAgentParams::default()
            };
            let ids: Vec<_> = (0..many)
                .map(|n| {
                    let at = wp(2.0 + f64::from(n % 5), 2.0 + f64::from(n / 5));
                    let id = walk.crowd.add_agent(&mesh, at, params).unwrap();
                    let to = MoveTarget::Point(wp(29.0, 6.0));
                    walk.crowd.set_target(id, to).unwrap();
                    id
                })
                .collect();
            let mut deepest = 0.0f64;
            for _ in 0..2_400 {
                walk.step(&mesh, DT);
                for id in &ids {
                    let at = walk.at(*id).0;
                    let [x0, _, x1, z1] = mud.map(f64::from);
                    deepest = deepest.max((at.x - x0).min(x1 - at.x).min(z1 - at.z));
                }
            }
            println!("{tile} {mud:?} {many}: {deepest:.2} m");
            let there = ids.iter().filter(|id| walk.at(**id).0.x > 26.5).count();
            assert_eq!(there, ids.len(), "{tile} {mud:?} {many}");
            assert!(deepest < 0.8, "{tile} {mud:?} {many}: {deepest} m into it");
        }
    }
}

/// What the walk of an agent of a crowd costs, and what its search found. It has to arrive.
fn walked_and_planned(
    mesh: &NavMesh,
    filter: &QueryFilter,
    (from, to): (WorldPos, WorldPos),
    speed: f32,
) -> (f64, f64) {
    let plan = mesh.find_path(L, from, to, NEAR, filter).unwrap();
    let mut planned = 0.0;
    for pair in plan.waypoints().windows(2) {
        let way = pair[1].pos.relative_to(pair[0].pos);
        for part in 0..40 {
            let at = pair[0].pos.offset(way * ((part as f32 + 0.5) / 40.0));
            planned += f64::from(way.length()) / 40.0 * ground(mesh, filter, at);
        }
    }

    let mut walk = Walk::new();
    let params = CrowdAgentParams {
        filter: *filter,
        max_speed_mps: speed,
        ..CrowdAgentParams::default()
    };
    let id = walk.crowd.add_agent(mesh, from, params).unwrap();
    walk.crowd.set_target(id, MoveTarget::Point(to)).unwrap();
    let (mut walked, mut at) = (0.0, from);
    for _ in 0..(6_300.0 / speed) as usize {
        walk.step(mesh, DT);
        let now = walk.at(id);
        walked += now.distance(at) * ground(mesh, filter, now);
        at = now;
        if let Some(way) = walk.crowd.agent(id).unwrap().corridor() {
            let (now, then) = (way.polys().len(), plan.polys().len());
            assert!(
                now <= then + 6,
                "{from:?} to {to:?}: {now} polygons of {then}"
            );
        }
    }
    let left = at.distance(to);
    assert!(
        left < 1.0,
        "{from:?} to {to:?}, {speed} m/s: stands at {at:?}"
    );
    (walked, planned)
}

/// On floors with mud all over, an agent's walk costs what its search found, and everyone arrives
/// (NAV-33). It may pay a little for a corner that it takes too wide. Slow agents graze the mud's edge the
/// most, and some stood still at it for ever.
#[test]
fn a_walk_costs_what_its_plan_does() {
    let filter = mud_costs();
    let mut rng = Rng::stream(5, StreamId::from_name("mud"));
    let (mut walks, mut dear, mut sum) = (0usize, 0, 0.0);
    for map in 0..12 {
        let mud: [[f32; 4]; 8] = std::array::from_fn(|_| {
            let (x, z) = (rng.f32() * 40.0, rng.f32() * 40.0);
            [x, z, x + 3.0 + rng.f32() * 12.0, z + 3.0 + rng.f32() * 12.0]
        });
        let mesh = muddy(48.0, [16.0, 48.0][map % 2], &mud);
        for _ in 0..12 {
            let mut spot = || {
                mesh.random_point(L, wp(24.0, 24.0), 60.0, &filter, &mut rng)
                    .unwrap()
                    .1
            };
            let (from, to) = (spot(), spot());
            if from.distance(to) < 8.0 {
                continue;
            }
            let speed = [3.5, 1.5][walks % 2];
            let (walked, planned) = walked_and_planned(&mesh, &filter, (from, to), speed);
            walks += 1;
            sum += walked / planned;
            if walked > 1.15 * planned {
                dear += 1;
                println!("map {map}: {:.2}, {from:?} to {to:?}", walked / planned);
            }
            assert!(walked < 2.0 * planned, "map {map}: {from:?} to {to:?}");
        }
    }
    let mean = sum / walks as f64;
    println!("{walks} walks, {dear} dear, {mean:.3} of the plan");
    assert!(walks > 100);
    assert!(dear * 30 <= walks, "{dear} of {walks}");
    assert!(mean <= 1.0, "{mean}");
}

/// A short cut over dear ground is taken where it costs less than the way round, and only there.
#[test]
fn a_short_cut_over_dear_ground_is_taken_where_it_pays() {
    let mesh = muddy(32.0, 32.0, &[[10.0, -1.0, 22.0, 10.0]]);
    let (from, to) = (wp(9.0, 3.0), wp(23.0, 3.0));
    for (cost, corners) in [(5.0, 3), (1.2, 1)] {
        let mut way = mesh.find_path(L, from, to, NEAR, &mud_costs()).unwrap();
        assert_eq!(way.corners(&mesh, 9).len(), 3);
        let filter = QueryFilter::default().with_area_cost(AreaId(3), cost);
        way.optimise_visibility(&mesh, to, &filter);
        assert_eq!(way.corners(&mesh, 9).len(), corners, "{cost}");
    }
}

/// An agent whose goal lies in mud grazes that mud where its way still runs along the edge. It is on the
/// goal's own polygon then, and goes on along the edge all the same (NAV-33).
#[test]
fn grazing_the_mud_of_the_goal_does_not_lead_through_it() {
    let filter = mud_costs();
    for (tile, mud, way) in [
        (
            48.0,
            [[28.3, 4.8, 40.4, 12.8], [18.5, 12.6, 23.4, 20.0]],
            (wp(29.1627, 21.55), wp(34.7349, 4.8073)),
        ),
        (
            16.0,
            [[21.9, 21.0, 28.3, 28.4], [9.7, 19.8, 22.0, 25.8]],
            (wp(8.4444, 27.1106), wp(27.1916, 21.8743)),
        ),
    ] {
        let mesh = muddy(48.0, tile, &mud);
        let (walked, planned) = walked_and_planned(&mesh, &filter, way, 1.5);
        assert!(walked < 1.1 * planned, "{tile}: {walked} for {planned}");
    }
}

/// Where the mud holds the start of a link, the agent goes round it, keeps the link in its direction
/// while it walks in the mud, and takes it.
#[test]
fn a_way_round_mud_keeps_its_link() {
    let filter = mud_costs();
    let mut input = NavInput::default();
    input.geometry.add_floor(0.0, 0.0, 48.0, 48.0, 0.0);
    input.geometry.add_floor(50.0, 16.0, 60.0, 26.0, 0.0);
    for [x0, z0, x1, z1] in [[21.9, 21.0, 28.3, 28.4], [9.7, 19.8, 22.0, 25.8]] {
        input.volumes.push(AreaVolume {
            min: v(x0, -1.0, z0),
            max: v(x1, 1.0, z1),
            area: AreaId(3),
        });
    }
    let config = NavBuildConfig {
        tile_size_m: 16.0,
        ..NavBuildConfig::default()
    };
    let (edge, island) = (wp(27.1916, 21.8743), wp(55.0, 20.0));
    for backwards in [false, true] {
        let mut mesh = bake_level(&input, WorldPos::ORIGIN, &AgentProfile::default(), &config)
            .unwrap()
            .into_mesh()
            .unwrap();
        let (a, b) = if backwards {
            (island, edge)
        } else {
            (edge, island)
        };
        let id = mesh
            .add_link(L, NavLink::new(NavLinkKind::Jump, a, b, true))
            .unwrap();

        let mut walk = Walk::new();
        let params = CrowdAgentParams {
            filter,
            max_speed_mps: 1.5,
            ..CrowdAgentParams::default()
        };
        let agent = walk
            .crowd
            .add_agent(&mesh, wp(8.4444, 27.1106), params)
            .unwrap();
        let goal = wp(57.0, 20.0);
        walk.crowd
            .set_target(agent, MoveTarget::Point(goal))
            .unwrap();
        let (mut grazed, mut cost, mut at) = (false, 0.0, walk.at(agent));
        for _ in 0..3_600 {
            walk.step(&mesh, DT);
            let now = walk.at(agent);
            if now.0.x < 27.0 {
                cost += now.distance(at) * ground(&mesh, &filter, now);
                if let Some(way) = walk.crowd.agent(agent).unwrap().corridor() {
                    grazed |= mesh.area_at(way.polys()[0]) == AreaId(3);
                    let link = way.steps().iter().find_map(|s| match s {
                        CorridorStep::Link { link, reverse } => Some((*link, *reverse)),
                        CorridorStep::Portal => None,
                    });
                    assert_eq!(link, Some((id, backwards)));
                }
            }
            at = now;
        }
        println!("{backwards}: {cost}");
        assert!(grazed, "it never touched the mud");
        // 13.3 m beside the mud and 6.8 m in it.
        assert!(cost < 49.0, "{cost}");
        assert!(at.distance(goal) < 1.0, "{at:?}");
    }
}

/// 32 agents, so that they share a flow field, who start at one place and take no notice of each other.
fn followers(mesh: &NavMesh, from: WorldPos, to: WorldPos) -> (Walk, CrowdAgentId) {
    some_who_walk(mesh, from, to, mud_costs(), 32)
}

/// As [`followers`], as many as asked for: a few have a path each.
fn some_who_walk(
    mesh: &NavMesh,
    from: WorldPos,
    to: WorldPos,
    filter: QueryFilter,
    n: u32,
) -> (Walk, CrowdAgentId) {
    let mut walk = Walk::new();
    let params = CrowdAgentParams {
        filter,
        lod: CrowdLod::None,
        ..CrowdAgentParams::default()
    };
    let mut first = None;
    for _ in 0..n {
        let id = walk.crowd.add_agent(mesh, from, params).unwrap();
        walk.crowd.set_target(id, MoveTarget::Point(to)).unwrap();
        first.get_or_insert(id);
    }
    (walk, first.unwrap())
}

/// Followers of a flow field who find themselves just inside a large mud keep near its edge, and
/// are not led through its middle (NAV-35).
#[test]
fn followers_keep_to_the_edge_of_the_mud_they_graze() {
    let mesh = muddy(32.0, 32.0, &[[10.0, -1.0, 22.0, 20.0]]);
    let to = wp(29.0, 6.0);
    for deep in [0.02, 0.1, 0.5] {
        // Inside its upper side, and inside the one that is turned away from the goal.
        for from in [
            wp(12.0, 20.0 - deep),
            wp(16.0, 20.0 - deep),
            wp(20.0, 20.0 - deep),
            wp(10.0 + deep, 15.0),
            wp(10.0 + deep, 5.0),
        ] {
            let (mut walk, id) = followers(&mesh, from, to);
            let mut deepest = 0.0f64;
            for _ in 0..1_500 {
                walk.step(&mesh, DT);
                let at = walk.at(id).0;
                deepest = deepest.max((at.x - 10.0).min(22.0 - at.x).min(20.0 - at.z));
            }
            assert!(walk.crowd.agent(id).unwrap().follows_flow_field());
            let left = walk.at(id).distance(to);
            assert!(left < 0.5, "{from:?}: {left} m off");
            assert!(deepest < deep + 0.8, "{from:?}: {deepest} m into it");
        }
    }
}

/// Floors on which followers swung for ever at the edge of a mud (NAV-35). On the first two the way out
/// of it was counted to the middle of a long edge. On the others the field led them back to the road,
/// and from there straight on through the same mud.
#[test]
fn no_follower_goes_to_and_fro() {
    let floors: [(&[[f32; 4]], WorldPos, WorldPos); 4] = [
        (
            &[[5.9, 22.2, 20.1, 32.0], [4.8, 3.2, 16.8, 15.0]],
            wp(8.37, 7.22),
            wp(17.25, 44.87),
        ),
        (
            &[
                [3.3, 17.4, 6.8, 31.3],
                [5.8, 16.1, 12.7, 22.1],
                [6.3, 21.2, 16.3, 33.7],
            ],
            wp(4.14, 43.55),
            wp(13.82, 12.44),
        ),
        (
            &[
                [16.3, 8.0, 25.5, 13.2],
                [13.6, 6.4, 24.3, 15.1],
                [25.5, 0.7, 38.8, 14.3],
            ],
            wp(21.08, 19.04),
            wp(31.92, 7.09),
        ),
        (
            &[
                [34.7, 15.5, 49.0, 30.2],
                [26.1, 33.9, 32.9, 45.7],
                [14.0, 26.3, 21.2, 33.0],
                [21.8, 21.4, 27.8, 30.0],
            ],
            wp(28.57, 17.65),
            wp(27.82, 41.09),
        ),
    ];
    for (mud, from, to) in floors {
        let mesh = muddy(48.0, 48.0, mud);
        let (mut walk, id) = followers(&mesh, from, to);
        for _ in 0..1_500 {
            walk.step(&mesh, DT);
        }
        let at = walk.at(id);
        assert!(
            at.distance(to) < 0.5,
            "{from:?} to {to:?}: stands at {at:?}"
        );
    }
}

/// What one walk to the goal cost and how it went over the mud, all by the mesh's own areas: the mud's
/// edge in it lies up to 7 cm inside the one that was asked for.
struct MudWalk {
    /// Metres, those in the mud five times.
    cost: f64,
    /// Metres in the mud.
    in_mud: f64,
    /// How often it came into the mud again, and how deep it then was at most.
    again: u32,
    again_m: f64,
}

/// One agent's walk past the large mud of a 32 m tile, with a path of its own or as one of 32 followers
/// of a field.
fn past_the_mud(
    from: WorldPos,
    to: WorldPos,
    followers: bool,
    (speed, accel): (f32, f32),
    dt: f32,
) -> MudWalk {
    let mesh = muddy(32.0, 32.0, &[[10.0, -1.0, 22.0, 20.0]]);
    let params = CrowdAgentParams {
        filter: mud_costs(),
        lod: CrowdLod::None,
        max_speed_mps: speed,
        max_accel_mps2: accel,
        ..CrowdAgentParams::default()
    };
    let mut walk = Walk::new();
    let ids: Vec<CrowdAgentId> = (0..if followers { 32 } else { 1 })
        .map(|_| {
            let id = walk.crowd.add_agent(&mesh, from, params).unwrap();
            walk.crowd.set_target(id, MoveTarget::Point(to)).unwrap();
            id
        })
        .collect();
    let id = ids[0];
    let muddy = |walk: &Walk| {
        let poly = walk.crowd.agent(id).unwrap().poly().unwrap();
        mesh.area_at(poly) == AreaId(3)
    };
    let mut out = MudWalk {
        cost: 0.0,
        in_mud: 0.0,
        again: 0,
        again_m: 0.0,
    };
    let (mut was, mut was_in, mut left) = (from, true, false);
    for _ in 0..(60.0 / speed / dt) as u32 {
        walk.step(&mesh, dt);
        let (at, is_in) = (walk.at(id), muddy(&walk));
        let long = at.distance(was);
        out.cost += long * if is_in { 5.0 } else { 1.0 };
        if is_in {
            out.in_mud += long;
        }
        if left && is_in {
            out.again += u32::from(!was_in);
            let deep = (at.0.x - 10.0).min(22.0 - at.0.x).min(20.0 - at.0.z);
            out.again_m = out.again_m.max(deep);
        }
        left |= !is_in;
        (was, was_in) = (at, is_in);
    }
    assert_eq!(
        walk.crowd.agent(id).unwrap().follows_flow_field(),
        followers
    );
    let off = walk.at(id).distance(to);
    assert!(off < 0.5, "{from:?}, followers {followers}: {off} m off");
    out
}

/// An agent just inside the edge of a large mud steps out of it, and does not walk along in it to the
/// next corner of its way (NAV-38).
#[test]
fn an_agent_steps_out_of_the_mud_first() {
    // Where it starts, how deep that is, how many corners of the mud it goes round, and what the walk may
    // cost: the best way and 15 %.
    let starts = [
        (wp(10.10, 5.0), 0.1, 2, 50.0),
        (wp(10.50, 5.0), 0.5, 2, 52.0),
        (wp(12.0, 19.90), 0.1, 1, 31.0),
        (wp(20.0, 19.50), 0.5, 1, 24.0),
    ];
    for (from, deep, corners, most) in starts {
        for followers in [false, true] {
            for (speed, dt) in [(1.5, DT), (3.5, DT), (1.5, 2.0 * DT), (3.5, 2.0 * DT)] {
                let w = past_the_mud(from, wp(29.0, 6.0), followers, (speed, 10.0), dt);
                let who = format!("{from:?}, followers {followers}, {speed} m/s, {dt} s");
                assert!(w.cost < most, "{who}: {}", w.cost);
                // A field counts by the middles of its edges, and so its followers cut the corners of the
                // mud by a metre each.
                let (more, again_m) = if followers {
                    (0.4 + 0.8 * f64::from(corners), 0.35)
                } else {
                    (0.5, 0.1)
                };
                assert!(w.in_mud < deep + more, "{who}: {} m in mud", w.in_mud);
                assert!(w.again <= corners, "{who}: in again {} times", w.again);
                assert!(w.again_m < again_m, "{who}: {} m into it again", w.again_m);
            }
        }
    }
}

/// An agent goes through mud where that is the cheaper way, and does not step out of it first on the side
/// that is turned away from its goal. Ground that is only a little dearer it leaves on its straight way,
/// not by the nearest point of the edge (NAV-38).
#[test]
fn mud_is_crossed_where_that_pays() {
    let narrow = (
        [10.0, -1.0, 12.0, 28.0],
        5.0,
        wp(10.2, 10.0),
        wp(20.0, 10.0),
    );
    let little = ([-1.0, -1.0, 10.0, 33.0], 1.2, wp(5.0, 5.0), wp(20.0, 20.0));
    for (mud, cost, from, to) in [narrow, little] {
        let mesh = muddy(32.0, 32.0, &[mud]);
        for n in [1, 32] {
            let filter = QueryFilter::default().with_area_cost(AreaId(3), cost);
            let (mut walk, id) = some_who_walk(&mesh, from, to, filter, n);
            let (mut was, mut long) = (from, 0.0);
            for _ in 0..600 {
                walk.step(&mesh, DT);
                long += walk.at(id).distance(was);
                was = walk.at(id);
            }
            assert!(was.distance(to) < 0.5, "{n} from {from:?}: {was:?}");
            let straight = from.distance(to);
            assert!(long < 1.01 * straight, "{n} from {from:?}: {long} m");
        }
    }
}

/// An agent that sets off slowly is not taken for one that is held up by others, and steps out of the mud
/// at once too (NAV-38).
#[test]
fn a_slow_starter_steps_out_of_the_mud() {
    // It stands 0.43 m deep in it. A follower cuts the two corners too.
    for (followers, most) in [(false, 0.65), (true, 1.1)] {
        let w = past_the_mud(wp(10.5, 5.0), wp(29.0, 6.0), followers, (3.5, 2.0), DT);
        assert!(w.cost < 55.0, "followers {followers}: {}", w.cost);
        let in_mud = w.in_mud;
        assert!(in_mud < most, "followers {followers}: {in_mud} m in mud");
    }
}

/// A fast agent that steps out of mud right before its goal brakes for the goal as it does so (NAV-38).
#[test]
fn a_step_out_brakes_for_the_goal_behind_it() {
    let mesh = muddy(32.0, 32.0, &[[-1.0, -1.0, 20.0, 33.0]]);
    let (from, to) = (wp(8.0, 10.0), wp(20.6, 11.0));
    for n in [1, 32] {
        let mut walk = Walk::new();
        let params = CrowdAgentParams {
            filter: mud_costs(),
            lod: CrowdLod::None,
            max_speed_mps: 7.0,
            ..CrowdAgentParams::default()
        };
        let ids: Vec<CrowdAgentId> = (0..n)
            .map(|_| {
                let id = walk.crowd.add_agent(&mesh, from, params).unwrap();
                walk.crowd.set_target(id, MoveTarget::Point(to)).unwrap();
                id
            })
            .collect();
        let mut past = 0.0f64;
        for _ in 0..300 {
            walk.step(&mesh, DT);
            past = past.max(walk.at(ids[0]).0.x - to.0.x);
        }
        assert!(past < 0.5, "{n}: {past} m past the goal");
        assert!(walk.at(ids[0]).distance(to) < 0.5);
    }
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

/// How many agents a press holds for good among walls and mud, with avoidance on: 40 of them on each of 40
/// random floors a seed, and a jam is one that never came within 3 m of its goal in 40 s (NAV-38). It
/// prints and asserts nothing: a single press is too chaotic. `EUC_SEEDS=40` runs seeds 1 to 40.
#[test]
#[ignore = "a measurement"]
fn measure_a_press_at_the_mud() {
    let _alone = euc_verify_harness::bench::exclusive();
    let seeds = std::env::var("EUC_SEEDS").map_or(1, |s| s.parse().unwrap());
    for followers in [false, true] {
        let jams: u32 = (1..=seeds)
            .map(|seed| jams_at_the_mud(seed, followers))
            .sum();
        println!("followers {followers}: {jams} jams, {seeds} seeds");
    }
}

/// The jams of one seed, for agents with a goal and a path each, or for followers of one goal.
fn jams_at_the_mud(seed: u64, followers: bool) -> u32 {
    let mut rng = Rng::stream(seed, StreamId::from_name("mud"));
    let mut jams = 0;
    for map in 0..40 {
        let mut input = NavInput::default();
        input.geometry.add_floor(0.0, 0.0, 48.0, 48.0, 0.0);
        let mut patch = |within: f32, least: f32, more: f32| {
            let (x, z) = (rng.f32() * within, rng.f32() * within);
            let (w, d) = (least + rng.f32() * more, least + rng.f32() * more);
            (x, z, x + w, z + d)
        };
        for _ in 0..8 {
            let (x0, z0, x1, z1) = patch(40.0, 3.0, 12.0);
            input.volumes.push(AreaVolume {
                min: Vec3::new(x0, -1.0, z0),
                max: Vec3::new(x1, 1.0, z1),
                area: AreaId(3),
            });
        }
        for _ in 0..12 {
            let (x0, z0, x1, z1) = patch(44.0, 0.3, 6.0);
            let (low, high) = (Vec3::new(x0, 0.0, z0), Vec3::new(x1, 3.0, z1));
            input.geometry.add_box(low, high);
        }
        let config = NavBuildConfig {
            tile_size_m: [16.0, 48.0][map % 2],
            ..NavBuildConfig::default()
        };
        let agent = AgentProfile::default();
        let mesh = bake_level(&input, WorldPos::ORIGIN, &agent, &config)
            .unwrap()
            .into_mesh()
            .unwrap();
        let mut spot = || {
            let middle = wp(24.0, 24.0);
            mesh.random_point(NavLayer(0), middle, 60.0, &mud_costs(), &mut rng)
                .unwrap()
                .1
        };
        let shared = spot();
        let from: Vec<WorldPos> = (0..40).map(|_| spot()).collect();
        let goal = |k: usize| {
            if followers {
                shared
            } else {
                from[(k + 7) % 40]
            }
        };
        let mut walk = Walk::new();
        let params = CrowdAgentParams {
            filter: mud_costs(),
            ..CrowdAgentParams::default()
        };
        let mut left: Vec<(CrowdAgentId, WorldPos)> = (from.iter().enumerate())
            .map(|(k, at)| {
                let id = walk.crowd.add_agent(&mesh, *at, params).unwrap();
                let to = goal(k);
                walk.crowd.set_target(id, MoveTarget::Point(to)).unwrap();
                (id, to)
            })
            .collect();
        for _ in 0..2_400 {
            walk.step(&mesh, DT);
            left.retain(|(id, to)| walk.at(*id).distance(*to) >= 3.0);
        }
        jams += left.len() as u32;
    }
    jams
}
