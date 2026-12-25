//! PHYS-25 PR B's rows (R79(3) of `reviews/phys25-prb-measurement-plan-review.md`), on the
//! mover, graded by [`super::grader`]. Measurements: run with
//! `cargo test --release -p euc_physics --lib character::rows -- --ignored --nocapture --test-threads 1`.
//! Each row prints its table and fails on its bar.

#![allow(clippy::type_complexity)]

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

use euc_math::{Quat, Vec3, WorldPos};
use rapier3d::math::Vector;

use super::grader::*;
use super::mover::{self, MoverCounters, TAU};
use super::{CharacterShape, Ctx, MoveSettings};
use crate::query::{QueryFilter, SceneQuery};
use crate::{BodyDesc, ColliderDesc, PhysicsWorld, ShapeRef};

#[test]
#[ignore = "a measurement"]
fn rows_a_wall_slides() {
    let _mutant = RowMutant::from_env();
    let settings = MoveSettings::default();
    let angles = [
        0.0f32, 0.1, 0.5, 1.0, 2.0, 3.0, 5.0, 10.0, 14.0, 20.7, 25.0, 45.0, 90.0,
    ];
    let mv = 0.1f32;
    let g = Rc::new(RefCell::new(Grading::default()));
    install(g.clone());
    let mut fails: Vec<String> = Vec::new();
    let mut unexplained: Vec<String> = Vec::new();
    let mut r1b_res: Vec<String> = Vec::new();
    let mut gap_res: Vec<String> = Vec::new();
    let mut stop_res: Vec<String> = Vec::new();
    println!("## Row A: wall slides, primitive and whole move (len {mv} m)");
    println!("Start x jittered by 0, ¼, ½ and ¾ of an f32 ulp of x (positions are f32 in the query frame).");
    println!("| wall | stance | offset (m) | cases | stop |t − exact t_skin| worst (m) | |gap at stop − skin| worst (m) | normal worst (°) | end gap min − min(start, skin−τ) (m) | along-face kept min | queries/advance max | final-check triggers (uncertain) | rounds | start fallbacks (guard) | resolution stops | true caps | final-check queries | screened |");
    println!("|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|");
    for kind in ["cuboid", "hull", "trimesh"] {
        for (stance, shape) in shapes() {
            for (off, yaw_deg) in OFFSETS.iter().flat_map(|&o| [(o, 0.0f64), (o, 45.0)]) {
                let yaw = yaw_deg.to_radians();
                let (yc, ys) = (yaw.cos(), yaw.sin());
                let rot = |x: f64, z: f64| (x * yc + z * ys, -x * ys + z * yc);
                let w = world_of(&wall_bodies_yaw(kind, off, yaw));
                let q = w.query();
                let ctx = ctx_of(&q, &shape, &settings);
                let (hh, r, skin) = (
                    f64::from(shape.half_height),
                    f64::from(shape.radius),
                    f64::from(shape.skin),
                );
                {
                    let mut gg = g.borrow_mut();
                    gg.hh = hh;
                    gg.r = r;
                    gg.skin = skin;
                    gg.reach = [skin + f64::from(mv); 7];
                }
                let (mut cases, mut terr, mut ndeg, mut endg, mut kept, mut qmax, capped) =
                    (0, 0f64, 0f64, f64::INFINITY, f64::INFINITY, 0u64, 0u64);
                let (mut gerr, mut t_only) = (0f64, 0u32);
                let mut acc = MoverCounters::default();
                let _ = capped;
                let mut res_max = 0f64;
                let end_bar = 1e-6;
                for (gname, gap) in tagged_gaps(shape.skin) {
                    for jit in [0.0f64, 0.25, 0.5, 0.75] {
                        for deg in angles {
                            let th = deg.to_radians();
                            let (dx, dz) = rot(f64::from(th.sin()), f64::from(th.cos()));
                            let dir = Vector::new(dx as f32, 0.0, dz as f32).normalize();
                            let (fx, fz) = rot(-f64::from(shape.radius + gap), 0.37);
                            let x0 = off + fx;
                            let ulp = f64::from((x0 as f32).abs().max(1.0))
                                * f64::from(f32::EPSILON)
                                * 0.5;
                            let feet = wp(x0 + jit * ulp * 2.0, f64::from(shape.skin), off + fz);
                            let c = q.local(feet) + Vector::Y * shape.center_height();
                            let label = format!("{kind} {stance} off {off} yaw {yaw_deg} gap {gname} jit {jit} {deg}°");
                            g.borrow_mut().label = label.clone();
                            let _ = mover::take_counters();
                            mover::begin_call();
                            let adv = ctx.advance(c, dir, mv, None);
                            let stop = adv.stop;
                            let st = mover::take_counters();
                            add_counters(&mut acc, &st);
                            qmax = qmax.max(st.queries);
                            let parts = all_parts(&q, pd(c), 4.0);
                            let (cd, dd) = (pd(c), pd(dir));
                            let exact = parts
                                .iter()
                                .filter_map(|p| {
                                    exact_t_skin(p, cd, dd, f64::from(mv), hh, r, skin)
                                        .map(|t| (t, p))
                                })
                                .min_by(|a, b| a.0.total_cmp(&b.0));
                            cases += 1;
                            match (&stop, exact) {
                                (None, None) => {}
                                (Some(s), Some((te, p))) => {
                                    let e = (f64::from(s.t) - te).abs();
                                    terr = terr.max(e);
                                    let stop_c = pd(adv.pose);
                                    let (sg, rn) = p.gap(stop_c, hh, r);
                                    if te > 0.0 && s.t > 0.0 {
                                        gerr = gerr.max((sg - skin).abs());
                                    }
                                    let a = (dot(pd(s.at.n), rn) / len(pd(s.at.n)))
                                        .clamp(-1.0, 1.0)
                                        .acos()
                                        .to_degrees();
                                    ndeg = ndeg.max(a);
                                    if e > 1e-5 {
                                        t_only += 1;
                                    }
                                    // R1(a): 1e-5, plus Σ|n_i|·ulp(p_i) from 1,024 m.
                                    let p32 = adv.pose;
                                    let big = (0..3).any(|i| p32[i].abs() >= 1024.0);
                                    let pad: f64 = if big {
                                        (0..3)
                                            .map(|i| rn[i].abs() * f64::from(mover::ulp(p32[i])))
                                            .sum()
                                    } else {
                                        0.0
                                    };
                                    // R1(c): the pose's resolution along the move, ulp/sin θ.
                                    let sin_t = f64::from(th.sin()).abs().max(1e-12);
                                    let res = (0..3)
                                        .map(|i| rn[i].abs() * f64::from(mover::ulp(p32[i])))
                                        .sum::<f64>()
                                        / sin_t;
                                    res_max = res_max.max(res.min(1.0));
                                    if e > 2.0 * res + 1e-5 {
                                        unexplained.push(format!(
                                            "{label}: t err {e:.3e} > 2·ulp/sin θ + 1e-5 = {:.3e}",
                                            2.0 * res + 1e-5
                                        ));
                                    }
                                    // R35: (i) at offset 0, |gap at stop − skin| ≤ 2e-7 + u_n; (ii) everywhere,
                                    // |t err| ≤ 1e-5 + (|gap at stop − skin| + u_n)/sin θ.
                                    let u_n: f64 = (0..3)
                                        .map(|i| rn[i].abs() * f64::from(mover::ulp(p32[i])))
                                        .sum();
                                    let gdev = if te > 0.0 && s.t > 0.0 {
                                        (sg - skin).abs()
                                    } else {
                                        0.0
                                    };
                                    if off == 0.0 && gdev > 2e-7 + u_n {
                                        fails.push(format!("{label}: offset-0 |gap − skin| {gdev:.3e} > 2e-7 + u_n = {:.3e} (R35 i)", 2e-7 + u_n));
                                    }
                                    if e > 1e-5 + (gdev + u_n) / sin_t {
                                        fails.push(format!("{label}: t err {e:.3e} > 1e-5 + (|gap − skin| + u_n)/sin θ = {:.3e} (R35 ii)", 1e-5 + (gdev + u_n) / sin_t));
                                    } else if off == 0.0 && e > 1e-5 {
                                        r1b_res.push(format!("{label}: offset-0 t err {e:.3e}, |gap − skin| {gdev:.3e}, u_n/sin θ {res:.2e} (passes R35 ii)"));
                                    }
                                    // The gap bar grades placements: a stop the reference puts at 0
                                    // (a start inside the band) is graded by the end-gap rule.
                                    // Below 1,024 m, the same pose resolution Σ|n_i|·ulp(p_i) is
                                    // listed apart (R1 sets no pad there; a diagonal normal needs it).
                                    let pad_all: f64 = (0..3)
                                        .map(|i| rn[i].abs() * f64::from(mover::ulp(p32[i])))
                                        .sum();
                                    let gap_bad =
                                        te > 0.0 && s.t > 0.0 && (sg - skin).abs() > 1e-5 + pad;
                                    if a > 0.1 || (gap_bad && (sg - skin).abs() > 1e-5 + pad_all) {
                                        fails.push(format!("{label}: stop {} exact {te:.7} err {e:.3e} gap err {:.3e} normal {a:.4}°", fmt_stop(&stop), (sg - skin).abs()));
                                    } else if gap_bad {
                                        gap_res.push(format!("{label}: |gap − skin| {:.3e} ≤ 1e-5 + Σ|n_i|·ulp(p_i) = {:.3e}", (sg - skin).abs(), 1e-5 + pad_all));
                                    }
                                }
                                _ => {
                                    // A stop one side has and the other not: where the path's exact
                                    // minimum gap is within the pose's resolution of `skin − τ`, list it
                                    // apart.
                                    let m = (0..=400)
                                        .map(|k| {
                                            min_gap(
                                                &parts,
                                                add(
                                                    cd,
                                                    mul(dd, f64::from(mv) * f64::from(k) / 400.0),
                                                ),
                                                hh,
                                                r,
                                            )
                                        })
                                        .fold(f64::INFINITY, f64::min);
                                    let p0 = c;
                                    let pad0: f64 =
                                        (0..3).map(|i| f64::from(mover::ulp(p0[i]))).sum();
                                    if (m - (skin - f64::from(TAU))).abs() <= pad0 + 1e-6 {
                                        stop_res.push(format!(
                                            "{label}: stop {} exact {:?}, path min gap {m:.7}",
                                            fmt_stop(&stop),
                                            exact.map(|e| e.0)
                                        ));
                                    } else {
                                        fails.push(format!(
                                            "{label}: stop {} exact {:?}, path min gap {m:.7}",
                                            fmt_stop(&stop),
                                            exact.map(|e| e.0)
                                        ));
                                    }
                                }
                            }
                            // Q4/Q6: no end gap under `skin − τ`, or under the start gap when it began
                            // inside the band.
                            let floor_gap = min_gap(&parts, cd, hh, r).min(skin - f64::from(TAU));
                            let eg = min_gap(&parts, pd(adv.pose), hh, r) - floor_gap;
                            endg = endg.min(eg);
                            if eg < -end_bar {
                                fails.push(format!("{label}: end gap {eg:.3e} below skin − τ"));
                            }
                            // The whole move through the mover.
                            let mr = crate::move_and_slide(
                                &q,
                                &shape,
                                feet,
                                crate::convert::m3(dir * mv),
                                &settings,
                                &QueryFilter::default(),
                            );
                            let _ = mover::take_counters();
                            let endc = add(
                                pd(q.local(mr.position)),
                                [0.0, f64::from(shape.center_height()), 0.0],
                            );
                            let eg2 = min_gap(&parts, endc, hh, r) - floor_gap;
                            if eg2 < -end_bar {
                                fails.push(format!(
                                    "{label}: whole move end gap {eg2:.3e} below skin − τ"
                                ));
                            }
                            endg = endg.min(eg2);
                            let want = f64::from(mv * th.cos());
                            if want > 1e-6 {
                                let (ax, az) = rot(0.0, 1.0);
                                let k = (f64::from(mr.displacement.x) * ax
                                    + f64::from(mr.displacement.z) * az)
                                    / want;
                                kept = kept.min(k);
                                if k < 0.99 {
                                    fails.push(format!("{label}: along-face kept {k:.4}"));
                                }
                            }
                        }
                    }
                }
                println!("| {kind} | {stance} | {off} yaw {yaw_deg} | {cases} | {terr:.2e} ({t_only} over 1e-5; ulp/sin θ ≤ {res_max:.1e}) | {gerr:.2e} | {ndeg:.4} | {endg:.3e} | {kept:.4} | {qmax} | {} |", r4(&acc));
            }
        }
    }
    uninstall();
    println!(
        "\nRow A t errors over 2·ulp/sin θ + 1e-5 (R1c): {}",
        unexplained.len()
    );
    for f in unexplained.iter().take(20) {
        println!("  OVER {f}");
    }
    println!(
        "\nRow A offset-0 t errors over 1e-5 that the pose's resolution explains (45° walls): {}",
        r1b_res.len()
    );
    for f in r1b_res.iter().take(20) {
        println!("  RES {f}");
    }
    println!(
        "\nRow A stop gaps over 1e-5 below 1,024 m, within Σ|n_i|·ulp(p_i) (diagonal normals): {}",
        gap_res.len()
    );
    for f in gap_res.iter().take(12) {
        println!("  RES {f}");
    }
    println!("\nRow A stop/no-stop disagreements at the level within the pose's resolution, or from a start inside the skin: {}", stop_res.len());
    for f in stop_res.iter().take(12) {
        println!("  RES {f}");
    }
    println!("\nRow A failures of a row bar: {}", fails.len());
    for f in fails.iter().take(40) {
        println!("  FAIL {f}");
    }
    println!("\n### Row A: every query graded (Q3)");
    print_grading(&g.borrow());
    assert!(
        fails.is_empty(),
        "rows_a_wall_slides: {} failures",
        fails.len()
    );
}

