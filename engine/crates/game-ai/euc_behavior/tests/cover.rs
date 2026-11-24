//! Cover points and position queries (BEH-06) on the navmesh test arena: 40 x 24 m with low
//! (1.0 m) and high (1.8 m) cover boxes across the middle.

use std::sync::Arc;

use euc_behavior::*;
use euc_ecs::{World, WorldDesc};
use euc_math::{DVec3, Vec3, WorldPos};
use euc_nav::{AgentProfile, NavLayer, NavMesh, QueryFilter as NavFilter};
use euc_nav_build::{bake_level, test_maps, NavBuildConfig};
use euc_physics::{
    BodyDesc, BodyKind, ColliderDesc, PhysicsWorld, PhysicsWorldDesc, QueryFilter, SceneQuery,
    ShapeRef,
};

struct Arena {
    mesh: NavMesh,
    query: Arc<SceneQuery>,
    solids: Vec<(Vec3, Vec3)>,
    _physics: PhysicsWorld,
}

fn arena() -> Arena {
    let map = test_maps::arena();
    let config = NavBuildConfig {
        voxel_size_m: 0.2,
        tile_size_m: 16.0,
        ..NavBuildConfig::default()
    };
    let mesh = bake_level(
        &map.input,
        WorldPos::ORIGIN,
        &AgentProfile::default(),
        &config,
    )
    .unwrap()
    .into_mesh()
    .unwrap();
    let mut physics = PhysicsWorld::new(PhysicsWorldDesc {
        deterministic: true,
        ..PhysicsWorldDesc::default()
    })
    .unwrap();
    for (min, max) in &map.solids {
        let body = physics
            .create_body(&BodyDesc::new(
                BodyKind::Static,
                WorldPos::ORIGIN.offset((*min + *max) * 0.5),
            ))
            .unwrap();
        physics
            .attach_collider(
                body,
                &ColliderDesc::new(ShapeRef::cuboid((*max - *min) * 0.5)),
            )
            .unwrap();
    }
    Arena {
        query: physics.query(),
        mesh,
        solids: map.solids,
        _physics: physics,
    }
}

fn wp(x: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, 0.0, z))
}

const EXTENTS: Vec3 = Vec3::new(1.0, 2.0, 1.0);

/// The box `point` hides behind: the solid it faces within a metre.
fn solid_behind(a: &Arena, point: &CoverPoint) -> Option<(Vec3, Vec3)> {
    let probe = point.pos.offset(point.facing * 0.5);
    let p = Vec3::new(probe.0.x as f32, 0.5, probe.0.z as f32);
    a.solids.iter().copied().find(|(min, max)| {
        p.x >= min.x - 0.2 && p.x <= max.x + 0.2 && p.z >= min.z - 0.2 && p.z <= max.z + 0.2
    })
}

#[test]
fn cooked_cover_has_heights_and_leans() {
    let a = arena();
    let points = cook_cover(&a.mesh, &a.query, &CoverCookConfig::default());
    assert!(points.len() > 40, "only {} cover points", points.len());
    let (mut low, mut high, mut leans) = (0, 0, 0);
    for p in &points {
        let (min, max) =
            solid_behind(&a, p).unwrap_or_else(|| panic!("{p:?} hides behind nothing"));
        let h = max.y - min.y;
        let want = if h >= 1.6 {
            CoverHeight::High
        } else {
            CoverHeight::Low
        };
        assert_eq!(p.height, want, "{p:?} behind a {h} m solid");
        match p.height {
            CoverHeight::Low => low += 1,
            CoverHeight::High => high += 1,
        }
        // Facing points at the solid, which is never more than a lean away.
        assert!((p.facing.length() - 1.0).abs() < 1e-4 && p.facing.y == 0.0);
        let along = p.left();
        let span = (max - min).x.abs() * along.x.abs() + (max - min).z.abs() * along.z.abs();
        if span <= 1.3 {
            assert!(
                p.lean_left || p.lean_right,
                "{p:?} beside a {span} m face cannot lean out"
            );
        }
        leans += usize::from(p.lean_left || p.lean_right);
        // Outer walls are 40 and 24 m long: points in their middle reach no end.
        if span > 20.0 {
            let mid = (p.pos.0.x - 20.0).abs() < 8.0 && (p.pos.0.z < 1.0 || p.pos.0.z > 23.0);
            if mid {
                assert!(
                    !p.lean_left && !p.lean_right,
                    "{p:?} leans out of a long wall"
                );
            }
        }
    }
    assert!(
        low >= 8 && high >= 20 && leans >= 10,
        "low {low} high {high} leans {leans}"
    );
    for (i, p) in points.iter().enumerate() {
        for q in &points[..i] {
            let d = p.pos.relative_to(q.pos);
            assert!((d.x * d.x + d.z * d.z).sqrt() >= 1.5 * 0.9 - 1e-3);
        }
    }
    assert_eq!(
        points,
        cook_cover(&a.mesh, &a.query, &CoverCookConfig::default())
    );
}

