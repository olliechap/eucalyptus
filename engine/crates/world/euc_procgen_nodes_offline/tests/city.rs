//! PROC-13: `city.layout@1`, the lot gate on generated cities, the road graph's invariants,
//! determinism and stable ids. Ruling: `reviews/p5/proc13-ruling.md`.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use euc_kernel::JobSystem;
use euc_math::{Rng, StreamId};
use euc_procgen::city::{BlockKind, CityLayout, JunctionKind, LandUse};
use euc_procgen::geom2d::{
    crosses_properly, on_segment, ring_centroid, ring_is_simple, twice_area, Containment, Polygon,
    P2,
};
use euc_procgen::{
    compile, CompileOptions, Edge, EvalConfig, EvalMode, EvalRequest, Evaluator, GenContext,
    GenSpline, GridRect, NodeDesc, NodeInputs, NodeInstance, NodeOutputs, NodeRegistry, NodeScope,
    NodeStableId, NodeTypeName, OutputElementId, ParamValue, Params, PinData, PinDesc, PinRef,
    PinType, ProcCache, ProcError, ProcGraph, ProcNode, SplineClass, SplineSet, SplineVertex,
};
use euc_procgen_nodes_offline::city::{lattice_roads, layout, CityParams};

const NODE: NodeStableId = NodeStableId(41);

// ---------- generated cities ----------

#[derive(Clone, Copy, Debug)]
struct Options {
    highway: bool,
    park: bool,
    ring_in_block: bool,
}

/// What a generated city is made of: its roads, its districts and what the test needs to know
/// about where things went.
struct City {
    roads: Vec<GenSpline>,
    districts: Vec<ParamValue>,
    side: f64,
}

fn text(s: &str) -> ParamValue {
    ParamValue::Text(s.into())
}

fn num(v: f64) -> ParamValue {
    ParamValue::Float(v)
}

fn kv(k: &str, v: ParamValue) -> ParamValue {
    ParamValue::List(vec![text(k), v])
}

fn district(name: &str, rect: [f64; 4], zoning: Vec<ParamValue>) -> ParamValue {
    let [x0, z0, x1, z1] = rect;
    let pts = [[x0, z0], [x1, z0], [x1, z1], [x0, z1]]
        .iter()
        .map(|[x, z]| ParamValue::List(vec![num(*x), num(*z)]))
        .collect();
    ParamValue::List(vec![
        text(name),
        ParamValue::List(pts),
        ParamValue::List(zoning),
    ])
}

struct Builder {
    roads: Vec<GenSpline>,
    next: u64,
}

impl Builder {
    fn road(&mut self, pts: &[[f64; 2]], width: f32, height: f64, tag: &str) {
        self.next += 1;
        self.roads.push(GenSpline {
            id: OutputElementId(0x1000 + self.next * 7919),
            class: SplineClass::Road,
            tag: tag.into(),
            lanes_each_way: 1,
            speed_limit_mps: 13.0,
            points: pts
                .iter()
                .map(|p| SplineVertex {
                    pos: [p[0], height, p[1]],
                    width_m: width,
                    bank_rad: 0.0,
                })
                .collect(),
        });
    }
}

/// The part of the line through `c` along `u` inside the rectangle, or `None`.
fn clip(c: [f64; 2], u: [f64; 2], r: [f64; 4]) -> Option<([f64; 2], [f64; 2])> {
    let (mut t0, mut t1) = (f64::NEG_INFINITY, f64::INFINITY);
    for (p, d, lo, hi) in [(c[0], u[0], r[0], r[2]), (c[1], u[1], r[1], r[3])] {
        if d.abs() < 1e-12 {
            if p < lo || p > hi {
                return None;
            }
        } else {
            let (a, b) = ((lo - p) / d, (hi - p) / d);
            t0 = t0.max(a.min(b));
            t1 = t1.min(a.max(b));
        }
    }
    (t1 - t0 > 20.0).then(|| {
        (
            [c[0] + u[0] * t0, c[1] + u[1] * t0],
            [c[0] + u[0] * t1, c[1] + u[1] * t1],
        )
    })
}