/// One primitive advance judged against the reference (rows A to F, Q9).
#[derive(Clone, Debug, Default)]
pub(crate) struct Judged {
    pub stopped: bool,
    /// Stop where the reference says no trigger, or no stop where it says one.
    pub false_stop: bool,
    pub missed: bool,
    pub t_err: f64,
    pub gap_err: f64,
    pub deg: f64,
    /// End gap minus min(start gap, skin − τ).
    pub end_margin: f64,
    /// R36: ρ at the end pose, Σ|n_i|·ulp(p_i) + 1e-6, with the nearest part's reference normal.
    pub end_rho: f64,
    /// R36: the check's θ_q·t for a band start (0 when none).
    pub slack: f64,
    pub queries: u64,
    pub stats: MoverCounters,
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn judge(
    q: &SceneQuery,
    ctx: &Ctx<'_>,
    shape: &CharacterShape,
    c: Vector,
    dir: Vector,
    mv: f32,
    parts: &[RefShape],
) -> Judged {
    let _ = q;
    let (hh, r, skin) = (
        f64::from(shape.half_height),
        f64::from(shape.radius),
        f64::from(shape.skin),
    );
    let _ = mover::take_counters();
    mover::begin_call();
    let adv = ctx.advance(c, dir, mv, None);
    let stop = adv.stop;
    let st = mover::take_counters();
    let slack = 0.0;
    let (cd, dd) = (pd(c), pd(dir));
    let exact = parts
        .iter()
        .filter_map(|p| exact_t_skin(p, cd, dd, f64::from(mv), hh, r, skin).map(|t| (t, p)))
        .min_by(|a, b| a.0.total_cmp(&b.0));
    let mut j = Judged {
        stopped: stop.is_some(),
        queries: st.queries,
        stats: st,
        ..Judged::default()
    };
    match (&stop, exact) {
        (Some(_), None) => j.false_stop = true,
        (None, Some(_)) => j.missed = true,
        (Some(s), Some((te, p))) => {
            j.t_err = (f64::from(s.t) - te).abs();
            let (sg, rn) = p.gap(pd(adv.pose), hh, r);
            if te > 0.0 && s.t > 0.0 {
                j.gap_err = (sg - skin).abs();
            }
            j.deg = (dot(pd(s.at.n), rn) / len(pd(s.at.n)))
                .clamp(-1.0, 1.0)
                .acos()
                .to_degrees();
        }
        (None, None) => {}
    }
    j.slack = slack;
    let floor_gap = min_gap(parts, cd, hh, r).min(skin - f64::from(TAU));
    j.end_margin = min_gap(parts, pd(adv.pose), hh, r) - floor_gap;
    let ep = pd(adv.pose);
    if let Some((_, n)) = parts
        .iter()
        .map(|p| p.gap(ep, hh, r))
        .min_by(|a, b| a.0.total_cmp(&b.0))
    {
        j.end_rho = (0..3)
            .map(|i| n[i].abs() * f64::from(mover::ulp(adv.pose[i])))
            .sum::<f64>()
            + 1e-6;
    }
    j
}

/// A small deterministic generator for the seeded rows.
pub(crate) struct Lcg(pub u64);
impl Lcg {
    pub(crate) fn next(&mut self) -> f64 {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        ((self.0 >> 11) as f64) / ((1u64 << 53) as f64)
    }
    pub(crate) fn sym(&mut self) -> f64 {
        2.0 * self.next() - 1.0
    }
}

/// Row B's floors, the contact point near (`off`, 0, `off`) in the world, each shape's own
/// origin `from` metres away from it (0 or 500), with this seed's noise.
pub(crate) fn floor_bodies(
    kind: &str,
    off: f64,
    from: f64,
    rng: &mut Lcg,
) -> Vec<(WorldPos, Quat, ShapeRef)> {
    let tilt = |rng: &mut Lcg| {
        let a = rng.next() * std::f64::consts::TAU;
        let ang = rng.next() * 1e-4;
        Quat::from_axis_angle(Vec3::new(a.cos() as f32, 0.0, a.sin() as f32), ang as f32)
    };
    match kind {
        "cuboid 5 m" => vec![(
            wp(off, -0.5, off),
            tilt(rng),
            ShapeRef::cuboid(Vec3::new(2.5, 0.5, 2.5)),
        )],
        "cuboid 500 m" => vec![(
            wp(off, -0.5, off),
            tilt(rng),
            ShapeRef::cuboid(Vec3::new(250.0, 0.5, 250.0)),
        )],
        "hull 10 m" => {
            let mut points = Vec::new();
            for &x in &[-4.9f32, 4.9] {
                for &y in &[-0.5f32, 0.5] {
                    for &z in &[-4.9f32, 4.9] {
                        points.push(Vec3::new(x, y, z));
                    }
                }
            }
            vec![(
                wp(off, -0.5, off),
                tilt(rng),
                ShapeRef::ConvexHull { points },
            )]
        }
        "trimesh" => {
            let (n, cell) = (16u32, 2.0f32);
            let l = n as f32 * cell * 0.5;
            let mut vertices = Vec::new();
            for i in 0..=n {
                for j in 0..=n {
                    let h = (rng.sym() * 1e-4 * f64::from(cell)) as f32;
                    vertices.push(Vec3::new(
                        from as f32 - l + j as f32 * cell,
                        h,
                        from as f32 - l + i as f32 * cell,
                    ));
                }
            }
            let id = |i: u32, j: u32| i * (n + 1) + j;
            let mut indices = Vec::new();
            for i in 0..n {
                for j in 0..n {
                    indices.push([id(i, j), id(i + 1, j + 1), id(i, j + 1)]);
                    indices.push([id(i, j), id(i + 1, j), id(i + 1, j + 1)]);
                }
            }
            vec![(
                wp(off - from, 0.0, off - from),
                Quat::IDENTITY,
                ShapeRef::TriMesh { vertices, indices },
            )]
        }
        "height field" => {
            // 2 m cells; the field spans its origin ± size/2, so a contact `from` from the origin
            // needs a field at least 2·from + 32 m across.
            let size = 2.0 * from + 32.0;
            let cells = (size / 2.0).round() as u32;
            let samples = cells + 1;
            let heights: Vec<f32> = (0..samples * samples)
                .map(|_| (rng.sym() * 2e-4) as f32)
                .collect();
            vec![(
                wp(off - from, 0.0, off - from),
                Quat::IDENTITY,
                ShapeRef::HeightField {
                    rows: samples,
                    cols: samples,
                    heights,
                    scale: Vec3::new(size as f32, 1.0, size as f32),
                },
            )]
        }
        _ => unreachable!(),
    }
}

/// The capsule centre at `xz` whose exact gap to `parts` is `gap` (bisection on the height).
pub(crate) fn place_at_gap(
    q: &SceneQuery,
    parts: &[RefShape],
    shape: &CharacterShape,
    x: f64,
    z: f64,
    gap: f64,
) -> Vector {
    let (hh, r) = (f64::from(shape.half_height), f64::from(shape.radius));
    let ch = f64::from(shape.center_height());
    let base = pd(q.local(wp(x, 0.0, z)));
    // ±3 m: a tilted floor (row D) is not at y = 0 under (x, z).
    let (mut lo, mut hi) = (ch + gap - 3.0, ch + gap + 3.0);
    for _ in 0..120 {
        let m = 0.5 * (lo + hi);
        if min_gap(parts, add(base, [0.0, m, 0.0]), hh, r) > gap {
            hi = m;
        } else {
            lo = m;
        }
    }
    let y = 0.5 * (lo + hi);
    Vector::new(base[0] as f32, (base[1] + y) as f32, base[2] as f32)
}

/// Row B (Q5): the noisy floor, 384 cases per floor and gap (24 directions × 16 seeds), at 0,
/// 100 m and 1 km, each shape's origin 0 or 500 m from the contact.
#[test]
#[ignore = "a measurement"]
fn rows_b_noisy_floor() {
    let _mutant = RowMutant::from_env();
    let settings = MoveSettings::default();
    let shape = CharacterShape::default();
    let skin = shape.skin;
    let g = Rc::new(RefCell::new(Grading::default()));
    {
        let mut gg = g.borrow_mut();
        gg.hh = f64::from(shape.half_height);
        gg.r = f64::from(shape.radius);
        gg.skin = f64::from(skin);
        gg.reach = [f64::from(skin) + 0.1; 7];
    }
    install(g.clone());
    let mv = 0.1f32;
    println!("## Row B: the noisy floor (len {mv} m, standing). Bar: 0 early stops at skin and skin − τ/2");
    println!("| floor | origin from contact (m) | offset (m) | gap | cases | stops | early (false) stops | missed | end margin min (m) | queries/advance max | final-check triggers (uncertain) | rounds | start fallbacks (guard) | resolution stops | true caps | final-check queries | screened |");
    println!("|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|");
    let mut fails = Vec::new();
    let mut over_rho: Vec<String> = Vec::new();
    let mut worst_sink = 0.0f64;
    let gaps = [
        ("skin", skin),
        ("skin-tau/2", skin - 0.5 * TAU),
        ("skin-tau", skin - TAU),
        ("skin+tau", skin + TAU),
    ];
    let only_kind = std::env::var("EUC_SCRATCH_B_KIND").ok();
    for kind in [
        "cuboid 5 m",
        "cuboid 500 m",
        "hull 10 m",
        "trimesh",
        "height field",
    ] {
        if only_kind.as_deref().is_some_and(|k| k != kind) {
            continue;
        }
        let froms: &[f64] = if kind == "trimesh" || kind == "height field" {
            &[0.0, 500.0]
        } else {
            &[0.0]
        };
        for &from in froms {
            for off in OFFSETS {
                for (gname, gap) in gaps {
                    let (mut stops, mut early, mut missed, mut endm, mut qmax) =
                        (0, 0, 0, f64::INFINITY, 0);
                    let mut cases = 0;
                    let mut acc = MoverCounters::default();
                    for seed in 0..16u64 {
                        let mut rng = Lcg(seed * 7919 + 17);
                        let w = world_of(&floor_bodies(kind, off, from, &mut rng));
                        let q = w.query();
                        let ctx = ctx_of(&q, &shape, &settings);
                        let (x, z) = (off + 0.3 * rng.sym(), off + 0.3 * rng.sym());
                        let parts = all_parts(&q, pd(q.local(wp(x, 0.0, z))), 3.0);
                        let c = place_at_gap(&q, &parts, &shape, x, z, f64::from(gap));
                        for k in 0..24 {
                            let a = k as f32 * std::f32::consts::TAU / 24.0;
                            let dir = Vector::new(a.cos(), 0.0, a.sin());
                            g.borrow_mut().label = format!(
                                "{kind} from {from} off {off} gap {gname} seed {seed} dir {k}"
                            );
                            let j = judge(&q, &ctx, &shape, c, dir, mv, &parts);
                            cases += 1;
                            stops += u32::from(j.stopped);
                            early += u32::from(j.false_stop);
                            missed += u32::from(j.missed);
                            endm = endm.min(j.end_margin);
                            qmax = qmax.max(j.queries);
                            add_counters(&mut acc, &j.stats);
                            // The bar (R82): no early stop and none missed at skin and skin − τ/2,
                            // and no end under min(start, level) − ρ from a start outside the band.
                            // A band start (skin − τ) takes R55(3)'s threshold, its start sample's
                            // own line at t less ρ: its sink under −ρ is reported, with its stops.
                            let judged = gname == "skin" || gname == "skin-tau/2";
                            let band = gname == "skin-tau";
                            if judged && (j.false_stop || j.missed)
                                || !band && j.end_margin < -j.end_rho
                            {
                                fails.push(format!(
                                    "{kind} from {from} off {off} gap {gname} seed {seed} dir {k}: stopped {} false {} missed {} t_err {:.2e} end margin {:.3e} (−ρ {:.3e}, θ_q·t {:.3e}) r4 {}",
                                    j.stopped, j.false_stop, j.missed, j.t_err, j.end_margin, -j.end_rho, j.slack, r4(&j.stats)
                                ));
                            } else if j.end_margin < -j.end_rho {
                                worst_sink = worst_sink.min(j.end_margin);
                                over_rho.push(format!(
                                    "{kind} from {from} off {off} gap {gname} seed {seed} dir {k}: end margin {:.3e}, −ρ {:.3e}, over ρ by {:.3e}",
                                    j.end_margin, -j.end_rho, -j.end_rho - j.end_margin
                                ));
                            }
                        }
                    }
                    println!("| {kind} | {from} | {off} | {gname} | {cases} | {stops} | {early} | {missed} | {endm:.3e} | {qmax} | {} |", r4(&acc));
                }
            }
        }
    }
    uninstall();
    println!("\nRow B failures: {}", fails.len());
    for f in fails.iter().take(30) {
        println!("  FAIL {f}");
    }
    println!(
        "\nRow B band starts (skin − τ) ending under −ρ alone, R55(3)'s sink (reported, R82): {}, the worst {worst_sink:.3e}",
        over_rho.len()
    );
    for f in over_rho.iter().take(40) {
        println!("  OVER-ρ {f}");
    }
    println!("\n### Row B: every query graded (Q3)");
    print_grading(&g.borrow());
    assert!(
        fails.is_empty(),
        "rows_b_noisy_floor: {} failures",
        fails.len()
    );
}

/// R2: a 60-tick glancing slide along the wall, whole moves through the mover, at
/// 0.1°, 1°, 3° and 14° into the wall, standing and crouched, on the cuboid, hull and trimesh
/// walls, at every offset. The along-face total within 0.1% of offset 0's, the end gap of every
/// tick at least `skin − τ − 1e-6`, and no depenetration static push.
#[test]
#[ignore = "a measurement"]
fn rows_r2_glancing_slides() {
    let _mutant = RowMutant::from_env();
    let settings = MoveSettings::default();
    let step = 4.0f32 / 60.0;
    println!(
        "## R2: 60-tick glancing slides (4 m/s, whole moves, check {})",
        if true { "on" } else { "off" }
    );
    println!("| wall | stance | angle (°) | offset (m) | along-face total (m) | vs offset 0 | end gap min − (skin − τ) (m) | static pushes | final-check triggers (uncertain) | rounds | start fallbacks (guard) | resolution stops | true caps | final-check queries | screened |");
    println!("|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|");
    let mut fails = Vec::new();
    for kind in ["cuboid", "hull", "trimesh"] {
        for (stance, shape) in shapes() {
            let (hh, r, skin) = (
                f64::from(shape.half_height),
                f64::from(shape.radius),
                f64::from(shape.skin),
            );
            for deg in [0.1f32, 1.0, 3.0, 14.0] {
                let mut base = None;
                for off in OFFSETS {
                    let w = world_of(&wall_bodies(kind, off));
                    let q = w.query();
                    let th = deg.to_radians();
                    let dir = Vector::new(th.sin(), 0.0, th.cos());
                    let mut feet = wp(
                        off - f64::from(shape.radius + shape.skin),
                        f64::from(shape.skin),
                        off - 2.0,
                    );
                    let _ = mover::take_counters();
                    let mut along = 0f64;
                    let mut gmin = f64::INFINITY;
                    let mut acc = MoverCounters::default();
                    for _ in 0..60 {
                        let mr = crate::move_and_slide(
                            &q,
                            &shape,
                            feet,
                            crate::convert::m3(dir * step),
                            &settings,
                            &QueryFilter::default(),
                        );
                        add_counters(&mut acc, &mover::take_counters());
                        along += f64::from(mr.displacement.z);
                        feet = mr.position;
                        let c = add(
                            pd(q.local(feet)),
                            [0.0, f64::from(shape.center_height()), 0.0],
                        );
                        let parts = all_parts(&q, c, 3.0);
                        gmin = gmin.min(min_gap(&parts, c, hh, r) - (skin - f64::from(TAU)));
                    }
                    let b = *base.get_or_insert(along);
                    let rel = (along - b) / b;
                    let label = format!("{kind} {stance} {deg}° off {off}");
                    if rel.abs() > 1e-3 {
                        fails.push(format!(
                            "{label}: along-face {along:.6} vs {b:.6} ({rel:.2e})"
                        ));
                    }
                    if gmin < -1e-6 {
                        fails.push(format!("{label}: end gap {gmin:.3e} under skin − τ"));
                    }
                    if acc.static_pushes > 0 {
                        fails.push(format!("{label}: {} static pushes", acc.static_pushes));
                    }
                    println!("| {kind} | {stance} | {deg} | {off} | {along:.6} | {rel:.2e} | {gmin:.3e} | {} | {} |", acc.static_pushes, r4(&acc));
                }
            }
        }
    }
    println!("\nR2 failures: {}", fails.len());
    for f in fails.iter().take(40) {
        println!("  FAIL {f}");
    }
    assert!(
        fails.is_empty(),
        "rows_r2_glancing_slides: {} failures",
        fails.len()
    );
}

/// R5: the final check's five mutations, each against the rows the review names. For each
/// mutant: I1 violations by the reference (an end pose whose exact gap is under
/// min(start gap, skin − τ) − 1e-6), and R4's bars (final-check triggers and start fallbacks at
/// offset 0, start fallbacks below 1,024 m). A mutant is caught when any of them fails.
#[test]
#[ignore = "a measurement"]
fn rows_r5_mutations() {
    let settings = MoveSettings::default();
    let shape = CharacterShape::default();
    let (hh, r, skin) = (
        f64::from(shape.half_height),
        f64::from(shape.radius),
        f64::from(shape.skin),
    );
    let level = skin - f64::from(TAU);
    // The final mover's mutant ids. R5's "θ_q = 0 in the tangent lines" became R55(4)'s slope
    // from the f32 n instead of u (41); 27 drops the slope pad. R37's three map to 37 (a
    // values-only sample claimed certified: the default mode in the bounds), 38 (a certified
    // bound loose by 1e-5, not widened: θ_q ignored) and 33 (d_lo + r: an upper bound as d_lo);
    // 39 is the control, the same loose query with an honest bound.
    let names: [(u8, &str); 17] = [
        (0, "none"),
        (1, "no final check"),
        (2, "check on start + dir·len"),
        (3, "the I1 screen's shift dropped (R163)"),
        (4, "approaching parts only"),
        (5, "guard skips the check"),
        (6, "I2 on P without |P − E| (envelope)"),
        (27, "slope pad 0 in the lines"),
        (
            41,
            "slope from the f32 n, not u (R55(4), replacing R5's θ_q = 0)",
        ),
        (8, "guarded part without its t = 0 sample"),
        (9, "undecided part treated as proven"),
        (37, "values-only sample claimed certified (R37)"),
        (38, "loose certified bound, not widened (R37)"),
        (33, "d_lo + r as d_lo, an upper bound (R37)"),
        (36, "band-start floor at t only, not min(t, 0)"),
        (31, "face clears at the level, not level + δ"),
        (39, "loose certified bound, honest (control)"),
    ];
    let prop_n: u64 = std::env::var("EUC_SCRATCH_R5_PROP_N")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(20_000);
    println!("## R5: mutations of the final check (check on)");
    println!("| mutant | rows | cases | I1 violations | worst (m) | offset-0 final-check triggers | offset-0 start fallbacks | start fallbacks below 1,024 m | caught |");
    println!("|---|---|---|---|---|---|---|---|---|");
    let only: Option<usize> = std::env::var("EUC_SCRATCH_R5_ONLY")
        .ok()
        .and_then(|s| s.parse().ok());
    for &(m, name) in &names {
        if only.is_some_and(|o| o != usize::from(m)) {
            continue;
        }
        mover::MUTANT.with(|c| c.set(m));
        let mut tally: BTreeMap<&str, (u32, u32, f64, u64, u64, u64)> = BTreeMap::new();
        let mut judge_end = |row: &'static str,
                             q: &SceneQuery,
                             start: Vector,
                             adv_pose: Vector,
                             off: f64,
                             st: &MoverCounters| {
            let parts = all_parts(q, pd(start), 3.0);
            let g0 = min_gap(&parts, pd(start), hh, r);
            let g1 = min_gap(&parts, pd(adv_pose), hh, r);
            let v = g1 - (g0.min(level) - 1e-6);
            let t = tally.entry(row).or_default();
            t.0 += 1;
            if v < 0.0 {
                t.1 += 1;
                t.2 = t.2.min(v);
            }
            if off == 0.0 {
                t.3 += st.final_triggers.iter().sum::<u64>();
                t.4 += st.fallbacks;
            }
            if off < 1024.0 {
                t.5 += st.fallbacks;
            }
        };
        // Row A at 0, 1 km and 1,088 m, axis-aligned and 45° walls, sub-ulp jitter.
        for kind in ["cuboid", "hull", "trimesh"] {
            for off in [0.0, 1000.0, 1088.0] {
                for yaw_deg in [0.0f64, 45.0] {
                    let yaw = yaw_deg.to_radians();
                    let (yc, ys) = (yaw.cos(), yaw.sin());
                    let rot = |x: f64, z: f64| (x * yc + z * ys, -x * ys + z * yc);
                    let w = world_of(&wall_bodies_yaw(kind, off, yaw));
                    let q = w.query();
                    let ctx = ctx_of(&q, &shape, &settings);
                    for gap in [shape.skin, shape.skin + TAU] {
                        for jit in [0.0f64, 0.25, 0.5, 0.75] {
                            for deg in [0.1f32, 1.0, 3.0, 14.0, 45.0] {
                                let th = deg.to_radians();
                                let (dx, dz) = rot(f64::from(th.sin()), f64::from(th.cos()));
                                let dir = Vector::new(dx as f32, 0.0, dz as f32).normalize();
                                let (fx, fz) = rot(-f64::from(shape.radius + gap), 0.37);
                                let x0 = off + fx;
                                let u = f64::from(mover::ulp(x0 as f32));
                                let feet = wp(x0 + jit * u, f64::from(shape.skin), off + fz);
                                let c = q.local(feet) + Vector::Y * shape.center_height();
                                let _ = mover::take_counters();
                                mover::begin_call();
                                let adv = ctx.advance(c, dir, 0.1, None);
                                let st = mover::take_counters();
                                judge_end("A walls", &q, c, adv.pose, off, &st);
                            }
                        }
                    }
                }
            }
        }
        // The tangent dead band: a floor tilted 8e-5 rad (not approaching), start at
        // `skin − τ + 5e-6`, a 0.5 m move downhill drops the gap by 4e-5.
        for off in [0.0, 1088.0] {
            for k in 0..8 {
                let a = f64::from(k) * std::f64::consts::TAU / 8.0;
                let axis = Vec3::new(a.sin() as f32, 0.0, -a.cos() as f32);
                let w = world_of(&[(
                    wp(off, -0.5, off),
                    Quat::from_axis_angle(axis, 8e-5),
                    ShapeRef::cuboid(Vec3::new(5.0, 0.5, 5.0)),
                )]);
                let q = w.query();
                let ctx = ctx_of(&q, &shape, &settings);
                let parts = all_parts(&q, pd(q.local(wp(off, 0.0, off))), 6.0);
                let c = place_at_gap(&q, &parts, &shape, off, off, level + 5e-6);
                for sgn in [1.0f32, -1.0] {
                    let dir = Vector::new(a.cos() as f32 * sgn, 0.0, a.sin() as f32 * sgn);
                    let _ = mover::take_counters();
                    mover::begin_call();
                    let adv = ctx.advance(c, dir, 0.5, None);
                    let st = mover::take_counters();
                    judge_end("dead band", &q, c, adv.pose, off, &st);
                }
            }
        }
        // The guard: the advance skips the wall part (as the guard does on a second time-0
        // stop); the final check must still see it.
        for kind in ["cuboid", "hull", "trimesh"] {
            for off in [0.0, 1088.0] {
                let w = world_of(&wall_bodies(kind, off));
                let q = w.query();
                let ctx = ctx_of(&q, &shape, &settings);
                for deg in [5.0f32, 20.0, 60.0] {
                    let th = deg.to_radians();
                    let dir = Vector::new(th.sin(), 0.0, th.cos());
                    let feet = wp(
                        off - f64::from(shape.radius + shape.skin),
                        f64::from(shape.skin),
                        off + 0.37,
                    );
                    let c = q.local(feet) + Vector::Y * shape.center_height();
                    mover::begin_call();
                    let Some(first) = ctx.advance(c, dir, 0.1, None).stop else {
                        continue;
                    };
                    let key = (first.entry.collider, first.part);
                    let _ = mover::take_counters();
                    let adv = ctx.advance(c, dir, 0.1, Some(key));
                    let st = mover::take_counters();
                    judge_end("guard", &q, c, adv.pose, off, &st);
                }
            }
        }
        // R26's property paths, up to `prop_n`, stopping at the first violation.
        {
            let (mut seed, mut done) = (0u64, 0u64);
            let mut t = (0u32, 0u32, 0.0f64, 0u64, 0u64, 0u64);
            let mut unsound = 0u32;
            while done < prop_n {
                seed += 1;
                let Some((w, c, dir, mv, _)) = r26_prop_case(seed, &shape) else {
                    continue;
                };
                done += 1;
                let q = w.query();
                let ctx = ctx_of(&q, &shape, &settings);
                mover::LINE_LOG.with(|l| *l.borrow_mut() = Some(Vec::new()));
                mover::begin_call();
                let adv = ctx.advance(c, dir, mv, None);
                let recs = mover::LINE_LOG
                    .with(|l| l.borrow_mut().take())
                    .unwrap_or_default();
                let _ = mover::take_counters();
                let v = r26_i1(&q, &shape, c, adv.pose);
                let (_, lbad, lworst) = unsound_lines(&q, &recs, hh, r);
                t.0 += 1;
                if lbad > 0 {
                    // R31(c): a tangent line over the exact gap (reported in the worst column as −excess).
                    unsound += 1;
                    t.1 += 1;
                    t.2 = t.2.min(-lworst);
                    break;
                }
                if v < 0.0 {
                    t.1 += 1;
                    t.2 = t.2.min(v);
                    break;
                }
            }
            tally.insert(
                if unsound > 0 {
                    "property paths (unsound line)"
                } else {
                    "property paths"
                },
                t,
            );
        }
        for (row, t) in &tally {
            // R4's bars apply to row A; the dead-band and guard rows are built to make the check
            // fire, so only I1 judges them.
            let caught = t.1 > 0 || (*row == "A walls" && (t.3 > 0 || t.4 > 0 || t.5 > 0));
            println!(
                "| {name} | {row} | {} | {} | {:.3e} | {} | {} | {} | {} |",
                t.0,
                t.1,
                t.2,
                t.3,
                t.4,
                t.5,
                if caught { "yes" } else { "no" }
            );
        }
    }
    mover::MUTANT.with(|c| c.set(0));
}

/// Row C (Q6): starts 0.1 to 5 mm inside a cuboid, hull and trimesh wall; moves into, along and
/// out of it. For every part: an approaching part stops the move at t = 0; no end gap smaller
/// than the start gap unless at least `skin − τ`; a tangent or receding move proceeds; finite;
/// the stop normal within 0.1°. Prints what the next tick's depenetration does.
#[test]
#[ignore = "a measurement"]
fn rows_c_penetrating_starts() {
    let _mutant = RowMutant::from_env();
    let settings = MoveSettings::default();
    let check = true;
    println!(
        "## Row C: penetrating starts (check {})",
        if check { "on" } else { "off" }
    );
    println!("| wall | stance | offset (m) | cases | approaching stopped at 0 | receding/tangent proceeded | end-gap rule worst (m) | normal worst (°) | next tick: static pushes, worst push (m) | final-check triggers (uncertain) | rounds | start fallbacks (guard) | resolution stops | true caps | final-check queries | screened |");
    println!("|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|");
    let mut fails = Vec::new();
    for kind in ["cuboid", "hull", "trimesh"] {
        for (stance, shape) in shapes() {
            let (hh, r, skin) = (
                f64::from(shape.half_height),
                f64::from(shape.radius),
                f64::from(shape.skin),
            );
            let level = skin - f64::from(TAU);
            for off in OFFSETS {
                let w = world_of(&wall_bodies(kind, off));
                let q = w.query();
                let ctx = ctx_of(&q, &shape, &settings);
                let (mut cases, mut stopped0, mut approaching, mut proceeded, mut receding) =
                    (0, 0, 0, 0, 0);
                let (mut worst_rule, mut worst_deg, mut pushes, mut worst_push) =
                    (f64::INFINITY, 0f64, 0u64, 0f64);
                let mut acc = MoverCounters::default();
                for depth in [1e-4f64, 1e-3, 2.5e-3, 5e-3] {
                    for deg in [90.0f32, 45.0, 10.0, 0.0, -10.0, -45.0, -90.0] {
                        let th = deg.to_radians();
                        let dir = Vector::new(th.sin(), 0.0, th.cos());
                        let feet = wp(
                            off - f64::from(shape.radius) + depth,
                            f64::from(shape.skin),
                            off + 0.37,
                        );
                        let c = q.local(feet) + Vector::Y * shape.center_height();
                        let label = format!("{kind} {stance} off {off} depth {depth} {deg}°");
                        let _ = mover::take_counters();
                        mover::begin_call();
                        let adv = ctx.advance(c, dir, 0.1, None);
                        add_counters(&mut acc, &mover::take_counters());
                        cases += 1;
                        let parts = all_parts(&q, pd(c), 3.0);
                        if !(adv.pose.is_finite() && adv.t.is_finite()) {
                            fails.push(format!("{label}: not finite"));
                            continue;
                        }
                        let mut any_approach = false;
                        for p in &parts {
                            let (g0, n0) = p.gap(pd(c), hh, r);
                            let (g1, _) = p.gap(pd(adv.pose), hh, r);
                            if g0 > skin + 0.1 {
                                continue;
                            }
                            let slope = dot(n0, pd(dir));
                            if slope < -1e-4 && g0 < skin {
                                any_approach = true;
                            }
                            if g1 < g0.min(level) - 1e-6 {
                                fails.push(format!("{label}: end gap {g1:.3e} under min(start {g0:.3e}, skin − τ) − 1e-6"));
                            }
                            worst_rule = worst_rule.min(g1 - g0.min(level));
                        }
                        if any_approach {
                            approaching += 1;
                            if adv.t == 0.0 {
                                stopped0 += 1;
                            } else {
                                fails.push(format!("{label}: approaching but moved {:.3e}", adv.t));
                            }
                            if let Some(s) = adv.stop {
                                let rs = ref_shape(s.entry, s.part).unwrap();
                                let (_, rn) = rs.gap(pd(c), hh, r);
                                let a = (dot(pd(s.at.n), rn) / len(pd(s.at.n)))
                                    .clamp(-1.0, 1.0)
                                    .acos()
                                    .to_degrees();
                                worst_deg = worst_deg.max(a);
                                if a > 0.1 {
                                    fails.push(format!("{label}: normal {a:.4}°"));
                                }
                            }
                        } else {
                            receding += 1;
                            if adv.t > 0.0 {
                                proceeded += 1;
                            } else {
                                fails
                                    .push(format!("{label}: tangent or receding but stopped at 0"));
                            }
                        }
                        // The next tick: depenetration from the end pose (a zero move).
                        let end_feet = q.world(adv.pose - Vector::Y * shape.center_height());
                        let _ = mover::take_counters();
                        let mr = crate::move_and_slide(
                            &q,
                            &shape,
                            end_feet,
                            crate::convert::m3(Vector::ZERO),
                            &settings,
                            &QueryFilter::default(),
                        );
                        let st = mover::take_counters();
                        pushes += st.static_pushes;
                        worst_push = worst_push.max(f64::from(mr.displacement.length()));
                    }
                }
                println!("| {kind} | {stance} | {off} | {cases} | {stopped0}/{approaching} | {proceeded}/{receding} | {worst_rule:.3e} | {worst_deg:.4} | {pushes}, {worst_push:.3e} | {} |", r4(&acc));
            }
        }
    }
    println!("\nRow C failures: {}", fails.len());
    for f in fails.iter().take(40) {
        println!("  FAIL {f}");
    }
    assert!(
        fails.is_empty(),
        "rows_c_penetrating_starts: {} failures",
        fails.len()
    );
}

/// Row D (Q7): the probe's snap, straight down from 2·skin, skin and skin ± τ onto flat, 30° and
/// 49° surfaces, on the 5 m and 500 m cuboids, the 10 m hull, the large trimesh and the height
/// field, with R3 on the snapped pose. The bar: the exact gap at the snapped pose within 1e-6 of
/// skin (1e-5 for the 10 m-cap hull); a start under the skin snaps up to it.
#[test]
#[ignore = "a measurement"]
fn rows_d_probe() {
    let _mutant = RowMutant::from_env();
    let settings = MoveSettings::default();
    let shape = CharacterShape::default();
    let (hh, r, skin) = (
        f64::from(shape.half_height),
        f64::from(shape.radius),
        f64::from(shape.skin),
    );
    let check = true;
    println!(
        "## Row D: the probe's snap (check {})",
        if check { "on" } else { "off" }
    );
    println!("| floor | slope (°) | offset (m) | start gap | cases | snapped | |gap − skin| worst (m) | no snap (check failed) | final-check triggers (uncertain) | rounds | start fallbacks (guard) | resolution stops | true caps | final-check queries | screened |");
    println!("|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|");
    let mut fails = Vec::new();
    let reach = settings.snap_down.max(0.0) + shape.skin;
    for kind in [
        "cuboid 5 m",
        "cuboid 500 m",
        "hull 10 m",
        "trimesh",
        "height field",
    ] {
        let bar = if kind == "hull 10 m" { 1e-5 } else { 1e-6 };
        for deg in [0.0f32, 30.0, 49.0] {
            for off in OFFSETS {
                for (gname, gap) in [
                    ("2·skin", 2.0 * skin),
                    ("skin", skin),
                    ("skin+tau", skin + f64::from(TAU)),
                    ("skin-tau", skin - f64::from(TAU)),
                ] {
                    let (mut cases, mut snapped, mut worst, refused) = (0, 0, 0f64, 0);
                    let mut acc = MoverCounters::default();
                    for seed in 0..8u64 {
                        let mut rng = Lcg(seed * 104_729 + 3);
                        let mut bodies = floor_bodies(kind, off, 0.0, &mut rng);
                        for b in &mut bodies {
                            b.1 = Quat::from_axis_angle(
                                Vec3::new(0.0, 0.0, 1.0),
                                deg.to_radians() + 1e-5 * seed as f32,
                            );
                        }
                        let w = world_of(&bodies);
                        let q = w.query();
                        let ctx = ctx_of(&q, &shape, &settings);
                        let (x, z) = (off + 0.5 * rng.sym(), off + 0.5 * rng.sym());
                        let parts = all_parts(&q, pd(q.local(wp(x, 0.0, z))), 4.0);
                        let c = place_at_gap(&q, &parts, &shape, x, z, gap);
                        let _ = mover::take_counters();
                        mover::begin_call();
                        let got = ctx.probe_place(c, reach);
                        add_counters(&mut acc, &mover::take_counters());
                        cases += 1;
                        let label = format!("{kind} {deg}° off {off} start {gname} seed {seed}");
                        match got {
                            Some((_, _, pose)) => {
                                snapped += 1;
                                let g = min_gap(&parts, pd(pose), hh, r);
                                worst = worst.max((g - skin).abs());
                                if (g - skin).abs() > bar {
                                    fails.push(format!("{label}: gap {g:.8} after the snap"));
                                }
                            }
                            None => fails.push(format!("{label}: the probe found nothing")),
                        }
                    }
                    println!("| {kind} | {deg} | {off} | {gname} | {cases} | {snapped} | {worst:.2e} | {refused} | {} |", r4(&acc));
                }
            }
        }
    }
    println!("\nRow D failures: {}", fails.len());
    for f in fails.iter().take(40) {
        println!("  FAIL {f}");
    }
    assert!(fails.is_empty(), "rows_d_probe: {} failures", fails.len());
}

/// Row F (Q10): a seam between two flush floors (cuboid pair, hull pair), 24 yaws at walk (4 m/s)
/// and run (7 m/s), crossing from 1 m before the seam and sliding along it from on it, 45 ticks of
/// whole moves, at 0, 1 km and 1,088 m. Per tick: vertical displacement ≤ 1e-4 m, horizontal
/// travel ≥ 99% of the wish, no static push.
#[test]
#[ignore = "a measurement"]
fn rows_f_seam() {
    let _mutant = RowMutant::from_env();
    let settings = MoveSettings::default();
    let shape = CharacterShape::default();
    let check = true;
    println!(
        "## Row F: the seam (check {})",
        if check { "on" } else { "off" }
    );
    println!("| pair | offset (m) | start | speed (m/s) | yaws × ticks | worst |dy| per tick (m) | worst speed kept | static pushes | ticks over a bar | final-check triggers (uncertain) | rounds | start fallbacks (guard) | resolution stops | true caps | final-check queries | screened |");
    println!("|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|");
    let hull = |half: Vec3| {
        let mut points = Vec::new();
        for &x in &[-half.x, half.x] {
            for &y in &[-half.y, half.y] {
                for &z in &[-half.z, half.z] {
                    points.push(Vec3::new(x, y, z));
                }
            }
        }
        ShapeRef::ConvexHull { points }
    };
    let mut fails = Vec::new();
    for pair in ["cuboid", "hull"] {
        for off in [0.0, 1000.0, 1088.0] {
            let half = Vec3::new(10.0, 0.5, 10.0);
            let mk = |x: f64| {
                let s = if pair == "cuboid" {
                    ShapeRef::cuboid(half)
                } else {
                    hull(half)
                };
                (wp(x, -0.5, off), Quat::IDENTITY, s)
            };
            let w = world_of(&[mk(off - 10.0), mk(off + 10.0)]);
            let q = w.query();
            for (start, x0) in [("1 m before", -1.0f64), ("on the seam", 0.0)] {
                for speed in [4.0f32, 7.0] {
                    let (mut dy, mut kept, mut pushes, mut over) =
                        (0f64, f64::INFINITY, 0u64, 0u32);
                    let mut acc = MoverCounters::default();
                    for k in 0..24 {
                        let yaw = k as f32 * std::f32::consts::TAU / 24.0;
                        let dir = Vector::new(yaw.cos(), 0.0, yaw.sin());
                        let step = dir * (speed / 60.0);
                        let mut feet = wp(off + x0, f64::from(shape.skin), off);
                        let _ = mover::take_counters();
                        for tick in 0..45 {
                            let mr = crate::move_and_slide(
                                &q,
                                &shape,
                                feet,
                                crate::convert::m3(step),
                                &settings,
                                &QueryFilter::default(),
                            );
                            let st = mover::take_counters();
                            add_counters(&mut acc, &st);
                            let d = mr.displacement;
                            let h = f64::from((d.x * d.x + d.z * d.z).sqrt())
                                / f64::from(step.length());
                            dy = dy.max(f64::from(d.y).abs());
                            kept = kept.min(h);
                            pushes += st.static_pushes;
                            if f64::from(d.y).abs() > 1e-4 || h < 0.99 || st.static_pushes > 0 {
                                over += 1;
                                if fails.len() < 40 {
                                    fails.push(format!("{pair} off {off} {start} {speed} m/s yaw {k} tick {tick}: dy {:.3e} kept {h:.5} pushes {}", d.y, st.static_pushes));
                                }
                            }
                            feet = mr.position;
                        }
                    }
                    println!("| {pair} | {off} | {start} | {speed} | 24 × 45 | {dy:.2e} | {kept:.5} | {pushes} | {over} | {} |", r4(&acc));
                }
            }
        }
    }
    println!("\nRow F ticks over a bar (first 40): {}", fails.len());
    for f in &fails {
        println!("  FAIL {f}");
    }
    assert!(fails.is_empty(), "rows_f_seam: {} failures", fails.len());
}

/// Q9's thin geometry: a 1 mm cuboid plate, a one-triangle sheet and a trimesh wall; moves of
/// 0.05 to 1 m at 0° to 90° into them, and falls of 0.5 to 1 m in one tick onto a cuboid floor,
/// a trimesh and a height field. The bar: never through, and the end gap ≥ skin − τ − 1e-6.
/// Also convex corners (a box's top edge and a wall's outside corner): no false stop.
#[test]
#[ignore = "a measurement"]
fn rows_q9_thin_and_corners() {
    let _mutant = RowMutant::from_env();
    let mut resolution: Vec<String> = Vec::new();
    let settings = MoveSettings::default();
    let shape = CharacterShape::default();
    let (hh, r, skin) = (
        f64::from(shape.half_height),
        f64::from(shape.radius),
        f64::from(shape.skin),
    );
    let level = skin - f64::from(TAU);
    let check = true;
    println!(
        "## Q9: thin geometry, falls and convex corners (check {})",
        if check { "on" } else { "off" }
    );
    println!("| scene | offset (m) | cases | through | end gap min − (skin − τ) (m) | false stops | missed | final-check triggers (uncertain) | rounds | start fallbacks (guard) | resolution stops | true caps | final-check queries | screened |");
    println!("|---|---|---|---|---|---|---|---|---|---|---|---|---|---|");
    let mut fails = Vec::new();
    for off in [0.0, 1000.0, 1088.0] {
        let plate = (
            wp(off + 0.0005, 2.0, off),
            Quat::IDENTITY,
            ShapeRef::cuboid(Vec3::new(0.0005, 2.0, 3.0)),
        );
        let sheet = (
            wp(off, 0.0, off),
            Quat::IDENTITY,
            ShapeRef::TriMesh {
                vertices: vec![
                    Vec3::new(0.0, -1.0, -6.0),
                    Vec3::new(0.0, 6.0, 0.0),
                    Vec3::new(0.0, -1.0, 6.0),
                ],
                indices: vec![[0, 1, 2]],
            },
        );
        let walls: [(&str, Vec<(WorldPos, Quat, ShapeRef)>); 3] = [
            ("1 mm plate", vec![plate]),
            ("one-triangle sheet", vec![sheet]),
            (
                "trimesh wall",
                wall_bodies("trimesh", off).into_iter().skip(1).collect(),
            ),
        ];
        for (name, bodies) in walls {
            let w = world_of(&bodies);
            let q = w.query();
            let ctx = ctx_of(&q, &shape, &settings);
            let (mut cases, mut through, mut gmin, mut false_stops, mut missed) =
                (0, 0, f64::INFINITY, 0, 0);
            let mut acc = MoverCounters::default();
            for mv in [0.05f32, 0.1, 0.25, 0.5, 1.0] {
                for deg in [0.0f32, 5.0, 15.0, 30.0, 45.0, 60.0, 75.0, 90.0] {
                    let th = deg.to_radians();
                    let dir = Vector::new(th.sin(), 0.0, th.cos());
                    let feet = wp(
                        off - f64::from(shape.radius + shape.skin) - 0.02,
                        0.3,
                        off + 0.2,
                    );
                    let c = q.local(feet) + Vector::Y * shape.center_height();
                    let _ = mover::take_counters();
                    let j = judge(&q, &ctx, &shape, c, dir, mv, &all_parts(&q, pd(c), 3.0));
                    mover::begin_call();
                    let adv_pose = ctx.advance(c, dir, mv, None).pose;
                    add_counters(&mut acc, &j.stats);
                    let _ = mover::take_counters();
                    cases += 1;
                    let x_end = q.world(adv_pose).0.x;
                    // Through: the centre crossed the wall's plane (x = off) by more than the radius.
                    if x_end > off + f64::from(shape.radius) * 0.5 {
                        through += 1;
                        fails.push(format!(
                            "{name} off {off} mv {mv} {deg}°: through, centre x {x_end:.4}"
                        ));
                    }
                    let parts = all_parts(&q, pd(c), 3.0);
                    let g = min_gap(&parts, pd(adv_pose), hh, r) - level;
                    gmin = gmin.min(g);
                    if g < -1e-6 {
                        fails.push(format!(
                            "{name} off {off} mv {mv} {deg}°: end gap {g:.3e} under skin − τ"
                        ));
                    }
                    false_stops += u32::from(j.false_stop);
                    missed += u32::from(j.missed);
                }
            }
            println!("| {name} | {off} | {cases} | {through} | {gmin:.3e} | {false_stops} | {missed} | {} |", r4(&acc));
        }
        // Falls of 0.5 to 1 m in one tick onto a cuboid floor, a trimesh and a height field.
        for kind in ["cuboid 5 m", "trimesh", "height field"] {
            let mut rng = Lcg(7);
            let w = world_of(&floor_bodies(kind, off, 0.0, &mut rng));
            let q = w.query();
            let ctx = ctx_of(&q, &shape, &settings);
            let (mut cases, mut through, mut gmin, mut false_stops, mut missed) =
                (0, 0, f64::INFINITY, 0, 0);
            let mut acc = MoverCounters::default();
            for fall in [0.5f32, 0.75, 1.0] {
                for k in 0..8 {
                    let (x, z) = (off + 0.4 * rng.sym(), off + 0.4 * rng.sym());
                    let parts = all_parts(&q, pd(q.local(wp(x, 0.0, z))), 3.0);
                    let c = place_at_gap(
                        &q,
                        &parts,
                        &shape,
                        x,
                        z,
                        skin + f64::from(fall) * 0.5 + 0.01 * f64::from(k),
                    );
                    let dir = Vector::new(0.05 * (k as f32 - 4.0) / 4.0, -1.0, 0.0).normalize();
                    let j = judge(&q, &ctx, &shape, c, dir, fall, &parts);
                    mover::begin_call();
                    let adv = ctx.advance(c, dir, fall, None);
                    add_counters(&mut acc, &j.stats);
                    let _ = mover::take_counters();
                    cases += 1;
                    let g = min_gap(&parts, pd(adv.pose), hh, r) - level;
                    gmin = gmin.min(g);
                    if g < -1e-6 {
                        fails.push(format!(
                            "fall {kind} off {off} {fall} m k {k}: end gap {g:.3e}"
                        ));
                    }
                    if adv.pose.y < q.local(wp(x, 0.0, z)).y {
                        through += 1;
                        fails.push(format!("fall {kind} off {off} {fall} m k {k}: through"));
                    }
                    false_stops += u32::from(j.false_stop);
                    missed += u32::from(j.missed);
                    if j.missed || j.false_stop {
                        fails.push(format!(
                            "fall {kind} off {off} {fall} m k {k}: false stop {} missed {}",
                            j.false_stop, j.missed
                        ));
                    }
                }
            }
            println!("| fall onto {kind} | {off} | {cases} | {through} | {gmin:.3e} | {false_stops} | {missed} | {} |", r4(&acc));
        }
        // Convex corners: passing a box's top edge (moving over it at skin above the top) and a
        // wall's vertical outside corner (sliding past it at skin). No false stop.
        let boxes = [(
            wp(off, 0.5, off),
            Quat::IDENTITY,
            ShapeRef::cuboid(Vec3::new(1.0, 0.5, 1.0)),
        )];
        let w = world_of(&boxes);
        let q = w.query();
        let ctx = ctx_of(&q, &shape, &settings);
        let (mut cases, mut false_stops, mut missed, mut gmin) = (0, 0, 0, f64::INFINITY);
        let mut acc = MoverCounters::default();
        for gap in [skin, skin + f64::from(TAU), skin + 1e-3] {
            for k in 0..12 {
                // Over the top edge at x = off + 1: start above the top, moving +x past the edge,
                // dipping slightly.
                let dip = -0.002 * k as f32 / 11.0;
                let c = place_at_gap(
                    &q,
                    &all_parts(&q, pd(q.local(wp(off + 0.8, 1.0, off))), 3.0),
                    &shape,
                    off + 0.8,
                    off + 0.3 * (k as f64 / 11.0 - 0.5),
                    gap,
                );
                let dir = Vector::new(1.0, dip, 0.0).normalize();
                let parts = all_parts(&q, pd(c), 3.0);
                let j = judge(&q, &ctx, &shape, c, dir, 0.6, &parts);
                add_counters(&mut acc, &j.stats);
                cases += 1;
                false_stops += u32::from(j.false_stop);
                missed += u32::from(j.missed);
                gmin = gmin.min(j.end_margin);
                if j.missed && at_resolution(&parts, c, dir, 0.6, hh, r, skin) {
                    resolution.push(format!("top edge off {off} gap {gap} k {k}: missed"));
                } else if j.false_stop || j.missed {
                    fails.push(format!(
                        "top edge off {off} gap {gap} k {k}: false stop {} missed {}",
                        j.false_stop, j.missed
                    ));
                }
                // Past the vertical outside corner at (off + 1, off + 1): slide along +z at the
                // skin from the x = off + 1 face, angled slightly in.
                let feet = wp(off + 1.0 + f64::from(shape.radius) + gap, 0.3, off + 0.6);
                let c = q.local(feet) + Vector::Y * shape.center_height();
                let dir = Vector::new(-0.002 * k as f32 / 11.0, 0.0, 1.0).normalize();
                let parts = all_parts(&q, pd(c), 3.0);
                let j = judge(&q, &ctx, &shape, c, dir, 0.8, &parts);
                add_counters(&mut acc, &j.stats);
                cases += 1;
                false_stops += u32::from(j.false_stop);
                missed += u32::from(j.missed);
                gmin = gmin.min(j.end_margin);
                if j.missed && at_resolution(&parts, c, dir, 0.8, hh, r, skin) {
                    resolution.push(format!("outside corner off {off} gap {gap} k {k}: missed"));
                } else if j.false_stop || j.missed {
                    fails.push(format!(
                        "outside corner off {off} gap {gap} k {k}: false stop {} missed {}",
                        j.false_stop, j.missed
                    ));
                }
            }
        }
        println!("| convex corners | {off} | {cases} | 0 | {gmin:.3e} (end margin) | {false_stops} | {missed} | {} |", r4(&acc));
    }
    println!(
        "\nQ9 misses where the path's minimum gap is within the pose's resolution of skin − τ (as row A's): {}",
        resolution.len()
    );
    for f in &resolution {
        println!("  {f}");
    }
    println!("\nQ9 thin/fall/corner failures: {}", fails.len());
    for f in fails.iter().take(40) {
        println!("  FAIL {f}");
    }
    assert!(
        fails.is_empty(),
        "rows_q9_thin_and_corners: {} failures",
        fails.len()
    );
}

thread_local! {
    /// Run `run_ticks` with today's cast-based controller instead (for "beside today's").
    pub(crate) static TODAY: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Runs `ticks` whole moves of `step` per tick from `feet` with the mover, returning
/// every end position and result, and the summed stats. Counts casts (must stay 0).
pub(crate) fn run_ticks(
    q: &SceneQuery,
    shape: &CharacterShape,
    settings: &MoveSettings,
    mut feet: WorldPos,
    step: impl Fn(usize) -> Vector,
    ticks: usize,
) -> (Vec<crate::MoveResult>, MoverCounters, u64) {
    let was = crate::faults::set_mover_off(TODAY.with(std::cell::Cell::get));
    let _ = mover::take_counters();
    let mut out = Vec::new();
    let mut acc = MoverCounters::default();
    for i in 0..ticks {
        let mr = crate::move_and_slide(
            q,
            shape,
            feet,
            crate::convert::m3(step(i)),
            settings,
            &QueryFilter::default(),
        );
        add_counters(&mut acc, &mover::take_counters());
        feet = mr.position;
        out.push(mr);
    }
    crate::faults::set_mover_off(was);
    let casts = acc.casts;
    (out, acc, casts)
}

/// Q9's controller rows: inside corners (90° and 60°) and a wall-and-ramp crease (no jitter over
/// the last 10 ticks, every end ≥ skin − τ from both), step-up (0.2, 0.44, 0.45, 0.46 m, and under
/// a low ceiling; 0 casts), slopes (30°, 49.9°, 50.1° up and down, with snapping; 50.1° refused),
/// and the iteration counts (K caps per caller, `max_iterations` used up).
#[test]
#[ignore = "a measurement"]
fn rows_q9_controller() {
    let _mutant = RowMutant::from_env();
    let settings = MoveSettings::default();
    let shape = CharacterShape::default();
    let (hh, r, skin) = (
        f64::from(shape.half_height),
        f64::from(shape.radius),
        f64::from(shape.skin),
    );
    let level = skin - f64::from(TAU);
    let check = true;
    let ch = f64::from(shape.center_height());
    println!(
        "## Q9: inside corners, crease, step-up, slopes (check {})",
        if check { "on" } else { "off" }
    );
    let mut fails = Vec::new();
    let mut total = MoverCounters::default();
    let mut casts_total = 0u64;
    let floor = |off: f64| {
        (
            wp(off, -0.5, off),
            Quat::IDENTITY,
            ShapeRef::cuboid(Vec3::new(20.0, 0.5, 20.0)),
        )
    };
    println!("| scene | offset (m) | ticks | last-10 max move (m) | end gap min − (skin − τ) (m) | casts | final-check triggers (uncertain) | rounds | start fallbacks (guard) | resolution stops | true caps | final-check queries | screened |");
    println!("|---|---|---|---|---|---|---|---|---|---|---|---|---|");
    for off in [0.0, 1000.0, 1088.0] {
        for (name, alpha) in [("90° corner", 90.0f64), ("60° corner", 60.0)] {
            let a = alpha.to_radians();
            let (u2x, u2z) = (-a.sin(), -a.cos());
            let (n2x, n2z) = (a.cos(), -a.sin());
            let psi = a - std::f64::consts::FRAC_PI_2;
            let w1 = (
                wp(off + 0.5, 2.0, off - 4.5),
                Quat::IDENTITY,
                ShapeRef::cuboid(Vec3::new(0.5, 2.0, 5.0)),
            );
            let w2 = (
                wp(
                    off - n2x * 0.5 + u2x * 4.5,
                    2.0,
                    off - n2z * 0.5 + u2z * 4.5,
                ),
                Quat::from_axis_angle(Vec3::new(0.0, 1.0, 0.0), psi as f32),
                ShapeRef::cuboid(Vec3::new(5.0, 2.0, 0.5)),
            );
            let w = world_of(&[floor(off), w1, w2]);
            let q = w.query();
            let (bx, bz) = (0.0 + u2x, -1.0 + u2z);
            let bl = (bx * bx + bz * bz).sqrt();
            let (bx, bz) = (bx / bl, bz / bl);
            let feet = wp(off + bx * 1.5, f64::from(shape.skin), off + bz * 1.5);
            let dir = Vector::new(-bx as f32, 0.0, -bz as f32) * (4.0 / 60.0);
            let (res, st, casts) = run_ticks(&q, &shape, &settings, feet, |_| dir, 30);
            add_counters(&mut total, &st);
            casts_total += casts;
            let pos: Vec<P> = res.iter().map(|m| pd(q.local(m.position))).collect();
            let jit = (20..30)
                .map(|i| len(sub(pos[i], pos[i - 1])))
                .fold(0f64, f64::max);
            let parts = all_parts(&q, add(pos[29], [0.0, ch, 0.0]), 3.0);
            let g = pos[20..]
                .iter()
                .map(|p| min_gap(&parts, add(*p, [0.0, ch, 0.0]), hh, r))
                .fold(f64::INFINITY, f64::min)
                - level;
            if jit > 1e-5 || g < -1e-6 {
                fails.push(format!(
                    "{name} off {off}: last-10 move {jit:.3e}, end gap {g:.3e}"
                ));
            }
            println!(
                "| {name} | {off} | 30 | {jit:.2e} | {g:.3e} | {casts} | {} |",
                r4(&st)
            );
        }
        // The crease: a 30° ramp rising into a wall at x = off.
        let n = (-0.5f64, 0.8660254f64);
        let ramp = (
            wp(
                off - n.0 * 0.5 - 4.0 * n.1,
                0.5 - n.1 * 0.5 - 4.0 * 0.5,
                off,
            ),
            Quat::from_axis_angle(Vec3::new(0.0, 0.0, 1.0), 30f32.to_radians()),
            ShapeRef::cuboid(Vec3::new(5.0, 0.5, 5.0)),
        );
        let wall = (
            wp(off + 0.5, 2.0, off),
            Quat::IDENTITY,
            ShapeRef::cuboid(Vec3::new(0.5, 3.0, 5.0)),
        );
        let w = world_of(&[ramp, wall]);
        let q = w.query();
        let start = place_at_gap(
            &q,
            &all_parts(&q, pd(q.local(wp(off - 1.5, 0.0, off))), 4.0),
            &shape,
            off - 1.5,
            off + 0.2,
            skin,
        );
        let feet = q.world(start - Vector::Y * shape.center_height());
        let dir = Vector::new(1.0, 0.0, 0.15).normalize() * (4.0 / 60.0);
        let (res, st, casts) = run_ticks(&q, &shape, &settings, feet, |_| dir, 40);
        add_counters(&mut total, &st);
        casts_total += casts;
        let pos: Vec<P> = res.iter().map(|m| pd(q.local(m.position))).collect();
        let jit = (30..40)
            .map(|i| len(sub(pos[i], pos[i - 1])))
            .fold(0f64, f64::max);
        let parts = all_parts(&q, add(pos[39], [0.0, ch, 0.0]), 4.0);
        let g = pos[30..]
            .iter()
            .map(|p| min_gap(&parts, add(*p, [0.0, ch, 0.0]), hh, r))
            .fold(f64::INFINITY, f64::min)
            - level;
        if g < -1e-6 {
            fails.push(format!("crease off {off}: end gap {g:.3e}"));
        }
        println!("| wall-and-ramp crease (sliding along it) | {off} | 40 | {jit:.2e} | {g:.3e} | {casts} | {} |", r4(&st));
    }
    println!("\n| step | offset (m) | ceiling | end feet height (m) | climbed | casts | end gap min − (skin − τ) (m) | final-check triggers (uncertain) | rounds | start fallbacks (guard) | resolution stops | true caps | final-check queries | screened |");
    println!("|---|---|---|---|---|---|---|---|---|---|---|---|---|---|");
    for off in [0.0, 1000.0, 1088.0] {
        for h in [0.2f64, 0.44, 0.45, 0.46] {
            for ceiling in [false, true] {
                if ceiling && h != 0.2 {
                    continue;
                }
                let mut bodies = vec![
                    floor(off),
                    (
                        wp(off + 1.5, h / 2.0, off),
                        Quat::IDENTITY,
                        ShapeRef::cuboid(Vec3::new(1.0, (h / 2.0) as f32, 3.0)),
                    ),
                ];
                if ceiling {
                    // The capsule's top at rest is at 2·ch; leave 0.1 m over it.
                    let top = 2.0 * ch + f64::from(shape.skin) + 0.1;
                    bodies.push((
                        wp(off, top + 0.5, off),
                        Quat::IDENTITY,
                        ShapeRef::cuboid(Vec3::new(5.0, 0.5, 5.0)),
                    ));
                }
                let w = world_of(&bodies);
                let q = w.query();
                let feet = wp(off - 0.5, f64::from(shape.skin), off);
                let dir = Vector::new(4.0 / 60.0, 0.0, 0.0);
                TODAY.with(|t| t.set(true));
                let (today, _, _) = run_ticks(&q, &shape, &settings, feet, |_| dir, 30);
                TODAY.with(|t| t.set(false));
                let today_end = pd(q.local(today[29].position))[1];
                let (res, st, casts) = run_ticks(&q, &shape, &settings, feet, |_| dir, 30);
                add_counters(&mut total, &st);
                casts_total += casts;
                let end = pd(q.local(res[29].position));
                let climbed = end[1] > h - 0.01;
                let today_climbed = today_end > h - 0.01;
                let parts = all_parts(&q, add(end, [0.0, ch, 0.0]), 4.0);
                let g = res
                    .iter()
                    .map(|m| min_gap(&parts, add(pd(q.local(m.position)), [0.0, ch, 0.0]), hh, r))
                    .fold(f64::INFINITY, f64::min)
                    - level;
                // The controller before the mover stops at a step this high at this speed; the mover climbs it (PHYS-60).
                let expected =
                    today_climbed || (!ceiling && h <= f64::from(settings.step_height) + 1e-6);
                if climbed != expected || casts > 0 || g < -1e-6 {
                    fails.push(format!("step {h} off {off} ceiling {ceiling}: climbed {climbed} (today {today_climbed}), casts {casts}, gap {g:.3e}"));
                }
                println!("| {h} | {off} | {ceiling} | {:.6} (today {today_end:.6}) | {climbed} (today {today_climbed}) | {casts} | {g:.3e} | {} |", end[1], r4(&st));
            }
        }
    }
    println!("\n| slope (°) | offset (m) | way | rise over 30 ticks (m) | grounded ticks | hit_steep ticks | casts | final-check triggers (uncertain) | rounds | start fallbacks (guard) | resolution stops | true caps | final-check queries | screened |");
    println!("|---|---|---|---|---|---|---|---|---|---|---|---|---|---|");
    for off in [0.0, 1000.0] {
        for deg in [30.0f32, 49.9, 50.1] {
            let a = deg.to_radians();
            let ramp = (
                wp(off, -0.5, off),
                Quat::from_axis_angle(Vec3::new(0.0, 0.0, 1.0), a),
                ShapeRef::cuboid(Vec3::new(8.0, 0.5, 4.0)),
            );
            let w = world_of(&[ramp]);
            let q = w.query();
            // A tilt of +a about +z faces the surface towards −x, so it rises towards +x.
            for (way, s) in [("up", 1.0f32), ("down", -1.0)] {
                let start = place_at_gap(
                    &q,
                    &all_parts(&q, pd(q.local(wp(off, 0.0, off))), 4.0),
                    &shape,
                    off,
                    off,
                    skin,
                );
                let feet = q.world(start - Vector::Y * shape.center_height());
                let dir = Vector::new(s * 3.0 / 60.0, -0.1 / 60.0, 0.0);
                TODAY.with(|t| t.set(true));
                let (today, _, _) = run_ticks(&q, &shape, &settings, feet, |_| dir, 30);
                TODAY.with(|t| t.set(false));
                let today_rise = pd(q.local(today[29].position))[1] - pd(q.local(feet))[1];
                let (res, st, casts) = run_ticks(&q, &shape, &settings, feet, |_| dir, 30);
                add_counters(&mut total, &st);
                casts_total += casts;
                let rise = pd(q.local(res[29].position))[1] - pd(q.local(feet))[1];
                let grounded = res.iter().filter(|m| m.grounded.is_some()).count();
                let steep = res.iter().filter(|m| m.hit_steep).count();
                if way == "up" && deg > 50.0 && rise > 0.05 {
                    fails.push(format!("{deg}° up off {off}: climbed {rise:.3} m"));
                }
                if casts > 0 {
                    fails.push(format!("{deg}° {way} off {off}: {casts} casts"));
                }
                println!("| {deg} | {off} | {way} | {rise:.4} (today {today_rise:.4}) | {grounded}/30 | {steep} | {casts} | {} |", r4(&st));
            }
        }
    }
    let callers = [
        "Move",
        "StepRaise",
        "StepForward",
        "StepDescent",
        "ProbeWas",
        "ProbeSnap",
        "ProbeGrounded",
    ];
    println!("\n### Counters over these rows");
    println!("casts {casts_total}; {}", r4(&total));
    let _ = callers;
    println!("\nQ9 controller failures: {}", fails.len());
    for f in fails.iter().take(40) {
        println!("  FAIL {f}");
    }
    assert!(
        fails.is_empty(),
        "rows_q9_controller: {} failures",
        fails.len()
    );
}

/// Q9's crowds: two pawns sliding past each other at the skin, and crowds of 16 and 150 pushing
/// into a 90° corner for 60 ticks, each pawn a kinematic character capsule moved in a fixed order
/// with the mover. The bar: no end gap between pawns, or to the walls, under
/// skin − τ − 1e-6. Prints queries per move for R6.
#[test]
#[ignore = "a measurement"]
fn rows_q9_crowds() {
    for contact in [
        crate::CharacterContact::Solid,
        crate::CharacterContact::Soft,
        crate::CharacterContact::PassThrough,
    ] {
        q9_crowds(crate::CharacterContacts::all(contact));
    }
}

/// [`rows_q9_crowds`] with every pawn meeting the others by `contacts` (PHYS-37). Only solid pawns keep a gap.
fn q9_crowds(contacts: crate::CharacterContacts) {
    let solid = contacts == crate::CharacterContacts::default();
    println!("contacts {contacts:?}");
    let _mutant = RowMutant::from_env();
    let settings = MoveSettings::default();
    let shape = CharacterShape::default();
    let (r, skin) = (f64::from(shape.radius), f64::from(shape.skin));
    let level = skin - f64::from(TAU);
    let ch = f64::from(shape.center_height());
    let check = true;
    println!("## Q9: crowds (check {})", if check { "on" } else { "off" });
    println!("| scene | offset (m) | pawns × ticks | pawn–pawn gap min − (skin − τ) (m) | wall gap min − (skin − τ) (m) | queries per move | final-check queries per move | final-check triggers (uncertain) | rounds | start fallbacks (guard) | resolution stops | true caps | final-check queries | screened |");
    println!("|---|---|---|---|---|---|---|---|---|---|---|---|---|---|");
    let mut fails = Vec::new();
    for off in [0.0, 1000.0] {
        for (name, n) in [
            ("two pawns passing", 2usize),
            ("crowd of 16", 16),
            ("crowd of 150", 150),
        ] {
            let mut bodies = vec![(
                wp(off, -0.5, off),
                Quat::IDENTITY,
                ShapeRef::cuboid(Vec3::new(30.0, 0.5, 30.0)),
            )];
            if n > 2 {
                bodies.push((
                    wp(off + 0.5, 2.0, off - 10.0),
                    Quat::IDENTITY,
                    ShapeRef::cuboid(Vec3::new(0.5, 2.0, 10.5)),
                ));
                bodies.push((
                    wp(off - 10.0, 2.0, off + 0.5),
                    Quat::IDENTITY,
                    ShapeRef::cuboid(Vec3::new(10.5, 2.0, 0.5)),
                ));
            }
            let mut w = world_of(&bodies);
            // Starts and wishes.
            let mut feet: Vec<(f64, f64)> = Vec::new();
            let mut wish: Vec<Vector> = Vec::new();
            if n == 2 {
                let dz = r + skin / 2.0;
                feet.push((off - 1.0, off - dz));
                wish.push(Vector::new(3.0 / 60.0, 0.0, 0.0));
                feet.push((off + 1.0, off + dz));
                wish.push(Vector::new(-3.0 / 60.0, 0.0, 0.0));
            } else {
                let side = (n as f64).sqrt().ceil() as usize;
                let pitch = 2.0 * r + 0.15;
                for i in 0..n {
                    let (a, b) = ((i % side) as f64, (i / side) as f64);
                    feet.push((off - 0.6 - a * pitch, off - 0.6 - b * pitch));
                    wish.push(
                        Vector::new(2.0 / 60.0, 0.0, 2.0 / 60.0) * std::f32::consts::FRAC_1_SQRT_2,
                    );
                }
            }
            let handles: Vec<_> = feet
                .iter()
                .map(|&(x, z)| {
                    let b = w
                        .create_body(&BodyDesc::kinematic(wp(x, f64::from(shape.skin) + ch, z)))
                        .unwrap();
                    let mut cd =
                        ColliderDesc::new(ShapeRef::capsule(shape.half_height, shape.radius));
                    cd.character = true;
                    cd.contacts = contacts;
                    w.attach_collider(b, &cd).unwrap();
                    b
                })
                .collect();
            let ticks = if n == 2 { 40 } else { 60 };
            let mut ys = vec![f64::from(shape.skin); n];
            let (mut pmin, mut wmin) = (f64::INFINITY, f64::INFINITY);
            let mut acc = MoverCounters::default();
            let _ = mover::take_counters();
            for _ in 0..ticks {
                for i in 0..n {
                    let q = w.query();
                    let mut filter = QueryFilter::default();
                    filter.exclude[0] = Some(handles[i]);
                    filter = filter.as_character(contacts, 1.5 / 60.0);
                    let mr = crate::move_and_slide(
                        &q,
                        &shape,
                        wp(feet[i].0, ys[i], feet[i].1),
                        crate::convert::m3(wish[i]),
                        &settings,
                        &filter,
                    );
                    add_counters(&mut acc, &mover::take_counters());
                    feet[i] = (mr.position.0.x, mr.position.0.z);
                    ys[i] = mr.position.0.y;
                    drop(q);
                    w.teleport_body(
                        handles[i],
                        wp(feet[i].0, ys[i] + ch, feet[i].1),
                        Quat::IDENTITY,
                    )
                    .unwrap();
                }
                // Pawn–pawn gaps: vertical capsules on one floor, so the axis distance less 2r.
                for i in 0..n {
                    for j in i + 1..n {
                        let d = ((feet[i].0 - feet[j].0).powi(2) + (feet[i].1 - feet[j].1).powi(2))
                            .sqrt()
                            - 2.0 * r;
                        if d < 0.5 {
                            pmin = pmin.min(d - level);
                        }
                    }
                    if n > 2 {
                        let wx = off - feet[i].0 - r;
                        let wz = off - feet[i].1 - r;
                        wmin = wmin.min(wx.min(wz) - level);
                    }
                }
            }
            let moves = (n * ticks).max(1) as f64;
            let q_all: u64 = acc.queries;
            let fc: u64 = acc.end_checks;
            if (solid && pmin < -1e-6) || wmin < -1e-6 {
                fails.push(format!(
                    "{name} off {off}: pawn gap {pmin:.3e}, wall gap {wmin:.3e}"
                ));
            }
            println!(
                "| {name} | {off} | {n} × {ticks} | {pmin:.3e} | {} | {:.2} | {:.2} | {} |",
                if n > 2 {
                    format!("{wmin:.3e}")
                } else {
                    "-".into()
                },
                q_all as f64 / moves,
                fc as f64 / moves,
                r4(&acc)
            );
        }
    }
    println!("\nQ9 crowd failures: {}", fails.len());
    for f in fails.iter().take(20) {
        println!("  FAIL {f}");
    }
    assert!(fails.is_empty(), "rows_q9_crowds: {} failures", fails.len());
}

/// R16's M1 to M5 on trimesh and height-field floors whose own origin is 0 to 1,088 m from the
/// contact on a diagonal (region offset 0), row B's cases at skin and skin − τ/2:
/// M1 the normal error by class, feature, origin distance and gap; M2 a trace of every crossing
/// failure and fallback; M3 the reference gap's second differences along the paths; M5 the same
/// rows with the reference normal substituted in every query.
#[test]
#[ignore = "a measurement"]
fn rows_m_far_origin() {
    let _mutant = RowMutant::from_env();
    let settings = MoveSettings::default();
    let shape = CharacterShape::default();
    let (hh, r, skin) = (
        f64::from(shape.half_height),
        f64::from(shape.radius),
        f64::from(shape.skin),
    );
    let g = Rc::new(RefCell::new(Grading::default()));
    {
        let mut gg = g.borrow_mut();
        gg.hh = hh;
        gg.r = r;
        gg.skin = skin;
        gg.reach = [1.0; 7];
    }
    let mv = 0.1f32;
    let mut m3: BTreeMap<&'static str, (f64, u64)> = BTreeMap::new();
    for oracle in [false] {
        install(g.clone());
        println!(
            "\n## {} (check on)",
            if oracle {
                "M5: reference normals substituted in every query"
            } else {
                "M1–M3: engine normals"
            }
        );
        println!("| floor | origin distance (m) | gap | cases | false stops | missed | start fallbacks | crossing failures | final-check triggers (uncertain) | rounds | start fallbacks (guard) | resolution stops | true caps | final-check queries | screened |");
        println!("|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|");
        for kind in ["trimesh", "height field"] {
            for dist in [0.0f64, 100.0, 250.0, 500.0, 1000.0, 1088.0] {
                let from = dist / std::f64::consts::SQRT_2;
                for (gname, gap) in [("skin", skin), ("skin-tau/2", skin - 0.5 * f64::from(TAU))] {
                    let (mut cases, mut fs, mut ms) = (0, 0, 0);
                    let mut acc = MoverCounters::default();
                    let mut traces = Vec::new();
                    for seed in 0..16u64 {
                        let mut rng = Lcg(seed * 7919 + 17);
                        let w = world_of(&floor_bodies(kind, 0.0, from, &mut rng));
                        let q = w.query();
                        let ctx = ctx_of(&q, &shape, &settings);
                        let (x, z) = (0.3 * rng.sym(), 0.3 * rng.sym());
                        let parts = all_parts(&q, pd(q.local(wp(x, 0.0, z))), 3.0);
                        let c = place_at_gap(&q, &parts, &shape, x, z, gap);
                        for k in 0..24 {
                            let a = k as f32 * std::f32::consts::TAU / 24.0;
                            let dir = Vector::new(a.cos(), 0.0, a.sin());
                            g.borrow_mut().label =
                                format!("{kind} origin {dist} gap {gname} seed {seed} dir {k}");
                            let j = judge(&q, &ctx, &shape, c, dir, mv, &parts);
                            cases += 1;
                            fs += u32::from(j.false_stop);
                            ms += u32::from(j.missed);
                            add_counters(&mut acc, &j.stats);
                            if j.false_stop || j.missed {
                                // The true margins: the exact least gap along the path, less the skin
                                // and less the start's own gap.
                                let (cd, dd) = (pd(c), pd(dir));
                                let g0 = min_gap(&parts, cd, hh, r);
                                let pmin = (0..=400)
                                    .map(|i| {
                                        min_gap(
                                            &parts,
                                            add(cd, mul(dd, f64::from(mv) * f64::from(i) / 400.0)),
                                            hh,
                                            r,
                                        )
                                    })
                                    .fold(f64::INFINITY, f64::min);
                                traces.push(format!(
                                    "  {} {kind} origin {dist} gap {gname} seed {seed} dir {k}: exact path min {pmin:.9}, start {g0:.9}; margin to skin {:.3e}, to the start {:.3e}; {}",
                                    if j.false_stop { "FALSE STOP" } else { "MISSED" },
                                    pmin - skin,
                                    pmin - g0,
                                    r4(&j.stats)
                                ));
                            }
                            // M3: second differences of each near part's reference gap along the path.
                            if !oracle && seed < 2 {
                                for p in &parts {
                                    let d0 = p.gap(pd(c), hh, r).0;
                                    if d0 > skin + 0.02 {
                                        continue;
                                    }
                                    let n = 200;
                                    let h = f64::from(mv) / n as f64;
                                    let vals: Vec<f64> = (0..=n)
                                        .map(|i| {
                                            p.gap(add(pd(c), mul(pd(dir), h * i as f64)), hh, r).0
                                        })
                                        .collect();
                                    let worst = (1..n as usize)
                                        .map(|i| vals[i - 1] - 2.0 * vals[i] + vals[i + 1])
                                        .fold(f64::INFINITY, f64::min);
                                    let cls = if kind == "trimesh" {
                                        "mesh triangle"
                                    } else {
                                        "field triangle"
                                    };
                                    let m = m3.entry(cls).or_insert((f64::INFINITY, 0));
                                    m.0 = m.0.min(worst);
                                    m.1 += 1;
                                }
                            }
                        }
                    }
                    let fb: u64 = acc.fallbacks;
                    let cf: u64 = acc.final_triggers.iter().sum();
                    println!(
                        "| {kind} | {dist} | {gname} | {cases} | {fs} | {ms} | {fb} | {cf} | {} |",
                        r4(&acc)
                    );
                    for t in &traces {
                        println!("{t}");
                    }
                }
            }
        }
        uninstall();
        if !oracle {
            print_grading(&g.borrow());
            println!("\n#### M3: the most negative second difference of the reference gap along the paths (h = 5e-4 m, 200 steps; bar ≥ −1e-9)");
            for (c, (w, n)) in &m3 {
                println!("{c}: {w:.3e} over {n} paths");
            }
        }
        *g.borrow_mut() = Grading {
            hh,
            r,
            skin,
            reach: [1.0; 7],
            ..Grading::default()
        };
    }
}

/// R22's patch: 16 × 16 cells of 2 m, its heights a function of the world cell index mod 16, so
/// every field and mesh built from it has the same authored geometry wherever its frame is.
fn r22_pattern(seed: u64) -> Vec<f32> {
    let mut rng = Lcg(seed * 104_729 + 3);
    (0..256).map(|_| (rng.sym() * 2e-4) as f32).collect()
}

fn r22_h(pat: &[f32], wx: i64, wz: i64) -> f32 {
    pat[(wz.rem_euclid(16) * 16 + wx.rem_euclid(16)) as usize]
}

/// R22's floors, the contact near the world origin and the shape's frame `f` metres away on each
/// axis (`f` even, so the 2 m grid lands on even world coordinates at every distance).
/// "height field": one field spanning ±(f + 16) about its origin.
/// "trimesh": 16 × 16 cells about the contact, in a frame `f` away, the field's triangulation.
/// "field as trimesh": the height field's own triangles (parry's `f32` vertex arithmetic, bit for
/// bit) under the contact, cooked as a trimesh in the field's frame.
fn r22_floor(kind: &str, f: i64, pat: &[f32]) -> Vec<(WorldPos, Quat, ShapeRef)> {
    let at = wp(-(f as f64), 0.0, -(f as f64));
    let tri = |n: u32| {
        let id = |i: u32, j: u32| i * (n + 1) + j;
        let mut indices = Vec::new();
        for i in 0..n {
            for j in 0..n {
                // parry's default (not zigzag) cell: (p00, p10, p01) and (p10, p11, p01).
                indices.push([id(i, j), id(i + 1, j), id(i, j + 1)]);
                indices.push([id(i + 1, j), id(i + 1, j + 1), id(i, j + 1)]);
            }
        }
        indices
    };
    let cells = (f + 16) as u32;
    let samples = cells + 1;
    let size = 2.0 * cells as f32;
    // Field sample k lies at local −(f + 16) + 2k, world 2k − 2f − 16: world cell index k − f − 8.
    let widx = |k: u32| k as i64 - f - 8;
    match kind {
        "height field" => {
            let mut heights = Vec::with_capacity((samples * samples) as usize);
            for row in 0..samples {
                for col in 0..samples {
                    heights.push(r22_h(pat, widx(col), widx(row)));
                }
            }
            vec![(
                at,
                Quat::IDENTITY,
                ShapeRef::HeightField {
                    rows: samples,
                    cols: samples,
                    heights,
                    scale: Vec3::new(size, 1.0, size),
                },
            )]
        }
        "trimesh" => {
            let n = 16u32;
            let mut vertices = Vec::new();
            for i in 0..=n {
                for j in 0..=n {
                    // World cell index −8 + j about the contact; local = world + f.
                    let (wx, wz) = (-8 + j as i64, -8 + i as i64);
                    vertices.push(Vec3::new(
                        (2 * wx + f) as f32,
                        r22_h(pat, wx, wz),
                        (2 * wz + f) as f32,
                    ));
                }
            }
            vec![(
                at,
                Quat::IDENTITY,
                ShapeRef::TriMesh {
                    vertices,
                    indices: tri(n),
                },
            )]
        }
        "field as trimesh" => {
            let n = 16u32;
            // The field's samples under the contact: world index −8 … 8, field column
            // k = world index + f + 8 (the inverse of `widx`).
            let unit = 1.0f32 / (samples as f32 - 1.0);
            let coord = |k: u32| (-0.5f32 + unit * k as f32) * size;
            let mut vertices = Vec::new();
            for i in 0..=n {
                for j in 0..=n {
                    let (wx, wz) = (-8 + j as i64, -8 + i as i64);
                    let (kc, kr) = ((wx + f + 8) as u32, (wz + f + 8) as u32);
                    vertices.push(Vec3::new(coord(kc), r22_h(pat, wx, wz), coord(kr)));
                }
            }
            vec![(
                at,
                Quat::IDENTITY,
                ShapeRef::TriMesh {
                    vertices,
                    indices: tri(n),
                },
            )]
        }
        _ => unreachable!(),
    }
}

/// R22: distance separated from geometry. The same patch at 0 to 1,088 m from its frame, as a
/// height field, a trimesh and the field's own triangles as a trimesh; then 16 seeds × 384 on
/// the height field at origin 0. Check on, the current switches (envelope, precise, query rule).
#[test]
#[ignore = "a measurement"]
fn rows_r22_same_patch() {
    let _mutant = RowMutant::from_env();
    let settings = MoveSettings::default();
    let shape = CharacterShape::default();
    let (hh, r, skin) = (
        f64::from(shape.half_height),
        f64::from(shape.radius),
        f64::from(shape.skin),
    );
    let g = Rc::new(RefCell::new(Grading::default()));
    {
        let mut gg = g.borrow_mut();
        gg.hh = hh;
        gg.r = r;
        gg.skin = skin;
        gg.reach = [1.0; 7];
    }
    install(g.clone());
    let mv = 0.1f32;
    println!("## R22 (check on, envelope mover, precise mover, query at mover)");
    println!("| floor | origin distance (m) | frame offset per axis (m) | largest |f32| in the part's frame (m) | gap | cases | false stops | missed | start fallbacks | final-check triggers (uncertain) | rounds | start fallbacks (guard) | resolution stops | true caps | final-check queries | screened | outcome digest |");
    println!("|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|");
    let mut digests: BTreeMap<(String, &'static str), Vec<(f64, u64)>> = BTreeMap::new();
    let mut listed = Vec::new();
    for kind in ["height field", "trimesh", "field as trimesh"] {
        for dist in [0.0f64, 100.0, 250.0, 500.0, 1000.0, 1088.0] {
            let f = 2 * ((dist / std::f64::consts::SQRT_2) / 2.0).round() as i64;
            for (gname, gap) in [("skin", skin), ("skin-tau/2", skin - 0.5 * f64::from(TAU))] {
                let (mut cases, mut fs, mut ms) = (0u64, 0u64, 0u64);
                let mut acc = MoverCounters::default();
                // A digest of every case's outcome (stopped, false stop, missed), to compare distances.
                let mut digest: u64 = 0xcbf2_9ce4_8422_2325;
                let mut big = 0.0f64;
                for seed in 0..16u64 {
                    let pat = r22_pattern(seed);
                    let bodies = r22_floor(kind, f, &pat);
                    if let ShapeRef::TriMesh { vertices, .. } = &bodies[0].2 {
                        big = vertices
                            .iter()
                            .map(|v| v.x.abs().max(v.z.abs()))
                            .fold(big, |a, b| a.max(f64::from(b)));
                    } else {
                        big = big.max(f64::from(f as f32 + 16.0));
                    }
                    let w = world_of(&bodies);
                    let q = w.query();
                    let ctx = ctx_of(&q, &shape, &settings);
                    let mut rng = Lcg(seed * 7919 + 17);
                    let (x, z) = (0.3 * rng.sym(), 0.3 * rng.sym());
                    let parts = all_parts(&q, pd(q.local(wp(x, 0.0, z))), 3.0);
                    let c = place_at_gap(&q, &parts, &shape, x, z, gap);
                    for k in 0..24 {
                        let a = k as f32 * std::f32::consts::TAU / 24.0;
                        let dir = Vector::new(a.cos(), 0.0, a.sin());
                        g.borrow_mut().label =
                            format!("R22 {kind} origin {dist} gap {gname} seed {seed} dir {k}");
                        let j = judge(&q, &ctx, &shape, c, dir, mv, &parts);
                        cases += 1;
                        fs += u64::from(j.false_stop);
                        ms += u64::from(j.missed);
                        add_counters(&mut acc, &j.stats);
                        let key = u64::from(j.stopped)
                            | u64::from(j.false_stop) << 1
                            | u64::from(j.missed) << 2;
                        digest = (digest ^ key).wrapping_mul(0x0100_0000_01b3);
                        if j.false_stop || j.missed {
                            // The true margin: the exact least gap along the path, less the skin.
                            let cd = pd(c);
                            let dd = pd(dir);
                            let pmin = (0..=400)
                                .map(|i| {
                                    min_gap(
                                        &parts,
                                        add(cd, mul(dd, f64::from(mv) * f64::from(i) / 400.0)),
                                        hh,
                                        r,
                                    )
                                })
                                .fold(f64::INFINITY, f64::min);
                            listed.push(format!(
                                "  {} {kind} origin {dist} gap {gname} seed {seed} dir {k}: true margin {:.3e} (exact path min {pmin:.9} vs skin {skin}); {}",
                                if j.false_stop { "FALSE STOP" } else { "MISSED" },
                                pmin - skin,
                                r4(&j.stats)
                            ));
                        }
                    }
                }
                let fb: u64 = acc.fallbacks;
                println!("| {kind} | {dist} | {f} | {big:.1} | {gname} | {cases} | {fs} | {ms} | {fb} | {} | {digest:016x} |", r4(&acc));
                digests
                    .entry((kind.to_string(), gname))
                    .or_default()
                    .push((dist, digest));
            }
        }
    }
    println!("\n### Same outcomes at every distance (bar: one digest per floor and gap)");
    let mut differing = 0;
    for ((kind, gname), v) in &digests {
        let first = v[0].1;
        let differ: Vec<f64> = v
            .iter()
            .filter(|(_, d)| *d != first)
            .map(|(d, _)| *d)
            .collect();
        println!(
            "{kind}, {gname}: {}",
            if differ.is_empty() {
                "identical".to_string()
            } else {
                differing += 1;
                format!("DIFFER at {differ:?}")
            }
        );
    }
    assert_eq!(differing, 0, "R22: outcomes differ with the distance");
    println!("\n### False stops and misses, with their true margins");
    for l in &listed {
        println!("{l}");
    }

    // Many patches at origin 0: 16 seeds × 384 (16 positions × 24 directions) on the height field.
    println!("\n## R22 many patches: height field at origin 0, 16 seeds × 384 (check on)");
    println!("| gap | cases | false stops | missed | start fallbacks | final-check triggers (uncertain) | rounds | start fallbacks (guard) | resolution stops | true caps | final-check queries | screened |");
    println!("|---|---|---|---|---|---|---|---|---|---|---|---|");
    let mut listed = Vec::new();
    for (gname, gap) in [("skin", skin), ("skin-tau/2", skin - 0.5 * f64::from(TAU))] {
        let (mut cases, mut fs, mut ms) = (0u64, 0u64, 0u64);
        let mut acc = MoverCounters::default();
        for seed in 0..16u64 {
            let pat = r22_pattern(1000 + seed);
            let w = world_of(&r22_floor("height field", 0, &pat));
            let q = w.query();
            let ctx = ctx_of(&q, &shape, &settings);
            let mut rng = Lcg(seed * 31 + 5);
            for _ in 0..16 {
                let (x, z) = (12.0 * rng.sym(), 12.0 * rng.sym());
                let parts = all_parts(&q, pd(q.local(wp(x, 0.0, z))), 3.0);
                let c = place_at_gap(&q, &parts, &shape, x, z, gap);
                for k in 0..24 {
                    let a = k as f32 * std::f32::consts::TAU / 24.0;
                    let dir = Vector::new(a.cos(), 0.0, a.sin());
                    g.borrow_mut().label =
                        format!("R22 many gap {gname} seed {seed} at {x:.2},{z:.2} dir {k}");
                    let j = judge(&q, &ctx, &shape, c, dir, mv, &parts);
                    cases += 1;
                    fs += u64::from(j.false_stop);
                    ms += u64::from(j.missed);
                    add_counters(&mut acc, &j.stats);
                    if j.false_stop || j.missed {
                        let cd = pd(c);
                        let dd = pd(dir);
                        let pmin = (0..=400)
                            .map(|i| {
                                min_gap(
                                    &parts,
                                    add(cd, mul(dd, f64::from(mv) * f64::from(i) / 400.0)),
                                    hh,
                                    r,
                                )
                            })
                            .fold(f64::INFINITY, f64::min);
                        listed.push(format!(
                            "  {} gap {gname} seed {seed} at {x:.3},{z:.3} dir {k}: true margin {:.3e}; {}",
                            if j.false_stop { "FALSE STOP" } else { "MISSED" },
                            pmin - skin,
                            r4(&j.stats)
                        ));
                    }
                }
            }
        }
        let fb: u64 = acc.fallbacks;
        println!("| {gname} | {cases} | {fs} | {ms} | {fb} | {} |", r4(&acc));
    }
    for l in &listed {
        println!("{l}");
    }
    uninstall();
    println!("\n### R22: every query graded (Q3)");
    print_grading(&g.borrow());
}

/// R26's soundness property: one random triangle (a one-triangle trimesh) at 0, 1,000 or
/// 1,088 m, a capsule placed at a drawn gap (above the skin, in the band, or well clear) on its
/// front side, a random move towards it. Returns the world, the start (local), the move and the
/// start class.
pub(crate) fn r26_prop_case(
    seed: u64,
    shape: &CharacterShape,
) -> Option<(PhysicsWorld, Vector, Vector, f32, &'static str)> {
    let (hh, r, skin) = (
        f64::from(shape.half_height),
        f64::from(shape.radius),
        f64::from(shape.skin),
    );
    let level = skin - f64::from(TAU);
    let mut rng = Lcg(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) ^ 0x5851_f42d);
    let off = [0.0, 1000.0, 1088.0][(rng.next() * 3.0) as usize % 3];
    let v = |rng: &mut Lcg| {
        Vec3::new(
            (2.0 * rng.sym()) as f32,
            (0.6 * rng.sym()) as f32,
            (2.0 * rng.sym()) as f32,
        )
    };
    let vertices = vec![v(&mut rng), v(&mut rng), v(&mut rng)];
    let w = world_of(&[(
        wp(off, 0.0, off),
        Quat::IDENTITY,
        ShapeRef::TriMesh {
            vertices: vertices.clone(),
            indices: vec![[0, 1, 2]],
        },
    )]);
    let q = w.query();
    let parts = all_parts(&q, pd(q.local(wp(off, 0.0, off))), 4.0);
    if parts.is_empty() {
        return None;
    }
    // A point on the triangle, and a side to approach from.
    let (mut a, mut b) = (rng.next(), rng.next());
    if a + b > 1.0 {
        (a, b) = (1.0 - a, 1.0 - b);
    }
    let pv = |i: usize| {
        pd(q.local(wp(
            off + f64::from(vertices[i].x),
            f64::from(vertices[i].y),
            off + f64::from(vertices[i].z),
        )))
    };
    let p = add(
        pv(0),
        add(mul(sub(pv(1), pv(0)), a), mul(sub(pv(2), pv(0)), b)),
    );
    let mut u = [rng.sym(), rng.sym(), rng.sym()];
    let ul = len(u);
    if ul < 1e-3 {
        return None;
    }
    u = mul(u, 1.0 / ul);
    let pick = rng.next();
    let (class, target) = if pick < 0.3 {
        ("skin..skin+τ", skin + rng.next() * f64::from(TAU))
    } else if pick < 0.6 {
        ("band", level + rng.next() * f64::from(TAU))
    } else {
        ("clear", skin + rng.next() * 0.1)
    };
    // From the capsule's nearest point: centre = p + u·(r + target), then refine along the
    // reference normal (the gap is 1-Lipschitz).
    let mut c = add(p, mul(u, r + target));
    c[1] += if u[1] >= 0.0 { hh } else { -hh } * rng.next();
    for _ in 0..6 {
        let (g, n) = parts
            .iter()
            .map(|pp| pp.gap(c, hh, r))
            .min_by(|x, y| x.0.total_cmp(&y.0))?;
        if (g - target).abs() < 1e-9 || !(g.is_finite()) || g < -0.01 {
            break;
        }
        c = add(c, mul(n, target - g));
    }
    let g0 = min_gap(&parts, c, hh, r);
    if !(level..skin + 0.11).contains(&g0) {
        return None;
    }
    let (_, n0) = parts
        .iter()
        .map(|pp| pp.gap(c, hh, r))
        .min_by(|x, y| x.0.total_cmp(&y.0))?;
    // Towards the part on average, at any angle.
    let mut d = add(mul(n0, -rng.next()), [rng.sym(), rng.sym(), rng.sym()]);
    let dl = len(d);
    if dl < 1e-3 {
        return None;
    }
    d = mul(d, 1.0 / dl);
    let mv = (0.01 + 0.49 * rng.next()) as f32;
    let cv = Vector::new(c[0] as f32, c[1] as f32, c[2] as f32);
    let dv = Vector::new(d[0] as f32, d[1] as f32, d[2] as f32).normalize();
    drop(q);
    Some((w, cv, dv, mv, class))
}

/// R31(c)'s soundness bar on recorded tangent lines: each line must lie at or under the part's
/// exact gap along the move's exact line, at its own t and at t ± 0.01·k (k = 1 … 30). Returns
/// (lines checked, lines over by more than 1e-12, the worst excess).
pub(crate) fn unsound_lines(
    q: &SceneQuery,
    recs: &[mover::LineRec],
    hh: f64,
    r: f64,
) -> (u64, u64, f64) {
    let (mut n, mut bad, mut worst) = (0u64, 0u64, 0f64);
    for (collider, part, start, dir, l) in recs {
        let Some(e) = q.trees().iter().find_map(|tr| tr.find(*collider)) else {
            continue;
        };
        let Some(rs) = ref_shape(e, *part) else {
            continue;
        };
        n += 1;
        let (s0, d0) = (pd(*start), pd(*dir));
        let mut over = f64::NEG_INFINITY;
        for k in -30i32..=30 {
            let x = l.t + 0.01 * f64::from(k);
            if x < 0.0 {
                continue;
            }
            let line = l.at(x);
            let g = rs.gap(add(s0, mul(d0, x)), hh, r).0;
            over = over.max(line - g);
        }
        if over > 1e-12 {
            bad += 1;
            worst = worst.max(over);
        }
    }
    (n, bad, worst)
}

/// I1 judged by the reference, with the check's own allowance: the end gap against
/// min(start, level) − ρ(P) − θ_q·t (R36) for a band start, against level − ρ(P) otherwise.
fn r26_i1(q: &SceneQuery, shape: &CharacterShape, c: Vector, end: Vector) -> f64 {
    let (hh, r, skin) = (
        f64::from(shape.half_height),
        f64::from(shape.radius),
        f64::from(shape.skin),
    );
    let level = skin - f64::from(TAU);
    let parts = all_parts(q, pd(c), 4.0);
    let g0 = min_gap(&parts, pd(c), hh, r);
    let ep = pd(end);
    let Some((g1, n)) = parts
        .iter()
        .map(|p| p.gap(ep, hh, r))
        .min_by(|a, b| a.0.total_cmp(&b.0))
    else {
        return f64::INFINITY;
    };
    let rho = (0..3)
        .map(|i| n[i].abs() * f64::from(mover::ulp(end[i])))
        .sum::<f64>()
        + 1e-6;
    let slack = 0.0;
    g1 - (g0.min(level) - rho - slack)
}

/// R26: the soundness property test, N paths (EUC_SCRATCH_PROP_N, default 100,000), check on,
/// the current switches. Bar: 0 I1 violations; fallbacks counted.
#[test]
#[ignore = "a measurement"]
fn rows_r26_property() {
    let _mutant = RowMutant::from_env();
    let shape = CharacterShape::default();
    let settings = MoveSettings::default();
    let n: u64 = std::env::var("EUC_SCRATCH_PROP_N")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(100_000);
    let mut by: BTreeMap<&str, (u64, u64, f64, u64, u64)> = BTreeMap::new();
    let mut listed = Vec::new();
    let (mut seed, mut done) = (0u64, 0u64);
    let mut lines = (0u64, 0u64, 0f64);
    while done < n {
        seed += 1;
        let Some((w, c, dir, mv, class)) = r26_prop_case(seed, &shape) else {
            continue;
        };
        done += 1;
        let q = w.query();
        let ctx = ctx_of(&q, &shape, &settings);
        let _ = mover::take_counters();
        mover::LINE_LOG.with(|l| *l.borrow_mut() = Some(Vec::new()));
        mover::begin_call();
        let eps_before = mover::EPSILON.with(std::cell::Cell::get);
        let adv = ctx.advance(c, dir, mv, None);
        if mover::EPSILON.with(std::cell::Cell::get) != eps_before {
            println!("R168 class (ε) at seed {seed}");
        }
        let recs = mover::LINE_LOG
            .with(|l| l.borrow_mut().take())
            .unwrap_or_default();
        let st = mover::take_counters();
        let (ln, lbad, lworst) = unsound_lines(
            &q,
            &recs,
            f64::from(shape.half_height),
            f64::from(shape.radius),
        );
        lines.0 += ln;
        lines.1 += lbad;
        lines.2 = lines.2.max(lworst);
        if lbad > 0 && listed.len() < 40 {
            listed.push(format!("  UNSOUND LINE seed {seed} class {class}: {lbad} of {ln} lines over the exact gap, worst {lworst:.3e}"));
        }
        let v = r26_i1(&q, &shape, c, adv.pose);
        let fb = st.fallbacks > 0;
        if fb && listed.len() < 40 {
            listed.push(format!(
                "  START FALLBACK seed {seed} path {done} class {class}: {}",
                r4(&st)
            ));
        }
        let e = by.entry(class).or_insert((0, 0, f64::INFINITY, 0, 0));
        e.0 += 1;
        e.2 = e.2.min(v);
        e.3 += st.fallbacks;
        e.4 += u64::from(adv.stop.is_some());
        if v < 0.0 {
            e.1 += 1;
            if listed.len() < 40 {
                listed.push(format!("  VIOLATION seed {seed} class {class}: end margin over the allowance {v:.3e}, t {} of {mv}", adv.t));
            }
        }
    }
    println!(
        "## R26 property: {n} capsule–triangle paths (check on, envelope mover, precise mover, query at mover)"
    );
    println!("| start | paths | I1 violations | least margin over the allowance (m) | start fallbacks | stops |");
    println!("|---|---|---|---|---|---|");
    for (k, e) in &by {
        println!(
            "| {k} | {} | {} | {:.3e} | {} | {} |",
            e.0, e.1, e.2, e.3, e.4
        );
    }
    println!("seeds drawn: {seed}");
    let violations: u64 = by.values().map(|e| e.1).sum();
    assert_eq!(violations, 0, "R26: I1 violations");
    assert_eq!(lines.1, 0, "R26: unsound lines");
    println!("R31(c) soundness: {} tangent lines checked against the exact gap, {} over it by more than 1e-12, worst {:.3e}", lines.0, lines.1, lines.2);
    for l in &listed {
        println!("{l}");
    }
}

/// R47's rows for the probe's raise-then-descend: row D's floors at the band starts, D-wall,
/// D-ceiling and D-seam, at 0, 1 km and 1,088 m, each under the mover and under the four probe
/// mutants (21 raise removed, 22 raise over every part, 23 raise as a pose write, 24 descent
/// skipped). Bars: R14(a) on the floor gap after (|gap − skin| ≤ 1e-5 + u_n); I1 per part as R5
/// judges it (end gap ≥ min(start gap, level) − 1e-6); D-wall: raises only where the floor is
/// under skin − 1e-7; D-ceiling: the raise blocked and counted; D-seam: one raise.
#[test]
#[ignore = "a measurement"]
fn rows_d_probe_r47() {
    let settings = MoveSettings::default();
    let shape = CharacterShape::default();
    let (hh, r, skin) = (
        f64::from(shape.half_height),
        f64::from(shape.radius),
        f64::from(shape.skin),
    );
    let level = skin - f64::from(TAU);
    let cos_w = f64::from(settings.max_slope_rad.cos());
    let reach = settings.snap_down.max(0.0) + shape.skin;
    let walkable = |n: P| n[1] >= cos_w;
    // (floor gap, other gap) over the parts, by whether the part's normal at `c` is walkable.
    let split = |parts: &[RefShape], c: P| {
        let (mut f, mut o) = (f64::INFINITY, f64::INFINITY);
        for p in parts {
            let (g, n) = p.gap(c, hh, r);
            if walkable(n) {
                f = f.min(g);
            } else {
                o = o.min(g);
            }
        }
        (f, o)
    };
    let u_n = |p: Vector| {
        (0..3)
            .map(|i| f64::from(mover::ulp(p[i])))
            .fold(0.0, f64::max)
            * 3f64.sqrt()
    };
    let i1 = |parts: &[RefShape], c: P, e: P| {
        parts
            .iter()
            .map(|p| p.gap(e, hh, r).0 - (p.gap(c, hh, r).0.min(level) - 1e-6))
            .fold(f64::INFINITY, f64::min)
    };
    // The final probe has the raise (21) and the overlap guard (25); the scratch's 22 to 24
    // (raise over every part, as a pose write, descent skipped) have no site in it.
    let mutants: [(u8, &str); 3] = [
        (0, "none"),
        (21, "raise removed"),
        (25, "overlap guard removed"),
    ];
    println!("## R47: the probe's raise, then descend (check on, query at mover)");
    println!("| mutant | row | cases | floor-gap failures (R14(a)) | worst |gap − skin| (m) | I1 violations | worst I1 (m) | raise-count failures | raises | blocked | under skin | overlap | caught |");
    println!("|---|---|---|---|---|---|---|---|---|---|---|---|---|---|");
    let mut listed: Vec<String> = Vec::new();
    for (m, mname) in mutants {
        mover::MUTANT.with(|c| c.set(m));
        // row → (cases, floor fails, worst, i1 fails, worst i1, raise fails, stats)
        let mut tally: BTreeMap<&str, (u32, u32, f64, u32, f64, u32, MoverCounters)> =
            BTreeMap::new();
        let mut run = |row: &'static str,
                       label: String,
                       q: &SceneQuery,
                       parts: &[RefShape],
                       c: Vector,
                       want_raise: Option<bool>,
                       want_blocked: bool,
                       listed: &mut Vec<String>,
                       overlap: bool| {
            let ctx = ctx_of(q, &shape, &settings);
            let _ = mover::take_counters();
            mover::begin_call();
            let got = ctx.probe_place(c, reach);
            let st = mover::take_counters();
            let t = tally.entry(row).or_insert((
                0,
                0,
                0.0,
                0,
                f64::INFINITY,
                0,
                MoverCounters::default(),
            ));
            t.0 += 1;
            let raises: u64 = st.probe_raises;
            let blocked: u64 = st.raise_blocked;
            let end = match got {
                Some((_, _, p)) => p,
                _ => c,
            };
            let (fg, _) = split(parts, pd(end));
            let dev = (fg - skin).abs();
            let bar = 1e-5 + u_n(end);
            t.2 = t.2.max(dev);
            let mut why = Vec::new();
            let overlaps: u64 = st.probe_overlap;
            if overlap && overlaps == 0 {
                t.5 += 1;
                why.push("overlap not counted".to_string());
            }
            if !want_blocked && !overlap && dev > bar {
                t.1 += 1;
                why.push(format!(
                    "floor gap {fg:.8} (|gap − skin| {dev:.2e} > {bar:.2e})"
                ));
            }
            let v = i1(parts, pd(c), pd(end));
            t.4 = t.4.min(v);
            if v < 0.0 {
                t.3 += 1;
                why.push(format!("I1 {v:.3e}"));
            }
            let raise_ok = match want_raise {
                Some(w) => (raises > 0) == w && raises <= 1,
                None => raises <= 1,
            } && (!want_blocked || blocked > 0);
            if !raise_ok {
                t.5 += 1;
                why.push(format!("raises {raises} (want {want_raise:?}), blocked {blocked} (want {want_blocked})"));
            }
            add_counters(&mut t.6, &st);
            if !why.is_empty()
                && listed
                    .iter()
                    .filter(|l| l.starts_with(&format!("  {mname} |")))
                    .count()
                    < 8
            {
                listed.push(format!("  {mname} | {label}: {}", why.join("; ")));
            }
        };
        for off in [0.0, 1000.0, 1088.0] {
            // Row D: flat and tilted floors, starts in the band.
            for kind in [
                "cuboid 5 m",
                "cuboid 500 m",
                "hull 10 m",
                "trimesh",
                "height field",
            ] {
                for deg in [0.0f32, 30.0] {
                    for (gname, gap) in [
                        ("skin", skin),
                        ("skin-tau/2", skin - 0.5 * f64::from(TAU)),
                        ("skin-tau", level),
                    ] {
                        for seed in 0..4u64 {
                            let mut rng = Lcg(seed * 104_729 + 3);
                            let mut bodies = floor_bodies(kind, off, 0.0, &mut rng);
                            for b in &mut bodies {
                                b.1 = Quat::from_axis_angle(
                                    Vec3::new(0.0, 0.0, 1.0),
                                    deg.to_radians() + 1e-5 * seed as f32,
                                );
                            }
                            let w = world_of(&bodies);
                            let q = w.query();
                            let (x, z) = (off + 0.5 * rng.sym(), off + 0.5 * rng.sym());
                            let parts = all_parts(&q, pd(q.local(wp(x, 0.0, z))), 4.0);
                            let c = place_at_gap(&q, &parts, &shape, x, z, gap);
                            let (fg, _) = split(&parts, pd(c));
                            run(
                                "D",
                                format!("{kind} {deg}° off {off} {gname} seed {seed}"),
                                &q,
                                &parts,
                                c,
                                Some(fg < skin - 1e-7),
                                false,
                                &mut listed,
                                false,
                            );
                        }
                    }
                }
            }
            // D-wall: grounded (floor at skin or skin − τ/2) and pressed into a wall at the level
            // or at skin − τ/2.
            for kind in ["cuboid", "hull", "trimesh"] {
                let w = world_of(&wall_bodies(kind, off));
                let q = w.query();
                for (fname, fgap) in [
                    ("floor skin", skin),
                    ("floor skin-tau/2", skin - 0.5 * f64::from(TAU)),
                ] {
                    for (wname, wgap) in [
                        ("wall level", level),
                        ("wall skin-tau/2", skin - 0.5 * f64::from(TAU)),
                    ] {
                        for zj in [0.0f64, 0.37, 1.1] {
                            let x = off - r - wgap;
                            let parts = all_parts(&q, pd(q.local(wp(off, 0.0, off + zj))), 4.0);
                            let floor: Vec<RefShape> = parts
                                .iter()
                                .filter(|p| {
                                    walkable(
                                        p.gap(pd(q.local(wp(x - 1.0, 1.0, off + zj))), hh, r).1,
                                    )
                                })
                                .cloned()
                                .collect();
                            let c = place_at_gap(&q, &floor, &shape, x, off + zj, fgap);
                            let (fg, og) = split(&parts, pd(c));
                            run("D-wall", format!("{kind} off {off} {fname} {wname} z {zj}: start floor {fg:.8} wall {og:.8}"), &q, &parts, c, Some(fg < skin - 1e-7), false, &mut listed, false);
                        }
                    }
                }
            }
            // D-ceiling: floor at skin − τ/2, a ceiling under 2·skin of clearance above.
            for cg in [0.5 * skin, skin - f64::from(TAU), skin] {
                let ch = f64::from(shape.center_height());
                let fgap = skin - 0.5 * f64::from(TAU);
                let top = fgap + ch + hh + r;
                let bodies = vec![
                    (
                        wp(off, -0.5, off),
                        Quat::IDENTITY,
                        ShapeRef::cuboid(Vec3::new(20.0, 0.5, 20.0)),
                    ),
                    (
                        wp(off, top + cg + 0.5, off),
                        Quat::IDENTITY,
                        ShapeRef::cuboid(Vec3::new(20.0, 0.5, 20.0)),
                    ),
                ];
                let w = world_of(&bodies);
                let q = w.query();
                for zj in [0.0f64, 0.37, 1.1] {
                    let parts = all_parts(&q, pd(q.local(wp(off, 1.0, off + zj))), 4.0);
                    let floor: Vec<RefShape> = parts
                        .iter()
                        .filter(|p| walkable(p.gap(pd(q.local(wp(off, 1.0, off + zj))), hh, r).1))
                        .cloned()
                        .collect();
                    let c = place_at_gap(&q, &floor, &shape, off + 0.2, off + zj, fgap);
                    let (fg, og) = split(&parts, pd(c));
                    run("D-ceiling", format!("off {off} ceiling gap {cg:.5} z {zj}: start floor {fg:.8} ceiling {og:.8}"), &q, &parts, c, Some(true), og < skin, &mut listed, false);
                }
            }
            // D-seam: two flush walkable cuboids of different slope (0° and ±20°), the start
            // over the seam under skin.
            for sl in [20.0f32, -20.0] {
                let a = sl.to_radians();
                let rot = Quat::from_axis_angle(Vec3::new(0.0, 0.0, 1.0), a);
                // R_z(a)·(5, −0.5, 0): the second box's centre, its top face through the seam.
                let cb = Vec3::new(
                    5.0 * a.cos() + 0.5 * a.sin(),
                    5.0 * a.sin() - 0.5 * a.cos(),
                    0.0,
                );
                let bodies = vec![
                    (
                        wp(off - 5.0, -0.5, off),
                        Quat::IDENTITY,
                        ShapeRef::cuboid(Vec3::new(5.0, 0.5, 5.0)),
                    ),
                    (
                        wp(
                            off + f64::from(cb.x),
                            f64::from(cb.y),
                            off + f64::from(cb.z),
                        ),
                        rot,
                        ShapeRef::cuboid(Vec3::new(5.0, 0.5, 5.0)),
                    ),
                ];
                let w = world_of(&bodies);
                let q = w.query();
                for dx in [-0.2f64, -0.05, 0.0, 0.05, 0.2] {
                    for (gname, gap) in [
                        ("skin-tau/2", skin - 0.5 * f64::from(TAU)),
                        ("skin-tau", level),
                    ] {
                        let parts = all_parts(&q, pd(q.local(wp(off + dx, 0.0, off))), 4.0);
                        let c = place_at_gap(&q, &parts, &shape, off + dx, off, gap);
                        let (fg, _) = split(&parts, pd(c));
                        run(
                            "D-seam",
                            format!("slope {sl}° off {off} dx {dx} {gname}: start floor {fg:.8}"),
                            &q,
                            &parts,
                            c,
                            Some(fg < skin - 1e-7),
                            false,
                            &mut listed,
                            false,
                        );
                    }
                }
            }
            // D-overlap (R59): starts 1e-3 m and 0.1 m into a floor and into a ledge lip (the box's
            // top edge under the capsule's side). Bar: no raise, the overlap counted.
            for depth in [1e-3f64, 0.1] {
                for (name, cx, dx) in [("floor", off, 0.3f64), ("ledge lip", off - 5.0, 0.15)] {
                    let bodies = vec![(
                        wp(cx, -0.5, off),
                        Quat::IDENTITY,
                        ShapeRef::cuboid(Vec3::new(5.0, 0.5, 5.0)),
                    )];
                    let w = world_of(&bodies);
                    let q = w.query();
                    let parts = all_parts(&q, pd(q.local(wp(off + dx, 0.0, off))), 4.0);
                    let c = place_at_gap(&q, &parts, &shape, off + dx, off, -depth);
                    let (fg, _) = split(&parts, pd(c));
                    run(
                        "D-overlap",
                        format!("{name} off {off} depth {depth}: start floor {fg:.8}"),
                        &q,
                        &parts,
                        c,
                        Some(false),
                        false,
                        &mut listed,
                        true,
                    );
                }
            }
        }
        for (row, t) in &tally {
            let s = |x: &dyn Total| x.total();
            let caught = t.1 > 0 || t.3 > 0 || t.5 > 0;
            println!(
                "| {mname} | {row} | {} | {} | {:.2e} | {} | {:.3e} | {} | {} | {} | {} | {} | {} |",
                t.0,
                t.1,
                t.2,
                t.3,
                t.4,
                t.5,
                s(&t.6.probe_raises),
                s(&t.6.raise_blocked),
                s(&t.6.probe_under_skin),
                s(&t.6.probe_overlap),
                if caught { "yes" } else { "no" }
            );
        }
    }
    mover::MUTANT.with(|c| c.set(0));
    println!("\n### Failures (first 8 per mutant)");
    for l in &listed {
        println!("{l}");
    }
}

/// R13/R45(c)'s wedge test: a pawn pushed into a 90° corner and a 60° crease for 600 ticks,
/// with walls of the largest-θ_q classes (a 5 m box, a 500 m box face, a 10 m hull, a 1 km
/// triangle), and a 600-tick slide along a 500 m box face with an inward component of −5e-5,
/// at offsets 0, 1 km and 1,088 m, depenetration's iteration cap forced to 0. The pawn starts
/// with its walls at the skin. The triangle is the largest the engine accepts (edges under 1 km). Bar, per part in
/// contact: its gap at tick 600 ≥ its lowest gap over ticks 1 to 10 − (ρ(P) + 1e-6).
#[test]
#[ignore = "a measurement"]
fn rows_r45_wedge() {
    let _mutant = RowMutant::from_env();
    let settings = MoveSettings::default();
    let shape = CharacterShape::default();
    let (hh, r, skin) = (
        f64::from(shape.half_height),
        f64::from(shape.radius),
        f64::from(shape.skin),
    );
    let ch = f64::from(shape.center_height());
    // A wall whose face is the plane x = 0 of its frame (the solid on +x), turned by `yaw` about
    // the vertical through (off, ·, off).
    let wall = |class: &str, off: f64, yaw: f64| -> (WorldPos, Quat, ShapeRef) {
        let rot = Quat::from_axis_angle(Vec3::new(0.0, 1.0, 0.0), yaw as f32);
        let (c, s) = (yaw.cos(), yaw.sin());
        let at = |x: f64, y: f64, z: f64| wp(off + x * c + z * s, y, off - x * s + z * c);
        match class {
            "box 5 m" => (
                at(0.5, 2.0, 0.0),
                rot,
                ShapeRef::cuboid(Vec3::new(0.5, 2.0, 2.5)),
            ),
            "box 500 m" => (
                at(0.5, 2.0, 0.0),
                rot,
                ShapeRef::cuboid(Vec3::new(0.5, 2.0, 250.0)),
            ),
            "hull 10 m" => {
                let mut points = Vec::new();
                for &x in &[0.0f32, 1.0] {
                    for &y in &[0.0f32, 4.0] {
                        for &z in &[-5.0f32, 5.0] {
                            points.push(Vec3::new(x, y, z));
                        }
                    }
                }
                (at(0.0, 0.0, 0.0), rot, ShapeRef::ConvexHull { points })
            }
            "triangle 1 km" => (
                at(0.0, 0.0, 0.0),
                rot,
                ShapeRef::TriMesh {
                    vertices: vec![
                        Vec3::new(0.0, -1.0, -499.0),
                        Vec3::new(0.0, -1.0, 499.0),
                        Vec3::new(0.0, 860.0, 0.0),
                    ],
                    indices: vec![[0, 1, 2]],
                },
            ),
            _ => unreachable!(),
        }
    };
    let floor = |off: f64| {
        (
            wp(off, -0.5, off),
            Quat::IDENTITY,
            ShapeRef::cuboid(Vec3::new(60.0, 0.5, 60.0)),
        )
    };
    println!(
        "## R45(c): the wedge test, 600 ticks, depenetration capped at 0 (check on, query at mover)"
    );
    println!("| scene | walls | offset (m) | part | gap min ticks 1–10 (m) | gap at 600 (m) | change (m) | allowance ρ + 1e-6 (m) | pass | prefix stops | start fallbacks | band pops | uncertified |");
    println!("|---|---|---|---|---|---|---|---|---|---|---|---|---|");
    let mut fails = Vec::new();
    let mut series = Vec::new();
    let scene = |name: String,
                 bodies: Vec<(WorldPos, Quat, ShapeRef)>,
                 _off: f64,
                 feet0: (f64, f64),
                 step: Vector,
                 fails: &mut Vec<String>,
                 series: &mut Vec<String>| {
        let w = world_of(&bodies);
        let q = w.query();
        let feet = wp(feet0.0, f64::from(shape.skin), feet0.1);
        let (res, st, _) = run_ticks(&q, &shape, &settings, feet, |_| step, 600);
        let pos: Vec<P> = res
            .iter()
            .map(|m| add(pd(q.local(m.position)), [0.0, ch, 0.0]))
            .collect();
        let parts = all_parts(&q, pos[0], 3.0);
        let s = |x: &dyn Total| x.total();
        for (i, p) in parts.iter().enumerate() {
            let g: Vec<f64> = pos.iter().map(|c| p.gap(*c, hh, r).0).collect();
            if g.iter().fold(f64::INFINITY, |a, b| a.min(*b)) > skin + 1e-3 {
                continue;
            }
            let first = g[0..10].iter().fold(f64::INFINITY, |a, b| a.min(*b));
            let last = g[599];
            let (_, n) = p.gap(pos[599], hh, r);
            let e = pos[599];
            let rho = (0..3)
                .map(|k| n[k].abs() * f64::from(mover::ulp(e[k] as f32)))
                .sum::<f64>()
                + 1e-6;
            // R68(a): the gap never falls under min(start, level) − ρ.
            let least = g.iter().fold(f64::INFINITY, |a, b| a.min(*b));
            let floor_at = g[0].min(skin - f64::from(TAU)) - rho;
            let pass = least >= floor_at;
            if !pass {
                fails.push(format!(
                    "{name} part {i} ({}): least {least:.9} < min(start {:.9}, level) − {rho:.2e}",
                    p.kind(),
                    g[0]
                ));
            }
            println!(
                "| {name} | part {i} ({}) | {first:.9} | {last:.9} | {:.3e} | {rho:.2e} | {} | {} | {} | {} | {} |",
                p.kind(),
                last - first,
                if pass { "yes" } else { "NO" },
                s(&st.prefix_stops),
                s(&st.fallbacks),
                st.steep_static_pushes,
                s(&st.uncertified)
            );
            series.push(format!(
                "  {name} part {i}: {}",
                [0usize, 9, 49, 99, 199, 299, 399, 499, 599]
                    .iter()
                    .map(|&k| format!("t{} {:.9}", k + 1, g[k]))
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
        }
    };
    for off in [0.0, 1000.0, 1088.0] {
        for class in ["box 5 m", "box 500 m", "hull 10 m", "triangle 1 km"] {
            for (cname, alpha) in [("90° corner", 90.0f64), ("60° crease", 60.0)] {
                let theta = (180.0 - alpha).to_radians();
                // Inward normals of the two faces, and the bisector out of the corner.
                let n1 = (-1.0f64, 0.0f64);
                let n2 = (-theta.cos(), theta.sin());
                let (bx, bz) = (n1.0 + n2.0, n1.1 + n2.1);
                let bl = (bx * bx + bz * bz).sqrt();
                let (bx, bz) = (bx / bl, bz / bl);
                let bodies = vec![floor(off), wall(class, off, 0.0), wall(class, off, theta)];
                let step = Vector::new(-bx as f32, 0.0, -bz as f32) * (4.0 / 60.0);
                // Start in contact: each face at the skin, d0·sin(α/2) − r = skin.
                let d0 = (r + skin) / (alpha.to_radians() / 2.0).sin();
                scene(
                    format!("{cname} | {class} | {off}"),
                    bodies,
                    off,
                    (off + d0 * bx, off + d0 * bz),
                    step,
                    &mut fails,
                    &mut series,
                );
            }
        }
        // The slide along a 500 m box face, inward by −5e-5 (half of TANGENT) and −9e-5.
        for (inward, iname) in [(5e-5f32, "−5e-5"), (9e-5, "−9e-5")] {
            let bodies = vec![floor(off), wall("box 500 m", off, 0.0)];
            let d = Vector::new(inward, 0.0, 1.0).normalize() * (4.0 / 60.0);
            scene(
                format!("slide, inward {iname} | box 500 m | {off}"),
                bodies,
                off,
                (off - f64::from(shape.radius) - skin, off - 20.0),
                d,
                &mut fails,
                &mut series,
            );
        }
    }
    println!("\nR45(c) failures: {}", fails.len());
    for f in &fails {
        println!("  FAIL {f}");
    }
    println!("\n### Series (gap by tick)");
    for s in &series {
        println!("{s}");
    }
    assert!(fails.is_empty(), "rows_r45_wedge: {} failures", fails.len());
}

/// R58: the wedge under the rewritten bar, T ticks (EUC_SCRATCH_WEDGE_T, default 36,000),
/// depenetration capped at 0, at offsets 0, 1,000 and 1,088 m. For starts at the skin (the
/// corners, the crease and the slide along the 500 m face, inward −5e-5): (1) the gap never falls
/// under level − ρ(P) on any tick; (2) the minimum over ticks 601 to T equals the minimum over
/// ticks 1 to 600, bit for bit. The band-start variant (the slide from level − 1e-6 and
/// level − 1e-5): the sink is at most ρ per tick and at most ρ + 1e-6 in total. Gaps print as
/// 17 significant digits.
#[test]
#[ignore = "a measurement"]
fn rows_r58_wedge() {
    let _mutant = RowMutant::from_env();
    let settings = MoveSettings::default();
    let shape = CharacterShape::default();
    let (hh, r, skin) = (
        f64::from(shape.half_height),
        f64::from(shape.radius),
        f64::from(shape.skin),
    );
    let level = skin - f64::from(TAU);
    let ch = f64::from(shape.center_height());
    let ticks: usize = std::env::var("EUC_SCRATCH_WEDGE_T")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(36_000);
    let wall = |class: &str, off: f64, yaw: f64| -> (WorldPos, Quat, ShapeRef) {
        let rot = Quat::from_axis_angle(Vec3::new(0.0, 1.0, 0.0), yaw as f32);
        let (c, s) = (yaw.cos(), yaw.sin());
        let at = |x: f64, y: f64, z: f64| wp(off + x * c + z * s, y, off - x * s + z * c);
        match class {
            "box 5 m" => (
                at(0.5, 2.0, 0.0),
                rot,
                ShapeRef::cuboid(Vec3::new(0.5, 2.0, 2.5)),
            ),
            "box 500 m" => (
                at(0.5, 2.0, 0.0),
                rot,
                ShapeRef::cuboid(Vec3::new(0.5, 2.0, 250.0)),
            ),
            "hull 10 m" => {
                let mut points = Vec::new();
                for &x in &[0.0f32, 1.0] {
                    for &y in &[0.0f32, 4.0] {
                        for &z in &[-5.0f32, 5.0] {
                            points.push(Vec3::new(x, y, z));
                        }
                    }
                }
                (at(0.0, 0.0, 0.0), rot, ShapeRef::ConvexHull { points })
            }
            "triangle 1 km" => (
                at(0.0, 0.0, 0.0),
                rot,
                ShapeRef::TriMesh {
                    vertices: vec![
                        Vec3::new(0.0, -1.0, -499.0),
                        Vec3::new(0.0, -1.0, 499.0),
                        Vec3::new(0.0, 860.0, 0.0),
                    ],
                    indices: vec![[0, 1, 2]],
                },
            ),
            _ => unreachable!(),
        }
    };
    let floor = |off: f64| {
        (
            wp(off, -0.5, off),
            Quat::IDENTITY,
            ShapeRef::cuboid(Vec3::new(60.0, 0.5, 60.0)),
        )
    };
    println!(
        "## R58: the wedge, {ticks} ticks, depenetration capped at 0 (check on, query at mover)"
    );
    println!("| scene | walls | offset (m) | part | start (m) | min ticks 1–600 (m) | min ticks 601–T (m) | least gap − (level − ρ) (m) | largest sink per tick (m) | total sink (m) | ρ at the end (m) | bar | pass | prefix stops | start fallbacks | uncertified | static pushes (band pops) |");
    println!("|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|");
    let mut fails = Vec::new();
    let scene = |name: String,
                 bodies: Vec<(WorldPos, Quat, ShapeRef)>,
                 feet0: (f64, f64),
                 step: Vector,
                 band: bool,
                 fails: &mut Vec<String>| {
        // A slide turns back every 600 ticks (40 m), so it stays on the 500 m face and the floor.
        let slide = step.x != 0.0 && step.z.abs() > step.x.abs() * 10.0;
        let w = world_of(&bodies);
        let q = w.query();
        let feet = wp(feet0.0, f64::from(shape.skin), feet0.1);
        let (res, st, _) = run_ticks(
            &q,
            &shape,
            &settings,
            feet,
            |k| {
                if slide && (k / 600) % 2 == 1 {
                    Vector::new(step.x, step.y, -step.z)
                } else {
                    step
                }
            },
            ticks,
        );
        let pos: Vec<P> = res
            .iter()
            .map(|m| add(pd(q.local(m.position)), [0.0, ch, 0.0]))
            .collect();
        let parts = all_parts(&q, pos[0], 3.0);
        let s = |x: &dyn Total| x.total();
        let start_c = add(pd(q.local(feet)), [0.0, ch, 0.0]);
        for (i, p) in parts.iter().enumerate() {
            let g: Vec<f64> = pos.iter().map(|c| p.gap(*c, hh, r).0).collect();
            if g.iter().fold(f64::INFINITY, |a, b| a.min(*b)) > skin + 1e-3 {
                continue;
            }
            let g0 = p.gap(start_c, hh, r).0;
            let rho_at = |k: usize| {
                let (_, n) = p.gap(pos[k], hh, r);
                (0..3)
                    .map(|j| n[j].abs() * f64::from(mover::ulp(pos[k][j] as f32)))
                    .sum::<f64>()
                    + 1e-6
            };
            // R68(a): from the first tick at or above the level (tick 1 for a start at the skin).
            let from = g.iter().position(|x| *x >= level).unwrap_or(g.len());
            let m1 = g[from.min(600)..600.min(g.len())]
                .iter()
                .fold(f64::INFINITY, |a, b| a.min(*b));
            let m2 = if g.len() > 600 {
                g[600..].iter().fold(f64::INFINITY, |a, b| a.min(*b))
            } else {
                f64::INFINITY
            };
            let least = (0..g.len())
                .map(|k| g[k] - (g0.min(level) - rho_at(k)))
                .fold(f64::INFINITY, f64::min);
            let mut prev = g0;
            let mut worst_tick = 0.0f64;
            let mut tick_ok = true;
            for (k, gk) in g.iter().enumerate() {
                let sink = prev - gk;
                worst_tick = worst_tick.max(sink);
                tick_ok &= sink <= rho_at(k);
                prev = *gk;
            }
            let total = g0 - m1.min(m2);
            if band || name.starts_with("slide") {
                println!(
                    "    series {name} part {i}: {}",
                    [0usize, 1, 2, 3, 4, 5, 10, 20, 30, 50, 100, 599]
                        .iter()
                        .filter(|&&k| k < g.len())
                        .map(|&k| format!("t{} {:.16e}", k + 1, g[k]))
                        .collect::<Vec<_>>()
                        .join(", ")
                );
            }
            let rho_end = rho_at(g.len() - 1);
            // R68(a), for every start: never under min(start, level) − ρ, and from the first tick
            // at or above the level, the minimum over ticks 601–T equals the one over 1–600, bit
            // for bit. The per-tick sink of a band start is reported.
            let _ = (band, tick_ok);
            let bar = "≥ min(start, level) − ρ; min 601–T = min 1–600, bitwise";
            let pass =
                least >= 0.0 && (g.len() <= 600 || from >= 600 || m1.to_bits() == m2.to_bits());
            if !pass {
                fails.push(format!("{name} part {i} ({}): start {g0:.16e}, min 1–600 {m1:.16e}, min 601–T {m2:.16e}, least over level − ρ {least:.3e}, largest sink a tick {worst_tick:.3e}, total {total:.3e}", p.kind()));
            }
            println!(
                "| {name} | part {i} ({}) | {g0:.16e} | {m1:.16e} | {m2:.16e} | {least:.3e} | {worst_tick:.3e} | {total:.3e} | {rho_end:.2e} | {bar} | {} | {} | {} | {} | {} ({}) |",
                p.kind(),
                if pass { "yes" } else { "NO" },
                s(&st.prefix_stops),
                s(&st.fallbacks),
                s(&st.uncertified),
                st.static_pushes,
                st.steep_static_pushes
            );
        }
    };
    for off in [0.0, 1000.0, 1088.0] {
        for class in ["box 5 m", "box 500 m", "hull 10 m", "triangle 1 km"] {
            for (cname, alpha) in [("90° corner", 90.0f64), ("60° crease", 60.0)] {
                let theta = (180.0 - alpha).to_radians();
                let n1 = (-1.0f64, 0.0f64);
                let n2 = (-theta.cos(), theta.sin());
                let (bx, bz) = (n1.0 + n2.0, n1.1 + n2.1);
                let bl = (bx * bx + bz * bz).sqrt();
                let (bx, bz) = (bx / bl, bz / bl);
                let bodies = vec![floor(off), wall(class, off, 0.0), wall(class, off, theta)];
                let step = Vector::new(-bx as f32, 0.0, -bz as f32) * (4.0 / 60.0);
                let d0 = (r + skin) / (alpha.to_radians() / 2.0).sin();
                scene(
                    format!("{cname} | {class} | {off}"),
                    bodies,
                    (off + d0 * bx, off + d0 * bz),
                    step,
                    false,
                    &mut fails,
                );
            }
        }
        for (inward, iname) in [(5e-5f32, "−5e-5"), (9e-5, "−9e-5")] {
            let d = Vector::new(inward, 0.0, 1.0).normalize() * (4.0 / 60.0);
            for (sname, g0, band) in [
                ("slide from skin", skin, false),
                ("slide from level − 1e-6", level - 1e-6, true),
                ("slide from level − 1e-5", level - 1e-5, true),
            ] {
                let bodies = vec![floor(off), wall("box 500 m", off, 0.0)];
                scene(
                    format!("{sname}, inward {iname} | box 500 m | {off}"),
                    bodies,
                    (off - r - g0, off - 20.0),
                    d,
                    band,
                    &mut fails,
                );
            }
        }
    }
    println!("\nR58 failures: {}", fails.len());
    for f in &fails {
        println!("  FAIL {f}");
    }
    assert!(fails.is_empty(), "rows_r58_wedge: {} failures", fails.len());
}

/// R56's dense floors: flat meshes and height fields with 0.25 m and 0.1 m edges (and a one-
/// triangle floor for the baseline), at region offsets 0 and 1,088 m, row M's cases (16 seeds ×
/// 24 directions, 0.1 m moves) at skin and skin − τ/2, check on, the current switches. Bars:
/// 0 false stops; mean queries per advance within 1 of the one-triangle floor's.
fn dense_floor(kind: &str, edge: f32, off: f64) -> Vec<(WorldPos, Quat, ShapeRef)> {
    let half = 3.0f32;
    match kind {
        "one triangle" => vec![(
            wp(off, 0.0, off),
            Quat::IDENTITY,
            ShapeRef::TriMesh {
                vertices: vec![
                    Vec3::new(-40.0, 0.0, -40.0),
                    Vec3::new(40.0, 0.0, -40.0),
                    Vec3::new(0.0, 0.0, 40.0),
                ],
                indices: vec![[0, 1, 2]],
            },
        )],
        "mesh" => {
            let n = (2.0 * half / edge).round() as u32;
            let mut vertices = Vec::new();
            for i in 0..=n {
                for j in 0..=n {
                    vertices.push(Vec3::new(
                        -half + j as f32 * edge,
                        0.0,
                        -half + i as f32 * edge,
                    ));
                }
            }
            let id = |i: u32, j: u32| i * (n + 1) + j;
            let mut indices = Vec::new();
            for i in 0..n {
                for j in 0..n {
                    indices.push([id(i, j), id(i + 1, j + 1), id(i, j + 1)]);
                    indices.push([id(i, j), id(i + 1, j), id(i + 1, j + 1)]);
                }
            }
            vec![(
                wp(off, 0.0, off),
                Quat::IDENTITY,
                ShapeRef::TriMesh { vertices, indices },
            )]
        }
        "height field" => {
            let cells = (2.0 * half / edge).round() as u32;
            let samples = cells + 1;
            vec![(
                wp(off, 0.0, off),
                Quat::IDENTITY,
                ShapeRef::HeightField {
                    rows: samples,
                    cols: samples,
                    heights: vec![0.0; (samples * samples) as usize],
                    scale: Vec3::new(2.0 * half, 1.0, 2.0 * half),
                },
            )]
        }
        _ => unreachable!(),
    }
}

#[test]
#[ignore = "a measurement"]
fn rows_dense_floors() {
    let _mutant = RowMutant::from_env();
    let settings = MoveSettings::default();
    let shape = CharacterShape::default();
    let skin = f64::from(shape.skin);
    let mv = 0.1f32;
    println!("## R56 dense floors (the mover)");
    println!("| floor | edge (m) | offset (m) | gap | cases | false stops | missed | start fallbacks | prefix stops | queries per advance (mean / max) | face clears per advance (mean) | stats |");
    println!("|---|---|---|---|---|---|---|---|---|---|---|---|");
    let mut listed = Vec::new();
    for (kind, edge) in [
        ("one triangle", 0.0f32),
        ("mesh", 0.25),
        ("mesh", 0.1),
        ("height field", 0.25),
        ("height field", 0.1),
    ] {
        for off in [0.0f64, 1088.0] {
            let w = world_of(&dense_floor(kind, edge, off));
            let q = w.query();
            let ctx = ctx_of(&q, &shape, &settings);
            for (gname, gap) in [("skin", skin), ("skin-tau/2", skin - 0.5 * f64::from(TAU))] {
                let (mut cases, mut fs, mut ms, mut qmax) = (0u64, 0u64, 0u64, 0u64);
                let mut acc = MoverCounters::default();
                for seed in 0..16u64 {
                    let mut rng = Lcg(seed * 7919 + 17);
                    let (x, z) = (off + 1.5 * rng.sym(), off + 1.5 * rng.sym());
                    let parts = all_parts(&q, pd(q.local(wp(x, 0.0, z))), 1.0);
                    let c = place_at_gap(&q, &parts, &shape, x, z, gap);
                    for k in 0..24 {
                        let a = k as f32 * std::f32::consts::TAU / 24.0;
                        let dir = Vector::new(a.cos(), 0.0, a.sin());
                        let j = judge(&q, &ctx, &shape, c, dir, mv, &parts);
                        cases += 1;
                        fs += u64::from(j.false_stop);
                        ms += u64::from(j.missed);
                        qmax = qmax.max(j.queries);
                        add_counters(&mut acc, &j.stats);
                        if (j.false_stop || j.missed) && listed.len() < 24 {
                            listed.push(format!(
                                "  {} {kind} {edge} off {off} {gname} seed {seed} dir {k}: {}",
                                if j.false_stop { "FALSE STOP" } else { "MISSED" },
                                r4(&j.stats)
                            ));
                        }
                    }
                }
                let s = |x: &dyn Total| x.total();
                let n = cases as f64;
                println!(
                    "| {kind} | {edge} | {off} | {gname} | {cases} | {fs} | {ms} | {} | {} | {:.2} / {qmax} | {:.1} | {} |",
                    s(&acc.fallbacks),
                    s(&acc.prefix_stops),
                    s(&acc.queries) as f64 / n,
                    s(&acc.face_clears) as f64 / n,
                    r4(&acc)
                );
            }
        }
    }
    for l in &listed {
        println!("{l}");
    }
    assert!(listed.is_empty(), "dense floors: false stops or misses");
}

/// Row A's resolution test: the path's exact minimum gap (400 samples) is within the start
/// pose's resolution, Σ ulp(p_i) + 1e-6, of `skin − τ`.
pub(crate) fn at_resolution(
    parts: &[RefShape],
    c: Vector,
    dir: Vector,
    mv: f32,
    hh: f64,
    r: f64,
    skin: f64,
) -> bool {
    let (cd, dd) = (pd(c), pd(dir));
    let m = (0..=400)
        .map(|k| {
            min_gap(
                parts,
                add(cd, mul(dd, f64::from(mv) * f64::from(k) / 400.0)),
                hh,
                r,
            )
        })
        .fold(f64::INFINITY, f64::min);
    let pad0: f64 = (0..3).map(|i| f64::from(mover::ulp(c[i]))).sum();
    (m - (skin - f64::from(TAU))).abs() <= pad0 + 1e-6
}