struct Scene {
    a: Arena,
    cover: CoverIndex,
    nav_filter: NavFilter,
    sight: QueryFilter,
}

impl Scene {
    fn new() -> Self {
        let a = arena();
        let cover = CoverIndex::new(cook_cover(&a.mesh, &a.query, &CoverCookConfig::default()));
        Self {
            a,
            cover,
            nav_filter: NavFilter::default(),
            sight: QueryFilter::default(),
        }
    }

    fn env(&self) -> EqsEnv<'_> {
        EqsEnv {
            mesh: &self.a.mesh,
            layer: NavLayer(0),
            nav_filter: &self.nav_filter,
            extents: EXTENTS,
            physics: &self.a.query,
            sight_filter: &self.sight,
            cover: Some(&self.cover),
            sight_blockers: None,
        }
    }
}

fn ctx(querier: WorldPos, target: WorldPos) -> EqsContexts {
    let d = target.relative_to(querier).normalize_or_zero();
    EqsContexts {
        querier,
        querier_facing: d,
        target: Some(target),
        target_facing: d * -1.0,
    }
}

fn sees(s: &Scene, from: WorldPos, to: WorldPos) -> bool {
    let up = Vec3::new(0.0, 1.5, 0.0);
    let (a, b) = (from.offset(up), to.offset(up));
    let d = b.relative_to(a);
    let len = d.length();
    let ray = euc_physics::Ray::new(a, d * (1.0 / len), len);
    !s.a.query
        .raycast(&ray, &s.sight)
        .is_some_and(|h| h.distance < len - 0.05)
}

fn run(s: &Scene, name: &str, c: EqsContexts) -> EqsResult {
    let lib = EqsLibrary::builtin();
    EqsRun::run(lib.get(name).unwrap(), c, &s.env())
}

#[test]
fn cover_from_threat_picks_near_high_cover_facing_the_threat() {
    let s = Scene::new();
    let (me, threat) = (wp(6.0, 12.0), wp(36.0, 12.0));
    let r = run(&s, "cover_from_threat", ctx(me, threat));
    let id = r.best_cover.expect("cover found");
    let p = *s.cover.point(id).unwrap();
    assert_eq!(
        p.height,
        CoverHeight::High,
        "low cover does not hide a standing body"
    );
    assert!(p.protection(threat) >= 0.7);
    assert!(!sees(&s, threat, p.pos));
    // Every survivor passed the filters, best first.
    for c in &r.candidates {
        let q = s.cover.point(c.cover.unwrap()).unwrap();
        assert!(q.protection(threat) >= 0.7 && c.values[2] <= 30.0);
        assert!(c.score <= r.score);
    }
    // The nearest such cover by path: no survivor is a shorter walk.
    assert!(r
        .candidates
        .iter()
        .all(|c| c.values[3] >= r.candidates[0].values[3]));
    assert_eq!(r, run(&s, "cover_from_threat", ctx(me, threat)));
}