/// A grid of streets at `angle` over the rectangle `q` (shrunk 1 m so street ends land within
/// the arterials' half width and snap onto them).
fn grid(b: &mut Builder, q: [f64; 4], angle: f64, spacing: f64, jitter: f64, rng: &mut Rng) {
    let inner = [q[0] + 1.0, q[1] + 1.0, q[2] - 1.0, q[3] - 1.0];
    let c = [(q[0] + q[2]) * 0.5, (q[1] + q[3]) * 0.5];
    let reach = (q[2] - q[0]).max(q[3] - q[1]);
    for turn in [0.0, std::f64::consts::FRAC_PI_2] {
        let a = angle + turn;
        let (u, n) = ([a.cos(), a.sin()], [-a.sin(), a.cos()]);
        let count = (reach / spacing).ceil() as i64;
        for k in -count..=count {
            let off = k as f64 * spacing + (rng.f64() * 2.0 - 1.0) * jitter;
            // A street hugging the quadrant's edge would leave only a sliver beside the arterial.
            let at = [c[0] + n[0] * off, c[1] + n[1] * off];
            let near_edge =
                turn == 0.0 && angle == 0.0 && (at[1] - q[1] < 25.0 || q[3] - at[1] < 25.0)
                    || turn != 0.0 && angle == 0.0 && (at[0] - q[0] < 25.0 || q[2] - at[0] < 25.0);
            if near_edge {
                continue;
            }
            let wobble = (rng.f64() * 2.0 - 1.0) * jitter * 0.002;
            let uu = [u[0] - n[0] * wobble, u[1] - n[1] * wobble];
            let p = [c[0] + n[0] * off, c[1] + n[1] * off];
            if let Some((s, e)) = clip(p, uu, inner) {
                b.road(&[s, e], 8.0, 0.0, "local");
            }
        }
    }
}

/// Rings and spokes around the middle of `q`.
fn rings(b: &mut Builder, q: [f64; 4]) {
    let c = [(q[0] + q[2]) * 0.5, (q[1] + q[3]) * 0.5];
    let half = (q[2] - q[0]).min(q[3] - q[1]) * 0.5;
    for r in [0.28, 0.6, 0.9] {
        let rad = half * r;
        let pts: Vec<[f64; 2]> = (0..=48)
            .map(|k| {
                let a = k as f64 / 48.0 * std::f64::consts::TAU;
                if k == 48 {
                    [c[0] + rad, c[1]]
                } else {
                    [c[0] + rad * a.cos(), c[1] + rad * a.sin()]
                }
            })
            .collect();
        b.road(&pts, 10.0, 0.0, "ring");
    }
    let inner = [q[0] + 1.0, q[1] + 1.0, q[2] - 1.0, q[3] - 1.0];
    for k in 0..8 {
        let a = k as f64 / 8.0 * std::f64::consts::TAU + 0.2;
        let u = [a.cos(), a.sin()];
        if let Some((_, e)) = clip(c, u, inner) {
            // From the centre out: clip gives both ends; the one along +u is `e`.
            b.road(&[c, e], 8.0, 0.0, "spoke");
        }
    }
}

fn make_city(seed: u64, side: f64, opt: Options) -> City {
    let mut rng = Rng::stream(seed, StreamId::from_name("proc13.city"));
    let mut b = Builder {
        roads: Vec::new(),
        next: seed * 1000,
    };
    let h = side * 0.5;
    // Arterials on the quadrant lines, past the edge so their corners are crossings.
    for at in [-h, 0.0, h] {
        b.road(&[[at, -h - 30.0], [at, h + 30.0]], 14.0, 0.0, "arterial");
        b.road(&[[-h - 30.0, at], [h + 30.0, at]], 14.0, 0.0, "arterial");
    }
    let quads = [
        [0.0, 0.0, h, h],
        [-h, 0.0, 0.0, h],
        [-h, -h, 0.0, 0.0],
        [0.0, -h, h, 0.0],
    ];
    // 1: a grid at a seeded angle, with a dead end.
    let angle = rng.f64() * 0.6 + 0.15;
    grid(
        &mut b,
        quads[0],
        angle,
        95.0 + rng.f64() * 20.0,
        0.0,
        &mut rng,
    );
    let mid = [quads[0][0] + h * 0.5 + 3.0, quads[0][1] + h * 0.5 + 3.0];
    let u = [angle.cos(), angle.sin()];
    b.road(
        &[
            [mid[0] + 47.0 * u[0], mid[1] + 47.0 * u[1]],
            [mid[0] + 20.0 * u[0], mid[1] + 20.0 * u[1]],
        ],
        8.0,
        0.0,
        "local",
    );
    // 2: rings and spokes.
    rings(&mut b, quads[1]);
    // 3: a jittered grid.
    grid(&mut b, quads[2], 0.0, 100.0, 15.0, &mut rng);
    // 4: large industrial lots, or a park; a road ring inside one block.
    let spacing4 = 160.0;
    grid(&mut b, quads[3], 0.0, spacing4, 0.0, &mut rng);
    if opt.ring_in_block {
        let c = [
            (quads[3][0] + quads[3][2]) * 0.5 + 80.0,
            (quads[3][1] + quads[3][3]) * 0.5 + 80.0,
        ];
        let pts: Vec<[f64; 2]> = (0..=16)
            .map(|k| {
                let a = k as f64 / 16.0 * std::f64::consts::TAU;
                if k == 16 {
                    [c[0] + 15.0, c[1]]
                } else {
                    [c[0] + 15.0 * a.cos(), c[1] + 15.0 * a.sin()]
                }
            })
            .collect();
        b.road(&pts, 6.0, 0.0, "loop");
    }
    if opt.highway {
        // An elevated highway over the city: every crossing passes over.
        b.road(
            &[[-h - 60.0, -h + 37.0], [h + 60.0, h - 23.0]],
            16.0,
            9.0,
            "highway",
        );
    }
    let districts = vec![
        district(
            "grid",
            quads[0],
            vec![
                kv("use", text("residential")),
                kv("floors_min", num(2.0)),
                kv("floors_max", num(5.0)),
                kv("era", text("1990s")),
            ],
        ),
        district(
            "rings",
            quads[1],
            vec![
                kv("use", text("commercial")),
                kv("density", num(0.8)),
                kv("style", text("glass")),
            ],
        ),
        district(
            "jitter",
            quads[2],
            vec![
                kv("use", text("residential")),
                kv("profile", text("suburb")),
            ],
        ),
        if opt.park {
            district("park", quads[3], vec![kv("use", text("park"))])
        } else {
            district(
                "works",
                quads[3],
                vec![
                    kv("use", text("industrial")),
                    kv("min_lot_m2", num(1500.0)),
                    kv("max_lot_m2", num(6000.0)),
                    kv("min_frontage_m", num(20.0)),
                ],
            )
        },
    ];
    City {
        roads: b.roads,
        districts,
        side,
    }
}

fn params(city: &City) -> Params {
    Params::new()
        .with("districts", ParamValue::List(city.districts.clone()))
        .with("sidewalk_m", num(3.0))
        .with("min_lot_m2", num(300.0))
        .with("max_lot_m2", num(2000.0))
        .with("min_frontage_m", num(8.0))
        .with("split_jitter", num(0.1))
        .with("curve_step_m", num(4.0))
        .with("max_height_gap_m", num(1.5))
}

fn rect(side: f64) -> GridRect {
    let n = (side + 400.0) as i64;
    GridRect::new(-n / 2, -n / 2, n as u32, n as u32)
}

fn set(city: &City) -> SplineSet {
    SplineSet::new(rect(city.side), 1.0, city.roads.clone()).expect("roads")
}

fn run(city: &City, seed: u64) -> CityLayout {
    let p = CityParams::read(&params(city)).expect("params");
    let ty = NodeTypeName::new("city.layout", 1).unwrap();
    let ctx = GenContext {
        seed,
        node: NODE,
        region: rect(city.side),
        tile: None,
        resolution_m: 1.0,
        mode: EvalMode::Offline,
        sources: None,
    };
    layout(NODE, &ty, ctx.hash_rng(), &set(city), &p).expect("a layout")
}

// ---------- checks ----------

#[derive(Default, Debug)]
struct Stats {
    lots: usize,
    oversize: usize,
    blocks: BTreeMap<&'static str, usize>,
    unbuildable_reasons: BTreeMap<String, usize>,
    junctions: BTreeMap<&'static str, usize>,
}