#[test]
fn flank_point_is_outside_the_targets_view_and_sees_it() {
    let s = Scene::new();
    let (me, target) = (wp(6.0, 12.0), wp(33.0, 12.0));
    let c = ctx(me, target);
    let r = run(&s, "flank_point", c);
    let best = r.best.expect("flank found");
    let to = best.relative_to(target);
    let to = Vec3::new(to.x, 0.0, to.z);
    assert!((10.0..=25.0).contains(&to.length()));
    let cos = to.normalize_or_zero().dot(c.target_facing);
    assert!(cos < 45f32.to_radians().cos(), "inside the view cone");
    assert!(sees(&s, target, best));
    let path =
        s.a.mesh
            .find_path(NavLayer(0), me, best, EXTENTS, &s.nav_filter)
            .unwrap();
    assert!(path.length_m() <= 40.0);
}

#[test]
fn retreat_hides_from_the_target_and_backs_off() {
    let s = Scene::new();
    let (me, target) = (wp(18.0, 12.0), wp(27.0, 12.0));
    let r = run(&s, "retreat", ctx(me, target));
    let best = r.best.expect("retreat found");
    assert!(!sees(&s, target, best));
    let far = |p: WorldPos| {
        let d = p.relative_to(target);
        (d.x * d.x + d.z * d.z).sqrt()
    };
    assert!(far(best) > far(me) + 4.0);
    // No target, no query: every built-in query measures from it.
    let mut lone = ctx(me, target);
    lone.target = None;
    let r = run(&s, "retreat", lone);
    assert!(r.best.is_none() && r.candidates.is_empty());
}

#[test]
fn scheduler_slices_match_a_whole_run() {
    let s = Scene::new();
    let lib = EqsLibrary::builtin();
    let jobs = [
        ("cover_from_threat", ctx(wp(6.0, 12.0), wp(36.0, 12.0))),
        ("flank_point", ctx(wp(6.0, 12.0), wp(33.0, 12.0))),
        ("retreat", ctx(wp(18.0, 12.0), wp(27.0, 12.0))),
    ];
    let mut sched = EqsScheduler::default();
    sched.evals_per_tick = 50;
    let tickets: Vec<EqsTicket> = jobs
        .iter()
        .map(|(n, c)| sched.submit(lib.get(n).unwrap(), *c))
        .collect();
    let mut results = Vec::new();
    let (mut ticks, mut spent) = (0, 0);
    while sched.pending() > 0 {
        results.extend(sched.tick(&s.env()));
        // A path cost test can end a tick over budget; the next tick pays it back.
        assert!(sched.spent_last_tick <= 50 + EQS_PATH_MAX_NODES as u32);
        ticks += 1;
        spent += sched.spent_last_tick;
        assert!(spent <= ticks * 50 + EQS_PATH_MAX_NODES as u32);
        assert!(ticks < 1000);
    }
    assert!(ticks > 3, "a 50-evaluation budget took only {ticks} ticks");
    for ((n, c), t) in jobs.iter().zip(&tickets) {
        let got = &results.iter().find(|(k, _)| k == t).unwrap().1;
        assert_eq!(*got, EqsRun::run(lib.get(n).unwrap(), *c, &s.env()), "{n}");
    }
    // A cancelled query never finishes.
    let t = sched.submit(lib.get("retreat").unwrap(), jobs[2].1);
    sched.cancel(t);
    assert_eq!(sched.pending(), 0);
    assert!(sched.tick(&s.env()).is_empty());
}

#[test]
fn claims_releases_and_destroyed_cover() {
    let mut s = Scene::new();
    let mut world = World::new(WorldDesc::default());
    let (e1, e2) = (world.spawn(), world.spawn());
    let (me, threat) = (wp(6.0, 12.0), wp(36.0, 12.0));
    let first = run(&s, "cover_from_threat", ctx(me, threat))
        .best_cover
        .unwrap();
    assert!(s.cover.claim(first, e1));
    assert!(s.cover.claim(first, e1), "the holder may claim again");
    assert!(!s.cover.claim(first, e2));
    assert_eq!(s.cover.occupant(first), Some(e1));
    // A held point is no candidate for anyone.
    let second = run(&s, "cover_from_threat", ctx(me, threat))
        .best_cover
        .unwrap();
    assert_ne!(second, first);
    s.cover.release(first, e2);
    assert_eq!(
        s.cover.occupant(first),
        Some(e1),
        "only the holder releases"
    );
    assert!(s.cover.claim(second, e1));
    s.cover.release_all(e1);
    assert_eq!(
        (s.cover.occupant(first), s.cover.occupant(second)),
        (None, None)
    );
    // The box behind the first point is blown away.
    let p = s.cover.point(first).unwrap().pos;
    let n = s.cover.invalidate(
        p.offset(Vec3::new(-0.5, -1.0, -0.5)),
        p.offset(Vec3::new(0.5, 1.0, 0.5)),
    );
    assert_eq!(n, 1);
    assert!(s.cover.is_destroyed(first) && !s.cover.claim(first, e2));
    let mut found = Vec::new();
    s.cover.query(p, 3.0, &[threat], &mut found);
    assert!(found.iter().all(|c| c.id != first));
    assert!(found.iter().all(|c| c.distance_m <= 3.0));
    assert_eq!(
        run(&s, "cover_from_threat", ctx(me, threat)).best_cover,
        Some(second)
    );
}

#[test]
fn cover_bytes_round_trip_and_reject_damage() {
    let s = Scene::new();
    let bytes = s.cover.to_bytes();
    assert_eq!(&bytes[..4], b"ECOV");
    let back = CoverIndex::from_bytes(&bytes).unwrap();
    assert_eq!(back.len(), s.cover.len());
    assert!(back.points().zip(s.cover.points()).all(|(a, b)| a == b));
    assert_eq!(back.to_bytes(), bytes);
    let mut bad = bytes.clone();
    bad[0] = b'X';
    assert!(CoverIndex::from_bytes(&bad).is_err());
    let mut newer = bytes.clone();
    newer[4..8].copy_from_slice(&(COVER_FORMAT_VERSION + 1).to_le_bytes());
    assert!(CoverIndex::from_bytes(&newer).is_err());
    for cut in [0, 7, 12, bytes.len() - 1] {
        assert!(
            CoverIndex::from_bytes(&bytes[..cut]).is_err(),
            "cut at {cut}"
        );
    }
    let mut long = bytes;
    long.push(0);
    assert!(CoverIndex::from_bytes(&long).is_err());
}

#[test]
fn queries_validate() {
    let lib = EqsLibrary::builtin();
    assert_eq!(
        lib.names().collect::<Vec<_>>(),
        ["cover_from_threat", "flank_point", "retreat"]
    );
    let bad = [
        "(name: \"a\", generator: Ring(around: Querier, min_m: 5.0, max_m: 2.0, count: 8), tests: [])",
        "(name: \"a\", generator: Ring(around: Querier, min_m: 0.0, max_m: 2.0, count: 0), tests: [])",
        "(name: \"a\", generator: Grid(around: Querier, half_m: 20.0, spacing_m: 1.0), tests: [])",
        // Ratios that wrap or saturate in integer arithmetic.
        "(name: \"a\", generator: Grid(around: Querier, half_m: 4611686018427387904.0, spacing_m: 1.0), tests: [])",
        "(name: \"a\", generator: Grid(around: Querier, half_m: 1.0, spacing_m: 1e-30), tests: [])",
        "(name: \"a\", generator: Grid(around: Querier, half_m: 3.0e38, spacing_m: 1e-38), tests: [])",
        "(name: \"a\", generator: Cover(around: Querier, radius_m: 0.0), tests: [])",
        "(name: \"a\", generator: Cover(around: Querier, radius_m: 5.0), tests: [(test: PathCost, mode: Filter(min: 3.0, max: 1.0))])",
        "(name: \"a\", generator: Cover(around: Querier, radius_m: 5.0), tests: [(test: InFacingCone(of: Target, half_angle_deg: 200.0), mode: Score(weight: 1.0))])",
        "(name: \"a\", generator: Cover(around: Querier, radius_m: 5.0), tests: [], extra: 1)",
    ];
    for text in bad {
        assert!(EqsQueryDef::from_ron(text).is_err(), "{text}");
    }
    let many = format!(
        "(name: \"a\", generator: Cover(around: Querier, radius_m: 5.0), tests: [{}])",
        vec!["(test: PathCost, mode: Score(weight: 1.0))"; EQS_MAX_TESTS + 1].join(",")
    );
    assert!(EqsQueryDef::from_ron(&many).is_err());
}