/// A point strictly inside a simple anticlockwise ring.
fn interior_point(ring: &[P2]) -> P2 {
    let poly = Polygon {
        points: ring.to_vec(),
    };
    let n = ring.len();
    for i in 0..n {
        let (u, v, w) = (ring[(i + n - 1) % n], ring[i], ring[(i + 1) % n]);
        if euc_procgen::geom2d::orient(u, v, w) <= 0 {
            continue;
        }
        for k in [2i64, 4, 8, 16, 32, 64, 128, 256, 1024] {
            let p = P2::new(
                v.x + ((u.x - v.x) + (w.x - v.x)) / (2 * k),
                v.z + ((u.z - v.z) + (w.z - v.z)) / (2 * k),
            );
            if poly.contains(p) == Containment::Inside {
                return p;
            }
        }
    }
    panic!("no interior point found for a ring of {n} points");
}

fn edges_of(ring: &[P2]) -> impl Iterator<Item = (P2, P2)> + '_ {
    (0..ring.len()).map(move |i| (ring[i], ring[(i + 1) % ring.len()]))
}

fn check_graph(city: &CityLayout, roads: &[Vec<P2>]) {
    let g = &city.road_graph;
    g.check().expect("the graph's structure");
    // No two edges cross properly and no vertex lies inside an edge.
    let mut cells: BTreeMap<(i64, i64), Vec<usize>> = BTreeMap::new();
    let cell = 64_000;
    let seg = |e: usize| {
        (
            g.vertices[g.half_edges[2 * e].origin as usize],
            g.vertices[g.half_edges[2 * e + 1].origin as usize],
        )
    };
    for e in 0..g.labels.len() {
        let (a, b) = seg(e);
        for cx in a.x.min(b.x).div_euclid(cell)..=a.x.max(b.x).div_euclid(cell) {
            for cz in a.z.min(b.z).div_euclid(cell)..=a.z.max(b.z).div_euclid(cell) {
                cells.entry((cx, cz)).or_default().push(e);
            }
        }
    }
    for list in cells.values() {
        for (i, &x) in list.iter().enumerate() {
            for &y in &list[i + 1..] {
                let ((a, b), (c, d)) = (seg(x), seg(y));
                assert!(!crosses_properly(a, b, c, d), "edges {x} and {y} cross");
                for p in [c, d] {
                    assert!(
                        p == a || p == b || !on_segment(p, a, b),
                        "a vertex lies inside edge {x}"
                    );
                }
                for p in [a, b] {
                    assert!(
                        p == c || p == d || !on_segment(p, c, d),
                        "a vertex lies inside edge {y}"
                    );
                }
            }
        }
    }
    // Every point of every road is a vertex.
    let vertices: BTreeSet<P2> = g.vertices.iter().copied().collect();
    for road in roads {
        for p in road {
            assert!(vertices.contains(p), "a road point is not on the graph");
        }
    }
    // Junction kinds follow degrees.
    let deg = g.degrees();
    for j in &city.junctions {
        let d = deg[j.vertex as usize];
        match j.kind {
            JunctionKind::DeadEnd => assert_eq!(d, 1),
            JunctionKind::T => assert_eq!(d, 3),
            JunctionKind::Cross => assert_eq!(d, 4),
            JunctionKind::NWay(n) => assert!(d >= 5 && u32::from(n) == d.min(255)),
            JunctionKind::Overpass => {}
        }
    }
    let ids: BTreeSet<_> = city.junctions.iter().map(|j| j.id).collect();
    assert_eq!(ids.len(), city.junctions.len());
}