#[test]
fn settings_file_and_cvars_set_the_evaluation_budget() {
    use euc_reflect::settings::{Catalogue, ModuleSettings, SettingValue, Values};
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../../../docs/game-engine/modules/game-ai/behavior.settings.ron"
    );
    let module = ModuleSettings::from_ron(&std::fs::read_to_string(path).unwrap()).unwrap();
    let catalogue = Catalogue::new(vec![module]);
    let d = EqsScheduler::from_settings(&catalogue.resolve(&Values::new(), None));
    assert_eq!(d.evals_per_tick, 256);
    let mut saved = Values::new();
    saved.set("ai.eqs_evals_per_tick", SettingValue::Int(64));
    let t = EqsScheduler::from_settings(&catalogue.resolve(&saved, None));
    assert_eq!(t.evals_per_tick, 64);
    let mut cvars = euc_reflect::CVarRegistry::new();
    cvars.set("ai.eqs_evals_per_tick", "i64", &512i64).unwrap();
    let mut c = EqsScheduler::default();
    c.apply_cvars(&cvars);
    assert_eq!(c.evals_per_tick, 512);
}

/// The spec's budget: a 32-point flank query with four tests in 60 µs (150 µs ceiling).
#[test]
#[ignore = "bench: cargo test -p euc_behavior --release --test cover -- --ignored bench_eqs_flank"]
fn bench_eqs_flank() {
    // Alone in this process for the whole bench (VER-26).
    let _alone = euc_verify_harness::bench::exclusive();
    let s = Scene::new();
    let q = EqsLibrary::builtin().get("flank_point").unwrap();
    let c = ctx(wp(6.0, 12.0), wp(33.0, 12.0));
    let env = s.env();
    euc_verify_harness::bench::measure("euc_behavior::bench_eqs_flank", || {
        EqsRun::run(q.clone(), c, &env).evaluations
    });
}

/// A target behind a shut door: the rooms still count as connected, so every path cost test
/// searches, and the node limit and the budget bound what it spends.
#[test]
fn unreachable_targets_stay_within_the_budget() {
    use euc_nav::{GateId, NavLink, NavLinkKind};
    let mut map = test_maps::arena();
    // Wall off the north-west corner (its doorway and its open east side), then join it to
    // the arena with a door.
    let g = &mut map.input.geometry;
    g.add_box(Vec3::new(4.8, 0.0, 16.8), Vec3::new(7.2, 3.0, 17.2));
    g.add_box(Vec3::new(11.8, 0.0, 16.8), Vec3::new(12.2, 3.0, 24.0));
    let config = NavBuildConfig {
        voxel_size_m: 0.2,
        tile_size_m: 16.0,
        ..NavBuildConfig::default()
    };
    let mut mesh = bake_level(
        &map.input,
        WorldPos::ORIGIN,
        &AgentProfile::default(),
        &config,
    )
    .unwrap()
    .into_mesh()
    .unwrap();
    let f = NavFilter::default();
    let (inside, outside) = (wp(6.0, 20.0), wp(6.0, 14.0));
    let (a, _) = mesh
        .nearest_poly(NavLayer(0), outside, EXTENTS, &f)
        .unwrap();
    let (b, _) = mesh.nearest_poly(NavLayer(0), inside, EXTENTS, &f).unwrap();
    assert!(!mesh.may_reach(a, b), "the doorway is not closed");
    let mut door = NavLink::new(NavLinkKind::Door, wp(6.0, 15.5), wp(6.0, 18.5), true);
    door.gate = Some(GateId(1));
    mesh.add_link(NavLayer(0), door).unwrap();
    mesh.set_gate_open(GateId(1), false);
    assert!(mesh.may_reach(a, b));

    let s = Scene::new();
    let env = EqsEnv {
        mesh: &mesh,
        ..s.env()
    };
    let query = Arc::new(
        EqsQueryDef::from_ron(
            "(name: \"room\", generator: Ring(around: Target, min_m: 0.5, max_m: 3.0, count: 12), \
             tests: [(test: PathCost, mode: Score(weight: -1.0))])",
        )
        .unwrap(),
    );
    let c = ctx(wp(30.0, 4.0), inside);
    let whole = EqsRun::run(query.clone(), c, &env);
    let n = whole.candidates.len() as u32;
    assert!(n >= 8, "{n} candidates");
    for cand in &whole.candidates {
        assert_eq!(cand.values[0], f32::INFINITY, "{cand:?}");
    }
    // Twelve snaps and a test per candidate, plus the polygons each search expanded: the
    // spend counts the navmesh work, and no search ran past the node limit.
    assert!(whole.evaluations > 12 + n, "{}", whole.evaluations);
    assert!(whole.evaluations <= 12 + n * (1 + EQS_PATH_MAX_NODES as u32));

    let mut sched = EqsScheduler::default();
    sched.evals_per_tick = 40;
    let t = sched.submit(query, c);
    let (mut ticks, mut spent, mut got) = (0, 0, None);
    while sched.pending() > 0 {
        for (k, r) in sched.tick(&env) {
            assert_eq!(k, t);
            got = Some(r);
        }
        assert!(sched.spent_last_tick <= 40 + EQS_PATH_MAX_NODES as u32);
        ticks += 1;
        spent += sched.spent_last_tick;
        assert!(spent <= ticks * 40 + EQS_PATH_MAX_NODES as u32);
        assert!(ticks < 1000);
    }
    assert_eq!(spent, whole.evaluations);
    assert_eq!(got.unwrap(), whole);
}

#[test]
fn a_negative_cover_radius_finds_nothing() {
    let s = Scene::new();
    let mut out = vec![];
    for radius in [-0.5, -100.0, f32::NEG_INFINITY] {
        s.cover.query(wp(20.0, 12.0), radius, &[], &mut out);
        assert!(out.is_empty(), "{radius}");
    }
    // A real radius still finds cover.
    s.cover.query(wp(20.0, 12.0), 30.0, &[], &mut out);
    assert!(!out.is_empty());
}

#[test]
fn a_query_built_in_code_that_validation_refuses_ends_empty() {
    let s = Scene::new();
    let c = ctx(wp(6.0, 12.0), wp(36.0, 12.0));
    let built = |generator| EqsQueryDef {
        name: "built".into(),
        generator,
        tests: vec![],
    };
    let refused = [
        built(EqsGenerator::Ring {
            around: EqsContext::Querier,
            min_m: 0.0,
            max_m: 4.0,
            count: EQS_MAX_CANDIDATES + 1,
        }),
        built(EqsGenerator::Grid {
            around: EqsContext::Querier,
            half_m: 20.0,
            spacing_m: 1.0,
        }),
        built(EqsGenerator::Cover {
            around: EqsContext::Querier,
            radius_m: -5.0,
        }),
        built(EqsGenerator::Grid {
            around: EqsContext::Querier,
            half_m: 2f32.powi(62),
            spacing_m: 1.0,
        }),
        built(EqsGenerator::Grid {
            around: EqsContext::Querier,
            half_m: 1.0,
            spacing_m: 1e-30,
        }),
    ];
    for def in refused {
        assert!(def.validate().is_err(), "{def:?}");
        // Through the library, as a run.
        let mut lib = EqsLibrary::default();
        lib.add(def.clone());
        let got = EqsRun::run(lib.get("built").unwrap(), c, &s.env());
        assert!(
            got.candidates.is_empty() && got.best.is_none(),
            "{def:?}: {got:?}"
        );
        // Through the scheduler.
        let mut sched = EqsScheduler::default();
        let t = sched.submit(Arc::new(def.clone()), c);
        let mut done = Vec::new();
        for _ in 0..10 {
            done.extend(sched.tick(&s.env()));
        }
        let got = &done.iter().find(|(k, _)| *k == t).expect("finished").1;
        assert!(
            got.candidates.is_empty() && got.best.is_none(),
            "{def:?}: {got:?}"
        );
    }
    // The same shapes within the limits still produce candidates.
    let fine = built(EqsGenerator::Ring {
        around: EqsContext::Querier,
        min_m: 0.0,
        max_m: 4.0,
        count: 16,
    });
    let got = EqsRun::run(Arc::new(fine), c, &s.env());
    assert!(!got.candidates.is_empty(), "{got:?}");
}