fn check_lots(city: &CityLayout, stats: &mut Stats) {
    let mut block_ids = BTreeSet::new();
    let mut lot_ids = BTreeSet::new();
    let mut eligible = 0usize;
    for (bi, block) in city.blocks.iter().enumerate() {
        assert!(block_ids.insert(block.id), "two blocks share an id");
        *stats.blocks.entry(block.kind.name()).or_default() += 1;
        if let BlockKind::Unbuildable(reason) = &block.kind {
            assert!(!reason.is_empty());
            *stats.unbuildable_reasons.entry(reason.clone()).or_default() += 1;
        }
        if matches!(
            block.kind,
            BlockKind::Subdivided | BlockKind::Unbuildable(_)
        ) {
            eligible += 1;
        }
        let lots = city.lots_of(bi);
        match block.kind {
            BlockKind::Subdivided => assert!(!lots.is_empty()),
            BlockKind::Park => assert_eq!(lots.len(), 1),
            _ => {
                assert!(lots.is_empty());
                continue;
            }
        }
        let d = block.district.expect("a built block has a district") as usize;
        let dist = &city.districts[d];
        let outline = Polygon {
            points: block.polygon.clone(),
        };
        assert!(ring_is_simple(&block.polygon) && outline.twice_area() > 0);
        // An exact tiling: the areas sum, no edges cross, no vertex is inside another lot, and
        // an inside point of each is in no other.
        let sum: i128 = lots.iter().map(|l| twice_area(&l.polygon)).sum();
        assert_eq!(
            sum,
            outline.twice_area(),
            "block {:016x}: lots do not tile it",
            block.id.0
        );
        let polys: Vec<Polygon> = lots
            .iter()
            .map(|l| Polygon {
                points: l.polygon.clone(),
            })
            .collect();
        let inner: Vec<P2> = lots.iter().map(|l| interior_point(&l.polygon)).collect();
        for (i, lot) in lots.iter().enumerate() {
            assert!(lot_ids.insert(lot.id), "two lots share an id");
            assert_eq!(lot.block as usize, bi);
            assert!(
                ring_is_simple(&lot.polygon),
                "lot {:016x} is not simple",
                lot.id.0
            );
            assert!(
                twice_area(&lot.polygon) > 0,
                "lot {:016x} is clockwise",
                lot.id.0
            );
            assert_eq!(lot.polygon[0], *lot.polygon.iter().min().unwrap());
            assert_eq!(lot.polygon.len(), lot.frontage.len());
            for p in &lot.polygon {
                assert_ne!(
                    outline.contains(*p),
                    Containment::Outside,
                    "a lot vertex is outside its block"
                );
            }
            for (j, other) in polys.iter().enumerate() {
                if i == j {
                    continue;
                }
                assert_ne!(
                    other.contains(inner[i]),
                    Containment::Inside,
                    "lots overlap"
                );
                for p in &lot.polygon {
                    assert_ne!(
                        other.contains(*p),
                        Containment::Inside,
                        "a lot vertex is inside another lot"
                    );
                }
                for (a, b) in edges_of(&lot.polygon) {
                    for (c, e) in edges_of(&other.points) {
                        assert!(!crosses_properly(a, b, c, e), "lot edges cross");
                    }
                }
            }
            // The district rule and zoning.
            let by_centroid = city
                .districts
                .iter()
                .position(|x| {
                    x.polygon.contains(ring_centroid(&lot.polygon)) != Containment::Outside
                })
                .unwrap_or(d);
            assert_eq!(lot.district as usize, by_centroid);
            assert_eq!(lot.zoning, city.districts[by_centroid].zoning);
            if block.kind == BlockKind::Subdivided {
                stats.lots += 1;
                let area = lot.area_m2();
                assert!(
                    f64::from(lot.frontage_m) >= dist.min_frontage_m - 1e-9,
                    "lot frontage {}",
                    lot.frontage_m
                );
                assert!(
                    twice_area(&lot.polygon) >= (dist.min_lot_m2 * 2.0e6).ceil() as i128,
                    "lot area {area}"
                );
                let over = twice_area(&lot.polygon) > (dist.max_lot_m2 * 2.0e6).floor() as i128;
                assert_eq!(lot.oversize, over);
                if over {
                    stats.oversize += 1;
                }
            }
        }
    }
    let unbuildable = stats.blocks.get("unbuildable").copied().unwrap_or(0);
    let _ = (eligible, unbuildable);
    for j in &city.junctions {
        *stats.junctions.entry(j.kind.name()).or_default() += 1;
    }
}

#[test]
fn ten_thousand_lots_keep_every_rule() {
    let mut total = Stats::default();
    let mut irregular_seen = false;
    let mut overpass_cities = 0;
    for seed in 0..16u64 {
        let opt = Options {
            highway: seed % 4 == 1,
            park: seed % 5 == 2,
            ring_in_block: seed % 3 == 0,
        };
        let city = make_city(seed, 1260.0, opt);
        let out = run(&city, 7 + seed);
        let p = CityParams::read(&params(&city)).unwrap();
        check_graph(&out, &lattice_roads(&set(&city), &p).unwrap());
        let mut stats = Stats::default();
        check_lots(&out, &mut stats);
        assert!(
            stats.junctions.get("dead_end").copied().unwrap_or(0) >= 1,
            "city {seed}: a dead end"
        );
        if opt.highway {
            assert!(
                stats.junctions.get("overpass").copied().unwrap_or(0) >= 4,
                "city {seed}: overpasses"
            );
            overpass_cities += 1;
        }
        if opt.ring_in_block {
            assert!(
                stats.blocks.get("irregular").copied().unwrap_or(0) >= 1,
                "city {seed}: the ring gives an irregular block"
            );
            irregular_seen = true;
        }
        println!(
            "city {seed}: {} lots, {:?}, {:?}, {:?}",
            stats.lots, stats.blocks, stats.junctions, stats.unbuildable_reasons
        );
        total.lots += stats.lots;
        total.oversize += stats.oversize;
        for (k, v) in stats.blocks {
            *total.blocks.entry(k).or_default() += v;
        }
        for (k, v) in stats.unbuildable_reasons {
            *total.unbuildable_reasons.entry(k).or_default() += v;
        }
    }
    println!("total: {total:?}");
    assert!(irregular_seen && overpass_cities >= 4);
    assert!(total.lots >= 10_000, "{} lots", total.lots);
    assert!(
        total.oversize * 50 <= total.lots,
        "{} of {} lots oversize",
        total.oversize,
        total.lots
    );
    let unbuildable = total.blocks.get("unbuildable").copied().unwrap_or(0);
    let built = total.blocks.get("subdivided").copied().unwrap_or(0) + unbuildable;
    assert!(
        unbuildable * 100 <= built,
        "{unbuildable} of {built} blocks unbuildable"
    );
}

// ---------- determinism and stable ids ----------

fn small_city() -> City {
    make_city(
        99,
        800.0,
        Options {
            highway: true,
            park: false,
            ring_in_block: true,
        },
    )
}

#[test]
fn the_same_roads_give_the_same_layout_in_either_direction() {
    let city = small_city();
    let a = run(&city, 5);
    let b = run(&city, 5);
    assert_eq!(a.content_hash(), b.content_hash());
    let mut reversed = City {
        roads: city.roads.clone(),
        districts: city.districts.clone(),
        side: city.side,
    };
    for r in &mut reversed.roads {
        r.points.reverse();
    }
    assert_eq!(run(&reversed, 5).content_hash(), a.content_hash());
}

/// A lot's id, outline, frontage flags and seed.
type LotBits = (OutputElementId, Vec<P2>, Vec<bool>, u64);

fn lots_by_district(c: &CityLayout) -> BTreeMap<u16, Vec<LotBits>> {
    let mut out: BTreeMap<u16, Vec<_>> = BTreeMap::new();
    for (bi, b) in c.blocks.iter().enumerate() {
        if let Some(d) = b.district {
            for l in c.lots_of(bi) {
                out.entry(d).or_default().push((
                    l.id,
                    l.polygon.clone(),
                    l.frontage.clone(),
                    l.seed,
                ));
            }
        }
    }
    out
}

fn set_zoning(city: &mut City, district: usize, key: &str, value: ParamValue) {
    let ParamValue::List(parts) = &mut city.districts[district] else {
        unreachable!()
    };
    let ParamValue::List(zoning) = &mut parts[2] else {
        unreachable!()
    };
    zoning.retain(|e| !matches!(e, ParamValue::List(p) if p[0] == text(key)));
    zoning.push(kv(key, value));
}

#[test]
fn ids_survive_changes_elsewhere() {
    let city = small_city();
    let base = run(&city, 5);
    let before = lots_by_district(&base);

    // One district's largest lot: every other district's lots are unchanged.
    let mut smaller = small_city();
    set_zoning(&mut smaller, 0, "max_lot_m2", num(900.0));
    let after = lots_by_district(&run(&smaller, 5));
    assert_ne!(before[&0], after[&0]);
    for d in 1..4u16 {
        assert_eq!(before.get(&d), after.get(&d), "district {d} changed");
    }

    // One district's use: no polygon or id changes anywhere; only its zoning.
    let mut shops = small_city();
    set_zoning(&mut shops, 2, "use", text("commercial"));
    let changed = run(&shops, 5);
    assert_eq!(lots_by_district(&changed), before);
    for (x, y) in base.lots.iter().zip(&changed.lots) {
        if x.district == 2 {
            assert_eq!(y.zoning.use_, LandUse::Commercial);
        } else {
            assert_eq!(x.zoning, y.zoning);
        }
    }

    // A reseed keeps every block id.
    let reseeded = run(&city, 6);
    let ids = |c: &CityLayout| c.blocks.iter().map(|b| b.id).collect::<Vec<_>>();
    assert_eq!(ids(&base), ids(&reseeded));

    // One more street across one block leaves every block it does not touch alone.
    let mut more = small_city();
    let target = base
        .blocks
        .iter()
        .find(|b| {
            b.kind == BlockKind::Subdivided
                && b.district == Some(2)
                && twice_area(&b.polygon) > 2 * 6_000_000_000
        })
        .expect("a large block");
    let c = ring_centroid(&target.polygon).to_m();
    more.roads.push(GenSpline {
        id: OutputElementId(0xfeed),
        class: SplineClass::Road,
        tag: "local".into(),
        lanes_each_way: 1,
        speed_limit_mps: 10.0,
        points: vec![
            SplineVertex {
                pos: [c[0] - 70.0, 0.0, c[1] + 0.3],
                width_m: 8.0,
                bank_rad: 0.0,
            },
            SplineVertex {
                pos: [c[0] + 70.0, 0.0, c[1] - 0.3],
                width_m: 8.0,
                bank_rad: 0.0,
            },
        ],
    });
    let grown = run(&more, 5);
    let old_vertices: BTreeSet<P2> = base.road_graph.vertices.iter().copied().collect();
    let old: BTreeMap<OutputElementId, usize> = base
        .blocks
        .iter()
        .enumerate()
        .map(|(i, b)| (b.id, i))
        .collect();
    let mut untouched = 0;
    let mut touched = 0;
    for (bi, b) in grown.blocks.iter().enumerate() {
        let face = grown
            .road_graph
            .cycle_points(grown.road_graph.faces[b.face as usize].outer);
        if face.iter().any(|p| !old_vertices.contains(p)) {
            touched += 1;
            continue;
        }
        untouched += 1;
        let oi = *old.get(&b.id).expect("an untouched block keeps its id");
        let o = &base.blocks[oi];
        assert_eq!(
            (&o.polygon, &o.frontage, &o.kind, o.district),
            (&b.polygon, &b.frontage, &b.kind, b.district)
        );
        let strip = |c: &CityLayout, i: usize| {
            c.lots_of(i)
                .iter()
                .map(|l| (l.id, l.polygon.clone(), l.seed))
                .collect::<Vec<_>>()
        };
        assert_eq!(strip(&base, oi), strip(&grown, bi));
    }
    assert!(
        touched >= 2 && untouched > 20,
        "touched {touched}, untouched {untouched}"
    );
}

// ---------- through the evaluator ----------

/// `test.roads@1`: hands the generated roads to the graph.
struct Roads(Vec<GenSpline>);

impl ProcNode for Roads {
    fn desc(&self) -> NodeDesc {
        NodeDesc {
            name: NodeTypeName::parse("test.roads@1").unwrap(),
            category: "test".into(),
            inputs: vec![],
            outputs: vec![PinDesc::new("splines", PinType::SplineSet)],
            params: vec![],
        }
    }

    fn scope(&self) -> NodeScope {
        NodeScope::Global
    }

    fn evaluate(
        &self,
        ctx: &GenContext,
        _: &Params,
        _: &NodeInputs<'_>,
    ) -> Result<NodeOutputs, ProcError> {
        let set = SplineSet::new(ctx.region, ctx.resolution_m, self.0.clone())?;
        Ok(NodeOutputs::new().with("splines", PinData::SplineSet(Arc::new(set))))
    }
}

fn evaluate(city: &City, workers: usize, tile_size_m: f32) -> Arc<CityLayout> {
    let mut registry = NodeRegistry::new();
    euc_procgen::nodes::register(&mut registry).unwrap();
    euc_procgen_nodes_offline::register(&mut registry).unwrap();
    registry
        .register(Box::new(Roads(city.roads.clone())))
        .unwrap();
    let graph = ProcGraph {
        nodes: vec![
            NodeInstance {
                stable_id: NodeStableId(1),
                node_type: NodeTypeName::parse("test.roads@1").unwrap(),
                params: Params::new(),
            },
            NodeInstance {
                stable_id: NODE,
                node_type: NodeTypeName::parse("city.layout@1").unwrap(),
                params: params(city),
            },
        ],
        edges: vec![Edge {
            from: PinRef::new(NodeStableId(1), "splines"),
            to: PinRef::new(NODE, "roads"),
        }],
        ..ProcGraph::default()
    };
    let compiled = compile(&graph, &registry, &CompileOptions::default()).expect("compiles");
    let pin = PinRef::new(NODE, "city");
    let request = EvalRequest {
        outputs: vec![pin.clone()],
        region: rect(city.side),
        seed: 5,
        mode: EvalMode::Offline,
    };
    let out = Evaluator::new(&registry, ProcCache::new(), EvalConfig { tile_size_m })
        .evaluate(&JobSystem::new(workers), &compiled, &request)
        .expect("runs");
    match out.get(&pin) {
        Some(PinData::CityLayout(c)) => Arc::clone(c),
        other => panic!("not a layout: {other:?}"),
    }
}

#[test]
fn the_evaluator_gives_the_same_layout_on_any_workers_and_tiles() {
    let city = small_city();
    let a = evaluate(&city, 0, 512.0);
    let b = evaluate(&city, 7, 256.0);
    assert!(a.same_bits(&b));
    assert_eq!(a.content_hash(), run(&city, 5).content_hash());
}

#[test]
fn bad_districts_are_refused() {
    let city = small_city();
    let read = |districts: Vec<ParamValue>| {
        CityParams::read(&params(&City {
            roads: Vec::new(),
            districts,
            side: 0.0,
        }))
    };
    assert!(read(city.districts.clone()).is_ok());
    let mut overlapping = city.districts.clone();
    overlapping.push(district("again", [10.0, 10.0, 50.0, 50.0], vec![]));
    assert!(matches!(read(overlapping), Err(ProcError::Param { .. })));
    let unknown = vec![district(
        "x",
        [0.0, 0.0, 10.0, 10.0],
        vec![kv("colour", text("red"))],
    )];
    assert!(read(unknown).is_err());
    let bow = vec![ParamValue::List(vec![
        text("bow"),
        ParamValue::List(
            [[0.0, 0.0], [10.0, 10.0], [10.0, 0.0], [0.0, 10.0]]
                .iter()
                .map(|[x, z]| ParamValue::List(vec![num(*x), num(*z)]))
                .collect(),
        ),
        ParamValue::List(vec![]),
    ])];
    assert!(read(bow).is_err());
}

#[test]
#[ignore = "bench: cargo test -p euc_procgen_nodes_offline --release --test city -- --ignored bench_city_layout"]
fn bench_city_layout() {
    let _alone = euc_verify_harness::bench::exclusive();
    // A 2 km × 2 km city: a 100 m jittered grid in four districts and two highways crossing.
    let mut city = make_city(
        3,
        2000.0,
        Options {
            highway: true,
            park: false,
            ring_in_block: false,
        },
    );
    city.roads.push(GenSpline {
        id: OutputElementId(0xbeef),
        class: SplineClass::Road,
        tag: "highway".into(),
        lanes_each_way: 2,
        speed_limit_mps: 30.0,
        points: vec![
            SplineVertex {
                pos: [-1060.0, 9.0, 977.0],
                width_m: 16.0,
                bank_rad: 0.0,
            },
            SplineVertex {
                pos: [1060.0, 9.0, -1023.0],
                width_m: 16.0,
                bank_rad: 0.0,
            },
        ],
    });
    let samples =
        euc_verify_harness::bench::measure("euc_procgen_nodes_offline::bench_city_layout", || {
            run(&city, 5).lots.len()
        });
    let mut sorted = samples.clone();
    sorted.sort_by(f64::total_cmp);
    let median = sorted[sorted.len() / 2];
    assert!(
        median <= 5000.0,
        "bench_city_layout median {median} ms over 5 s"
    );
}
